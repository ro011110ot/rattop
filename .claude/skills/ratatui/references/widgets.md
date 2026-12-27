# Built-in widgets (Ratatui 0.30.2)

`Canvas`, `Chart`, `Sparkline` and `BarChart` are covered in `canvas-charts.md`.

## Rules for all widgets
- Every widget also implements `Widget` for its reference, so `&widget` can be reused.
- Setters consume and return the widget. A dropped return value is a silent no-op
  (the compiler only warns).
- `.style()` is the base style; styles on the block, rows, cells and text patch it.
- `.block(..)` draws the block and renders into its inner area. If you need that area
  yourself, call `block.inner(area)` first and render the block separately.
- An area outside the buffer **panics** in `Gauge`, `LineGauge`, `Sparkline`,
  `BarChart`, `Canvas` and `Chart`. `Block`, `Paragraph`, `Clear`, `Fill`, `List`,
  `Table`, `Tabs` and `Scrollbar` clip. Always derive areas from `frame.area()`.

## Block
```rust
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Padding};

/// Draws the frame of a panel and returns the area for its content.
pub fn panel(frame: &mut Frame, area: Rect, title: &str, status: &str) -> Rect {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(Color::DarkGray))
        .title_top(Line::from(format!(" {title} ")))
        .title_top(Line::from(format!(" {status} ")).right_aligned())
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}
```

- `Block::new()` has no borders; `Block::bordered()` has all four.
- Several titles per side are allowed. The alignment comes from the `Line`.
- `merge_borders(MergeStrategy)` joins the lines of overlapping blocks.
- `shadow(Shadow::..)` draws outside the block, offset by one cell by default.

## Paragraph
```rust
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::widgets::{Block, Paragraph, Wrap};

pub fn help(frame: &mut Frame, area: Rect, text: &str, scroll: u16) {
    let paragraph = Paragraph::new(text)
        .block(Block::bordered().title("Help"))
        .wrap(Wrap { trim: false })
        .scroll((scroll, 0));
    frame.render_widget(paragraph, area);
}
```

- `scroll` takes **(y, x)**. x only works without wrapping and with left alignment.
- `scroll` is not clamped: scrolling past the end shows an empty area.
- `Wrap { trim: true }` removes leading whitespace, so indentation is lost.
- `line_count` and `line_width` need the feature `unstable-rendered-line-info`.
  `line_count(width)` adds the block's rows but does not subtract its columns, so pass
  the inner width.
- Without wrapping, scrolling or a block, render the `Text` or `Line` directly.

## List
```rust
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{HighlightSpacing, List, ListState};

pub fn menu(frame: &mut Frame, area: Rect, items: &[&str], state: &mut ListState) {
    let list = List::new(items.iter().copied())
        .highlight_symbol("> ")
        .highlight_spacing(HighlightSpacing::Always)
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .scroll_padding(2);
    frame.render_stateful_widget(list, area, state);
}
```

- The height of an item is its number of lines. An item higher than the list is not
  shown at all.
- `ListDirection::BottomToTop` puts the first item at the bottom.

## Table
```rust
use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Text;
use ratatui::widgets::{Cell, HighlightSpacing, Row, Table, TableState};

pub struct Process {
    pub pid: u32,
    pub name: String,
    pub cpu: f64,
}

pub fn processes(
    frame: &mut Frame,
    area: Rect,
    list: &[Process],
    state: &mut TableState,
    color: fn(f64) -> Color,
) {
    let rows = list.iter().map(|process| {
        Row::new([
            Cell::from(Text::from(process.pid.to_string()).right_aligned()),
            Cell::from(process.name.as_str()),
            Cell::from(Text::from(format!("{:.1}", process.cpu)).right_aligned())
                .style(color(process.cpu)),
        ])
    });
    let widths = [
        Constraint::Length(7),
        Constraint::Fill(1),
        Constraint::Length(6),
    ];
    let header = Row::new(["PID", "Name", "CPU%"])
        .style(Style::new().add_modifier(Modifier::BOLD));
    let table = Table::new(rows, widths)
        .header(header)
        .column_spacing(1)
        .highlight_symbol("> ")
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    frame.render_stateful_widget(table, area, state);
}
```

- Without widths all columns are equally wide. `Percentage` above 100 panics.
- Rows are one line high unless `.height(n)` is set; extra lines are cut off.
- There is no per-column alignment. Align the `Text` inside the cell, header included.
- `Cell::column_span(n)` spans columns. The highlight styles are applied in the order
  row, column, cell and override the cell colors.
- `highlight_style` is deprecated; use `row_highlight_style`.
- Every `Row` passed in is built, also the invisible ones. For long lists build only
  the visible slice and shift the indices, or write a custom widget.

## Selection state of `ListState` and `TableState`
- Keep the state in the application. Rendering changes it: the offset follows the
  selection, and an index that is too large is clamped to the last entry.
- `select_last()` and `select_previous()` without a selection store `usize::MAX` until
  the next render. Never use `selected()` as an index without `get()`.
- `select(None)` also resets the offset to 0. Rendering an empty list deselects.
- With a selection the offset cannot scroll the selected entry out of view.
- The state is an **index**, not an identity. When the data is sorted again, look up the
  selected entry by its key and select the new index.
- `HighlightSpacing::WhenSelected` is the default and shifts the content as soon as
  something is selected; prefer `Always`.

## Scrollbar
```rust
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState};

/// `offset` is the first visible row, `visible` the number of visible rows.
pub fn scrollbar(frame: &mut Frame, area: Rect, total: usize, visible: usize, offset: usize) {
    if total <= visible {
        return;
    }
    let mut state = ScrollbarState::new(total - visible + 1)
        .viewport_content_length(visible)
        .position(offset);
    let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None);
    frame.render_stateful_widget(bar, area, &mut state);
}
```

- It is independent of the scrolled widget and draws **over** the edge of `area`.
- The last position is `content_length - 1`. When scrolling by offset, pass
  `total - visible + 1` as above; with `total` the thumb never reaches the end.
- With `content_length` 0 (the default) nothing is drawn.

## Gauge and LineGauge
```rust
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::symbols;
use ratatui::widgets::{Gauge, LineGauge};

pub fn memory(frame: &mut Frame, area: Rect, percent: f64, color: Color) {
    let gauge = Gauge::default()
        .ratio(safe_ratio(percent))
        .label(format!("{percent:.1}%"))
        .use_unicode(true)
        .gauge_style(color);
    frame.render_widget(gauge, area);
}

pub fn core(frame: &mut Frame, area: Rect, percent: f64, color: Color) {
    let gauge = LineGauge::default()
        .ratio(safe_ratio(percent))
        .label(format!("{percent:>5.1}%"))
        .filled_symbol(symbols::line::THICK_HORIZONTAL)
        .filled_style(color)
        .unfilled_style(Color::DarkGray);
    frame.render_widget(gauge, area);
}

fn safe_ratio(percent: f64) -> f64 {
    if percent.is_finite() {
        (percent / 100.0).clamp(0.0, 1.0)
    } else {
        0.0
    }
}
```

- `ratio` **panics** outside 0.0 to 1.0 and on NaN, `percent` above 100. `clamp` alone
  keeps NaN, so check for it.
- `Gauge` fills the whole area and centers its label. `LineGauge` uses one row with the
  label on the left.
- `use_unicode(true)` gives eighths of a cell; `LineGauge` only has whole cells.
- `LineGauge::line_set` and `LineGauge::gauge_style` are deprecated.

## Tabs
```rust
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::Tabs;

pub fn tabs(frame: &mut Frame, area: Rect, titles: &[&str], selected: usize) {
    let tabs = Tabs::new(titles.iter().copied())
        .select(selected)
        .highlight_style(Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED))
        .divider("|")
        .padding(" ", " ");
    frame.render_widget(tabs, area);
}
```

- One row, no scrolling: titles that do not fit are cut off.
- The first tab is selected by default; `select(None)` selects none. An index that is
  too large highlights nothing.
- There is no hit test for the mouse; compute the title positions yourself.

## Clear and Fill
```rust
use ratatui::Frame;
use ratatui::layout::Constraint;
use ratatui::style::Color;
use ratatui::widgets::{Block, Clear, Fill, Paragraph};

pub fn confirm(frame: &mut Frame, question: &str) {
    let area = frame
        .area()
        .centered(Constraint::Max(50), Constraint::Max(5));
    frame.render_widget(Clear, area);
    let block = Block::bordered().title("Confirm");
    frame.render_widget(Paragraph::new(question).block(block), area);
}

pub fn separator(frame: &mut Frame, area: ratatui::layout::Rect) {
    frame.render_widget(Fill::new("─").style(Color::DarkGray), area);
}
```

- A popup needs `Clear` first; otherwise the old text shows through.
- `Clear` resets cells in the buffer, not the terminal. For that use
  `Terminal::clear`.

## Calendar, logo, mascot
- `calendar::Monthly` needs the feature `widget-calendar` (on by default through
  `all-widgets`) and a direct dependency on the `time` crate. Weeks start on Sunday.
- `RatatuiLogo::tiny()` is 15x2 cells and `small()` 27x2. `RatatuiMascot` is 32x16.
- To drop the calendar and its dependencies, set `default-features = false` and enable
  `crossterm`, `layout-cache`, `macros` and `underline-color`.

## Text input and cursor
There is no input widget. Edit by character, but place the cursor by **display width**;
the `user-input` example uses the character count, which is wrong for wide characters.

```rust
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::text::Span;
use ratatui::widgets::{Block, Paragraph};

#[derive(Default)]
pub struct Input {
    pub text: String,
    /// Byte index, always on a character boundary.
    pub cursor: usize,
}

impl Input {
    pub fn insert(&mut self, c: char) {
        self.text.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    pub fn backspace(&mut self) {
        if let Some((index, _)) = self.text[..self.cursor].char_indices().next_back() {
            self.text.remove(index);
            self.cursor = index;
        }
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let block = Block::bordered().title("Filter");
        let inner = block.inner(area);
        let before = Span::raw(&self.text[..self.cursor]).width();
        let column = u16::try_from(before).unwrap_or(u16::MAX);
        // Scroll sideways so that the cursor stays visible.
        let scroll = column.saturating_sub(inner.width.saturating_sub(1));
        let text = Paragraph::new(self.text.as_str()).scroll((0, scroll));
        frame.render_widget(text.block(block), area);
        if !inner.is_empty() {
            frame.set_cursor_position(Position::new(inner.x + column - scroll, inner.y));
        }
    }
}
```

## Collapsed borders
Lay the panels out with `Spacing::Overlap(1)`, give every block
`merge_borders(MergeStrategy::Exact)`, and draw the focused block last, for example with
`BorderType::Thick`. Otherwise a neighbour draws over its border.
