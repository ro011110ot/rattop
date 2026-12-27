use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Widget};

use super::View;
use super::widgets::frame;
use crate::app::{Dialog, SIGNALS, Signal, Target};

const HELP: [(&str, &str); 26] = [
    ("Up Down  j k", "select a process"),
    ("PgUp PgDn  Ctrl-U Ctrl-D", "one page"),
    ("Home End  g G", "first, last"),
    ("Tab", "next panel to scroll"),
    ("Esc", "drop the selection"),
    ("", ""),
    ("s  S", "next, previous sort column"),
    ("r", "reverse the order"),
    ("e", "tree"),
    ("Left Right  h l", "close, open a branch"),
    ("/  f", "filter: name, command, user, PID"),
    ("", "  !text is a regular expression"),
    ("Delete", "clear the filter"),
    ("x", "send a signal, asks first"),
    ("", ""),
    ("Mouse", "wheel, row, column title"),
    ("Ctrl-Z", "back to the shell, fg returns"),
    ("q  Ctrl-C", "quit"),
    ("", ""),
    ("RAM", "total minus available; cache is free"),
    ("Disk %", "time with requests in flight; an"),
    ("", "  NVMe disk at 100% can do still more"),
    ("Net color", "share of the link speed, else of"),
    ("", "  the config or the highest rate"),
    ("GPU", "without cap_perfmon only your own"),
    ("", "  processes (setcap cap_perfmon+ep)"),
];

pub fn draw(view: &View, dialog: &Dialog, buf: &mut Buffer) {
    match dialog {
        Dialog::Help { offset } => help(view, *offset, buf),
        Dialog::Signals { target, selected } => signals(view, target, *selected, buf),
        Dialog::Confirm {
            target,
            signal,
            yes,
        } => confirm(view, target, *signal, *yes, buf),
    }
}

fn window(view: &View, title: &str, width: u16, lines: usize, buf: &mut Buffer) -> Rect {
    let height = u16::try_from(lines + 2).unwrap_or(u16::MAX);
    let area = buf
        .area
        .centered(Constraint::Max(width), Constraint::Max(height));
    Clear.render(area, buf);
    frame(title, Line::default(), true, view.theme, area, buf)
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

fn confirm(view: &View, target: &Target, signal: Signal, yes: bool, buf: &mut Buffer) {
    let theme = view.theme;
    let inner = window(view, "CONFIRM", 56, 4, buf);
    let button = |text: &'static str, active: bool| {
        Span::styled(text, if active { theme.selected } else { theme.dim })
    };
    let lines = [
        Line::from(vec![
            "Send ".into(),
            Span::styled(signal.name, theme.warning),
            " to PID ".into(),
            Span::styled(target.id.pid.to_string(), theme.title),
            "?".into(),
        ]),
        Line::styled(target.name.to_string(), theme.title),
        Line::default(),
        Line::from(vec![
            button("  [y] Yes  ", yes),
            "   ".into(),
            button("  [n] No  ", !yes),
        ]),
    ];
    for (row, line) in inner.rows().zip(lines) {
        line.render(row, buf);
    }
}
