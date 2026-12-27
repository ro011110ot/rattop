use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use super::{info, lines, stall};
use crate::model::{Memory, Panel};
use crate::theme::Metric;
use crate::ui::View;
use crate::ui::format::{fit, optional, percent, size};
use crate::ui::widgets::{Point, frame, graph, meter};

pub fn draw(view: &View, area: Rect, buf: &mut Buffer) {
    let snapshot = &view.app.snapshot;
    let pressure = snapshot.pressure.get().map(|pressure| pressure.memory);
    let note = info(vec![
        view.age(&snapshot.memory),
        view.alarm(Panel::Memory),
        stall(view, pressure, area.width >= 42),
    ]);
    let inner = frame(
        "MEM",
        note,
        view.theme.borders.memory,
        view.theme,
        area,
        buf,
    );
    let Some(memory) = snapshot.memory.get() else {
        return;
    };
    let text = text(view, memory, usize::from(inner.width));
    let rest = lines(text, inner, buf);
    let points = view.app.past().map(|old| {
        let used = old.memory.get()?.used_percent()?;
        Some(Point::percent(view.theme, Metric::Memory, used))
    });
    graph(points, view.symbols, rest, buf);
}

fn text(view: &View, memory: &Memory, width: usize) -> Vec<Line<'static>> {
    let usage = |name: &str, metric, value: Option<f64>, used: Option<u64>, total: u64| {
        let amount = optional(used, size);
        let amount = if width >= 40 {
            format!(" {amount:>5} / {:>5}", size(total))
        } else {
            format!(" {amount:>5}")
        };
        let bar = width.saturating_sub(5 + 5 + amount.len());
        let mut line = Line::from(format!("{name:<5}"));
        line.extend(meter(view.theme, metric, value, bar));
        let style = view.theme.percent(metric, value.unwrap_or(0.0));
        line.push_span(Span::styled(format!(" {}", percent(value)), style));
        line.push_span(amount);
        line
    };
    let mut lines = vec![usage(
        "RAM",
        Metric::Memory,
        memory.used_percent(),
        memory.used(),
        memory.total,
    )];
    if memory.swap_total > 0 {
        lines.push(usage(
            "Swap",
            Metric::Swap,
            memory.swap_percent(),
            Some(memory.swap_used()),
            memory.swap_total,
        ));
    }
    let mut details = format!(
        "avail {}  cache {}",
        optional(memory.available, size),
        optional(memory.cached, size)
    );
    if let Some(arc) = memory.arc {
        details.push_str(&format!("  ARC {}", size(arc)));
    }
    lines.push(Line::styled(fit(&details, width), view.theme.dim));
    if let Some(zram) = memory.zram {
        let text = format!(
            "zram {} stored in {}",
            size(zram.original),
            size(zram.stored)
        );
        lines.push(Line::styled(fit(&text, width), view.theme.dim));
    }
    lines
}
