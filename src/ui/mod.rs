//! Draws the state of the app. Everything here only reads.

mod areas;
mod format;
mod panels;
mod popup;
#[cfg(test)]
mod tests;
mod widgets;

use std::time::Instant;

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use crate::app::{App, Mode};
use crate::model::Sample;
use crate::theme::Theme;

pub use areas::{Areas, Hit};
pub use widgets::Symbols;

/// Everything a panel needs besides its area.
pub struct View<'a> {
    pub app: &'a App,
    pub theme: &'a Theme,
    pub symbols: Symbols,
    pub now: Instant,
}

impl View<'_> {
    /// A note for the title if a collector has stopped sending.
    fn age<T>(&self, sample: &Sample<T>) -> Option<Span<'static>> {
        let age = self.now.saturating_duration_since(sample.at()?);
        let limit = self.app.interval * 4 + std::time::Duration::from_secs(6);
        (age > limit).then(|| {
            let text = format!("{} s old", age.as_secs());
            Span::styled(text, self.theme.warning)
        })
    }
}

pub fn draw(frame: &mut Frame, areas: &Areas, view: &View) {
    let buf = frame.buffer_mut();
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
    panels::processes::draw(view, areas, buf);
    footer(view, areas.footer, buf);
    if let Some(dialog) = &view.app.dialog {
        popup::draw(view, dialog, buf);
    }
}

fn header(view: &View, area: Rect, buf: &mut Buffer) {
    let (app, theme) = (view.app, view.theme);
    let mut line = Line::from(vec![
        Span::styled("rsTOP", theme.key),
        format!("  {}", app.host).into(),
    ]);
    let cpu = app.snapshot.cpu.get();
    if let Some([one, five, fifteen]) = cpu.and_then(|cpu| cpu.load) {
        line.push_span(Span::styled("  load ", theme.dim));
        line.push_span(format!("{one:.2} {five:.2} {fifteen:.2}"));
    }
    if let Some(processes) = app.snapshot.processes.get() {
        line.push_span(Span::styled("  procs ", theme.dim));
        line.push_span(processes.len().to_string());
    }
    let interval = Line::styled(format!("{:.1}s", app.interval.as_secs_f64()), theme.dim);
    let fits = line.width() + interval.width() + 2 <= usize::from(area.width);
    line.render(area, buf);
    if fits {
        interval.right_aligned().render(area, buf);
    }
}

fn footer(view: &View, area: Rect, buf: &mut Buffer) {
    let (app, theme) = (view.app, view.theme);
    let view = &app.processes;
    if app.mode() == Mode::Filter {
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
    let hints = [
        ("?", "help"),
        ("/", "filter"),
        ("s", "sort"),
        ("r", "reverse"),
        ("e", "tree"),
        ("x", "signal"),
        ("Tab", "panel"),
        ("q", "quit"),
    ];
    let mut line = Line::default();
    for (key, text) in hints {
        let next = [
            Span::styled(key, theme.key),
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
