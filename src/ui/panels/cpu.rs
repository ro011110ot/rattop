use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use super::{info_within, stall, temperature};
use crate::model::{Core, Cpu, Fan, Panel, Snapshot};
use crate::theme::Metric;
use crate::ui::View;
use crate::ui::format::{fit, percent};
use crate::ui::widgets::{Point, frame, graph, meter};

pub fn draw(view: &View, area: Rect, buf: &mut Buffer) {
    let snapshot = &view.app.snapshot;
    let Some(cpu) = snapshot.cpu.get() else {
        frame(
            "CPU",
            Line::default(),
            view.theme.borders.cpu,
            view.theme,
            area,
            buf,
        );
        return;
    };
    let usage = cpu.usage.map(|usage| {
        let style = view.theme.percent(Metric::Cpu, usage);
        Span::styled(format!("{usage:.0}%"), style)
    });
    let sensors = snapshot.sensors.get();
    let package = sensors.and_then(|sensors| sensors.package);
    let fans = sensors.and_then(|sensors| fans(&sensors.fans));
    let parts = vec![
        view.age(&snapshot.cpu),
        view.alarm(Panel::Cpu),
        usage,
        cpu.mhz.map(|mhz| clock(mhz).into()),
        package.map(|value| temperature(view, value)),
        stall(view, snapshot.pressure.get().map(|p| p.cpu), false),
        cpu.watts.map(|watts| format!("{watts:.1} W").into()),
        fans.map(Into::into),
    ];
    let note = info_within(parts, usize::from(area.width).saturating_sub(14));
    let title = match cpu.name.as_deref().filter(|_| area.width >= 100) {
        Some(name) => format!("CPU  {name}"),
        None => "CPU".to_owned(),
    };
    let inner = frame(&title, note, view.theme.borders.cpu, view.theme, area, buf);
    let grid = Grid::new(cpu.cores.len(), inner);
    let details_width = grid.width().min(inner.width);
    let left = inner.width.saturating_sub(details_width + 1);
    let points = view.app.past().map(|old: &Snapshot| {
        let usage = old.cpu.get()?.usage?;
        Some(Point::percent(view.theme, Metric::Cpu, usage))
    });
    graph(
        points,
        view.symbols,
        Rect {
            width: left,
            ..inner
        },
        buf,
    );
    let details = Rect {
        x: inner.right() - details_width,
        width: details_width,
        ..inner
    };
    cores(view, cpu, &grid, details, buf);
}

/// `fan 2900 rpm`, or all turning fans of a desktop computer.
fn fans(fans: &[Fan]) -> Option<String> {
    let turning: Vec<_> = fans.iter().filter(|fan| fan.rpm > 0).collect();
    match (&turning[..], fans) {
        (_, []) => None,
        ([], [..]) => Some("fan off".into()),
        ([fan], _) => Some(format!("fan {} rpm", fan.rpm)),
        (several, _) => {
            let name = |fan: &&Fan| match &*fan.name {
                "" => fan.rpm.to_string(),
                name => format!("{name} {}", fan.rpm),
            };
            let speeds: Vec<_> = several.iter().map(name).collect();
            Some(format!("fans {} rpm", speeds.join(", ")))
        }
    }
}

fn clock(mhz: u32) -> String {
    format!("{:.1} GHz", f64::from(mhz) / 1000.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cell {
    /// Number, usage.
    Small,
    /// Plus clock and temperature.
    Medium,
    /// Plus a bar.
    Large,
    /// Plus a graph below.
    Graph,
}

impl Cell {
    fn size(self) -> (u16, u16) {
        match self {
            Self::Small => (8, 1),
            Self::Medium => (20, 1),
            Self::Large => (34, 1),
            Self::Graph => (42, 3),
        }
    }
}

/// How the cores are arranged: as detailed as possible, but the graph keeps some space.
struct Grid {
    cell: Cell,
    columns: u16,
    rows: u16,
}

impl Grid {
    fn new(cores: usize, area: Rect) -> Self {
        let cores = u16::try_from(cores.max(1)).unwrap_or(u16::MAX);
        let limit = area.width * 3 / 5;
        let mut last = None;
        for cell in [Cell::Graph, Cell::Large, Cell::Medium, Cell::Small] {
            let (width, height) = cell.size();
            let rows = (area.height / height).max(1);
            let columns = cores.div_ceil(rows);
            let grid = Self {
                cell,
                columns,
                rows,
            };
            if u32::from(columns) * u32::from(width + 1) <= u32::from(limit) {
                return grid;
            }
            last = Some(grid);
        }
        // Too many cores: as many as possible, with a note about the rest.
        Self {
            cell: Cell::Small,
            columns: (limit / 9).max(1),
            rows: last.map_or(1, |grid| grid.rows),
        }
    }

    fn width(&self) -> u16 {
        (self.columns * (self.cell.size().0 + 1)).saturating_sub(1)
    }

    fn capacity(&self) -> usize {
        usize::from(self.columns) * usize::from(self.rows)
    }
}

fn cores(view: &View, cpu: &Cpu, grid: &Grid, area: Rect, buf: &mut Buffer) {
    let (width, height) = grid.cell.size();
    let hidden = cpu.cores.len().saturating_sub(grid.capacity());
    let shown = if hidden > 0 {
        grid.capacity() - 1
    } else {
        cpu.cores.len()
    };
    let cell = |index: usize| {
        let index = index as u16;
        Rect {
            x: area.x + index / grid.rows * (width + 1),
            y: area.y + index % grid.rows * height,
            width,
            height,
        }
        .intersection(area)
    };
    for (index, core) in cpu.cores.iter().take(shown).enumerate() {
        let place = cell(index);
        core_line(view, core, grid.cell).render(place, buf);
        if grid.cell == Cell::Graph && place.height > 1 {
            let below = Rect {
                y: place.y + 1,
                height: place.height - 1,
                ..place
            };
            let points = view.app.past().map(|old| {
                let old = old.cpu.get()?.cores.iter().find(|old| old.id == core.id)?;
                Some(Point::percent(view.theme, Metric::Cpu, old.usage?))
            });
            graph(points, view.symbols, below, buf);
        }
    }
    if hidden > 0 {
        Line::styled(format!("+{}", hidden + 1), view.theme.dim).render(cell(shown), buf);
    }
    let used = cpu.cores.len() as u16 * height;
    if grid.columns == 1
        && used < area.height
        && let Some(shares) = cpu.shares
    {
        let text = format!(
            "user {:.0}% sys {:.0}% io {:.0}% steal {:.0}%",
            shares.user, shares.system, shares.iowait, shares.steal
        );
        let row = Rect {
            y: area.bottom() - 1,
            height: 1,
            ..area
        };
        let style = view.theme.dim;
        Line::styled(fit(&text, usize::from(area.width)), style).render(row, buf);
    }
}

fn core_line(view: &View, core: &Core, cell: Cell) -> Line<'static> {
    let theme = view.theme;
    let mut line = Line::styled(format!("{:<4}", format!("C{}", core.id)), theme.dim);
    let usage = percent(core.usage);
    let style = theme.percent(Metric::Cpu, core.usage.unwrap_or(0.0));
    let bar = match cell {
        Cell::Small | Cell::Medium => 0,
        Cell::Large => 13,
        Cell::Graph => 21,
    };
    if bar > 0 {
        line.extend(meter(theme, Metric::Cpu, core.usage, bar));
        line.push_span(" ");
    }
    line.push_span(Span::styled(usage, style));
    if cell != Cell::Small {
        let mhz = core
            .mhz
            .map(|mhz| format!("{:.1}G", f64::from(mhz) / 1000.0));
        line.push_span(format!(" {:>5}", mhz.unwrap_or_default()));
        let sensors = view.app.snapshot.sensors.get();
        let value = core
            .location
            .and_then(|location| sensors?.cores.get(&location).copied());
        if let Some(value) = value {
            line.push_span(" ");
            line.push_span(temperature(view, value));
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(cores: usize, width: u16, height: u16) -> (Cell, u16) {
        let grid = Grid::new(cores, Rect::new(0, 0, width, height));
        (grid.cell, grid.columns)
    }

    #[test]
    fn unused_fan_headers_are_not_shown() {
        let fan = |name: &str, rpm| Fan {
            name: name.into(),
            rpm,
        };
        assert_eq!(fans(&[]), None);
        assert_eq!(fans(&[fan("", 0)]).unwrap(), "fan off");
        assert_eq!(fans(&[fan("", 0), fan("", 900)]).unwrap(), "fan 900 rpm");
        let two = [fan("rear", 800), fan("", 900)];
        assert_eq!(fans(&two).unwrap(), "fans rear 800, 900 rpm");
    }

    #[test]
    fn cells_shrink_with_the_space() {
        assert_eq!(grid(4, 126, 26), (Cell::Graph, 1));
        assert_eq!(grid(4, 76, 4), (Cell::Large, 1));
        assert_eq!(grid(16, 76, 6), (Cell::Small, 3));
        assert_eq!(grid(16, 116, 8), (Cell::Medium, 2));
        assert_eq!(grid(256, 76, 6), (Cell::Small, 5));
        assert_eq!(grid(0, 0, 0).0, Cell::Small);
    }
}
