use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use super::{info, lines, window};
use crate::model::{Interface, Panel};
use crate::theme::Metric;
use crate::ui::View;
use crate::ui::format::{bytes, fit, optional};
use crate::ui::widgets::{Point, frame, graph};

/// Without a known link speed, a rate below this is never shown as a high load.
const SMALLEST_PEAK: f64 = 1_000_000.0;
/// Smallest full height of a graph, so that background noise stays small.
const SMALLEST_SCALE: f64 = 10_240.0;
/// Percent of TCP data sent again that counts as 100 %. Healthy connections are below 1.
const BAD_CONNECTION: f64 = 5.0;

type Rate = fn(&Interface) -> Option<f64>;

pub fn draw(view: &View, gpu_line: bool, area: Rect, buf: &mut Buffer) {
    let app = view.app;
    let snapshot = &app.snapshot;
    let interfaces = snapshot.network.get().map_or(&[][..], Vec::as_slice);
    let inner_height = area.height.saturating_sub(2);
    let gpu = u16::from(gpu_line && inner_height > 1);
    let available = inner_height - gpu;
    let wanted = u16::try_from(interfaces.len()).unwrap_or(u16::MAX);
    // The graph of the first interface needs its title line and two rows.
    let graph_height = available.saturating_sub(wanted);
    let graph_height = if graph_height >= 2 { graph_height } else { 0 };
    let list_height = usize::from(available - graph_height);
    let (offset, position) = window(interfaces.len(), list_height, app.network_offset);
    let note = info(vec![
        view.age(&snapshot.network),
        retransmitted(view),
        position.map(Into::into),
    ]);
    let border = view.border(Panel::Network, view.theme.borders.network);
    let inner = frame("NET", note, border, view.theme, area, buf);
    let width = usize::from(inner.width);
    let mut rest = inner;
    if let Some(first) = interfaces.first().filter(|_| graph_height > 0) {
        rest = lines(vec![line(view, first, width)], rest, buf);
        let graphs = Rect {
            height: graph_height.min(rest.height),
            ..rest
        };
        both_graphs(view, first, graphs, buf);
        rest.y += graphs.height;
        rest.height -= graphs.height;
    }
    let skip = usize::from(graph_height > 0).max(offset);
    let text = interfaces.iter().skip(skip);
    let room = Rect {
        height: rest.height.saturating_sub(gpu),
        ..rest
    };
    lines(text.map(|i| line(view, i, width)).collect(), room, buf);
    if gpu > 0 {
        let row = Rect {
            y: inner.bottom() - 1,
            height: 1,
            ..inner
        };
        super::gpu::short_line(view, width).render(row, buf);
    }
}

fn retransmitted(view: &View) -> Option<Span<'static>> {
    let percent = view.app.snapshot.tcp.get()?.retransmitted?;
    let style = view
        .theme
        .percent(Metric::Network, percent / BAD_CONNECTION * 100.0);
    Some(Span::styled(format!("resent {percent:.1}%"), style))
}

/// Bytes per second that count as 100 %: link, configured value or highest rate so far.
fn full_speed(view: &View, interface: &Interface) -> f64 {
    let configured = || view.app.config.link_speed(&interface.name);
    interface.link_speed.or_else(configured).unwrap_or_else(|| {
        let down = peak(view, interface, |i| i.down);
        down.max(peak(view, interface, |i| i.up_rate))
            .max(SMALLEST_PEAK)
    })
}

fn peak(view: &View, interface: &Interface, rate: Rate) -> f64 {
    past(view, interface, rate).flatten().fold(0.0, f64::max)
}

fn past<'a>(
    view: &'a View,
    interface: &'a Interface,
    rate: Rate,
) -> impl Iterator<Item = Option<f64>> + 'a {
    view.app.past().map(move |old| {
        let mut interfaces = old.network.get()?.iter();
        rate(interfaces.find(|old| old.name == interface.name)?)
    })
}

fn both_graphs(view: &View, interface: &Interface, area: Rect, buf: &mut Buffer) {
    let width = area.width.saturating_sub(2) / 2;
    let full = full_speed(view, interface);
    for (index, rate) in [(|i| i.down) as Rate, |i| i.up_rate]
        .into_iter()
        .enumerate()
    {
        let half = Rect {
            x: area.x + index as u16 * (width + 2),
            width,
            ..area
        };
        let visible = usize::from(width) * 2;
        let highest = past(view, interface, rate)
            .take(visible)
            .flatten()
            .fold(0.0, f64::max);
        let scale = highest.max(SMALLEST_SCALE);
        let points = past(view, interface, rate).map(|value| {
            let value = value?;
            let style = view.theme.percent(Metric::Network, value / full * 100.0);
            Some(Point {
                height: value / scale,
                style,
            })
        });
        graph(points, view.symbols, half, buf);
    }
}

fn line(view: &View, interface: &Interface, width: usize) -> Line<'static> {
    let theme = view.theme;
    let name = width.saturating_sub(if width < 34 { 16 } else { 26 });
    if !interface.up {
        let text = format!("{}down", fit(&interface.name, name + 1));
        return Line::styled(text.replace("down", "off"), theme.dim);
    }
    let full = full_speed(view, interface);
    let rate = |value: Option<f64>| {
        let style = theme.percent(Metric::Network, value.unwrap_or(0.0) / full * 100.0);
        Span::styled(format!("{:>5}", optional(value, bytes)), style)
    };
    let unit = if width < 34 { "" } else { "/s" };
    let gap = if width < 34 { "" } else { "  " };
    let (down, up) = match width < 34 {
        true => ("▼", "▲"),
        false => ("▼ ", "▲ "),
    };
    Line::from(vec![
        fit(&interface.name, name).into(),
        Span::styled(format!(" {gap}{down}"), theme.dim),
        rate(interface.down),
        unit.into(),
        Span::styled(format!(" {gap}{up}"), theme.dim),
        rate(interface.up_rate),
        unit.into(),
    ])
}
