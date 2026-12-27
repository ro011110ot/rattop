# Testing (Ratatui 0.30.2)

- Test a single widget directly against a `Buffer`; use `TestBackend` for whole screens.
- `Buffer` equality includes styles. `Buffer::with_lines` accepts styled `Line`s.
- `assert_buffer_eq!` is deprecated; use `assert_eq!`.
- `TestBackend` implements `Display`, which is what text snapshots record. That output
  has **no colors**, so test colors separately through `buffer()[(x, y)].fg`.

```rust
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use ratatui::widgets::Widget;

pub fn widget_against_buffer() {
    let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
    "ok".green().render(buf.area, &mut buf);
    let expected = Buffer::with_lines([Line::from(vec!["ok".green(), "  ".into()])]);
    assert_eq!(buf, expected);
}

pub fn whole_screen() -> Result<(), Box<dyn std::error::Error>> {
    let mut terminal = Terminal::new(TestBackend::new(80, 24))?;
    terminal.draw(|frame| frame.render_widget("CPU".red(), frame.area()))?;
    assert_eq!(terminal.backend().buffer()[(0, 0)].fg, Color::Red);
    let screen = terminal.backend().to_string();
    assert!(screen.contains("CPU"));
    Ok(())
}
```

Other helpers: `assert_buffer_lines`, `assert_cursor_position`, and `resize(w, h)` on
`backend_mut()` to test size changes.
