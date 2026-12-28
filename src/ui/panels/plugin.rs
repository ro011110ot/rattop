//! What a program of the user has printed. Every plugin has its own panel.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::{info, lines};
use crate::model::{Plugin, PluginReport, PluginRow, PluginState, Sample};
use crate::theme::{Metric, Theme};
use crate::ui::View;
use crate::ui::format::{MISSING, fit, number, percent, wrap};
use crate::ui::widgets::{Point, frame, graph, meter};

/// A title and at least two lines of graph.
const GRAPH: u16 = 3;
/// A shorter meter says nothing.
const SMALLEST_METER: usize = 5;

/// Lines that the panel would like to have, and whether it can use more.
pub fn height(plugin: &Plugin) -> (usize, bool) {
    let Some(report) = plugin.report.get() else {
        return (if plugin.error.is_some() { 2 } else { 1 }, false);
    };
    let graphs = report.rows.iter().filter(|row| row.graph).count();
    let lines = report.rows.len().max(1) + graphs * usize::from(GRAPH);
    (lines, graphs > 0)
}

pub fn draw(view: &View, plugin: &Plugin, area: Rect, buf: &mut Buffer) {
    let theme = view.theme;
    let report = plugin.report.get();
    let title = report.and_then(|report| report.title.as_deref());
    let room = usize::from(area.height.saturating_sub(2));
    let hidden = report.map_or(0, |report| report.rows.len().saturating_sub(room));
    let age = plugin
        .fresh
        .and_then(|limit| view.age_after(&plugin.report, limit));
    let more = (hidden > 0).then(|| Span::styled(format!("+{hidden} rows"), theme.dim));
    let inner = frame(
        title.unwrap_or(&plugin.name),
        info(vec![age, more]),
        theme.borders.cpu,
        theme,
        area,
        buf,
    );
    let width = usize::from(inner.width);
    let text = match (report, &plugin.error) {
        (Some(report), _) => rows(theme, report, width),
        (None, Some(error)) => {
            let text = format!("{MISSING}: {error}");
            let mut wrapped = wrap(&text, width);
            if wrapped.len() > usize::from(inner.height) {
                wrapped = vec![fit(&text, width)];
            }
            wrapped
                .into_iter()
                .map(|line| Line::styled(line, theme.warning))
                .collect()
        }
        (None, None) if matches!(plugin.report, Sample::Pending) => {
            vec![Line::styled(
                fit("waiting for the program", width),
                theme.dim,
            )]
        }
        (None, None) => vec![Line::from(MISSING)],
    };
    let below = lines(text, inner, buf);
    if let Some(report) = report {
        graphs(view, plugin, report, below, buf);
    }
}

/// Label, meter or free space, value, percent and state, in columns.
fn rows(theme: &Theme, report: &PluginReport, width: usize) -> Vec<Line<'static>> {
    let widest = |text: &dyn Fn(&PluginRow) -> usize| {
        let widths = report.rows.iter().map(text);
        widths.max().unwrap_or(0)
    };
    let label_width = widest(&|row| row.label.width()).min(width / 2);
    let state_width = widest(&|row| row.state.map_or(0, |state| state.label().len() + 1));
    // Only rows with a meter have to agree about the width of their values.
    let value_width = widest(&|row| match row.percent {
        Some(_) => value(row).width(),
        None => 0,
    });
    let rows = report.rows.iter().map(|row| {
        let style = style(theme, row);
        let mut line = Line::from(vec![fit(&row.label, label_width).into(), " ".into()]);
        let room = width.saturating_sub(label_width + 1 + state_width);
        let text = value(row);
        match row.percent {
            Some(share) => {
                let numbers = format!(" {text:>value_width$} {}", percent(Some(share)));
                let bar = room.saturating_sub(numbers.width());
                if bar >= SMALLEST_METER {
                    line.extend(meter(theme, Metric::Cpu, Some(share), bar));
                    line.push_span(Span::styled(numbers, style));
                } else {
                    line.push_span(Span::styled(right(numbers.trim_start(), room), style));
                }
            }
            None => line.push_span(Span::styled(right(&text, room), style)),
        }
        if state_width > 0 {
            let word = row.state.map_or("", PluginState::label);
            line.push_span(Span::styled(right(word, state_width), style));
        }
        line
    });
    rows.collect()
}

fn right(text: &str, width: usize) -> String {
    let free = width.saturating_sub(text.width());
    fit(&format!("{}{text}", " ".repeat(free)), width)
}

/// Empty for a row that only has a state.
fn value(row: &PluginRow) -> String {
    if let Some(text) = &row.text {
        return text.clone();
    }
    let Some(value) = row.value else {
        return String::new();
    };
    match (value, &row.unit) {
        (None, _) => MISSING.into(),
        (Some(value), None) => number(value),
        (Some(value), Some(unit)) if unit.starts_with(['%', '°']) => {
            format!("{}{unit}", number(value))
        }
        (Some(value), Some(unit)) => format!("{} {unit}", number(value)),
    }
}

/// The program knows better than the percentage what is bad.
fn style(theme: &Theme, row: &PluginRow) -> Style {
    let share = match (row.state, row.percent) {
        (Some(PluginState::Ok), _) => 0.0,
        (Some(PluginState::Warn), _) => 75.0,
        (Some(PluginState::Bad), _) => 100.0,
        (None, Some(percent)) => percent,
        (None, None) => return Style::new(),
    };
    theme.percent(Metric::Cpu, share)
}

fn graphs(view: &View, plugin: &Plugin, report: &PluginReport, area: Rect, buf: &mut Buffer) {
    let wanted: Vec<_> = report.rows.iter().filter(|row| row.graph).collect();
    let count = wanted.len().min(usize::from(area.height / GRAPH));
    let mut rest = area;
    for (index, row) in wanted.into_iter().take(count).enumerate() {
        let height = rest.height / (count - index) as u16;
        let part = Rect { height, ..rest };
        rest.y += height;
        rest.height -= height;
        draw_graph(view, plugin, row, part, buf);
    }
}

/// With a percentage up to 100 %, else up to the highest value on the screen.
fn draw_graph(view: &View, plugin: &Plugin, row: &PluginRow, area: Rect, buf: &mut Buffer) {
    // Two values for each cell.
    let past = view.app.past().take(usize::from(area.width) * 2);
    let past: Vec<Option<&PluginRow>> = past
        .map(|old| {
            let mut plugins = old.plugins.iter();
            let old = plugins.find(|old| old.index == plugin.index)?;
            old.report.get()?.row(&row.label)
        })
        .collect();
    let value = |row: &PluginRow| row.value.flatten();
    let highest = past.iter().flatten().filter_map(|row| value(row));
    let highest = highest.fold(0.0, f64::max);
    let is_share = row.percent.is_some();
    let top = match (&row.unit, is_share) {
        (_, true) => "100%".to_owned(),
        (Some(unit), false) => format!("{} {unit}", number(highest)),
        (None, false) => number(highest),
    };
    let width = usize::from(area.width);
    let title = fit(&format!("{}, up to {top}", row.label), width);
    let below = lines(vec![Line::styled(title, view.theme.dim)], area, buf);
    let points = past.into_iter().map(|old| {
        let old = old?;
        let height = if is_share {
            old.percent? / 100.0
        } else {
            // Without any value above 0, there is nothing to divide by.
            value(old)? / if highest > 0.0 { highest } else { 1.0 }
        };
        let style = style(view.theme, old);
        Some(Point { height, style })
    });
    graph(points, view.symbols, below, buf);
}
