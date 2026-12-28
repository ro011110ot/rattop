pub mod cpu;
pub mod disks;
pub mod gpu;
pub mod memory;
pub mod network;
pub mod plugin;
pub mod processes;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use super::View;
use crate::model::{Stall, Temperature};
use crate::theme::Metric;

/// 30 °C counts as 0 %, the critical temperature as 100 %.
const COOL: f64 = 30.0;
const DEFAULT_CRITICAL: f64 = 95.0;

fn temperature(view: &View, value: Temperature) -> Span<'static> {
    let config = view.app.config.critical_temperature;
    let critical = config.or(value.critical).unwrap_or(DEFAULT_CRITICAL);
    let percent = (value.celsius - COOL) / (critical - COOL) * 100.0;
    let style = view.theme.percent(Metric::Temperature, percent);
    Span::styled(format!("{:.0}°C", value.celsius), style)
}

/// `stall 12% full 3%`: the share of time that tasks had to wait. `full` needs more space.
fn stall(view: &View, value: Option<Stall>, with_full: bool) -> Option<Span<'static>> {
    let stall = value?;
    let some = stall.some?;
    let mut text = format!("stall {some:.0}%");
    if let Some(full) = stall.full.filter(|_| with_full) {
        text.push_str(&format!(" full {full:.0}%"));
    }
    Some(Span::styled(
        text,
        view.theme.percent(Metric::Pressure, some),
    ))
}

/// Draws lines from the top and leaves out what does not fit. Returns the space below.
fn lines(lines: Vec<Line<'_>>, area: Rect, buf: &mut Buffer) -> Rect {
    let count = lines.len().min(usize::from(area.height));
    for (row, line) in area.rows().zip(lines) {
        line.render(row, buf);
    }
    let used = count as u16;
    Rect {
        y: area.y + used,
        height: area.height - used,
        ..area
    }
}

/// The part of a list that is visible, and its position for the title.
fn window(total: usize, height: usize, offset: usize) -> (usize, Option<String>) {
    let offset = offset.min(total.saturating_sub(height));
    let note = (total > height && height > 0)
        .then(|| format!("{}-{}/{total}", offset + 1, offset + height));
    (offset, note)
}

fn info(parts: Vec<Option<Span<'static>>>) -> Line<'static> {
    let mut line = Line::default();
    for part in parts.into_iter().flatten() {
        if !line.spans.is_empty() {
            line.push_span("  ");
        }
        line.push_span(part);
    }
    line
}

/// Like `info`, but leaves out parts that do not fit. The most important come first.
fn info_within(parts: Vec<Option<Span<'static>>>, room: usize) -> Line<'static> {
    let mut used = 0;
    let fitting = parts.into_iter().flatten().filter(|part| {
        let width = part.width() + if used > 0 { 2 } else { 0 };
        let fits = used + width <= room;
        if fits {
            used += width;
        }
        fits
    });
    info(fitting.map(Some).collect())
}
