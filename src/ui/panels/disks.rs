use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use super::{info_within, lines, stall, window};
use crate::model::{Disk, Filesystem, Panel, Snapshot};
use crate::theme::Metric;
use crate::ui::View;
use crate::ui::areas::is_compact;
use crate::ui::format::{bytes, fit, optional, percent, size};
use crate::ui::widgets::{frame, meter};

/// A line of the panel.
pub enum Entry<'a> {
    Disk(&'a Disk),
    /// A pool or a server, which has no counters of its own.
    Group(&'a str),
    Filesystem(&'a Filesystem),
    /// File system and disk in one line, if there is little space.
    Both(&'a Filesystem, Option<&'a Disk>),
}

pub fn entries(snapshot: &Snapshot, compact: bool) -> Vec<Entry<'_>> {
    let disks = snapshot.disks.get().map_or(&[][..], Vec::as_slice);
    let filesystems = snapshot.filesystems.get().map_or(&[][..], Vec::as_slice);
    let mut entries = Vec::new();
    for disk in disks {
        let mut own = filesystems
            .iter()
            .filter(|fs| fs.disk == disk.name)
            .peekable();
        if !compact || own.peek().is_none() {
            entries.push(Entry::Disk(disk));
        }
        entries.extend(own.map(|fs| match compact {
            true => Entry::Both(fs, Some(disk)),
            false => Entry::Filesystem(fs),
        }));
    }
    let mut group = None;
    for fs in filesystems {
        if disks.iter().any(|disk| disk.name == fs.disk) {
            continue;
        }
        if compact {
            entries.push(Entry::Both(fs, None));
            continue;
        }
        if group != Some(&fs.disk) {
            entries.push(Entry::Group(&fs.disk));
            group = Some(&fs.disk);
        }
        entries.push(Entry::Filesystem(fs));
    }
    entries
}

pub fn draw(view: &View, area: Rect, buf: &mut Buffer) {
    let app = view.app;
    let snapshot = &app.snapshot;
    let compact = is_compact(area);
    let entries = entries(snapshot, compact);
    let height = usize::from(area.height.saturating_sub(2));
    let (offset, position) = window(entries.len(), height, app.disk_offset);
    let pressure = snapshot.pressure.get().map(|pressure| pressure.io);
    let parts = vec![
        view.age(&snapshot.disks),
        view.alarm(Panel::Disks),
        stall(view, pressure, area.width >= 42),
        position.map(Into::into),
    ];
    let note = info_within(parts, usize::from(area.width).saturating_sub(12));
    let border = view.border(Panel::Disks, view.theme.borders.memory);
    let inner = frame("DISK", note, border, view.theme, area, buf);
    let width = usize::from(inner.width);
    let text = entries[offset..]
        .iter()
        .map(|entry| line(view, entry, width))
        .collect();
    lines(text, inner, buf);
}

fn line(view: &View, entry: &Entry, width: usize) -> Line<'static> {
    match entry {
        Entry::Disk(disk) if width < 40 => {
            let mut line = Line::from(fit(&disk.name, width.saturating_sub(17)));
            line.extend(rates(view, Some(disk), false));
            line
        }
        Entry::Disk(disk) => {
            let mut line = Line::from(fit(&disk.name, width.saturating_sub(27)));
            line.extend(rates(view, Some(disk), true));
            line
        }
        Entry::Group(name) => Line::from(fit(name, width)),
        Entry::Both(fs, disk) => {
            let mut line = Line::from(fit(&fs.mount, width.saturating_sub(21)));
            line.push_span(used(view, fs));
            if disk.is_some() {
                line.extend(rates(view, *disk, false));
            } else {
                line.push_span(format!("  {:>13}", amount(fs)));
            }
            line
        }
        Entry::Filesystem(fs) => filesystem(view, fs, width),
    }
}

/// ` R2.1M W8.4M   4%`, 17 cells wide, or 27 with units.
fn rates(view: &View, disk: Option<&Disk>, units: bool) -> Vec<Span<'static>> {
    let unit = if units { "/s" } else { "" };
    let rate = |value: Option<f64>| {
        let text = optional(value, |value| format!("{}{unit}", bytes(value)));
        format!("{text:>width$}", width = 4 + unit.len() * 3 / 2)
    };
    let busy = disk.and_then(|disk| disk.busy);
    let gap = if units { "  " } else { " " };
    vec![
        Span::styled(" R", view.theme.dim),
        rate(disk.and_then(|disk| disk.read)).into(),
        Span::styled(format!("{gap}W"), view.theme.dim),
        rate(disk.and_then(|disk| disk.write)).into(),
        Span::styled(
            format!(
                "{:>width$}",
                percent(busy),
                width = if units { 7 } else { 5 }
            ),
            view.theme.percent(Metric::Disk, busy.unwrap_or(0.0)),
        ),
    ]
}

fn used(view: &View, fs: &Filesystem) -> Span<'static> {
    if fs.stalled {
        return Span::styled("wait", view.theme.warning);
    }
    let used = fs.usage.and_then(|usage| usage.percent());
    let style = view.theme.percent(Metric::Disk, used.unwrap_or(0.0));
    Span::styled(percent(used), style)
}

fn amount(fs: &Filesystem) -> String {
    optional(fs.usage, |usage| {
        format!("{:>5} /{:>5}", size(usage.used), size(usage.total))
    })
}

fn filesystem(view: &View, fs: &Filesystem, width: usize) -> Line<'static> {
    let mut mount = format!("  {}", fs.mount);
    if fs.more_mounts > 0 {
        mount.push_str(&format!(" +{}", fs.more_mounts));
    }
    let free = width.saturating_sub(4 + 14 + 1);
    let name = (free / 2).min(30);
    let bar = free.saturating_sub(name + 1);
    let value = fs.usage.and_then(|usage| usage.percent());
    let mut line = Line::from(fit(&mount, name));
    line.push_span(" ");
    line.extend(meter(view.theme, Metric::Disk, value, bar));
    line.push_span(" ");
    line.push_span(used(view, fs));
    line.push_span(format!(" {:>13}", amount(fs)));
    line
}
