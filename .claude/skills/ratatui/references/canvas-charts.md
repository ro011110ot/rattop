# Graphs: Sparkline, BarChart, Chart, Canvas (Ratatui 0.30.2)

| Widget | Input | Resolution per cell | Color |
| :--- | :--- | :--- | :--- |
| `Sparkline` | `u64` or `None` | 1x8 | per bar |
| `BarChart` | `u64` | 1x8 vertical, whole cells horizontal | per bar |
| `Chart` | `&[(f64, f64)]` | depends on the marker | per dataset |
| `Canvas` | shapes in a closure | depends on the marker | per shape |

All four panic if their area lies outside the buffer.

## Sparkline
```rust
use std::collections::VecDeque;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::{RenderDirection, Sparkline, SparklineBar};

/// `history` is ordered from old to new; `None` means that no value was measured.
pub fn cpu_history(
    frame: &mut Frame,
    area: Rect,
    history: &VecDeque<Option<f64>>,
    color: fn(f64) -> Color,
) {
    let bars = history.iter().rev().map(|sample| match sample {
        Some(percent) => SparklineBar::from((percent * 10.0).round() as u64)
            .style(Style::new().fg(color(*percent))),
        None => SparklineBar::from(None),
    });
    let sparkline = Sparkline::default()
        .data(bars)
        .max(1000)
        .direction(RenderDirection::RightToLeft)
        .absent_value_symbol("·")
        .absent_value_style(Color::DarkGray);
    frame.render_widget(sparkline, area);
}
```

- It draws the **first** `width` values and drops the rest. To show the newest on the
  right, pass newest first and use `RightToLeft`, as above.
- Without `.max(..)` the scale follows the largest value and jumps. For percentages
  always set it.
- Values are integers: multiply first, or small values vanish. Rounding is downwards.
- The absent symbol fills the whole height of the column. By default it is a space.

## BarChart
```rust
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::{Bar, BarChart};

pub fn cores(frame: &mut Frame, area: Rect, usage: &[u64], color: fn(f64) -> Color) {
    let bars: Vec<Bar> = usage
        .iter()
        .enumerate()
        .map(|(index, percent)| {
            Bar::with_label(format!("{index}"), *percent)
                .text_value(format!("{percent}%"))
                .style(color(*percent as f64))
        })
        .collect();
    let chart = BarChart::vertical(bars).max(100).bar_width(4).bar_gap(1);
    frame.render_widget(chart, area);
}
```

- `BarChart::horizontal(..)` and `BarChart::grouped(..)` with `BarGroup` also exist.
- Bars that do not fit are left out without a hint.
- For groups set `group_gap`; horizontal charts only show group labels if it is > 0.

## Chart
```rust
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::symbols::Marker;
use ratatui::widgets::{Axis, Chart, Dataset, GraphType};

/// x is the age in seconds as a negative number, y the rate in MiB/s.
pub fn network(
    frame: &mut Frame,
    area: Rect,
    down: &[(f64, f64)],
    up: &[(f64, f64)],
    top: f64,
) {
    let datasets = vec![
        Dataset::default()
            .name("down")
            .marker(Marker::Braille)
            .graph_type(GraphType::Area)
            .style(Color::Green)
            .data(down),
        Dataset::default()
            .name("up")
            .marker(Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Color::Magenta)
            .data(up),
    ];
    let top = if top.is_finite() { top.max(0.1) } else { 0.1 };
    let chart = Chart::new(datasets)
        .x_axis(Axis::default().bounds([-60.0, 0.0]).labels(["-60s", "now"]))
        .y_axis(
            Axis::default()
                .bounds([0.0, top])
                .labels(["0".to_string(), format!("{top:.1}")]),
        );
    frame.render_widget(chart, area);
}
```

- Bounds are never derived from the data. The default `[0, 0]` draws nothing, and so
  does any range of zero width: guard against a maximum of 0.
- Points outside the bounds are left out; lines are clipped at the edge.
- An axis line and its labels only appear if there are labels: at least two. More than
  three labels on the x axis are misplaced (upstream issue 334).
- `GraphType::Bar` starts at y = 0, `Area` fills down to `.fill_to_y(..)` (default 0).
- Only named datasets are in the legend. It disappears if it takes more than a quarter
  of the width or height; change this with `hidden_legend_constraints`. Hide it with
  `legend_position(None)`.
- `Dataset` borrows its data, so the point slices must outlive the chart.

## Canvas
```rust
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::symbols::Marker;
use ratatui::widgets::canvas::{Canvas, FilledLine, Line, Painter, Shape};

/// Vertical bars from the bottom, one per dot column, colored by height.
struct Columns<'a> {
    samples: &'a [f64],
    color: fn(f64) -> Color,
}

impl Shape for Columns<'_> {
    fn draw(&self, painter: &mut Painter) {
        for (index, value) in self.samples.iter().enumerate() {
            if !value.is_finite() {
                continue;
            }
            let x = index as f64;
            let base = painter.get_point(x, 0.0);
            let top = painter.get_point(x, value.clamp(0.0, 100.0));
            if let (Some((column, bottom)), Some((_, top))) = (base, top) {
                for row in top..=bottom {
                    painter.paint(column, row, (self.color)(*value));
                }
            }
        }
    }
}

pub fn graph(frame: &mut Frame, area: Rect, samples: &[f64], color: fn(f64) -> Color) {
    let right = samples.len().saturating_sub(1).max(1) as f64;
    let canvas = Canvas::default()
        .marker(Marker::Braille)
        .x_bounds([0.0, right])
        .y_bounds([0.0, 100.0])
        .paint(|ctx| {
            ctx.draw(&Columns { samples, color });
            ctx.layer();
            ctx.draw(&Line::new(0.0, 90.0, right, 90.0, Color::Red));
            ctx.print(0.0, 100.0, "100%");
        });
    frame.render_widget(canvas, area);
}

pub fn area_segment(from: (f64, f64), to: (f64, f64), color: Color) -> FilledLine {
    FilledLine::new(from.0, from.1, to.0, to.1, 0.0, color)
}
```

- The origin is at the **bottom left**, unlike everywhere else. `Painter::paint` takes
  dots from the top left; convert with `get_point`, which returns `None` out of bounds.
- **NaN passes the bounds check** and is drawn at the left or top edge. Filter it.
- Set both bounds. The default `[0, 0]` draws no shapes.
- Shapes: `Line`, `FilledLine`, `Rectangle`, `Circle`, `Points`, `Map`. `Circle` draws
  360 points, so large circles have gaps.
- `ctx.layer()` starts a new layer above the last one. `ctx.print` is always on top.
- The closure is `Fn`, not `FnMut`: compute the data before.

## Markers
| Marker | Dots per cell | Colors per cell |
| :--- | :--- | :--- |
| `Braille`, `Octant` | 2x4 | 1 |
| `Sextant` | 2x3 | 1 |
| `Quadrant` | 2x2 | 1 |
| `HalfBlock` | 1x2 | 2 |
| `Block`, `Bar`, `Dot`, `Custom(char)` | 1x1 | 1 |

- With one color per cell the last painted dot decides, also between datasets that
  share a cell on the same layer.
- `Octant` needs a very recent font. Fallback order: `Braille`, `HalfBlock`, `Block`.
- `Canvas` and `Chart` allocate a grid per layer and frame, and `Chart` starts a layer
  per dataset. For many small graphs a custom widget that writes cells directly is
  cheaper (see `custom-widgets.md`).
