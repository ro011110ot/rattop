use std::path::PathBuf;
use std::time::Duration;

use clap::{Parser, ValueEnum};
use tracing::level_filters::LevelFilter;

use crate::theme::Depth;
use crate::ui::Symbols;

/// Fast, clearly structured system monitor for the Linux terminal
#[derive(Debug, Parser)]
#[command(version)]
pub struct Args {
    /// Seconds between two updates (0.1 to 60)
    #[arg(short, long, default_value = "1", value_parser = parse_interval)]
    pub interval: Duration,

    /// Start with the process tree
    #[arg(short, long)]
    pub tree: bool,

    /// Number of colors; over SSH, detection often finds too few
    #[arg(long, value_enum, default_value_t)]
    pub color: ColorChoice,

    /// Characters for graphs
    #[arg(long, value_enum, default_value_t)]
    pub symbols: SymbolChoice,

    /// Config file [default: ~/.config/rstop/config.toml]
    #[arg(short, long, value_name = "FILE")]
    pub config: Option<PathBuf>,

    /// Detail of the log in ~/.local/state/rstop/rstop.log: off, error, warn, info, debug
    #[arg(long, value_name = "LEVEL", default_value = "warn")]
    pub log_level: LevelFilter,
}

fn parse_interval(text: &str) -> Result<Duration, String> {
    match text.parse::<f64>() {
        Ok(seconds) if (0.1..=60.0).contains(&seconds) => Ok(Duration::from_secs_f64(seconds)),
        _ => Err("must be a number from 0.1 to 60".into()),
    }
}

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum ColorChoice {
    #[default]
    Auto,
    Never,
    #[value(name = "16")]
    Ansi16,
    #[value(name = "256")]
    Ansi256,
    Truecolor,
}

impl ColorChoice {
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

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum SymbolChoice {
    #[default]
    Auto,
    Braille,
    Blocks,
}

impl SymbolChoice {
    pub fn choose(self) -> Symbols {
        match self {
            Self::Braille => Symbols::Braille,
            Self::Blocks => Symbols::Blocks,
            // The font of the Linux console has no braille.
            Self::Auto if std::env::var_os("TERM").is_some_and(|term| term == "linux") => {
                Symbols::Blocks
            }
            Self::Auto => Symbols::Braille,
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn arguments() {
        Args::command().debug_assert();
        let args = Args::try_parse_from(["rstop", "-i", "0.5", "--color", "256"]).unwrap();
        assert_eq!(args.interval, Duration::from_millis(500));
        assert_eq!(args.color.depth(), Some(Depth::Ansi256));
        for bad in ["0", "61", "NaN", "x", "-1"] {
            assert!(Args::try_parse_from(["rstop", &format!("--interval={bad}")]).is_err());
        }
    }
}
