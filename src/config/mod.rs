//! `config.toml`. For now only colors and the limits that the kernel cannot tell us.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::theme::{Gradient, Gradients, Stop};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Color stops for all metrics.
    colors: Option<Vec<ColorStop>>,
    /// Color stops for single metrics.
    metric_colors: MetricColors,
    /// Temperature in °C that counts as 100 %, instead of the limit of the sensor.
    pub critical_temperature: Option<f64>,
    /// Speed in Mbit/s for interfaces that do not report one, such as Wi-Fi.
    link_speed: BTreeMap<String, f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct MetricColors {
    cpu: Option<Vec<ColorStop>>,
    memory: Option<Vec<ColorStop>>,
    swap: Option<Vec<ColorStop>>,
    gpu: Option<Vec<ColorStop>>,
    temperature: Option<Vec<ColorStop>>,
    disk: Option<Vec<ColorStop>>,
    network: Option<Vec<ColorStop>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ColorStop {
    percent: f64,
    color: String,
}

impl Config {
    /// A missing file is only an error if the user has asked for this very file.
    pub fn load(chosen: Option<&Path>) -> Result<Self> {
        let Some(path) = chosen.map(Path::to_owned).or_else(default_path) else {
            return Ok(Self::default());
        };
        match fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text).with_context(|| format!("in {}", path.display())),
            Err(error) if error.kind() == ErrorKind::NotFound && chosen.is_none() => {
                Ok(Self::default())
            }
            Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    fn parse(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text)?;
        config.gradients()?;
        if let Some(limit) = config.critical_temperature {
            ensure!(
                (40.0..=150.0).contains(&limit),
                "critical_temperature must be between 40 and 150, not {limit}"
            );
        }
        for (name, speed) in &config.link_speed {
            ensure!(*speed > 0.0, "link_speed.{name} must be greater than 0");
        }
        Ok(config)
    }

    pub fn gradients(&self) -> Result<Gradients> {
        let general = gradient("colors", self.colors.as_deref(), &Gradient::default())?;
        let single = |name: &str, stops: &Option<Vec<ColorStop>>| {
            gradient(&format!("metric_colors.{name}"), stops.as_deref(), &general)
        };
        let metrics = &self.metric_colors;
        Ok(Gradients {
            cpu: single("cpu", &metrics.cpu)?,
            memory: single("memory", &metrics.memory)?,
            swap: single("swap", &metrics.swap)?,
            gpu: single("gpu", &metrics.gpu)?,
            temperature: single("temperature", &metrics.temperature)?,
            disk: single("disk", &metrics.disk)?,
            network: single("network", &metrics.network)?,
        })
    }

    /// Bytes per second.
    pub fn link_speed(&self, interface: &str) -> Option<f64> {
        let mbit = self.link_speed.get(interface)?;
        Some(mbit * 1_000_000.0 / 8.0)
    }
}

fn gradient(name: &str, stops: Option<&[ColorStop]>, default: &Gradient) -> Result<Gradient> {
    let Some(stops) = stops else {
        return Ok(default.clone());
    };
    let stops = stops
        .iter()
        .map(|stop| {
            let color = parse_color(&stop.color).with_context(|| {
                format!("{name}: \"{}\" is not a color like #4ec24e", stop.color)
            })?;
            Ok(Stop {
                percent: stop.percent,
                color,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Gradient::new(stops)
        .with_context(|| format!("{name}: needs at least one stop, with percent from 0 to 100"))
}

fn parse_color(text: &str) -> Option<(u8, u8, u8)> {
    let hex = text.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    let value = u32::from_str_radix(hex, 16).ok()?;
    let [_, red, green, blue] = value.to_be_bytes();
    Some((red, green, blue))
}

fn default_path() -> Option<PathBuf> {
    Some(base_directory("XDG_CONFIG_HOME", ".config")?.join("rstop/config.toml"))
}

/// The XDG directory, or its default below the home directory.
pub fn base_directory(variable: &str, default: &str) -> Option<PathBuf> {
    let absolute = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    absolute(variable).or_else(|| Some(absolute("HOME")?.join(default)))
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;

    use super::*;
    use crate::theme::Depth;

    #[test]
    fn single_metric_wins_over_general_colors() {
        let config = Config::parse(
            "critical_temperature = 90\n\
             colors = [{ percent = 0, color = \"#0000ff\" }]\n\
             [metric_colors]\n\
             cpu = [{ percent = 0, color = \"#ff0000\" }]\n\
             [link_speed]\n\
             wlan0 = 400\n",
        )
        .unwrap();
        let gradients = config.gradients().unwrap();
        let color = |gradient: &Gradient| gradient.color(10.0, Depth::TrueColor);
        assert_eq!(color(&gradients.cpu), Color::Rgb(255, 0, 0));
        assert_eq!(color(&gradients.disk), Color::Rgb(0, 0, 255));
        assert_eq!(config.link_speed("wlan0"), Some(50_000_000.0));
        assert_eq!(config.link_speed("eth0"), None);
    }

    #[test]
    fn errors_name_the_problem() {
        let message = |text: &str| format!("{:#}", Config::parse(text).unwrap_err());
        assert!(message("\nintervall = 1\n").contains("line 2"));
        let color = "colors = [{ percent = 0, color = \"red\" }]";
        assert!(message(color).contains("\"red\" is not a color"));
        assert!(message("colors = [{ percent = 120, color = \"#000000\" }]").contains("0 to 100"));
        assert!(message("[link_speed]\nwlan0 = 0").contains("wlan0"));
        assert!(message("critical_temperature = 9").contains("between 40"));
    }

    #[test]
    fn only_a_chosen_file_must_exist() {
        assert!(Config::load(Some(Path::new("/nonexistent/config.toml"))).is_err());
    }
}
