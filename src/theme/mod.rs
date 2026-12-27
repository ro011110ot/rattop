//! Colors. One shared function turns a percentage into a color for every metric.

use std::ffi::OsStr;

use ratatui::crossterm::style::{available_color_count, force_color_output};
use ratatui::style::{Color, Modifier, Style};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    None,
    Ansi16,
    Ansi256,
    TrueColor,
}

/// `chosen` comes from the command line. Detection is a guess, above all over SSH.
pub fn depth(chosen: Option<Depth>, no_color: Option<&OsStr>) -> Depth {
    if let Some(depth) = chosen {
        // Otherwise crossterm still drops all colors when NO_COLOR is set.
        force_color_output(depth != Depth::None);
        return depth;
    }
    if no_color.is_some_and(|value| !value.is_empty()) {
        return Depth::None;
    }
    match available_color_count() {
        u16::MAX => Depth::TrueColor,
        256 => Depth::Ansi256,
        _ => Depth::Ansi16,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    Cpu,
    Memory,
    Swap,
    Gpu,
    Temperature,
    Disk,
    Network,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub percent: f64,
    pub color: (u8, u8, u8),
}

/// At least one stop, sorted by percent.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient(Vec<Stop>);

impl Default for Gradient {
    fn default() -> Self {
        let stop = |percent, color| Stop { percent, color };
        Self(vec![
            stop(0.0, (0x4e, 0xc2, 0x4e)),
            stop(50.0, (0xe6, 0xd0, 0x3c)),
            stop(75.0, (0xf0, 0x8c, 0x28)),
            stop(90.0, (0xe6, 0x3c, 0x3c)),
        ])
    }
}

impl Gradient {
    pub fn new(mut stops: Vec<Stop>) -> Option<Self> {
        let valid = |stop: &Stop| (0.0..=100.0).contains(&stop.percent);
        if stops.is_empty() || !stops.iter().all(valid) {
            return None;
        }
        stops.sort_by(|a, b| a.percent.total_cmp(&b.percent));
        Some(Self(stops))
    }

    /// The color for a percentage. Values outside of the range use the nearest stop.
    pub fn color(&self, percent: f64, depth: Depth) -> Color {
        let after = self.0.partition_point(|stop| stop.percent <= percent);
        let Some(low) = self.0.get(after.saturating_sub(1)) else {
            return Color::Reset;
        };
        // 16 colors cannot fade, so the color changes at each stop.
        if depth == Depth::Ansi16 {
            return ansi16(low.color);
        }
        let mixed = match self.0.get(after) {
            Some(high) if after > 0 => {
                let part = (percent - low.percent) / (high.percent - low.percent);
                mix(low.color, high.color, part)
            }
            _ => low.color,
        };
        match depth {
            Depth::None => Color::Reset,
            Depth::Ansi256 => Color::Indexed(ansi256(mixed)),
            _ => Color::Rgb(mixed.0, mixed.1, mixed.2),
        }
    }
}

fn mix(a: (u8, u8, u8), b: (u8, u8, u8), part: f64) -> (u8, u8, u8) {
    let one = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * part).round() as u8;
    (one(a.0, b.0), one(a.1, b.1), one(a.2, b.2))
}

fn distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
    let one = |a: u8, b: u8| u32::from(a.abs_diff(b)).pow(2);
    one(a.0, b.0) + one(a.1, b.1) + one(a.2, b.2)
}

/// Nearest color of the 6x6x6 cube or the grey ramp.
fn ansi256(color: (u8, u8, u8)) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let nearest = |value: u8| (0..6_u8).min_by_key(|&i| LEVELS[usize::from(i)].abs_diff(value));
    let level = |value| nearest(value).unwrap_or(0);
    let (r, g, b) = (level(color.0), level(color.1), level(color.2));
    let cube = [r, g, b].map(|i| LEVELS[usize::from(i)]);
    let average = (u16::from(color.0) + u16::from(color.1) + u16::from(color.2)) / 3;
    let step = (average.saturating_sub(3) / 10).min(23) as u8;
    let grey = 8 + step * 10;
    if distance(color, (grey, grey, grey)) < distance(color, (cube[0], cube[1], cube[2])) {
        232 + step
    } else {
        16 + 36 * r + 6 * g + b
    }
}

/// Orange has no counterpart; light red keeps it apart from yellow and red.
fn ansi16(color: (u8, u8, u8)) -> Color {
    const COLORS: [((u8, u8, u8), Color); 9] = [
        ((78, 194, 78), Color::Green),
        ((230, 208, 60), Color::Yellow),
        ((240, 140, 40), Color::LightRed),
        ((230, 60, 60), Color::Red),
        ((60, 100, 230), Color::Blue),
        ((190, 70, 200), Color::Magenta),
        ((60, 200, 210), Color::Cyan),
        ((235, 235, 235), Color::White),
        ((90, 90, 90), Color::DarkGray),
    ];
    let nearest = COLORS.iter().min_by_key(|(rgb, _)| distance(color, *rgb));
    nearest.map_or(Color::Reset, |(_, name)| *name)
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub depth: Depth,
    pub gradients: Gradients,
    pub title: Style,
    pub border: Style,
    pub dim: Style,
    pub key: Style,
    pub selected: Style,
    pub warning: Style,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gradients {
    pub cpu: Gradient,
    pub memory: Gradient,
    pub swap: Gradient,
    pub gpu: Gradient,
    pub temperature: Gradient,
    pub disk: Gradient,
    pub network: Gradient,
}

impl Theme {
    pub fn new(depth: Depth, gradients: Gradients) -> Self {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let color = |rgb: (u8, u8, u8), ansi: Color| match depth {
            Depth::None => Style::new(),
            Depth::Ansi16 => Style::new().fg(ansi),
            Depth::Ansi256 => Style::new().fg(Color::Indexed(ansi256(rgb))),
            Depth::TrueColor => Style::new().fg(Color::Rgb(rgb.0, rgb.1, rgb.2)),
        };
        Self {
            depth,
            gradients,
            title: bold,
            border: color((0x5a, 0x64, 0x78), Color::DarkGray),
            dim: color((0x8c, 0x94, 0xa4), Color::Gray),
            key: color((0x64, 0xb4, 0xf0), Color::Cyan).add_modifier(Modifier::BOLD),
            selected: Style::new().add_modifier(Modifier::REVERSED),
            warning: color((0xf0, 0x8c, 0x28), Color::Yellow).add_modifier(Modifier::BOLD),
        }
    }

    pub fn percent(&self, metric: Metric, percent: f64) -> Style {
        if self.depth == Depth::None {
            return Style::new();
        }
        let gradients = &self.gradients;
        let gradient = match metric {
            Metric::Cpu => &gradients.cpu,
            Metric::Memory => &gradients.memory,
            Metric::Swap => &gradients.swap,
            Metric::Gpu => &gradients.gpu,
            Metric::Temperature => &gradients.temperature,
            Metric::Disk => &gradients.disk,
            Metric::Network => &gradients.network,
        };
        Style::new().fg(gradient.color(percent, self.depth))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_and_values_between() {
        let gradient = Gradient::default();
        let color = |percent| gradient.color(percent, Depth::TrueColor);
        assert_eq!(color(0.0), Color::Rgb(0x4e, 0xc2, 0x4e));
        assert_eq!(color(25.0), Color::Rgb(154, 201, 69));
        assert_eq!(color(50.0), Color::Rgb(0xe6, 0xd0, 0x3c));
        assert_eq!(color(75.0), Color::Rgb(0xf0, 0x8c, 0x28));
        for red in [90.0, 100.0, 250.0] {
            assert_eq!(color(red), Color::Rgb(0xe6, 0x3c, 0x3c));
        }
        assert_eq!(color(-5.0), color(0.0));
    }

    #[test]
    fn sixteen_colors_change_at_the_stops() {
        let gradient = Gradient::default();
        let color = |percent| gradient.color(percent, Depth::Ansi16);
        assert_eq!(color(49.0), Color::Green);
        assert_eq!(color(50.0), Color::Yellow);
        assert_eq!(color(80.0), Color::LightRed);
        assert_eq!(color(95.0), Color::Red);
    }

    #[test]
    fn cube_and_grey() {
        assert_eq!(ansi256((255, 0, 0)), 196);
        assert_eq!(ansi256((128, 128, 128)), 244);
        assert_eq!(ansi256((255, 255, 255)), 231);
    }

    #[test]
    fn no_color_means_no_color_at_all() {
        let theme = Theme::new(Depth::None, Gradients::default());
        for style in [theme.key, theme.dim, theme.percent(Metric::Cpu, 99.0)] {
            assert_eq!((style.fg, style.bg), (None, None));
        }
        assert_eq!(depth(None, Some(OsStr::new("1"))), Depth::None);
    }

    #[test]
    fn invalid_gradients() {
        assert_eq!(Gradient::new(Vec::new()), None);
        let stop = Stop {
            percent: f64::NAN,
            color: (0, 0, 0),
        };
        assert_eq!(Gradient::new(vec![stop]), None);
    }
}
