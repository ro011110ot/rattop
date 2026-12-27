# Layout (Ratatui 0.30.2)

Coordinates are `u16` cells, origin top left. `Rect::right()` and `bottom()` are the
first cell **outside** the rect.

## Constraints, strongest first
`Min` > `Max` > `Length` > `Percentage` > `Ratio` > `Fill`

- `Percentage` and `Ratio` refer to the whole area, not to what is left over. Mixing
  them with `Min` gives surprising splits; prefer `Length` plus `Fill`.
- `Fill(n)` shares the remaining space in proportion to `n`.
- A `u16` converts to `Length`, so `Layout::vertical([1, 2, 3])` works.
- `Flex` places leftover space: `Start` (default), `End`, `Center`, `SpaceBetween`,
  `SpaceAround` (inner gaps are twice the edge gap), `SpaceEvenly`, and `Legacy`
  (stretches the last element).
- `.spacing(1)` adds gaps and `.spacing(-1)` overlaps, for collapsed borders. Spacing
  is ignored for the three `Space*` flex modes.

```rust
use ratatui::layout::{Constraint, Layout, Margin, Position, Rect};

pub fn panels(area: Rect) -> [Rect; 4] {
    let rows = Layout::vertical([
        Constraint::Length(3),
        Constraint::Fill(1),
        Constraint::Length(1),
    ]);
    let [header, body, footer] = area.layout(&rows);
    let columns = Layout::horizontal([Constraint::Length(30), Constraint::Fill(1)]);
    let [side, main] = columns.areas(body);
    [header, side, main, footer]
}

/// The number of columns is only known at runtime.
pub fn columns(area: Rect, count: usize) -> Vec<Rect> {
    area.layout_vec(&Layout::horizontal(vec![Constraint::Fill(1); count]))
}

pub fn popup(area: Rect) -> Rect {
    area.centered(Constraint::Max(60), Constraint::Max(12))
}

pub fn padded(area: Rect) -> Rect {
    area.inner(Margin::new(2, 1))
}

pub fn hit(area: Rect, column: u16, row: u16) -> bool {
    area.contains(Position::new(column, row))
}
```

## Rect helpers
- `areas::<N>`, `layout::<N>` and `spacers::<N>` panic if N does not match; `try_areas`
  and `try_layout` return a `Result`. `split` returns `Rc<[Rect]>`.
- `intersection` cuts off, `clamp` moves the rect inside. `outer` can leave the buffer,
  so clamp it.
- `rows()` and `columns()` yield full `Rect`s, `positions()` yields single cells.
- `Rect + Offset` moves and clamps at the `u16` limits.

## Cost
Results are cached per thread in an LRU cache (500 entries, `Layout::init_cache`).
Do not run the solver per table row; compute simple splits with plain arithmetic.
