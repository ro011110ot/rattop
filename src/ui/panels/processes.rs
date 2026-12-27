use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use super::{info_within, window};
use crate::app::SortKey;
use crate::model::{Panel, Process};
use crate::theme::Metric;
use crate::ui::format::{duration, fit, optional, size};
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

/// Columns for a width, separated by one space. The last one takes what is left.
pub fn columns(width: usize) -> Vec<Column> {
    let mut columns = vec![
        column(SortKey::Pid, 7, "PID", true),
        column(SortKey::Name, NAME, "NAME", false),
        column(SortKey::Cpu, 6, "CPU%", true),
        column(SortKey::Memory, 5, "MEM", true),
    ];
    let used = |columns: &[Column]| columns.iter().map(|c| c.width + 1).sum::<usize>();
    // Most important first, with its position in the finished table.
    let user = if width >= 100 { 12 } else { 8 };
    let optional = [
        (2, column(SortKey::User, user, "USER", false)),
        (5, column(SortKey::Time, 8, "TIME", true)),
        (5, column(SortKey::Nice, 3, "NI", true)),
    ];
    for (position, column) in optional {
        if used(&columns) + column.width <= width && position <= columns.len() {
            columns.insert(position, column);
        }
    }
    let rest = width.saturating_sub(used(&columns));
    if rest >= 12 {
        // A long command line needs little of a very wide table.
        let name = if rest > 60 { 15 } else { 0 };
        columns[1].width += name;
        columns.push(column(SortKey::Command, rest - name, "COMMAND", false));
    } else {
        columns[1].width = (NAME + rest + 1).min(width.saturating_sub(used(&columns) - NAME - 1));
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
        let Some(process) = processes.get(row.index) else {
            continue;
        };
        line(view, &columns, process, &row.prefix).render(area, buf);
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
            SortKey::Cpu => {
                let style = theme.percent(Metric::Cpu, process.cpu.unwrap_or(0.0));
                (optional(process.cpu, |cpu| format!("{cpu:.1}")), style)
            }
            SortKey::Memory => {
                let memory = view.app.snapshot.memory.get();
                let share = memory.map_or(0.0, |memory| {
                    process.memory as f64 / memory.total as f64 * 100.0
                });
                (size(process.memory), theme.percent(Metric::Memory, share))
            }
            SortKey::Nice => (process.nice.to_string(), theme.dim),
            SortKey::Time => (duration(process.cpu_time), Style::new()),
            SortKey::Command => (command(process), theme.dim),
        };
        line.push_span(Span::styled(align(&text, column), style));
        line.push_span(" ");
    }
    line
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
            let columns = columns(width);
            let used: usize = columns.iter().map(|c| c.width + 1).sum::<usize>() - 1;
            assert!(used <= width, "{used} of {width}");
        }
    }

    #[test]
    fn important_columns_come_first() {
        let keys = |width| columns(width).iter().map(|c| c.key).collect::<Vec<_>>();
        use SortKey::*;
        assert_eq!(keys(44), [Pid, Name, Cpu, Memory]);
        assert_eq!(keys(46), [Pid, Name, User, Cpu, Memory]);
        let all = [Pid, Name, User, Cpu, Memory, Nice, Time, Command];
        assert_eq!(keys(75), all);
    }
}
