---
name: ratatui
description: Ratatui 0.30.2 reference for rattop. Use before writing, changing, reviewing or debugging any terminal UI code here - widgets, layout, styles and colors, graphs, tables, custom widgets, terminal setup and restore, event loop, mouse, TestBackend tests - and whenever a Ratatui or crossterm API, a deprecation or a compile error from them comes up.
---

# Ratatui for rattop

Documents **Ratatui 0.30.2** (tag `ratatui-v0.30.2`): `ratatui-core` 0.1.2,
`ratatui-widgets` 0.3.2, crossterm 0.29.0, minimum Rust 1.88. Many examples on the web are
older. If this skill does not answer a question, read the source of the version in
`Cargo.lock` (`~/.cargo/registry/src/` or `~/.cache/rstop-research/ratatui`). Never guess.
After an update of Ratatui, check `BREAKING-CHANGES.md` and update this skill.

## References
Read only what the task needs.

| File | Content |
| :--- | :--- |
| [app-lifecycle.md](references/app-lifecycle.md) | setup and restore, panic hook, event loop, workers, Ctrl-Z |
| [layout.md](references/layout.md) | constraints, `Flex`, `Rect` helpers, popups, optional panels |
| [styling-text.md](references/styling-text.md) | `Text`, `Line`, `Span`, themes, color depth, `NO_COLOR`, symbols |
| [widgets.md](references/widgets.md) | every built-in widget, selection, scrollbar, text input, borders |
| [canvas-charts.md](references/canvas-charts.md) | `Sparkline`, `BarChart`, `Chart`, `Canvas`, markers |
| [custom-widgets.md](references/custom-widgets.md) | widget traits, writing to `Buffer`, hit tests, scrolled content |
| [testing.md](references/testing.md) | `Buffer` tests, `TestBackend`, snapshots |
| [breaking-changes.md](references/breaking-changes.md) | outdated patterns and their replacement |

## Core rules
1. **Draw everything, every time.** Each `draw` starts with an empty buffer; Ratatui sends
   only the changed cells. What is not drawn disappears.
2. **Rendering only reads.** No I/O, no clock, no change of application data. Only widget
   state such as the scroll offset may change.
3. **Use `frame.area()`**, not the size from a resize event, and expect any size down to
   1x1. Calculate with `saturating_sub`, `inner` and `intersection`.
4. **Stay inside the buffer.** `Gauge`, `LineGauge`, `Sparkline`, `BarChart`, `Canvas` and
   `Chart` panic outside of it.
5. **Check numbers first.** `Gauge` and `LineGauge` panic on NaN and values outside 0 to 1.
6. **Use the display width** (`Line::width`, `Span::width`), never `len()` or `chars()`.
7. **Setters return a new value.** `text.centered();` alone does nothing.
8. **Order is depth.** Later widgets draw over earlier ones. Draw `Clear` before a popup.
9. **Restore on every path**, including mouse capture, which Ratatui does not manage.
10. **One crossterm.** Import it as `ratatui::crossterm`; check with
    `cargo tree -p crossterm`.
11. **No unstable features** (`unstable-*`, `WidgetRef`). Implement `Widget for &T`.

## Traps in a system monitor
- A selection is only a row number. After sorting, find the process again by PID and
  start time.
- `Table` processes invisible rows too. Pass only the visible ones for long lists.
- `Sparkline` draws the **first** values that fit. For a history, pass the newest part.
- The scrollbar reaches its end only with `content_length = total - visible + 1`.
- Tick by elapsed time after every event, not only when `poll` times out.
- `terminal.clear()` fails while another thread waits in `event::read`. Use
  `terminal.resize(..)` with the current size.
- With `NO_COLOR`, crossterm also drops bold and reversed on cells that have a color. Use
  a theme without colors.

## Minimal program
```rust
use ratatui::crossterm::event;
use ratatui::widgets::{Block, Paragraph};

pub fn main() -> std::io::Result<()> {
    ratatui::run(|terminal| {
        loop {
            terminal.draw(|frame| {
                let block = Block::bordered().title("rattop");
                frame.render_widget(Paragraph::new("any key quits").block(block), frame.area());
            })?;
            if event::read()?.is_key_press() {
                return Ok(());
            }
        }
    })
}
```

## Cargo features
Default: `all-widgets`, `crossterm`, `layout-cache`, `macros`, `underline-color`. With
`default-features = false`, enable `crossterm` and `layout-cache` again.
