# Outdated patterns to avoid (Ratatui 0.30.2)

Changes since 0.28, from `BREAKING-CHANGES.md` and `CHANGELOG.md`. Most tutorials and
older code use the left column.

## Replace on sight
| Outdated | Use now | Since |
| :--- | :--- | :--- |
| `frame.size()` | `frame.area()` | 0.28 |
| `frame.set_cursor(x, y)` | `frame.set_cursor_position((x, y))` | 0.28 |
| `buf.get(x, y)`, `buf.get_mut(x, y)` | `buf.cell(..)`, `buf.cell_mut(..)`, `buf[(x, y)]` | 0.28 |
| `ratatui::terminal::Terminal` | `ratatui::Terminal` (module is private) | 0.28 |
| own raw mode and panic hook setup | `ratatui::init`, `restore`, `run` | 0.28.1, `run` 0.30 |
| `Table::highlight_style` | `row_highlight_style` | 0.29 |
| `LineGauge::gauge_style`, `line_set` | `filled_style`, `filled_symbol`, `unfilled_symbol` | 0.27, 0.30 |
| `block::Title`, `block::Position` | `Line` with `title_bottom`, `TitlePosition` | 0.30 |
| `widgets::block::BlockExt` | `widgets::BlockExt` | 0.30 |
| `Alignment` | `HorizontalAlignment` (the alias still works, not for globs) | 0.30 |
| `some_style.reset()` | `Style::reset()` | 0.30 |
| `impl WidgetRef for T` | `impl Widget for &T` | 0.30 |
| `Color::from(crossterm_color)`, `.into()` | `FromCrossterm`, `IntoCrossterm` | 0.30 |
| `symbols::braille::{BLANK, DOTS}` | `symbols::braille::BRAILLE` | 0.30 |
| `Cell::skip`, `set_skip` | `set_diff_option(CellDiffOption::Skip)` | 0.30.1 |
| `assert_buffer_eq!` | `assert_eq!` | see testing.md |

## Same code, different behavior
- `Flex::SpaceAround` has outer gaps half as wide as the inner ones since 0.30. The old
  look is `Flex::SpaceEvenly`.
- `Rect::area()` returns `u32` since 0.29.
- `Color::from_hsl` takes a `palette::Hsl` and needs the feature `palette` (0.29).
- With `default-features = false` the layout cache is off (0.30). Enable `layout-cache`,
  or every frame solves all layouts again.
- Canvas rounds to the nearest cell and draws lines that start outside (0.30).

## Type inference
These now take `Into<..>`, so an extra `.into()` in the argument no longer compiles:
`Bar::label`, `BarGroup::label`, `Bar::text_value`, `List::highlight_symbol`,
`Tabs::select`, `Axis::labels`, `Sparkline::data`. Pass the plain value.

## Generic code and tests
- `Backend` has an associated `Error`. Return `Result<(), B::Error>`, or better take
  `&mut DefaultTerminal`. `TestBackend` fails with `Infallible`.
- `Marker` is `#[non_exhaustive]`; a `match` needs a wildcard arm.
- crossterm: use `ratatui::crossterm`. Ratatui 0.30 supports 0.28 and 0.29 through the
  features `crossterm_0_28` and `crossterm_0_29`; a second version in the tree has its own
  event queue and raw mode state.
- Minimum Rust version: 1.88 (0.30.1).

## Fixes that make 0.30.2 the minimum
- Cells uncovered when a wide character disappears are redrawn (0.30.2).
- A large scrollbar thumb stays inside the track at the end (0.30.2).
- `Clear` outside the buffer no longer panics; chart scaling no longer overflows (0.30.1).

```rust
use ratatui::Frame;
use ratatui::layout::{HorizontalAlignment, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, LineGauge, Row, Table, TableState};

pub fn current_api(frame: &mut Frame, state: &mut TableState) {
    let area: Rect = frame.area();
    let block = Block::bordered()
        .title(Line::from("Processes"))
        .title_alignment(HorizontalAlignment::Left)
        .title_bottom(Line::from("q quit").right_aligned());
    let table = Table::new([Row::new(["1", "init"])], [6, 20])
        .row_highlight_style(Style::new().reversed())
        .block(block);
    frame.render_stateful_widget(table, area, state);
    let gauge = LineGauge::default().filled_style(Color::Green).ratio(0.5);
    frame.render_widget(gauge, area.rows().next_back().unwrap_or_default());
}
```

## Outdated pages on ratatui.rs
Checked against the source of 0.30.2; the website still says otherwise:
- "Widgets": `Widget for &T where T: WidgetRef`. It is the other way round since 0.30.
- "Layout": left-over space goes to the last area. That is only `Flex::Legacy`; the
  default is `Flex::Start`.
- "Under the hood" uses `buf.get_mut`, "The Elm Architecture" uses `frame.set_cursor`.
- The panic hook examples with `unwrap` and the `Tui` struct (tokio, unbounded channel,
  `unwrap` in `Drop`) are not a model for rattop.
