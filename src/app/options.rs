//! The settings of the options menu.

use std::time::Duration;

use super::SortKey;
use crate::config::{ColorChoice, Settings, SymbolChoice};

/// Milliseconds.
const INTERVALS: [u64; 9] = [100, 200, 500, 1000, 2000, 5000, 10_000, 30_000, 60_000];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Interval,
    Theme,
    ThemeBackground,
    Color,
    Symbols,
    Preset,
    Tree,
    Groups,
    Sort,
    Notifications,
}

impl Setting {
    pub const ALL: [Self; 10] = [
        Self::Interval,
        Self::Theme,
        Self::ThemeBackground,
        Self::Color,
        Self::Symbols,
        Self::Preset,
        Self::Tree,
        Self::Groups,
        Self::Sort,
        Self::Notifications,
    ];

    /// The name in the config file.
    pub fn key(self) -> &'static str {
        match self {
            Self::Interval => "interval",
            Self::Theme => "theme",
            Self::ThemeBackground => "theme_background",
            Self::Color => "color",
            Self::Symbols => "symbols",
            Self::Preset => "preset",
            Self::Tree => "tree",
            Self::Groups => "groups",
            Self::Sort => "sort",
            Self::Notifications => "notifications",
        }
    }

    pub fn meaning(self) -> &'static str {
        match self {
            Self::Interval => "seconds between two updates",
            Self::Theme => "own and btop themes",
            Self::ThemeBackground => "background color of the theme",
            Self::Color => "number of colors",
            Self::Symbols => "characters for graphs",
            Self::Preset => "panels at the start",
            Self::Tree => "process tree",
            Self::Groups => "processes by service, app and container",
            Self::Sort => "column that sorts the processes",
            Self::Notifications => "alarms on the desktop too",
        }
    }

    pub fn text(self, settings: &Settings) -> String {
        let on_off = |on| if on { "on" } else { "off" }.to_owned();
        match self {
            Self::Interval => format!("{:.1}", settings.interval.as_secs_f64()),
            Self::Theme => settings.theme.clone(),
            Self::ThemeBackground => on_off(settings.theme_background),
            Self::Color => settings.color.name().into(),
            Self::Symbols => settings.symbols.name().into(),
            Self::Preset => settings.preset.clone(),
            Self::Tree => on_off(settings.tree),
            Self::Groups => on_off(settings.groups),
            Self::Sort => settings.sort.name().into(),
            Self::Notifications => on_off(settings.notifications),
        }
    }

    pub fn change(self, settings: &mut Settings, by: isize, themes: &[String], presets: &[String]) {
        match self {
            Self::Interval => settings.interval = step_interval(settings.interval, by),
            Self::Theme => settings.theme = step(themes, &settings.theme, by),
            Self::ThemeBackground => settings.theme_background = !settings.theme_background,
            Self::Color => settings.color = step(&ColorChoice::ALL, &settings.color, by),
            Self::Symbols => settings.symbols = step(&SymbolChoice::ALL, &settings.symbols, by),
            Self::Preset => settings.preset = step(presets, &settings.preset, by),
            Self::Tree => settings.tree = !settings.tree,
            Self::Groups => settings.groups = !settings.groups,
            Self::Sort => settings.sort = step(&SortKey::ALL, &settings.sort, by),
            Self::Notifications => settings.notifications = !settings.notifications,
        }
    }
}

/// The next entry of a list that starts again at its end.
pub fn step<T: Clone + PartialEq>(all: &[T], now: &T, by: isize) -> T {
    let Ok(count) = isize::try_from(all.len()) else {
        return now.clone();
    };
    if count == 0 {
        return now.clone();
    }
    let position = all.iter().position(|entry| entry == now);
    let position = position.map_or(0, |at| (at as isize + by).rem_euclid(count));
    all[position as usize].clone()
}

/// The next longer or shorter step, also from a value between two steps.
pub fn step_interval(now: Duration, by: isize) -> Duration {
    let mut steps = INTERVALS.map(Duration::from_millis).into_iter();
    let next = if by > 0 {
        steps.find(|step| *step > now)
    } else {
        steps.rfind(|step| *step < now)
    };
    next.unwrap_or(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_have_ends() {
        let ms = Duration::from_millis;
        assert_eq!(step_interval(ms(1000), 1), ms(2000));
        assert_eq!(step_interval(ms(1500), -1), ms(1000));
        assert_eq!(step_interval(ms(100), -1), ms(100));
        assert_eq!(step_interval(ms(60_000), 1), ms(60_000));
    }

    #[test]
    fn lists_start_again() {
        assert_eq!(step(&[1, 2, 3], &3, 1), 1);
        assert_eq!(step(&[1, 2, 3], &1, -1), 3);
        assert_eq!(step(&[1, 2, 3], &9, 1), 1);
        assert_eq!(step(&[], &9, 1), 9);
    }
}
