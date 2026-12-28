use std::path::PathBuf;
use std::time::Duration;

use clap::Parser;
use clap_complete::Shell;
use tracing::level_filters::LevelFilter;

use crate::config::{ColorChoice, MAX_INTERVAL, MIN_INTERVAL, Settings, SymbolChoice};

/// Fast, clearly structured system monitor for the Linux terminal
///
/// Options win over the config file.
#[derive(Debug, Parser)]
#[command(version)]
pub struct Args {
    /// Seconds between two updates (0.1 to 60)
    #[arg(short, long, value_name = "SECONDS", value_parser = parse_interval)]
    pub interval: Option<Duration>,

    /// Start with the process tree
    #[arg(short, long)]
    pub tree: bool,

    /// Start with sums per service, app, container and virtual machine
    #[arg(short, long, conflicts_with = "tree")]
    pub groups: bool,

    /// Number of colors; over SSH, detection often finds too few
    #[arg(long, value_enum)]
    pub color: Option<ColorChoice>,

    /// Characters for graphs
    #[arg(long, value_enum)]
    pub symbols: Option<SymbolChoice>,

    /// Name of a btop theme or path of a .theme file
    #[arg(long, value_name = "THEME")]
    pub theme: Option<String>,

    /// Preset to start with: all, processes, system or one from the config file
    #[arg(short, long, value_name = "NAME")]
    pub preset: Option<String>,

    /// Measure for one interval, print the result and exit
    #[arg(long, requires = "json")]
    pub once: bool,

    /// Format of --once. Missing values are null, command lines are left out
    #[arg(long, requires = "once")]
    pub json: bool,

    /// Serve metrics for Prometheus without a terminal, until a signal ends it
    #[arg(long, conflicts_with = "once")]
    pub serve: bool,

    /// Print a commented config file with all defaults
    #[arg(long)]
    pub default_config: bool,

    /// Print the names of all themes that can be found
    #[arg(long)]
    pub list_themes: bool,

    /// Print a script that completes these options in a shell
    #[arg(long, value_name = "SHELL")]
    pub completions: Option<Shell>,

    /// Print the manual page
    #[arg(long)]
    pub man: bool,

    /// Config file [default: ~/.config/rattop/config.toml]
    #[arg(short, long, value_name = "FILE")]
    pub config: Option<PathBuf>,

    /// Detail of the log in ~/.local/state/rattop/rattop.log: off, error, warn, info, debug
    #[arg(long, value_name = "LEVEL", default_value = "warn")]
    pub log_level: LevelFilter,
}

impl Args {
    /// The settings from the file with the changes from the command line.
    pub fn apply(&self, mut settings: Settings) -> Settings {
        settings.interval = self.interval.unwrap_or(settings.interval);
        settings.color = self.color.unwrap_or(settings.color);
        settings.symbols = self.symbols.unwrap_or(settings.symbols);
        settings.theme = self.theme.clone().unwrap_or(settings.theme);
        settings.preset = self.preset.clone().unwrap_or(settings.preset);
        // One of them on the command line replaces the view from the file.
        if self.tree || self.groups {
            (settings.tree, settings.groups) = (self.tree, self.groups);
        }
        settings
    }
}

fn parse_interval(text: &str) -> Result<Duration, String> {
    match text.parse::<f64>() {
        Ok(seconds) if (MIN_INTERVAL..=MAX_INTERVAL).contains(&seconds) => {
            Ok(Duration::from_secs_f64(seconds))
        }
        _ => Err("must be a number from 0.1 to 60".into()),
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn arguments() {
        Args::command().debug_assert();
        let args = Args::try_parse_from(["rattop", "-i", "0.5", "--color", "256"]).unwrap();
        let file = Settings {
            theme: "nord".into(),
            tree: true,
            ..Settings::default()
        };
        let settings = args.apply(file);
        assert!(Args::try_parse_from(["rattop", "--once"]).is_err());
        assert_eq!(settings.interval, Duration::from_millis(500));
        assert_eq!(settings.color, ColorChoice::Ansi256);
        assert_eq!((&*settings.theme, settings.tree), ("nord", true));
        for bad in ["0", "61", "NaN", "x", "-1"] {
            assert!(Args::try_parse_from(["rattop", &format!("--interval={bad}")]).is_err());
        }
    }
}
