use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Widget};

use super::View;
use super::format::{duration, fit, optional, percent, size, span, wrap};
use super::widgets::{Point, frame, graph};
use crate::app::{App, Change, Details, Dialog, SIGNALS, Setting, Target};
use crate::model::Priority;
use crate::theme::Metric;

/// Size of the details window without its border.
const DETAILS_WIDTH: u16 = 100;
const DETAILS_GRAPH: u16 = 4;

/// Keys, then the meaning of some words. Empty lines separate groups; a line without a key
/// continues the one above. The manual page has the same content.
pub const HELP: [(&str, &str); 55] = [
    ("Up Down  j k", "select a process"),
    ("PgUp PgDn  Ctrl-U Ctrl-D", "one page"),
    ("Home End  g G", "first, last"),
    ("Tab", "next panel to scroll"),
    ("Esc", "drop the selection"),
    ("", ""),
    ("Enter", "details of the process, or open a group"),
    ("F", "follow the process in the list"),
    ("x", "send a signal, asks first"),
    ("z", "freeze or continue, asks first"),
    ("n", "CPU and disk priority, asks first"),
    ("s  S", "next, previous sort column"),
    ("r", "reverse the order"),
    ("e", "tree"),
    ("c", "groups: service, app, container, VM"),
    ("Left Right  h l", "close, open a branch or group"),
    ("/  f", "filter: name, command, user, PID;"),
    ("", "  !text is a regular expression"),
    ("Delete", "clear the filter"),
    ("", ""),
    ("Space", "pause, or back to live"),
    (",  .", "rewind: 1 s back, forward"),
    (";  :", "rewind: 10 s"),
    ("<  >", "rewind: 1 min"),
    ("+  -", "longer, shorter interval"),
    ("1 2 3", "show or hide CPU, memory, disks"),
    ("4 5 6", "show or hide network, GPU, processes"),
    ("7", "show or hide your plugins"),
    ("p  P", "next, previous preset"),
    ("o", "options"),
    ("Mouse", "wheel, row, column title"),
    ("Ctrl-Z", "back to the shell, fg returns"),
    ("q  Ctrl-C", "quit"),
    ("", ""),
    ("ALARM", "a limit of the config was exceeded"),
    ("!", "on the timeline: an alarm began"),
    ("RAM", "total minus available; cache is free"),
    ("stall", "time that tasks had to wait (PSI);"),
    ("", "  full: all of them at once"),
    ("THROTTLED", "too hot, the CPU became slower"),
    ("Disk %", "time with requests in flight; an"),
    ("", "  NVMe disk at 100% can do still more"),
    ("Net color", "share of the link speed, else of"),
    ("", "  the config or the highest rate"),
    ("resent", "TCP data that was lost and sent again;"),
    ("", "  from 1% on, a connection is bad"),
    ("GPU", "without cap_perfmon only your own"),
    ("", "  processes (setcap cap_perfmon+ep)"),
    ("DISK/s", "n/a: belongs to another user"),
    ("Groups", "shared memory counts several times"),
    ("GPU%", "empty: no known use of the GPU"),
    ("Disk priority", "only some I/O schedulers use it,"),
    ("", "  such as BFQ and mq-deadline"),
    ("Watts", "CPU packages; needs cap_perfmon"),
    ("Battery", "+ charging, - discharging"),
];

pub fn draw(view: &View, dialog: &Dialog, buf: &mut Buffer) {
    match dialog {
        Dialog::Help { offset } => help(view, *offset, buf),
        Dialog::Details { offset } => {
            if let Some(open) = &view.app.details {
                details(view, open, *offset, buf);
            }
        }
        Dialog::Options { selected } => options(view, *selected, buf),
        Dialog::Signals { target, selected } => signals(view, target, *selected, buf),
        Dialog::Priority {
            target,
            new,
            io_selected,
            ..
        } => priority(view, target, *new, *io_selected, buf),
        Dialog::Confirm {
            target,
            change,
            yes,
        } => confirm(view, target, *change, *yes, buf),
    }
}

fn window(view: &View, title: &str, width: u16, lines: usize, buf: &mut Buffer) -> Rect {
    let height = u16::try_from(lines + 2).unwrap_or(u16::MAX);
    let area = buf
        .area
        .centered(Constraint::Max(width), Constraint::Max(height));
    Clear.render(area, buf);
    buf.set_style(area, view.theme.base);
    frame(
        title,
        Line::default(),
        view.theme.key,
        view.theme,
        area,
        buf,
    )
}

fn help(view: &View, offset: usize, buf: &mut Buffer) {
    let inner = window(view, "HELP", 70, HELP.len(), buf);
    let last = HELP.len().saturating_sub(usize::from(inner.height));
    for (row, (key, text)) in inner.rows().zip(&HELP[offset.min(last)..]) {
        let line = Line::from(vec![
            Span::styled(format!("{key:<26}"), view.theme.key),
            (*text).into(),
        ]);
        line.render(row, buf);
    }
}

/// Keeps a window from scrolling beyond its end.
pub fn limit(app: &mut App, screen: Rect) {
    let height = usize::from(screen.height.saturating_sub(2));
    match &mut app.dialog {
        Some(Dialog::Help { offset }) => {
            *offset = (*offset).min(HELP.len().saturating_sub(height));
        }
        Some(Dialog::Details { offset }) => {
            let width = usize::from(screen.width.saturating_sub(4)).min(DETAILS_WIDTH.into());
            let command = app
                .details
                .as_ref()
                .map_or(0, |open| command(open, width).len());
            let facts = usize::from(DETAILS_GRAPH) + FACTS;
            *offset = (*offset).min(command.saturating_sub(height.saturating_sub(facts).max(1)));
        }
        _ => {}
    }
}

/// Lines above the command, without the graph.
const FACTS: usize = 9;

fn facts(view: &View, open: &Details, width: usize) -> [Line<'static>; FACTS] {
    let (theme, process) = (view.theme, &open.process);
    let data = open.data.as_ref();
    let bytes = |value: Option<u64>| optional(value, size);
    let rate =
        |value: Option<f64>| optional(value, |rate| format!("{}/s", super::format::bytes(rate)));
    // Pairs of a name and a value.
    let line = |parts: &[(&'static str, String)]| {
        let mut line = Line::default();
        for (name, value) in parts {
            line.push_span(Span::styled(format!("{name} "), theme.dim));
            line.push_span(format!("{value}  "));
        }
        line
    };
    let long = |name: &'static str, value: Option<String>| {
        let value = optional(value, |value| value);
        line(&[(name, fit(&value, width.saturating_sub(name.len() + 1)))])
    };
    let state = if open.ended {
        "ended"
    } else {
        state(process.state)
    };
    let cpu = process.cpu.unwrap_or(0.0);
    [
        line(&[
            ("PID", process.id.pid.to_string()),
            ("parent", process.parent.to_string()),
            ("user", process.user.to_string()),
            ("nice", process.nice.to_string()),
            (
                "in",
                format!("{} {}", process.group.kind.label(), process.group.name),
            ),
            ("state", state.into()),
        ]),
        Line::from(vec![
            Span::styled("CPU ", theme.dim),
            Span::styled(percent(process.cpu), theme.percent(Metric::Cpu, cpu)),
            Span::styled("  CPU time ", theme.dim),
            duration(process.cpu_time).into(),
            Span::styled("  running for ", theme.dim),
            optional(process.age, span).into(),
        ]),
        line(&[
            ("memory", size(process.memory)),
            ("own share", bytes(data.and_then(|data| data.proportional))),
            ("swap", bytes(data.and_then(|data| data.swap))),
        ]),
        line(&[
            ("read", rate(data.and_then(|data| data.read_rate))),
            ("write", rate(data.and_then(|data| data.write_rate))),
            ("total read", bytes(data.and_then(|data| data.read_total))),
            ("written", bytes(data.and_then(|data| data.written_total))),
        ]),
        line(&[
            (
                "threads",
                optional(data.and_then(|data| data.threads), |n| n.to_string()),
            ),
            (
                "open files",
                optional(data.and_then(|data| data.files), |n| n.to_string()),
            ),
        ]),
        long("program", data.and_then(|data| data.executable.clone())),
        long("cgroup", data.and_then(|data| data.cgroup.clone())),
        Line::default(),
        Line::styled("COMMAND", theme.title),
    ]
}

fn state(letter: char) -> &'static str {
    match letter {
        'R' => "running",
        'S' => "sleeping",
        'D' => "waiting for a device",
        'Z' => "ended, waiting for its parent",
        'T' | 't' => "stopped",
        'I' => "idle",
        _ => "unknown",
    }
}

fn command(open: &Details, width: usize) -> Vec<String> {
    let full = open.data.as_ref().map(|data| &*data.command);
    match full.unwrap_or(&open.process.command) {
        "" => vec!["(none)".into()],
        text => wrap(text, width),
    }
}

fn details(view: &View, open: &Details, offset: usize, buf: &mut Buffer) {
    let width = usize::from(buf.area.width.saturating_sub(4)).min(DETAILS_WIDTH.into());
    let command = command(open, width);
    let lines = FACTS + usize::from(DETAILS_GRAPH) + command.len();
    let title = format!("{} (PID {})", open.target.name, open.target.id.pid);
    let mut inner = window(view, &title, DETAILS_WIDTH + 4, lines, buf);
    let graph_height = DETAILS_GRAPH.min(inner.height / 4);
    let points = open.cpu.iter().map(|cpu| {
        let cpu = (*cpu)?;
        Some(Point::percent(view.theme, Metric::Cpu, cpu))
    });
    let top = Rect {
        height: graph_height,
        ..inner
    };
    graph(points, view.symbols, top, buf);
    inner.y += graph_height;
    inner.height -= graph_height;
    let rows = usize::from(inner.height).saturating_sub(FACTS);
    let offset = offset.min(command.len().saturating_sub(rows));
    let mut facts = facts(view, open, width);
    if command.len() > rows && rows > 0 {
        let note = format!("  {}-{}/{}", offset + 1, offset + rows, command.len());
        facts[FACTS - 1].push_span(Span::styled(note, view.theme.dim));
    }
    let text = command.into_iter().skip(offset).map(Line::from);
    for (row, line) in inner.rows().zip(facts.into_iter().chain(text)) {
        line.render(row, buf);
    }
}

fn options(view: &View, selected: usize, buf: &mut Buffer) {
    let (app, theme) = (view.app, view.theme);
    let inner = window(view, "OPTIONS", 64, Setting::ALL.len() + 3, buf);
    let settings = app.settings();
    let unsaved = app.unsaved();
    let height = usize::from(inner.height).max(1);
    let offset = (selected + 1).saturating_sub(height);
    for (row, (index, setting)) in inner
        .rows()
        .zip(Setting::ALL.iter().enumerate().skip(offset))
    {
        let mark = if unsaved.contains(setting) { "*" } else { " " };
        let line = Line::from(vec![
            Span::styled(format!("{mark}{:<18}", setting.key()), theme.key),
            format!("< {} >", fit(&setting.text(&settings), 32)).into(),
        ]);
        line.render(row, buf);
        if index == selected {
            buf.set_style(row, theme.selected);
        }
    }
    let notes = [
        Line::styled(Setting::ALL[selected].meaning(), theme.dim),
        Line::styled("Left Right change   s save (*)   Esc close", theme.dim),
    ];
    let below = inner.rows().skip(Setting::ALL.len() + 1);
    for (row, line) in below.zip(notes) {
        line.render(row, buf);
    }
}

fn signals(view: &View, target: &Target, selected: usize, buf: &mut Buffer) {
    let title = format!("SIGNAL TO {} (PID {})", target.name, target.id.pid);
    let inner = window(view, &title, 56, SIGNALS.len(), buf);
    let height = usize::from(inner.height).max(1);
    let offset = (selected + 1).saturating_sub(height);
    for (row, (index, signal)) in inner.rows().zip(SIGNALS.iter().enumerate().skip(offset)) {
        let line = Line::from(vec![
            Span::styled(format!("{:<10}", signal.name), view.theme.key),
            Span::styled(signal.meaning, view.theme.dim),
        ]);
        line.render(row, buf);
        if index == selected {
            buf.set_style(row, view.theme.selected);
        }
    }
}

fn priority(view: &View, target: &Target, new: Priority, io_selected: bool, buf: &mut Buffer) {
    let theme = view.theme;
    let title = format!("PRIORITY OF {} (PID {})", target.name, target.id.pid);
    let inner = window(view, &title, 60, 5, buf);
    let line = |name: &'static str, value: String, note: &'static str| {
        Line::from(vec![
            Span::styled(format!("{name:<11}"), theme.key),
            format!("< {value:<13} > ").into(),
            Span::styled(note, theme.dim),
        ])
    };
    let io = optional(new.io, |io| io.text());
    let lines = [
        line("CPU (nice)", new.nice.to_string(), "19 is the lowest"),
        line("disk", io, "7 is lower than 0"),
        Line::default(),
        Line::styled(
            "Usually only root can lower the nice value again.",
            theme.dim,
        ),
        Line::styled("Left Right change   Enter continue   Esc close", theme.dim),
    ];
    for (index, (row, text)) in inner.rows().zip(lines).enumerate() {
        text.render(row, buf);
        if index == usize::from(io_selected) {
            buf.set_style(row, theme.selected);
        }
    }
}

fn confirm(view: &View, target: &Target, change: Change, yes: bool, buf: &mut Buffer) {
    let theme = view.theme;
    let button = |text: &'static str, active: bool| {
        Span::styled(text, if active { theme.selected } else { theme.dim })
    };
    let pid = Span::styled(target.id.pid.to_string(), theme.title);
    let name = Line::styled(target.name.to_string(), theme.title);
    let mut lines = match change {
        Change::Signal(signal) => vec![
            Line::from(vec![
                "Send ".into(),
                Span::styled(signal.name, theme.warning),
                " to PID ".into(),
                pid,
                "?".into(),
            ]),
            name,
            Line::styled(signal.meaning, theme.dim),
        ],
        Change::Priority { old, new } => {
            let mut lines = vec![
                Line::from(vec!["Change the priority of PID ".into(), pid, "?".into()]),
                name,
            ];
            let mut add = |name: &str, old: String, new: String| {
                if old != new {
                    lines.push(Line::from(vec![
                        format!("{name} {old} -> ").into(),
                        Span::styled(new, theme.warning),
                    ]));
                }
            };
            add("nice", old.nice.to_string(), new.nice.to_string());
            let io = |priority: Priority| optional(priority.io, |io| io.text());
            add("disk", io(old), io(new));
            lines
        }
    };
    lines.push(Line::default());
    lines.push(Line::from(vec![
        button("  [y] Yes  ", yes),
        "   ".into(),
        button("  [n] No  ", !yes),
    ]));
    let inner = window(view, "CONFIRM", 56, lines.len(), buf);
    for (row, line) in inner.rows().zip(lines) {
        line.render(row, buf);
    }
}
