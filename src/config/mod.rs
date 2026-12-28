//! `config.toml`: reading, checking and saving.

mod file;
mod save;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use clap::ValueEnum;
use serde::Deserialize;

use crate::app::{Rule, SortKey};
use crate::collect::PluginCommand;
use crate::model::Panel;
use crate::theme::{Depth, Gradient, Gradients};
use crate::ui::Symbols;

pub use save::save;

pub const TEMPLATE: &str = include_str!("default.toml");
pub const DEFAULT_THEME: &str = "default";
pub const MIN_INTERVAL: f64 = 0.1;
pub const MAX_INTERVAL: f64 = 60.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub settings: Settings,
    /// At least one.
    pub presets: Vec<Preset>,
    colors: Colors,
    /// Temperature in °C that counts as 100 %, instead of the limit of the sensor.
    pub critical_temperature: Option<f64>,
    /// How far the display can be rewound.
    pub history: Duration,
    /// Empty if there should be none.
    pub alarms: Vec<Rule>,
    /// Ask Docker and Podman for the names of containers.
    pub container_names: bool,
    pub prometheus: Prometheus,
    pub plugins: Vec<PluginCommand>,
    /// Mbit/s.
    link_speed: BTreeMap<String, f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prometheus {
    pub enabled: bool,
    pub address: SocketAddr,
}

impl Default for Prometheus {
    fn default() -> Self {
        Self {
            enabled: false,
            address: (Ipv4Addr::LOCALHOST, 9469).into(),
        }
    }
}

/// What the options menu can change.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub interval: Duration,
    pub theme: String,
    pub theme_background: bool,
    pub color: ColorChoice,
    pub symbols: SymbolChoice,
    pub preset: String,
    pub tree: bool,
    pub groups: bool,
    pub sort: SortKey,
    /// Show alarms on the desktop too.
    pub notifications: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    pub panels: Vec<Panel>,
}

/// Gradients that replace those of the theme.
#[derive(Clone, Debug, Default, PartialEq)]
struct Colors {
    all: Option<Gradient>,
    cpu: Option<Gradient>,
    memory: Option<Gradient>,
    swap: Option<Gradient>,
    gpu: Option<Gradient>,
    temperature: Option<Gradient>,
    disk: Option<Gradient>,
    network: Option<Gradient>,
    pressure: Option<Gradient>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(1),
            theme: DEFAULT_THEME.into(),
            theme_background: true,
            color: ColorChoice::Auto,
            symbols: SymbolChoice::Auto,
            preset: "all".into(),
            tree: false,
            groups: false,
            sort: SortKey::Cpu,
            notifications: false,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            presets: default_presets(),
            colors: Colors::default(),
            critical_temperature: None,
            history: Duration::from_secs(600),
            alarms: Rule::defaults(),
            container_names: false,
            prometheus: Prometheus::default(),
            plugins: Vec::new(),
            link_speed: BTreeMap::new(),
        }
    }
}

fn default_presets() -> Vec<Preset> {
    use Panel::{Cpu, Disks, Gpu, Memory, Network, Plugins, Processes};
    let preset = |name: &str, panels: &[Panel]| Preset {
        name: name.into(),
        panels: panels.to_vec(),
    };
    vec![
        preset("all", &Panel::ALL),
        preset("processes", &[Cpu, Processes]),
        preset("system", &[Cpu, Memory, Disks, Network, Gpu, Plugins]),
    ]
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

    pub fn parse(text: &str) -> Result<Self> {
        file::parse(text)
    }

    /// The gradients of the theme with the changes from the file.
    pub fn gradients(&self, theme: &Gradients) -> Gradients {
        let colors = &self.colors;
        let choose = |own: &Option<Gradient>, theme: &Gradient| {
            let chosen = own.as_ref().or(colors.all.as_ref());
            chosen.unwrap_or(theme).clone()
        };
        Gradients {
            cpu: choose(&colors.cpu, &theme.cpu),
            memory: choose(&colors.memory, &theme.memory),
            swap: choose(&colors.swap, &theme.swap),
            gpu: choose(&colors.gpu, &theme.gpu),
            temperature: choose(&colors.temperature, &theme.temperature),
            disk: choose(&colors.disk, &theme.disk),
            network: choose(&colors.network, &theme.network),
            pressure: choose(&colors.pressure, &theme.pressure),
        }
    }

    /// Bytes per second.
    pub fn link_speed(&self, interface: &str) -> Option<f64> {
        let mbit = self.link_speed.get(interface)?;
        Some(mbit * 1_000_000.0 / 8.0)
    }
}

pub fn default_path() -> Option<PathBuf> {
    Some(base_directory("XDG_CONFIG_HOME", ".config")?.join("rattop/config.toml"))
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum ColorChoice {
    #[default]
    Auto,
    Never,
    #[value(name = "16")]
    #[serde(rename = "16")]
    Ansi16,
    #[value(name = "256")]
    #[serde(rename = "256")]
    Ansi256,
    Truecolor,
}

impl ColorChoice {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Never,
        Self::Ansi16,
        Self::Ansi256,
        Self::Truecolor,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Never => "never",
            Self::Ansi16 => "16",
            Self::Ansi256 => "256",
            Self::Truecolor => "truecolor",
        }
    }

    pub fn depth(self) -> Option<Depth> {
        match self {
            Self::Auto => None,
            Self::Never => Some(Depth::None),
            Self::Ansi16 => Some(Depth::Ansi16),
            Self::Ansi256 => Some(Depth::Ansi256),
            Self::Truecolor => Some(Depth::TrueColor),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum SymbolChoice {
    #[default]
    Auto,
    Braille,
    Blocks,
}

impl SymbolChoice {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Braille, Self::Blocks];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Braille => "braille",
            Self::Blocks => "blocks",
        }
    }

    /// `term` is the environment variable `TERM`.
    pub fn choose(self, term: Option<&OsStr>) -> Symbols {
        match self {
            Self::Braille => Symbols::Braille,
            Self::Blocks => Symbols::Blocks,
            // The font of the Linux console has no braille.
            Self::Auto if term.is_some_and(|term| term == "linux") => Symbols::Blocks,
            Self::Auto => Symbols::Braille,
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;

    use super::*;
    use crate::model::AlarmMetric;

    #[test]
    fn template_contains_the_defaults() {
        assert_eq!(Config::parse(TEMPLATE).unwrap(), Config::default());
        assert_eq!(Config::parse("").unwrap(), Config::default());
    }

    #[test]
    fn commented_examples_are_valid() {
        // Prose has a sentence after the comment sign, examples have TOML.
        let is_example = |line: &str| {
            let text = line.trim_start_matches("# ").trim_start();
            text.starts_with(['[', '{', ']']) || text.contains(" = ")
        };
        let lines = TEMPLATE.lines().map(|line| match line.strip_prefix("# ") {
            Some(text) if is_example(line) => text,
            _ => line,
        });
        let config = Config::parse(&lines.collect::<Vec<_>>().join("\n")).unwrap();
        assert_eq!(config.presets, default_presets());
        assert_eq!(config.alarms, Rule::defaults());
        assert_eq!(config.critical_temperature, Some(95.0));
        assert!(config.colors.all == Some(Gradient::default()));
        assert!(config.colors.temperature.is_some());
        let plugin = PluginCommand {
            name: "backup".into(),
            command: vec!["/home/me/bin/backup-status".into(), "--short".into()],
            interval: Some(Duration::from_secs(60)),
        };
        assert_eq!(config.plugins, [plugin]);
    }

    #[test]
    fn single_metric_wins_over_general_colors() {
        let config = Config::parse(
            "colors = [{ percent = 0, color = \"#0000ff\" }]\n\
             [metric_colors]\n\
             cpu = [{ percent = 0, color = \"#ff0000\" }]\n\
             [link_speed]\n\
             wlan0 = 400\n",
        )
        .unwrap();
        let gradients = config.gradients(&Gradients::default());
        let color = |gradient: &Gradient| gradient.color(10.0, Depth::TrueColor);
        assert_eq!(color(&gradients.cpu), Color::Rgb(255, 0, 0));
        assert_eq!(color(&gradients.disk), Color::Rgb(0, 0, 255));
        assert_eq!(config.link_speed("wlan0"), Some(50_000_000.0));
        assert_eq!(config.link_speed("eth0"), None);
    }

    #[test]
    fn container_names() {
        assert!(!Config::default().container_names);
        assert!(
            Config::parse("container_names = true")
                .unwrap()
                .container_names
        );
    }

    #[test]
    fn alarms() {
        assert_eq!(Config::parse("alarms = []").unwrap().alarms, []);
        let text = "[[alarms]]\nmetric = \"temperature\"\nlimit = 80\nclear = 60\nseconds = 3";
        let rule = Rule {
            clear: 60.0,
            ..Rule::new(AlarmMetric::Temperature, 80.0, 3)
        };
        assert_eq!(Config::parse(text).unwrap().alarms, [rule]);
    }

    #[test]
    fn errors_name_line_and_problem() {
        let cases = [
            ("\nintervall = 1\n", 2, "intervall"),
            ("tree = false\ninterval = 0\n", 2, "0.1 to 60"),
            (
                "colors = [\n{ percent = 0, color = \"red\" },\n]",
                2,
                "\"red\" is not a color",
            ),
            (
                "colors = [\n{ percent = 120, color = \"#000000\" }]",
                2,
                "0 to 100",
            ),
            ("\n\ncolors = []", 3, "at least one"),
            ("[metric_colors]\ncpu = []", 2, "metric_colors.cpu"),
            ("[link_speed]\nwlan0 = 0", 2, "greater than 0"),
            ("history_minutes = 0", 1, "1 to 120"),
            ("[[alarms]]\nmetric = \"cpu\"\nlimit = 101", 3, "1 to 100"),
            (
                "[[alarms]]\nmetric = \"cpu\"\nlimit = 90\nclear = 95",
                4,
                "clear must be below",
            ),
            (
                "[[alarms]]\nmetric = \"battery\"\nlimit = 10\nclear = 5",
                4,
                "clear must be above",
            ),
            ("[[alarms]]\nmetric = \"rain\"\nlimit = 1", 2, "rain"),
            (
                "[prometheus]\naddress = \"localhost\"",
                2,
                "IP address and port",
            ),
            ("critical_temperature = 9", 1, "40 to 150"),
            ("\npreset = \"nope\"", 2, "there is no preset \"nope\""),
            (
                "preset = \"a\"\n[[presets]]\nname = \"a\"\npanels = []",
                4,
                "at least one panel",
            ),
            ("sort = \"size\"", 1, "size"),
            (
                "[[plugins]]\nname = \"a\"\ncommand = [\"a.sh\"]",
                3,
                "full path",
            ),
            ("[[plugins]]\nname = \"a\"\ncommand = []", 3, "full path"),
            (
                "[[plugins]]\nname = \" \"\ncommand = [\"/a\"]",
                2,
                "needs a name",
            ),
            (
                "[[plugins]]\nname = \"a\"\ncommand = [\"/a\"]\n\
                 [[plugins]]\nname = \"a\"\ncommand = [\"/a\"]",
                5,
                "two plugins",
            ),
            (
                "[[plugins]]\nname = \"a\"\ncommand = [\"/a\"]\ninterval = 0.1",
                4,
                "1 to 86400",
            ),
        ];
        for (text, line, part) in cases {
            let message = format!("{:#}", Config::parse(text).unwrap_err());
            assert!(message.contains(&format!("line {line}")), "{message}");
            assert!(message.contains(part), "{message}");
        }
    }

    #[test]
    fn only_a_chosen_file_must_exist() {
        assert!(Config::load(Some(Path::new("/nonexistent/config.toml"))).is_err());
    }
}
