//! The file as it is written, with positions for error messages.

use std::collections::BTreeMap;
use std::ops::Range;
use std::time::Duration;

use anyhow::{Result, anyhow};
use serde::Deserialize;
use toml::Spanned;

use super::{
    ColorChoice, Colors, Config, MAX_INTERVAL, MIN_INTERVAL, Preset, Prometheus, Settings,
    SymbolChoice, default_presets,
};
use crate::app::{Rule, SortKey};
use crate::collect::PluginCommand;
use crate::model::{AlarmMetric, Panel};
use crate::theme::{Gradient, Stop, parse_color};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct File {
    interval: Option<Spanned<f64>>,
    theme: Option<String>,
    theme_background: Option<bool>,
    color: Option<ColorChoice>,
    symbols: Option<SymbolChoice>,
    preset: Option<Spanned<String>>,
    tree: Option<bool>,
    groups: Option<bool>,
    sort: Option<SortKey>,
    critical_temperature: Option<Spanned<f64>>,
    history_minutes: Option<Spanned<f64>>,
    colors: Stops,
    metric_colors: MetricColors,
    link_speed: BTreeMap<String, Spanned<f64>>,
    presets: Option<Vec<FilePreset>>,
    notifications: Option<bool>,
    alarms: Option<Vec<FileAlarm>>,
    container_names: bool,
    prometheus: FilePrometheus,
    plugins: Vec<FilePlugin>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FilePlugin {
    name: Spanned<String>,
    command: Spanned<Vec<String>>,
    interval: Option<Spanned<f64>>,
}

type Stops = Option<Spanned<Vec<Spanned<ColorStop>>>>;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct MetricColors {
    cpu: Stops,
    memory: Stops,
    swap: Stops,
    gpu: Stops,
    temperature: Stops,
    disk: Stops,
    network: Stops,
    pressure: Stops,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ColorStop {
    percent: f64,
    color: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FilePreset {
    name: String,
    panels: Spanned<Vec<Panel>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct FilePrometheus {
    enabled: bool,
    address: Option<Spanned<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileAlarm {
    metric: AlarmMetric,
    limit: Spanned<f64>,
    clear: Option<Spanned<f64>>,
    seconds: Option<Spanned<f64>>,
}

pub fn parse(text: &str) -> Result<Config> {
    let file: File = toml::from_str(text)?;
    let checker = Checker { text };
    let presets = checker.presets(file.presets)?;
    let default = Settings::default();
    let metrics = file.metric_colors;
    Ok(Config {
        settings: Settings {
            interval: match file.interval {
                Some(value) => Duration::from_secs_f64(checker.range(
                    "interval",
                    &value,
                    MIN_INTERVAL,
                    MAX_INTERVAL,
                )?),
                None => default.interval,
            },
            theme: file.theme.unwrap_or(default.theme),
            theme_background: file.theme_background.unwrap_or(default.theme_background),
            color: file.color.unwrap_or_default(),
            symbols: file.symbols.unwrap_or_default(),
            preset: match file.preset {
                Some(name) if presets.iter().any(|preset| preset.name == *name.get_ref()) => {
                    name.into_inner()
                }
                Some(name) => {
                    let message = format!("there is no preset \"{}\"", name.get_ref());
                    return Err(checker.error(name.span(), &message));
                }
                None => presets[0].name.clone(),
            },
            tree: file.tree.unwrap_or(default.tree),
            groups: file.groups.unwrap_or(default.groups),
            sort: file.sort.unwrap_or(default.sort),
            notifications: file.notifications.unwrap_or(default.notifications),
        },
        presets,
        colors: Colors {
            all: checker.gradient("colors", file.colors)?,
            cpu: checker.gradient("metric_colors.cpu", metrics.cpu)?,
            memory: checker.gradient("metric_colors.memory", metrics.memory)?,
            swap: checker.gradient("metric_colors.swap", metrics.swap)?,
            gpu: checker.gradient("metric_colors.gpu", metrics.gpu)?,
            temperature: checker.gradient("metric_colors.temperature", metrics.temperature)?,
            disk: checker.gradient("metric_colors.disk", metrics.disk)?,
            network: checker.gradient("metric_colors.network", metrics.network)?,
            pressure: checker.gradient("metric_colors.pressure", metrics.pressure)?,
        },
        critical_temperature: match file.critical_temperature {
            Some(value) => Some(checker.range("critical_temperature", &value, 40.0, 150.0)?),
            None => None,
        },
        history: match file.history_minutes {
            Some(value) => {
                let minutes = checker.range("history_minutes", &value, 1.0, 120.0)?;
                Duration::from_secs_f64(minutes * 60.0)
            }
            None => Config::default().history,
        },
        link_speed: checker.speeds(file.link_speed)?,
        alarms: checker.alarms(file.alarms)?,
        container_names: file.container_names,
        plugins: checker.plugins(file.plugins)?,
        prometheus: Prometheus {
            enabled: file.prometheus.enabled,
            address: match file.prometheus.address {
                Some(text) => text.get_ref().parse().map_err(|_| {
                    let message = format!(
                        "\"{}\" is no IP address and port like \"127.0.0.1:9469\"",
                        text.get_ref()
                    );
                    checker.error(text.span(), &message)
                })?,
                None => Prometheus::default().address,
            },
        },
    })
}

struct Checker<'a> {
    text: &'a str,
}

impl Checker<'_> {
    fn error(&self, span: Range<usize>, message: &str) -> anyhow::Error {
        let before = self.text.get(..span.start).unwrap_or_default();
        anyhow!("line {}: {message}", before.matches('\n').count() + 1)
    }

    fn range(&self, name: &str, value: &Spanned<f64>, min: f64, max: f64) -> Result<f64> {
        let number = *value.get_ref();
        if (min..=max).contains(&number) {
            return Ok(number);
        }
        let message = format!("{name} must be from {min} to {max}, not {number}");
        Err(self.error(value.span(), &message))
    }

    fn presets(&self, presets: Option<Vec<FilePreset>>) -> Result<Vec<Preset>> {
        let mut result = Vec::new();
        for preset in presets.unwrap_or_default() {
            if preset.panels.get_ref().is_empty() {
                let message = format!("preset \"{}\" needs at least one panel", preset.name);
                return Err(self.error(preset.panels.span(), &message));
            }
            result.push(Preset {
                name: preset.name,
                panels: preset.panels.into_inner(),
            });
        }
        if result.is_empty() {
            result = default_presets();
        }
        Ok(result)
    }

    fn alarms(&self, alarms: Option<Vec<FileAlarm>>) -> Result<Vec<Rule>> {
        let Some(alarms) = alarms else {
            return Ok(Rule::defaults());
        };
        let mut rules = Vec::new();
        for alarm in alarms {
            let metric = alarm.metric;
            let highest = if metric == AlarmMetric::Temperature {
                150.0
            } else {
                100.0
            };
            let limit = self.range("limit", &alarm.limit, 1.0, highest)?;
            let clear = match &alarm.clear {
                Some(clear) => {
                    let value = *clear.get_ref();
                    let (is_right, side) = if metric.counts_down() {
                        (value > limit, "above")
                    } else {
                        (value < limit && value > 0.0, "below")
                    };
                    if !is_right {
                        let message = format!("clear must be {side} limit, not {value}");
                        return Err(self.error(clear.span(), &message));
                    }
                    value
                }
                None => Rule::default_clear(metric, limit),
            };
            let seconds = match &alarm.seconds {
                Some(seconds) => self.range("seconds", seconds, 0.0, 86_400.0)?,
                None => 10.0,
            };
            rules.push(Rule {
                metric,
                limit,
                clear,
                time: Duration::from_secs_f64(seconds),
            });
        }
        Ok(rules)
    }

    fn plugins(&self, plugins: Vec<FilePlugin>) -> Result<Vec<PluginCommand>> {
        let mut result: Vec<PluginCommand> = Vec::new();
        for plugin in plugins {
            let name = plugin.name.get_ref();
            let problem = if name.trim().is_empty() || name.contains(char::is_control) {
                Some("a plugin needs a name".to_owned())
            } else if result.iter().any(|other| other.name == *name) {
                Some(format!("there are two plugins \"{name}\""))
            } else {
                None
            };
            if let Some(problem) = problem {
                return Err(self.error(plugin.name.span(), &problem));
            }
            let program = plugin.command.get_ref().first();
            if !program.is_some_and(|program| program.starts_with('/')) {
                let message = format!("command of \"{name}\" must begin with a full path");
                return Err(self.error(plugin.command.span(), &message));
            }
            let interval = plugin.interval.as_ref();
            let interval = interval.map(|value| self.range("interval", value, 1.0, 86_400.0));
            result.push(PluginCommand {
                name: plugin.name.into_inner(),
                command: plugin.command.into_inner(),
                interval: interval.transpose()?.map(Duration::from_secs_f64),
            });
        }
        Ok(result)
    }

    fn speeds(&self, speeds: BTreeMap<String, Spanned<f64>>) -> Result<BTreeMap<String, f64>> {
        let mut result = BTreeMap::new();
        for (name, speed) in speeds {
            let value = *speed.get_ref();
            if !(value > 0.0 && value.is_finite()) {
                let message = format!("link_speed.{name} must be greater than 0");
                return Err(self.error(speed.span(), &message));
            }
            result.insert(name, value);
        }
        Ok(result)
    }

    fn gradient(&self, name: &str, stops: Stops) -> Result<Option<Gradient>> {
        let Some(stops) = stops else {
            return Ok(None);
        };
        let span = stops.span();
        let mut result = Vec::new();
        for stop in stops.into_inner() {
            let span = stop.span();
            let ColorStop { percent, color } = stop.into_inner();
            if !(0.0..=100.0).contains(&percent) {
                let message = format!("{name}: percent must be from 0 to 100, not {percent}");
                return Err(self.error(span, &message));
            }
            let Some(rgb) = parse_color(&color) else {
                let message = format!("{name}: \"{color}\" is not a color like \"#4ec24e\"");
                return Err(self.error(span, &message));
            };
            result.push(Stop {
                percent,
                color: rgb,
            });
        }
        let gradient = Gradient::new(result);
        gradient
            .map(Some)
            .ok_or_else(|| self.error(span, &format!("{name} needs at least one color")))
    }
}
