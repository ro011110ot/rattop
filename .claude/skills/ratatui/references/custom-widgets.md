# Custom widgets (Ratatui 0.30.2)

- Implement `Widget for &MyWidget`: it can be reused and draws from borrowed data.
- Use `StatefulWidget` when state must outlive the widget (selection, scroll offset).
- Use `Widget for &mut MyWidget` only if the state belongs to the widget itself.
- `WidgetRef` and `StatefulWidgetRef` need the feature `unstable-widget-ref`; avoid them.

```rust
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::symbols::bar;
use ratatui::widgets::{StatefulWidget, Widget};

/// One-row history graph, newest sample on the right. Samples are 0.0 to 1.0.
pub struct History<'a> {
    pub samples: &'a [f64],
    pub color: fn(f64) -> Color,
}

impl Widget for &History<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        let levels = [
            " ", bar::ONE_EIGHTH, bar::ONE_QUARTER, bar::THREE_EIGHTHS, bar::HALF,
            bar::FIVE_EIGHTHS, bar::THREE_QUARTERS, bar::SEVEN_EIGHTHS, bar::FULL,
        ];
        for (x, value) in area.columns().rev().zip(self.samples.iter().rev()) {
            let value = value.clamp(0.0, 1.0);
            let level = (value * 8.0).round() as usize;
            if let Some(cell) = buf.cell_mut((x.x, area.bottom() - 1)) {
                cell.set_symbol(levels[level]).set_fg((self.color)(value));
            }
        }
    }
}

#[derive(Default)]
pub struct Scroll {
    pub offset: usize,
}

pub struct Rows<'a>(pub &'a [String]);

impl StatefulWidget for &Rows<'_> {
    type State = Scroll;

    fn render(self, area: Rect, buf: &mut Buffer, state: &mut Scroll) {
        let last = self.0.len().saturating_sub(usize::from(area.height));
        state.offset = state.offset.min(last);
        for (row, text) in area.rows().zip(&self.0[state.offset..]) {
            text.as_str().render(row, buf);
        }
    }
}
```

## Writing to the buffer
- Coordinates are **global**; start at `area.x` and `area.y`, never at 0.
- `buf[(x, y)]` panics outside the buffer; `cell()` and `cell_mut()` return `Option`.
  `set_style` and `set_stringn` clip.
- `set_stringn`, `set_line` and `set_span` return the position after the text.
- Avoid `index_of`, `pos_of` and direct access to `content`.
- A double-width character covers the next cell too; leave that cell blank.
- `CellDiffOption::{Skip, AlwaysUpdate, ForcedWidth}` controls diffing. `Cell::skip`
  and `set_skip` are deprecated since 0.30.1.
- `Cell::merge_symbol` with `MergeStrategy::{Replace, Exact, Fuzzy}` joins box lines.

## Where the state lives
| Pattern | Use |
| :--- | :--- |
| function `render(frame, area, &data)` | one-off parts of a screen |
| `Widget for &T` | default: draws from data that it does not change |
| `StatefulWidget` | the widget must correct or report state (offset, visible rows) |
| `Widget for &mut T` | caches that belong to one widget, such as a size-dependent table |
| `Rc<RefCell<T>>`, `&'a mut` field, own trait | avoid; more trouble, no gain here |

Never advance data inside `render`: the number of frames is not a clock.

## Hit testing and scrolled content
- Save the areas from the last frame and test clicks with `Rect::contains`. Hard-coded
  columns, as in the `custom-widget` example, break with the first layout change.
- For content taller than the screen that is not a list, draw into an own `Buffer` and
  copy the visible part. The `flex` and `constraints` examples do this through `content`
  with `u16` products, which overflow for large areas; copy by position instead.

```rust
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::widgets::Widget;

/// Draws `content` with its full height and shows it from line `offset` on.
/// Returns the offset that was used.
pub fn scrolled(
    content: impl Widget,
    height: u16,
    offset: u16,
    area: Rect,
    buf: &mut Buffer,
) -> u16 {
    let area = area.intersection(buf.area);
    let offset = offset.min(height.saturating_sub(area.height));
    let mut full = Buffer::empty(Rect::new(0, 0, area.width, height));
    content.render(full.area, &mut full);
    for target in area.positions() {
        let source = Position::new(target.x - area.x, target.y - area.y + offset);
        if let (Some(from), Some(to)) = (full.cell(source), buf.cell_mut(target)) {
            *to = from.clone();
        }
    }
    offset
}

#[derive(Default)]
pub struct HitAreas(Vec<(usize, Rect)>);

impl HitAreas {
    /// Call at the start of every frame.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn add(&mut self, id: usize, area: Rect) {
        self.0.push((id, area));
    }

    /// The area that was added last is on top.
    pub fn at(&self, column: u16, row: u16) -> Option<usize> {
        let position = Position::new(column, row);
        let hit = self.0.iter().rev().find(|(_, area)| area.contains(position));
        hit.map(|(id, _)| *id)
    }
}
```
