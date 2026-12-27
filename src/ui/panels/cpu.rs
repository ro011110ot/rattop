use std::time::Duration;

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

const MINUTE: Duration = Duration::from_secs(60);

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
    // Below the cores is a better place for it, if there is one.
    let below = facts_below(cpu, &Grid::new(cpu.cores.len(), inner_size(area)), area);
    let governor = cpu.governor.as_ref().filter(|_| below < 2);
    let governor = governor.map(|governor| format!("governor {}", governor.text()));
    let parts = vec![
        view.age(&snapshot.cpu),
        view.alarm(Panel::Cpu),
        usage,
        throttled(view, cpu),
        cpu.mhz.map(|mhz| clock(mhz).into()),
        package.map(|value| temperature(view, value)),
        stall(view, snapshot.pressure.get().map(|p| p.cpu), false),
        cpu.watts.map(|watts| format!("{watts:.1} W").into()),
        fans.map(Into::into),
        governor.map(Into::into),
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

fn inner_size(area: Rect) -> Rect {
    Rect {
        width: area.width.saturating_sub(2),
        height: area.height.saturating_sub(2),
        ..area
    }
}

/// Free lines below the cores.
fn facts_below(cpu: &Cpu, grid: &Grid, area: Rect) -> u16 {
    let used = cpu.cores.len() as u16 * grid.cell.size().1;
    if grid.columns == 1 {
        inner_size(area).height.saturating_sub(used)
    } else {
        0
    }
}

/// How often the heat has slowed the CPU down during the last minute.
fn throttled(view: &View, cpu: &Cpu) -> Option<Span<'static>> {
    let now = cpu.throttle?;
    let newest = view.app.snapshot.cpu.at()?;
    let recent = view.app.past().map_while(|old| {
        let age = newest.saturating_duration_since(old.cpu.at()?);
        (age <= MINUTE).then_some(old.cpu.get()?.throttle?)
    });
    let count = recent.last().map(|old| now.since(old))?;
    (count > 0).then(|| {
        let text = format!("THROTTLED {count}x/min");
        Span::styled(text, view.theme.warning)
    })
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
    if grid.columns == 1 {
        let used = (cpu.cores.len() as u16).saturating_mul(height);
        let free = area.height.saturating_sub(used);
        let facts = facts(cpu);
        // The first ones are the most important.
        let count = facts.len().min(usize::from(free)) as u16;
        let rows = Rect {
            y: area.bottom() - count,
            height: count,
            ..area
        };
        for (row, text) in rows.rows().zip(facts) {
            let text = fit(&text, usize::from(area.width));
            Line::styled(text, view.theme.dim).render(row, buf);
        }
    }
}

fn facts(cpu: &Cpu) -> Vec<String> {
    let shares = cpu.shares.map(|shares| {
        format!(
            "user {:.0}% sys {:.0}% io {:.0}% steal {:.0}%",
            shares.user, shares.system, shares.iowait, shares.steal
        )
    });
    let governor = cpu.governor.as_ref();
    let governor = governor.map(|governor| format!("gov {}", governor.text()));
    let throttle = cpu.throttle.map(|throttle| {
        let (core, package) = (throttle.core, throttle.package);
        format!("throttled since boot: {package}, cores {core}")
    });
    [shares, governor, throttle].into_iter().flatten().collect()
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
