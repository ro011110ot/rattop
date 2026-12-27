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

## Choosing the color depth
Order: command line, config file, `NO_COLOR` (if not empty), detection. Detection is a
guess: SSH passes on `TERM` but usually not `COLORTERM`, so a truecolor terminal looks
like a 256-color one on a server. Always offer an option to override it.

```rust
use std::ffi::OsStr;

use ratatui::crossterm::style::{available_color_count, force_color_output};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    None,
    Ansi16,
    Ansi256,
    TrueColor,
}

/// `chosen` comes from the command line or the config file.
pub fn depth(chosen: Option<Depth>, no_color: Option<&OsStr>) -> Depth {
    if let Some(depth) = chosen {
        // Otherwise crossterm still drops all colors when NO_COLOR is set.
        force_color_output(depth != Depth::None);
        return depth;
    }
    if no_color.is_some_and(|value| !value.is_empty()) {
        return Depth::None;
    }
    match available_color_count() {
        u16::MAX => Depth::TrueColor,
        256 => Depth::Ansi256,
        _ => Depth::Ansi16,
    }
}
```

- Pick the 16-color theme by hand. Automatic conversion can change the hue.
- Crates that detect more: `supports-color` (level, `NO_COLOR`), `termprofile` (also
  converts colors and can ask the terminal), `detect-terminal` (also names the terminal).
- Test with every value of the option and with `NO_COLOR=1`.

## Palettes
`tailwind` has 22 palettes with `c50` to `c950`, `material` 16 with `c50` to `c900` plus
the accents `a100` to `a700`, and `BROWN`, `GRAY`, `BLUE_GRAY` without accents. All are
`const` and **only truecolor** (`Color::Rgb`), so they need a fallback like any RGB color.
