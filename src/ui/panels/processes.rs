use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use super::{info_within, window};
use crate::app::{GroupRow, Row, SortKey};
use crate::model::{Panel, Process};
use crate::theme::Metric;
use crate::ui::format::{MISSING, bytes, duration, fit, optional, size};
use crate::ui::widgets::frame;
use crate::ui::{Areas, View};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Column {
    pub key: SortKey,
    pub width: usize,
    title: &'static str,
    right: bool,
}

const fn column(key: SortKey, width: usize, title: &'static str, right: bool) -> Column {
    Column {
        key,
        width,
        title,
        right,
    }
}

const NAME: usize = 15;

/// Space for the command line, below which columns of little importance are left out.
const COMMAND: usize = 20;

/// Columns for a width, separated by one space. The last one takes what is left. The
/// column that sorts the list is always there if it fits.
pub fn columns(width: usize, sort: SortKey, has_gpu: bool) -> Vec<Column> {
    let user = if width >= 100 { 12 } else { 8 };
    // In the order on the screen.
    let all = [
        column(SortKey::Pid, 7, "PID", true),
        column(SortKey::Name, NAME, "NAME", false),
        column(SortKey::User, user, "USER", false),
        column(SortKey::Cpu, 6, "CPU%", true),
        column(SortKey::Memory, 5, "MEM", true),
        column(SortKey::Io, 6, "DISK/s", true),
        column(SortKey::Gpu, 5, "GPU%", true),
        column(SortKey::Nice, 3, "NI", true),
        column(SortKey::Time, 8, "TIME", true),
    ];
    let mut keys = vec![SortKey::Pid, SortKey::Name, SortKey::Cpu, SortKey::Memory];
    let used = |keys: &[SortKey]| {
        let shown = all.iter().filter(|column| keys.contains(&column.key));
        shown.map(|column| column.width + 1).sum::<usize>()
    };
    // Most important first, with the space that must be left.
    let mut optional = vec![
        (SortKey::User, 0),
        (SortKey::Time, 0),
        (SortKey::Nice, 0),
        (SortKey::Io, COMMAND),
    ];
    if has_gpu {
        optional.push((SortKey::Gpu, COMMAND));
    }
    if all.iter().any(|column| column.key == sort) {
        optional.insert(0, (sort, 0));
    }
    for (key, reserve) in optional {
        let own = all.iter().find(|column| column.key == key);
        let own = own.map_or(0, |column| column.width);
        if keys.contains(&key) {
            continue;
        }
        // A less important column does not take the place of a more important one.
        if used(&keys) + own + reserve > width {
            break;
        }
        keys.push(key);
    }
    let used = used(&keys);
    let mut columns: Vec<Column> = all.into_iter().filter(|c| keys.contains(&c.key)).collect();
    let rest = width.saturating_sub(used);
    if rest >= 12 {
        // A long command line needs little of a very wide table.
        let name = if rest > 60 { 15 } else { 0 };
        columns[1].width += name;
        columns.push(column(SortKey::Command, rest - name, "COMMAND", false));
    } else {
        columns[1].width = (NAME + rest + 1).min(width.saturating_sub(used - NAME - 1));
    }
    columns
}

pub fn draw(view: &View, areas: &Areas, buf: &mut Buffer) {
    let app = view.app;
    let list = &app.processes;
    let rows = areas.process_rows();
    if !areas.bare {
        let height = usize::from(rows.height);
        let (_, position) = window(list.rows().len(), height, list.offset());
        let filter = list.filter_text();
        let filter = (!filter.is_empty()).then(|| {
            Span::styled(
                format!("filter: {}", fit(filter, filter.len().min(20))),
                view.theme.warning,
            )
        });
        let direction = if list.is_descending() { "▼" } else { "▲" };
        let parts = vec![
            view.age(&app.snapshot.processes),
            app.rewound_to().map(|_| {
                let shown = app.snapshot.processes.get().map_or(0, Vec::len);
                let all = app.snapshot.process_count.unwrap_or(shown);
                Span::styled(format!("only top {shown} of {all}"), view.theme.warning)
            }),
            list.followed().map(|followed| {
                let text = match followed.ended {
                    true => format!("{} (PID {}) has ended", followed.name, followed.id.pid),
                    false => format!("following {}", followed.name),
                };
                Span::styled(text, view.theme.warning)
            }),
            filter,
            Some(format!("{}{direction}", list.sort.label()).into()),
            position.map(Into::into),
        ];
        let room = usize::from(areas.processes.width).saturating_sub(17);
        let note = info_within(parts, room);
        let border = view.border(Panel::Processes, view.theme.borders.processes);
        frame("PROCESSES", note, border, view.theme, areas.processes, buf);
    }
    let columns = areas.columns();
    let inner = areas.process_inner();
    if inner.is_empty() {
        return;
    }
    title(view, &columns, Rect { height: 1, ..inner }, buf);
    let Some(processes) = app.snapshot.processes.get() else {
        return;
    };
    for (area, row) in rows.rows().zip(list.visible_rows()) {
        let line = match row {
            Row::Process { index, prefix, .. } => {
                let Some(process) = processes.get(*index) else {
                    continue;
                };
                line(view, &columns, process, prefix)
            }
            Row::Group(row) => group(view, &columns, row),
        };
        line.render(area, buf);
        if list.is_selected(row) {
            buf.set_style(area, view.theme.selected);
        }
    }
}

fn title(view: &View, columns: &[Column], area: Rect, buf: &mut Buffer) {
    let mut line = Line::default();
    for column in columns {
        let style = if column.key == view.app.processes.sort {
            view.theme.key
        } else {
            view.theme.dim
        };
        line.push_span(Span::styled(align(column.title, column), style));
        line.push_span(" ");
    }
    line.render(area, buf);
}

fn align(text: &str, column: &Column) -> String {
    let width = column.width;
    if column.right {
        format!("{text:>width$}")
    } else {
        fit(text, width)
    }
}

fn line(view: &View, columns: &[Column], process: &Process, prefix: &str) -> Line<'static> {
    let theme = view.theme;
    let mut line = Line::default();
    for column in columns {
        let (text, style) = match column.key {
            SortKey::Pid => (process.id.pid.to_string(), theme.dim),
            SortKey::Name => (format!("{prefix}{}", process.name), Style::new()),
            SortKey::User => (process.user.to_string(), theme.dim),
            SortKey::Cpu => cpu(view, process.cpu),
            SortKey::Memory => memory(view, process.memory),
            SortKey::Io => io(view, process.io),
            SortKey::Gpu => gpu(view, process.gpu),
            SortKey::Nice => (process.nice.to_string(), theme.dim),
            SortKey::Time => (duration(process.cpu_time), Style::new()),
            SortKey::Command => (command(process), theme.dim),
        };
        line.push_span(Span::styled(align(&text, column), style));
        line.push_span(" ");
    }
    line
}

fn group(view: &View, columns: &[Column], row: &GroupRow) -> Line<'static> {
    let theme = view.theme;
    let mut line = Line::default();
    for column in columns {
        let (text, style) = match column.key {
            SortKey::Pid => (format!("x{}", row.count), theme.dim),
            SortKey::Name => {
                let mark = if row.open { "[-]" } else { "[+]" };
                (format!("{mark} {}", row.group.name), theme.title)
            }
            SortKey::User => (row.group.kind.label().to_owned(), theme.dim),
            SortKey::Cpu => cpu(view, row.cpu),
            SortKey::Memory => memory(view, row.memory),
            SortKey::Io => io(view, row.io),
            SortKey::Gpu => gpu(view, row.gpu),
            SortKey::Nice => (String::new(), theme.dim),
            SortKey::Time => (duration(row.cpu_time), Style::new()),
            SortKey::Command => (format!("first: {}", row.first), theme.dim),
        };
        line.push_span(Span::styled(align(&text, column), style));
        line.push_span(" ");
    }
    line
}

/// Percent of one core.
fn cpu(view: &View, value: Option<f64>) -> (String, Style) {
    let style = view.theme.percent(Metric::Cpu, value.unwrap_or(0.0));
    (optional(value, |cpu| format!("{cpu:.1}")), style)
}

fn memory(view: &View, value: u64) -> (String, Style) {
    let memory = view.app.snapshot.memory.get();
    let share = memory.map_or(0.0, |memory| value as f64 / memory.total as f64 * 100.0);
    (size(value), view.theme.percent(Metric::Memory, share))
}

fn io(view: &View, value: Option<f64>) -> (String, Style) {
    match value {
        Some(rate) => (bytes(rate), Style::new()),
        None => (MISSING.to_owned(), view.theme.dim),
    }
}

fn gpu(view: &View, value: Option<f64>) -> (String, Style) {
    let style = view.theme.percent(Metric::Gpu, value.unwrap_or(0.0));
    let text = value.map_or(String::new(), |gpu| format!("{gpu:.0}"));
    (text, style)
}

/// Kernel threads have no command line; zombies have none any more.
fn command(process: &Process) -> String {
    match process.state {
        'Z' => "(ended, waiting for its parent)".to_owned(),
        _ if process.command.is_empty() => "(kernel)".to_owned(),
        _ => process.command.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_never_exceed_the_width() {
        for width in 40..400 {
            for sort in SortKey::ALL {
                let columns = columns(width, sort, true);
                let used: usize = columns.iter().map(|c| c.width + 1).sum::<usize>() - 1;
                assert!(used <= width, "{used} of {width}");
            }
        }
    }

    #[test]
    fn important_columns_come_first() {
        use SortKey::*;
        let keys = |width, sort, gpu| {
            let columns = columns(width, sort, gpu);
            columns.iter().map(|c| c.key).collect::<Vec<_>>()
        };
        assert_eq!(keys(44, Cpu, true), [Pid, Name, Cpu, Memory]);
        assert_eq!(keys(46, Cpu, true), [Pid, Name, User, Cpu, Memory]);
        let normal = [Pid, Name, User, Cpu, Memory, Nice, Time, Command];
        assert_eq!(keys(75, Cpu, true), normal);
        assert_eq!(keys(46, Io, true), [Pid, Name, Cpu, Memory, Io]);
        let all = [Pid, Name, User, Cpu, Memory, Io, Gpu, Nice, Time, Command];
        assert_eq!(keys(150, Cpu, true), all);
        assert!(!keys(150, Cpu, false).contains(&Gpu));
    }
}
