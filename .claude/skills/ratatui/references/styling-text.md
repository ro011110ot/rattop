# Styling and text (Ratatui 0.30.2)

`Text` holds `Line`s, a `Line` holds `Span`s, a `Span` is one string with one style.

- Styles are **patches**: applying S1 then S2 merges them. `Style::reset()` clears all.
- `style()` replaces a style, `patch_style()` merges into it.
- `Into<Style>` accepts `Color`, `Modifier`, `(fg, bg)`, `(fg, modifier)` and more.
- Alignment set on a `Line` wins over `Text`, which wins over the widget.
- `width()` is the display width in cells, not bytes or chars. Use it for padding.
- `Line::raw` drops newlines; `Text::raw` splits at them.

```rust
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span, Text};

pub fn cpu_line(percent: f64, color: Color) -> Line<'static> {
    Line::from(vec![
        "CPU ".bold(),
        Span::styled(format!("{percent:>5.1}%"), color),
        Span::styled(" busy", (Color::DarkGray, Modifier::ITALIC)),
    ])
}

pub fn help() -> Text<'static> {
    let mut text = Text::from("Keys").style(Style::new().fg(Color::Gray));
    text.push_line(Line::from("q  quit").right_aligned());
    text
}
```

## Color
- `Color::Rgb` on a terminal without truecolor is **unpredictable** with crossterm;
  there is no automatic fallback. Map to `Indexed(u8)` or the 16 ANSI colors yourself.
- `Color::Gray` is ANSI 37 and `Color::White` is bright white (97).
- `"#ff8800"`, `"light-red"` and `"42"` parse with `FromStr`; serde uses the same format.
- `Color::Reset` means the terminal default.
- Built-in palettes: `style::palette::{material, tailwind}`.

## Symbols
`symbols::bar` holds vertical eighths (`▁` to `█`), `block` horizontal eighths,
`shade` `░▒▓`, `border` and `line` the box drawing sets. `symbols::braille::BRAILLE`
has 256 characters indexed by dot pattern in row-major order (bit 0 top left, bit 1 top
right, and so on), **not** by code point.

## Theme
`Style::new()`, `fg`, `bg` and `add_modifier` are `const`, so a theme can be a constant
struct of styles. Choose the color depth once at startup and pass the theme down.

```rust
use ratatui::style::{Color, Modifier, Style};

pub struct Theme {
    pub title: Style,
    pub key: Style,
    pub selected: Style,
}

pub const TRUECOLOR: Theme = Theme {
    title: Style::new().fg(Color::Rgb(238, 238, 238)).add_modifier(Modifier::BOLD),
    key: Style::new().fg(Color::Rgb(64, 96, 192)),
    selected: Style::new().add_modifier(Modifier::REVERSED),
};

/// Works without any color.
pub const MONOCHROME: Theme = Theme {
    title: Style::new().add_modifier(Modifier::BOLD),
    key: Style::new().add_modifier(Modifier::UNDERLINED),
    selected: Style::new().add_modifier(Modifier::REVERSED),
};
```

- Ratatui does not detect the color depth. crossterm's `style::available_color_count()`
  reads `COLORTERM`, and `TERM` only if `COLORTERM` is unset.
- `NO_COLOR` trap: crossterm 0.29 then writes empty color sequences (`ESC[;m`), and the
  terminal reads those as a full reset. A cell with a color **and** a modifier loses its
  bold or reversed look. With `NO_COLOR` set, use a theme without any color; then no color
  sequence is sent before the text and the modifiers survive.
