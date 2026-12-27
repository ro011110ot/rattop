# Ratatui documentation coverage

Version: `ratatui-v0.30.2` (commit `e665c36c`), website commit `9d8d74c7`.
Only boxes for material that was really read are ticked. "Read" means all doc comments
and public signatures from the source at that tag, without unit tests.

## ratatui
- [x] crate root, `init`, `prelude`
- [x] `widgets` (module guide), `WidgetRef`, `StatefulWidgetRef`, `FrameExt`

## ratatui-core
- [x] `backend`, `backend::TestBackend`
- [x] `buffer`: `Buffer`, `Cell`, `CellDiffOption`, `CellWidth`, `BufferDiff`
- [x] `layout`: `Layout`, `Constraint`, `Flex`, `Spacing`, `Rect`, iterators, `Margin`,
  `Offset`, `Position`, `Size`, `Direction`, alignment
- [x] `style`: `Style`, `Modifier`, `Color`, `Stylize`, anstyle and palette conversion
- [x] `style::palette::{material, tailwind}` (constant tables)
- [x] `symbols`: bar, block, border, braille, half_block, line, marker, merge, pixel,
  scrollbar, shade
- [x] `terminal`: `Terminal`, `Frame`, `Viewport`, render, resize, inline, cursor
- [x] `text`: `Text`, `Line`, `Span`, `Masked`, `StyledGrapheme`
- [x] `widgets`: `Widget`, `StatefulWidget`

## ratatui-crossterm, ratatui-macros
- [x] `CrosstermBackend`, conversions, version features
- [x] `constraint!`, `constraints!`, `vertical!`, `horizontal!`, `span!`, `line!`,
  `text!`, `row!`

## ratatui-widgets
- [x] `block` (padding, shadow, title), `borders`
- [x] `barchart`
- [x] `sparkline`
- [x] `calendar`
- [x] `canvas` (circle, line, map, points, rectangle; without the coordinate table in
  `world.rs`)
- [x] `chart`
- [x] `clear`, `fill`
- [x] `gauge` (`Gauge`, `LineGauge`)
- [x] `list`
- [x] `logo`, `mascot`
- [x] `paragraph`, `reflow`
- [x] `scrollbar`
- [x] `table`
- [x] `tabs`

## Examples
- [x] `examples/apps`
- [x] `examples/concepts/state`
- [x] `ratatui-widgets/examples`

## Changes since 0.28
- [x] `BREAKING-CHANGES.md` (0.28.0 to 0.30.1; no entry for 0.30.2)
- [x] `CHANGELOG.md` (0.28.0 to 0.30.2: entry titles, without the quoted commit
  messages and dependency updates)

## ratatui.rs
- [x] concepts, with the code they include
- [x] recipes, with the code they include (images not viewed)
