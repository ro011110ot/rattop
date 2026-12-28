//! Draws the state of the app. Everything here only reads.

mod areas;
mod format;
mod panels;
mod popup;
#[cfg(test)]
mod screenshot;
#[cfg(test)]
mod tests;
mod timeline;
mod widgets;

pub use popup::HELP;

use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use crate::app::{App, Mode};
use crate::model::{Alarm, Battery, BatteryState, Panel, Sample};
use crate::theme::Theme;

pub use areas::{Areas, Hit};
pub use widgets::Symbols;

/// Everything a panel needs besides its area.
pub struct View<'a> {
    pub app: &'a App,
    pub theme: &'a Theme,
    pub symbols: Symbols,
    /// The moment on the screen, which can be in the past.
    pub now: Instant,
    pub real_now: Instant,
}

impl View<'_> {
    /// A note for the title if a collector has stopped sending.
    fn age<T>(&self, sample: &Sample<T>) -> Option<Span<'static>> {
        self.age_after(sample, self.app.interval() * 4 + Duration::from_secs(6))
    }

    fn age_after<T>(&self, sample: &Sample<T>, limit: Duration) -> Option<Span<'static>> {
        let age = self.now.saturating_duration_since(sample.at()?);
        (age > limit).then(|| {
            let text = format!("{} s old", age.as_secs());
            Span::styled(text, self.theme.warning)
        })
    }

    /// A mark for the title of the panel that has the problem.
    fn alarm(&self, panel: Panel) -> Option<Span<'static>> {
        let mut alarms = self.app.snapshot.alarms.iter();
        let found = alarms.any(|alarm| alarm.metric.panel() == Some(panel));
        found.then(|| Span::styled("ALARM", self.theme.warning))
    }

    fn border(&self, panel: Panel, normal: Style) -> Style {
        if self.app.focus == panel {
            self.theme.key
        } else {
            normal
        }
    }
}

pub fn draw(frame: &mut Frame, areas: &Areas, view: &View) {
    let buf = frame.buffer_mut();
    buf.set_style(buf.area, view.theme.base);
    header(view, areas.header, buf);
    if let Some(area) = areas.cpu {
        panels::cpu::draw(view, area, buf);
    }
    if let Some(area) = areas.memory {
        panels::memory::draw(view, area, buf);
    }
    if let Some(area) = areas.disks {
        panels::disks::draw(view, area, buf);
    }
    if let Some(area) = areas.network {
        panels::network::draw(view, areas.gpu_line, area, buf);
    }
    if let Some(area) = areas.gpu {
        panels::gpu::draw(view, area, buf);
    }
    for (index, area) in &areas.plugins {
        if let Some(plugin) = view.app.snapshot.plugins.get(*index) {
            panels::plugin::draw(view, plugin, *area, buf);
        }
    }
    if !areas.processes.is_empty() {
        panels::processes::draw(view, areas, buf);
    }
    if let Some(area) = areas.timeline {
        timeline::draw(view, area, buf);
    }
    footer(view, areas.footer, buf);
    if let Some(dialog) = &view.app.dialog {
        popup::draw(view, dialog, buf);
    }
}

fn header(view: &View, area: Rect, buf: &mut Buffer) {
    let (app, theme) = (view.app, view.theme);
    let snapshot = &app.snapshot;
    let mut line = Line::from(vec![
        Span::styled("rattop", theme.key),
        format!("  {}", app.host).into(),
    ]);
    let interval = format!("{:.1}s", app.interval().as_secs_f64());
    // A style of the whole line would also color everything to the left of it.
    let interval = Line::from(Span::styled(interval, theme.dim));
    let room = usize::from(area.width).saturating_sub(interval.width() + 2);
    // Most important first. What does not fit is left out.
    let mut add = |part: Vec<Span<'static>>| {
        let width: usize = part.iter().map(Span::width).sum();
        let fits = line.width() + 2 + width <= room;
        if fits {
            line.push_span("  ");
            line.extend(part);
        }
        fits
    };
    if let Some(at) = app.stopped_at() {
        let age = view.real_now.saturating_duration_since(at).as_secs_f64();
        let text = match app.rewound_to() {
            Some(_) => format!("NOT LIVE, {} ago", format::duration(age)),
            None => format!("PAUSED {}", format::duration(age)),
        };
        add(vec![Span::styled(text, theme.warning)]);
    }
    if !snapshot.alarms.is_empty() {
        let texts: Vec<_> = snapshot.alarms.iter().map(Alarm::text).collect();
        let count = texts.len();
        let versions = [
            format!("ALARM {}", texts.join(", ")),
            format!("ALARMS: {count}"),
        ];
        // The first one that fits.
        let _ = versions
            .into_iter()
            .any(|text| add(vec![Span::styled(text, theme.warning)]));
    }
    let cpu = snapshot.cpu.get();
    if let Some([one, five, fifteen]) = cpu.and_then(|cpu| cpu.load) {
        let text = format!("{one:.2} {five:.2} {fifteen:.2}");
        add(vec![Span::styled("load ", theme.dim), text.into()]);
    }
    if let Some(battery) = snapshot.battery.get() {
        add(self::battery(view, battery));
    }
    if let Some(count) = snapshot.process_count {
        add(vec![
            Span::styled("procs ", theme.dim),
            count.to_string().into(),
        ]);
    }
    if let Some(uptime) = cpu.and_then(|cpu| cpu.uptime) {
        let text = format::span(uptime);
        add(vec![Span::styled("up ", theme.dim), text.into()]);
    }
    let fits = line.width() <= room;
    line.render(area, buf);
    if fits {
        interval.right_aligned().render(area, buf);
    }
}

/// `bat 87% -12.3W 2h 10m`
fn battery(view: &View, battery: &Battery) -> Vec<Span<'static>> {
    let theme = view.theme;
    let sign = match battery.state {
        BatteryState::Discharging => "-",
        BatteryState::Charging => "+",
        BatteryState::Idle => "",
    };
    let is_low = battery.percent.is_some_and(|percent| percent <= 20.0);
    let style = if is_low && battery.state == BatteryState::Discharging {
        theme.warning
    } else {
        Style::new()
    };
    let mut text = format::percent(battery.percent).trim_start().to_owned();
    if let Some(watts) = battery.watts {
        text.push_str(&format!(" {sign}{watts:.1}W"));
    }
    if let Some(seconds) = battery.seconds {
        text.push_str(&format!(" {}", format::span(seconds)));
    }
    vec![Span::styled("bat ", theme.dim), Span::styled(text, style)]
}

fn footer(view: &View, area: Rect, buf: &mut Buffer) {
    let (app, theme) = (view.app, view.theme);
    if app.mode() == Mode::Filter {
        let view = &app.processes;
        let mut line = Line::from(vec![
            Span::styled("Filter: ", theme.key),
            view.filter_text().to_owned().into(),
            Span::styled(" ", theme.selected),
        ]);
        let note = if view.filter_is_invalid() {
            Span::styled("  incomplete expression", theme.warning)
        } else {
            Span::styled(
                "  Enter keep  Esc cancel  !text regular expression",
                theme.dim,
            )
        };
        line.push_span(note);
        return line.render(area, buf);
    }
    if let Some(message) = &app.message {
        let style = if message.is_error {
            theme.warning
        } else {
            theme.title
        };
        return Line::styled(message.text.clone(), style).render(area, buf);
    }
    if app.mode() == Mode::Details {
        let hints =
            "Up Down scroll  x signal  z freeze  n priority  F follow  Space pause  Esc close";
        return Line::styled(hints, theme.dim).render(area, buf);
    }
    if app.rewound_to().is_some() {
        let hints = [
            (", .", "1 s"),
            ("; :", "10 s"),
            ("< >", "1 min"),
            ("Space", "live"),
        ];
        return self::hints(view, &hints, area, buf);
    }
    let hints = [
        ("?", "help"),
        ("/", "filter"),
        ("s", "sort"),
        ("r", "reverse"),
        ("e", "tree"),
        ("x", "signal"),
        ("Tab", "panel"),
        ("q", "quit"),
        ("c", "groups"),
        ("Enter", "details"),
        ("Space", "pause"),
        ("z", "freeze"),
        ("n", "priority"),
        ("o", "options"),
        ("p", "preset"),
        ("F", "follow"),
    ];
    self::hints(view, &hints, area, buf);
}

fn hints(view: &View, hints: &[(&str, &str)], area: Rect, buf: &mut Buffer) {
    let theme = view.theme;
    let mut line = Line::default();
    for (key, text) in hints {
        let next = [
            Span::styled(*key, theme.key),
            Span::styled(format!(" {text}  "), theme.dim),
        ];
        let width: usize = next.iter().map(Span::width).sum();
        if line.width() + width > usize::from(area.width) + 2 {
            break;
        }
        line.extend(next);
    }
    line.render(area, buf);
}
