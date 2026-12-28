//! Decides which panels are shown and where.

use ratatui::layout::{Position, Rect};

use super::panels::processes::{self, Column};
use crate::app::{App, SortKey};
use crate::model::{Panel, Sample};

/// Position of everything on the screen. An absent panel is `None`.
#[derive(Clone, Debug, Default)]
pub struct Areas {
    pub header: Rect,
    pub footer: Rect,
    /// Only while rewinding.
    pub timeline: Option<Rect>,
    pub cpu: Option<Rect>,
    pub memory: Option<Rect>,
    pub disks: Option<Rect>,
    pub network: Option<Rect>,
    pub gpu: Option<Rect>,
    /// Position in the snapshot, and place on the screen.
    pub plugins: Vec<(usize, Rect)>,
    pub processes: Rect,
    /// No border around the process list, because there is no space.
    pub bare: bool,
    /// The GPU is a line in the network panel.
    pub gpu_line: bool,
    sort: SortKey,
    has_gpu_processes: bool,
}

/// What is below the mouse pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Panel(Panel),
    Column(SortKey),
    /// Visible row of the process list.
    Row(usize),
}

/// Space that a panel needs at least and can use at most.
#[derive(Clone, Copy)]
struct Want {
    min: u16,
    best: u16,
    /// Takes part in sharing what is left over.
    grows: bool,
}

fn want(shown: bool, min: u16, best: usize, grows: bool) -> Option<Want> {
    let best = u16::try_from(best).unwrap_or(u16::MAX).max(min);
    shown.then_some(Want { min, best, grows })
}

fn is_shown<T>(sample: &Sample<T>) -> bool {
    !matches!(sample, Sample::Unavailable)
}

impl Areas {
    pub fn new(area: Rect, app: &App) -> Self {
        let line = |y: u16| Rect::new(area.x, y, area.width, 1).intersection(area);
        let mut body = Rect {
            y: area.y + 1,
            height: area.height.saturating_sub(2),
            ..area
        }
        .intersection(area);
        let mut timeline = None;
        if app.rewound_to().is_some() && body.height > 1 {
            body.height -= 1;
            timeline = Some(line(body.bottom()));
        }
        let mut areas = Self {
            header: line(area.y),
            footer: line(area.bottom().saturating_sub(1).max(area.y + 1)),
            timeline,
            sort: app.processes.sort,
            has_gpu_processes: app.snapshot.has_gpu_processes(),
            ..Self::default()
        };
        if area.width < 40 || area.height < 10 {
            areas.single(body, app);
        } else if area.width >= 240 && area.height >= 32 {
            areas.wide(body, app);
        } else {
            areas.normal(body, app, area.width < 110 || area.height < 32);
        }
        areas
    }

    /// Only the most important panel, because there is no space for more.
    fn single(&mut self, body: Rect, app: &App) {
        if app.shows(Panel::Processes) {
            self.bare = true;
            self.processes = body;
            return;
        }
        let panels = [
            (Panel::Cpu, &mut self.cpu),
            (Panel::Memory, &mut self.memory),
            (Panel::Disks, &mut self.disks),
            (Panel::Network, &mut self.network),
            (Panel::Gpu, &mut self.gpu),
        ];
        let first = panels.into_iter().find(|(panel, _)| visible(app, *panel));
        if let Some((_, area)) = first {
            *area = Some(body);
        } else if visible(app, Panel::Plugins) {
            self.plugins = vec![(0, body)];
        }
    }

    fn normal(&mut self, body: Rect, app: &App, compact: bool) {
        let snapshot = &app.snapshot;
        let list = app.shows(Panel::Processes);
        let side = [
            Panel::Memory,
            Panel::Disks,
            Panel::Network,
            Panel::Gpu,
            Panel::Plugins,
        ];
        let has_side = side.iter().any(|panel| visible(app, *panel));
        let mut rest = body;
        if visible(app, Panel::Cpu) && !list && !has_side {
            self.cpu = Some(body);
            return;
        }
        if visible(app, Panel::Cpu) && body.height >= 14 {
            let cores = snapshot.cpu.get().map_or(4, |cpu| cpu.cores.len());
            let wished = if compact {
                (cores as u16).clamp(3, 6) + 2
            } else {
                (body.height / 4).clamp(9, 14)
            };
            let [cpu, below] = split_y(body, wished.min(body.height / 2));
            self.cpu = Some(cpu);
            rest = below;
        }
        if !list {
            let left = [Panel::Memory, Panel::Disks];
            let right = [Panel::Network, Panel::Gpu, Panel::Plugins];
            let used = |panels: &[Panel]| panels.iter().any(|panel| visible(app, *panel));
            let width = match (used(&left), used(&right)) {
                (true, true) => rest.width / 2,
                (true, false) => rest.width,
                _ => 0,
            };
            let [left, right] = split_x(rest, width);
            let [memory, disks, network, gpu] = side_wants(app, compact, true, false);
            [self.memory, self.disks] = stack(left, [memory, disks]);
            [self.network, self.gpu] = self.with_plugins(right, [network, gpu], app);
            return;
        }
        self.processes = rest;
        if body.width < 60 {
            return;
        }
        let left = if compact {
            (body.width * 2 / 5).clamp(34, 46)
        } else {
            (body.width * 36 / 100).clamp(44, 80)
        };
        let [column, processes] = split_x(rest, left);
        self.processes = processes;
        self.gpu_line = compact && visible(app, Panel::Gpu) && visible(app, Panel::Network);
        let wants = side_wants(app, compact, false, self.gpu_line);
        [self.memory, self.disks, self.network, self.gpu] = self.with_plugins(column, wants, app);
        let panels = [self.memory, self.disks, self.network, self.gpu];
        if panels.iter().all(Option::is_none) && self.plugins.is_empty() {
            self.processes = rest;
        }
    }

    fn wide(&mut self, body: Rect, app: &App) {
        let snapshot = &app.snapshot;
        let shown = |panel| visible(app, panel);
        let half = usize::from(body.height / 2);
        let left_wants = [
            want(shown(Panel::Cpu), 10, half, true),
            want(shown(Panel::Gpu), 8, half, true),
        ];
        let middle_wants = [
            want(shown(Panel::Memory), 8, 12, true),
            want(shown(Panel::Disks), 6, disk_rows(app, false) + 2, false),
            want(shown(Panel::Network), 8, rows(&snapshot.network) + 8, true),
        ];
        let weight = |shown: bool, weight: u32| if shown { weight } else { 0 };
        let [left, middle, right] = columns(
            body,
            [
                weight(left_wants.iter().any(Option::is_some), 32),
                weight(
                    middle_wants.iter().any(Option::is_some) || shown(Panel::Plugins),
                    22,
                ),
                weight(shown(Panel::Processes), 46),
            ],
        );
        self.processes = right;
        [self.cpu, self.gpu] = stack(left, left_wants);
        [self.memory, self.disks, self.network] = self.with_plugins(middle, middle_wants, app);
    }

    /// The plugins come below the other panels of a column.
    fn with_plugins<const N: usize>(
        &mut self,
        area: Rect,
        wants: [Option<Want>; N],
        app: &App,
    ) -> [Option<Rect>; N] {
        let plugins = app.snapshot.plugins.iter();
        let plugins = plugins.map(|plugin| {
            let (lines, grows) = super::panels::plugin::height(plugin);
            want(visible(app, Panel::Plugins), 3, lines + 2, grows)
        });
        let all: Vec<_> = wants.into_iter().chain(plugins).collect();
        let places = stack_all(area, &all);
        let found = places[N..].iter().enumerate();
        self.plugins = found.filter_map(|(i, area)| Some((i, (*area)?))).collect();
        std::array::from_fn(|index| places[index])
    }

    /// Tells the app how much fits, and keeps all lists from scrolling beyond their end.
    pub fn limit(&self, app: &mut App) {
        app.processes
            .set_height(usize::from(self.process_rows().height));
        if let Some(area) = self.disks {
            let count = super::panels::disks::entries(&app.snapshot, is_compact(area)).len();
            let height = usize::from(area.height.saturating_sub(2));
            app.disk_offset = app.disk_offset.min(count.saturating_sub(height));
        }
        let interfaces = app.snapshot.network.get().map_or(0, Vec::len);
        app.network_offset = app.network_offset.min(interfaces.saturating_sub(1));
        super::popup::limit(app, self.screen());
    }

    fn screen(&self) -> Rect {
        Rect {
            height: self.footer.bottom() - self.header.y,
            ..self.header
        }
    }

    /// Space for the rows of the process list, without border and column titles.
    pub fn process_rows(&self) -> Rect {
        let inner = self.process_inner();
        split_y(inner, 1)[1]
    }

    pub fn process_inner(&self) -> Rect {
        if self.bare {
            return self.processes;
        }
        let area = self.processes;
        Rect {
            x: area.x + 2,
            y: area.y + 1,
            width: area.width.saturating_sub(4),
            height: area.height.saturating_sub(2),
        }
        .intersection(area)
    }

    pub fn columns(&self) -> Vec<Column> {
        processes::columns(
            usize::from(self.process_inner().width),
            self.sort,
            self.has_gpu_processes,
        )
    }

    pub fn hit(&self, x: u16, y: u16) -> Option<Hit> {
        let position = Position::new(x, y);
        let inside = |area: Option<Rect>| area.is_some_and(|area| area.contains(position));
        if inside(self.disks) {
            return Some(Hit::Panel(Panel::Disks));
        }
        if inside(self.network) {
            return Some(Hit::Panel(Panel::Network));
        }
        if !self.processes.contains(position) {
            return None;
        }
        let rows = self.process_rows();
        if rows.contains(position) {
            return Some(Hit::Row(usize::from(y - rows.y)));
        }
        if y + 1 == rows.y && x >= rows.x {
            let mut start = usize::from(rows.x);
            for column in self.columns() {
                let end = start + column.width + 1;
                if (start..end).contains(&usize::from(x)) {
                    return Some(Hit::Column(column.key));
                }
                start = end;
            }
        }
        Some(Hit::Panel(Panel::Processes))
    }
}

fn visible(app: &App, panel: Panel) -> bool {
    let snapshot = &app.snapshot;
    app.shows(panel)
        && match panel {
            Panel::Cpu => is_shown(&snapshot.cpu),
            Panel::Memory => is_shown(&snapshot.memory),
            Panel::Disks => is_shown(&snapshot.disks),
            Panel::Network => is_shown(&snapshot.network),
            Panel::Gpu => snapshot.gpus.get().is_some(),
            Panel::Processes => true,
            Panel::Plugins => !snapshot.plugins.is_empty(),
        }
}

/// Whether the disk panel puts a disk and its file system into one line.
pub fn is_compact(disks: Rect) -> bool {
    disks.width < 44
}

/// Memory, disks, network and GPU. `grow` lets all of them share the space that is left.
fn side_wants(app: &App, compact: bool, grow: bool, gpu_line: bool) -> [Option<Want>; 4] {
    let snapshot = &app.snapshot;
    let shown = |panel| visible(app, panel);
    let memory = if compact { 5 } else { 8 };
    let gpus = snapshot.gpus.get();
    let gpu = gpus.map_or(0, |gpus| super::panels::gpu::height(gpus)) + 2;
    let network = rows(&snapshot.network) + usize::from(gpu_line) + 2;
    let disks = disk_rows(app, compact && !grow) + 2;
    [
        want(shown(Panel::Memory), memory, memory.into(), grow),
        want(shown(Panel::Disks), 4, disks, false),
        want(shown(Panel::Network), 4, network, true),
        want(shown(Panel::Gpu) && !gpu_line, 5, gpu, grow),
    ]
}

/// Three columns by weight. A weight of 0 leaves the column out.
fn columns(area: Rect, weights: [u32; 3]) -> [Rect; 3] {
    let total = weights.iter().sum::<u32>().max(1);
    let last = weights.iter().rposition(|weight| *weight > 0);
    let mut rest = area;
    let mut index = 0;
    weights.map(|weight| {
        let width = if Some(index) == last {
            rest.width
        } else {
            (u32::from(area.width) * weight / total) as u16
        };
        index += 1;
        let [column, right] = split_x(rest, width);
        rest = right;
        column
    })
}

fn rows<T>(sample: &Sample<Vec<T>>) -> usize {
    sample.get().map_or(2, Vec::len)
}

fn disk_rows(app: &App, compact: bool) -> usize {
    super::panels::disks::entries(&app.snapshot, compact)
        .len()
        .max(1)
}

fn split_y(area: Rect, height: u16) -> [Rect; 2] {
    let height = height.min(area.height);
    let top = Rect { height, ..area };
    let bottom = Rect {
        y: area.y + height,
        height: area.height - height,
        ..area
    };
    [top, bottom]
}

fn split_x(area: Rect, width: u16) -> [Rect; 2] {
    let width = width.min(area.width);
    let left = Rect { width, ..area };
    let right = Rect {
        x: area.x + width,
        width: area.width - width,
        ..area
    };
    [left, right]
}

/// Places panels below each other. The first ones win if not all of them fit.
fn stack<const N: usize>(area: Rect, wants: [Option<Want>; N]) -> [Option<Rect>; N] {
    let places = stack_all(area, &wants);
    std::array::from_fn(|index| places[index])
}

fn stack_all(area: Rect, wants: &[Option<Want>]) -> Vec<Option<Rect>> {
    let mut heights = vec![0_u16; wants.len()];
    let mut left = area.height;
    for (height, want) in heights.iter_mut().zip(wants) {
        if let Some(want) = want.filter(|want| want.min <= left) {
            *height = want.min;
            left -= want.min;
        }
    }
    let present = |height: u16, want: &Option<Want>| want.filter(|_| height > 0);
    for (height, want) in heights.iter_mut().zip(wants) {
        if let Some(want) = present(*height, want) {
            let more = (want.best - want.min).min(left);
            *height += more;
            left -= more;
        }
    }
    let growing = heights
        .iter()
        .zip(wants)
        .filter(|(h, w)| present(**h, w).is_some_and(|w| w.grows));
    let mut growing = growing.count() as u16;
    let last = heights.iter().rposition(|height| *height > 0);
    for (index, (height, want)) in heights.iter_mut().zip(wants).enumerate() {
        let grows = present(*height, want).is_some_and(|want| want.grows);
        if grows {
            let share = left / growing;
            *height += share;
            left -= share;
            growing -= 1;
        } else if growing == 0 && Some(index) == last {
            *height += left;
            left = 0;
        }
    }
    let mut y = area.y;
    let place = |height| {
        let rect = Rect { y, height, ..area };
        y += height;
        (height > 0).then_some(rect)
    };
    heights.into_iter().map(place).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_columns_give_their_space_away() {
        let area = Rect::new(0, 0, 300, 5);
        let widths = |weights| columns(area, weights).map(|column| column.width);
        assert_eq!(widths([32, 22, 46]), [96, 66, 138]);
        assert_eq!(widths([32, 0, 0]), [300, 0, 0]);
        assert_eq!(widths([0, 0, 46]), [0, 0, 300]);
        assert_eq!(widths([0, 0, 0]), [0, 0, 0]);
    }

    #[test]
    fn stack_fills_the_space_and_drops_the_last() {
        let area = Rect::new(0, 5, 10, 20);
        let wants = [
            want(true, 5, 5, false),
            want(false, 5, 5, false),
            want(true, 4, 8, true),
        ];
        let [first, hidden, last] = stack(area, wants);
        assert_eq!(first, Some(Rect::new(0, 5, 10, 5)));
        assert_eq!(hidden, None);
        assert_eq!(last, Some(Rect::new(0, 10, 10, 15)));
        let small = stack(Rect::new(0, 0, 10, 6), wants);
        assert_eq!(small, [Some(Rect::new(0, 0, 10, 6)), None, None]);
    }
}
