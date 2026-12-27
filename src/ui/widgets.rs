//! Graph, meter and panel frame.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Widget};

use crate::theme::{Metric, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbols {
    Braille,
    /// For fonts without braille, such as the Linux console.
    Blocks,
}

/// One value of a graph.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    /// Part of the full height, 0 to 1.
    pub height: f64,
    pub style: Style,
}

impl Point {
    pub fn percent(theme: &Theme, metric: Metric, value: f64) -> Self {
        Self {
            height: value / 100.0,
            style: theme.percent(metric, value),
        }
    }
}

/// Draws a history with the newest value on the right. `points` starts with the newest.
/// A missing value leaves a gap, while a real 0 is a line at the bottom.
pub fn graph(
    points: impl Iterator<Item = Option<Point>>,
    symbols: Symbols,
    area: Rect,
    buf: &mut Buffer,
) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let (per_cell, steps) = match symbols {
        Symbols::Braille => (2, 4),
        Symbols::Blocks => (1, 2),
    };
    let full = usize::from(area.height) * steps;
    let level = |point: Option<Point>| {
        point.map_or(0, |point| {
            let height = point.height.clamp(0.0, 1.0);
            ((height * full as f64).round() as usize).max(1)
        })
    };
    let mut points = points;
    for x in area.columns().rev() {
        let right = points.next();
        let left = if per_cell == 2 { points.next() } else { right };
        let (Some(right), left) = (right, left.flatten()) else {
            return;
        };
        let higher = if level(left) > level(right) {
            left
        } else {
            right
        };
        let Some(style) = higher.map(|point| point.style) else {
            continue;
        };
        for (row, y) in (area.top()..area.bottom()).rev().enumerate() {
            let filled = |level: usize| level.saturating_sub(row * steps).min(steps);
            let (left, right) = (filled(level(left)), filled(level(right)));
            if left + right == 0 {
                break;
            }
            let symbol = match symbols {
                Symbols::Braille => braille(left, right),
                Symbols::Blocks if right == 1 => '▄',
                Symbols::Blocks => '█',
            };
            if let Some(cell) = buf.cell_mut((x.x, y)) {
                cell.set_char(symbol).set_style(style);
            }
        }
    }
}

/// Two columns, filled from the bottom with 0 to 4 dots.
fn braille(left: usize, right: usize) -> char {
    const LEFT: [u32; 5] = [0, 0x40, 0x44, 0x46, 0x47];
    const RIGHT: [u32; 5] = [0, 0x80, 0xa0, 0xb0, 0xb8];
    char::from_u32(0x2800 + LEFT[left] + RIGHT[right]).unwrap_or(' ')
}

/// A bar such as `■■■■······`.
pub fn meter(
    theme: &Theme,
    metric: Metric,
    value: Option<f64>,
    width: usize,
) -> Vec<Span<'static>> {
    let value = value.unwrap_or(0.0);
    let part = (value / 100.0).clamp(0.0, 1.0);
    let filled = (part * width as f64).round() as usize;
    vec![
        Span::styled("■".repeat(filled), theme.percent(metric, value)),
        Span::styled("·".repeat(width - filled), theme.dim),
    ]
}

/// Draws the border and returns the space inside.
pub fn frame(
    title: &str,
    info: Line<'_>,
    focused: bool,
    theme: &Theme,
    area: Rect,
    buf: &mut Buffer,
) -> Rect {
    let border = if focused { theme.key } else { theme.border };
    let first = title.split("  ").next().unwrap_or(title);
    let first = Line::styled(format!(" {first} "), theme.title);
    let mut title = Line::styled(format!(" {title} "), theme.title);
    let info_width = info.width();
    let space = usize::from(area.width).saturating_sub(4);
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border);
    if info_width > 0 && title.width() + info_width + 2 <= space {
        let mut info = info;
        info.spans.insert(0, " ".into());
        info.spans.push(" ".into());
        block = block.title(info.right_aligned());
    } else if info_width > 0 && first.width() + info_width + 2 <= space {
        // The name after the title is less important than the values.
        title = first;
        let mut info = info;
        info.spans.insert(0, " ".into());
        info.spans.push(" ".into());
        block = block.title(info.right_aligned());
    } else if title.width() > space {
        title = Line::default();
    }
    let block = block.title(title);
    let inner = block.inner(area);
    block.render(area, buf);
    Rect {
        x: inner.x + u16::from(inner.width > 2),
        width: if inner.width > 2 {
            inner.width - 2
        } else {
            inner.width
        },
        ..inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Depth, Gradients};

    fn draw(values: &[Option<f64>], symbols: Symbols, width: u16, height: u16) -> Vec<String> {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        let point = |value: &Option<f64>| {
            value.map(|height| Point {
                height,
                style: Style::new(),
            })
        };
        graph(values.iter().map(point), symbols, area, &mut buf);
        area.rows()
            .map(|row| {
                row.columns()
                    .map(|c| buf[(c.x, c.y)].symbol().to_owned())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn newest_value_is_on_the_right() {
        let lines = draw(&[Some(1.0), Some(0.5), Some(0.25)], Symbols::Braille, 3, 1);
        assert_eq!(lines, [" ⢀⣼"], "a missing left neighbour stays empty");
    }

    #[test]
    fn gap_is_different_from_zero() {
        let lines = draw(&[Some(0.0), Some(0.0), None, None], Symbols::Braille, 3, 2);
        assert_eq!(lines, ["   ", "  ⣀"]);
    }

    #[test]
    fn blocks_and_values_out_of_range() {
        let lines = draw(&[Some(9.0), Some(0.25), Some(-1.0)], Symbols::Blocks, 3, 2);
        assert_eq!(lines, ["  █", "▄▄█"]);
        draw(&[Some(f64::NAN)], Symbols::Blocks, 1, 1);
        draw(&[Some(1.0)], Symbols::Braille, 0, 0);
    }

    #[test]
    fn meter_has_a_fixed_width() {
        let theme = Theme::new(Depth::None, Gradients::default());
        for value in [None, Some(-3.0), Some(50.0), Some(400.0)] {
            let line = Line::from(meter(&theme, Metric::Cpu, value, 10));
            assert_eq!(line.width(), 10);
        }
    }
}
