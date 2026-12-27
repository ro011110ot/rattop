use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use super::{info, lines, temperature};
use crate::model::{Gpu, Panel, percent as share};
use crate::theme::Metric;
use crate::ui::View;
use crate::ui::format::{fit, optional, percent, size};
use crate::ui::widgets::{Point, frame, graph, meter};

/// Lines of text for all cards.
pub fn height(gpus: &[Gpu]) -> usize {
    let lines = |gpu: &Gpu| {
        let extra = [gpu.memory.is_some(), gpu.hint.is_some(), gpus.len() > 1];
        1 + engine_lines(gpu) + extra.iter().filter(|shown| **shown).count()
    };
    gpus.iter().map(lines).sum()
}

fn engine_lines(gpu: &Gpu) -> usize {
    gpu.engines.len().max(1)
}

pub fn draw(view: &View, area: Rect, buf: &mut Buffer) {
    let snapshot = &view.app.snapshot;
    let gpus = snapshot.gpus.get().map_or(&[][..], Vec::as_slice);
    let [first, ..] = gpus else {
        return;
    };
    let note = info(vec![
        view.age(&snapshot.gpus),
        view.alarm(Panel::Gpu),
        Some(first.source.label().into()),
    ]);
    let title = format!("GPU  {}", first.name);
    let inner = frame(&title, note, view.theme.borders.cpu, view.theme, area, buf);
    let wide = inner.width >= 90;
    let text_area = Rect {
        width: if wide { 44 } else { inner.width },
        ..inner
    };
    let width = usize::from(text_area.width);
    let short = height(gpus) > usize::from(text_area.height);
    let mut text = Vec::new();
    for gpu in gpus {
        if gpus.len() > 1 {
            text.push(Line::styled(fit(&gpu.name, width), view.theme.title));
        }
        text.extend(details(view, gpu, width, short));
    }
    let below = lines(text, text_area, buf);
    let space = if wide {
        Rect {
            x: text_area.right() + 1,
            width: inner.width - text_area.width - 1,
            ..inner
        }
    } else {
        below
    };
    let points = view.app.past().map(|old| {
        let usage = old.gpus.get()?.first()?.usage?;
        Some(Point::percent(view.theme, Metric::Gpu, usage))
    });
    graph(points, view.symbols, space, buf);
}

fn details(view: &View, gpu: &Gpu, width: usize, short: bool) -> Vec<Line<'static>> {
    let theme = view.theme;
    let bar = |name: &str, usage: Option<f64>| {
        let mut line = Line::from(fit(name, 10));
        line.extend(meter(theme, Metric::Gpu, usage, width.saturating_sub(15)));
        let style = theme.percent(Metric::Gpu, usage.unwrap_or(0.0));
        line.push_span(Span::styled(format!(" {}", percent(usage)), style));
        line
    };
    let mut lines: Vec<Line> = gpu
        .engines
        .iter()
        // Without space for all engines, the busiest one stands for the card.
        .filter(|_| !short)
        .map(|engine| bar(&engine.name, engine.usage))
        .collect();
    if lines.is_empty() {
        lines.push(bar("usage", gpu.usage));
    }
    if let Some((used, total)) = gpu.memory {
        let mut line = bar("memory", share(used, total));
        let amount = format!(" {}/{}", size(used), size(total));
        if width >= 40 {
            line.spans.truncate(1);
            let meter_width = width.saturating_sub(15 + amount.len());
            line.extend(meter(theme, Metric::Gpu, share(used, total), meter_width));
            line.push_span(format!(" {}{amount}", percent(share(used, total))));
        }
        lines.push(line);
    }
    let clock = match gpu.max_mhz {
        Some(max) => format!("{} / {max} MHz", optional(gpu.mhz, |mhz| mhz.to_string())),
        None => optional(gpu.mhz, |mhz| format!("{mhz} MHz")),
    };
    lines.push(info(vec![
        Some(Span::styled(format!("clock {clock}"), theme.dim)),
        gpu.temperature.map(|value| temperature(view, value)),
        gpu.watts.map(|watts| format!("{watts:.1} W").into()),
    ]));
    if let Some(hint) = gpu.hint {
        let text = if width >= hint.len() {
            hint
        } else {
            "own processes only, see ?"
        };
        lines.push(Line::styled(fit(text, width), theme.dim));
    }
    lines
}

/// The first card in one line, for the network panel of small terminals.
pub fn short_line(view: &View, width: usize) -> Line<'static> {
    let gpus = view.app.snapshot.gpus.get();
    let Some(gpu) = gpus.and_then(|gpus| gpus.first()) else {
        return Line::default();
    };
    let style = view.theme.percent(Metric::Gpu, gpu.usage.unwrap_or(0.0));
    let clock = optional(gpu.mhz, |mhz| format!("{mhz} MHz"));
    let name = match gpu.hint {
        Some(_) => "GPU (own)",
        None => "GPU",
    };
    Line::from(vec![
        fit(name, width.saturating_sub(14)).into(),
        Span::styled(percent(gpu.usage), style),
        format!("{clock:>10}").into(),
    ])
}
