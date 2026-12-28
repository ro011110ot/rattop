//! Turns keys and mouse events into actions.

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use crate::app::{Action, Mode};
use crate::model::Panel;
use crate::ui::{Areas, Hit};

const WHEEL: isize = 3;

pub fn action(event: &Event, mode: Mode, areas: &Areas) -> Option<Action> {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => key_action(*key, mode),
        Event::Mouse(mouse) => mouse_action(*mouse, mode, areas),
        _ => None,
    }
}

fn key_action(key: KeyEvent, mode: Mode) -> Option<Action> {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
            KeyCode::Char('c') => Some(Action::Quit),
            KeyCode::Char('z') => Some(Action::Suspend),
            KeyCode::Char('d') if mode == Mode::Normal => Some(Action::Page(1)),
            KeyCode::Char('u') if mode == Mode::Normal => Some(Action::Page(-1)),
            _ => None,
        };
    }
    match mode {
        Mode::Normal => normal(key.code),
        Mode::Filter => match key.code {
            KeyCode::Char(c) => Some(Action::Type(c)),
            KeyCode::Backspace => Some(Action::Backspace),
            KeyCode::Enter | KeyCode::Down => Some(Action::Accept),
            KeyCode::Esc => Some(Action::Cancel),
            KeyCode::Delete => Some(Action::ClearFilter),
            _ => None,
        },
        Mode::Help | Mode::Signals => match key.code {
            KeyCode::Up | KeyCode::Char('k') => Some(Action::Move(-1)),
            KeyCode::Down | KeyCode::Char('j') => Some(Action::Move(1)),
            KeyCode::Enter => Some(Action::Accept),
            KeyCode::Esc | KeyCode::Char('q') => Some(Action::Cancel),
            KeyCode::Char('?') => Some(Action::Help),
            _ => None,
        },
        Mode::Details => match key.code {
            KeyCode::Up | KeyCode::Char('k') => Some(Action::Move(-1)),
            KeyCode::Down | KeyCode::Char('j') => Some(Action::Move(1)),
            KeyCode::PageUp => Some(Action::Page(-1)),
            KeyCode::PageDown => Some(Action::Page(1)),
            KeyCode::Char('x') => Some(Action::ChooseSignal),
            KeyCode::Char('z') => Some(Action::Freeze),
            KeyCode::Char('n') => Some(Action::Priority),
            KeyCode::Char('F') => Some(Action::Follow),
            KeyCode::Char(' ') => Some(Action::Pause),
            KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q') => Some(Action::Cancel),
            _ => None,
        },
        Mode::Options => match key.code {
            KeyCode::Up | KeyCode::Char('k') => Some(Action::Move(-1)),
            KeyCode::Down | KeyCode::Char('j') => Some(Action::Move(1)),
            KeyCode::Left | KeyCode::Char('h') => Some(Action::Change(-1)),
            KeyCode::Right | KeyCode::Char('l' | ' ') | KeyCode::Enter => Some(Action::Change(1)),
            KeyCode::Char('s') => Some(Action::Save),
            KeyCode::Esc | KeyCode::Char('q' | 'o') => Some(Action::Cancel),
            _ => None,
        },
        Mode::Priority => match key.code {
            KeyCode::Up | KeyCode::Char('k') => Some(Action::Move(-1)),
            KeyCode::Down | KeyCode::Char('j') => Some(Action::Move(1)),
            KeyCode::Left | KeyCode::Char('h' | '-') => Some(Action::Change(-1)),
            KeyCode::Right | KeyCode::Char('l' | '+') => Some(Action::Change(1)),
            KeyCode::Enter => Some(Action::Accept),
            KeyCode::Esc | KeyCode::Char('q') => Some(Action::Cancel),
            _ => None,
        },
        Mode::Confirm => match key.code {
            KeyCode::Char('y') => Some(Action::Answer(true)),
            KeyCode::Char('n') => Some(Action::Answer(false)),
            KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::Char('h' | 'l') => {
                Some(Action::ToggleAnswer)
            }
            KeyCode::Enter => Some(Action::Accept),
            KeyCode::Esc | KeyCode::Char('q') => Some(Action::Cancel),
            _ => None,
        },
    }
}

fn normal(code: KeyCode) -> Option<Action> {
    Some(match code {
        KeyCode::Char('q') => Action::Quit,
        KeyCode::Char('?') | KeyCode::F(1) => Action::Help,
        KeyCode::Up | KeyCode::Char('k') => Action::Move(-1),
        KeyCode::Down | KeyCode::Char('j') => Action::Move(1),
        KeyCode::PageUp => Action::Page(-1),
        KeyCode::PageDown => Action::Page(1),
        KeyCode::Home | KeyCode::Char('g') => Action::First,
        KeyCode::End | KeyCode::Char('G') => Action::Last,
        KeyCode::Tab => Action::NextPanel,
        KeyCode::Left | KeyCode::Char('h') => Action::Collapse,
        KeyCode::Right | KeyCode::Char('l') => Action::Expand,
        KeyCode::Char('s') => Action::SortStep(1),
        KeyCode::Char('S') => Action::SortStep(-1),
        KeyCode::Char('r') => Action::ReverseSort,
        KeyCode::Char('e') => Action::ToggleTree,
        KeyCode::Char('c') => Action::ToggleGroups,
        KeyCode::Char('/' | 'f') => Action::EditFilter,
        KeyCode::Delete => Action::ClearFilter,
        KeyCode::Char('x') => Action::ChooseSignal,
        KeyCode::Char('z') => Action::Freeze,
        KeyCode::Char('n') => Action::Priority,
        KeyCode::Enter => Action::Details,
        KeyCode::Char('F') => Action::Follow,
        KeyCode::Char(' ') => Action::Pause,
        KeyCode::Char('o') => Action::Options,
        // These pairs are on two keys next to each other, on German keyboards too.
        KeyCode::Char(',') => Action::Rewind(-1),
        KeyCode::Char('.') => Action::Rewind(1),
        KeyCode::Char(';') => Action::Rewind(-10),
        KeyCode::Char(':') => Action::Rewind(10),
        KeyCode::Char('<') => Action::Rewind(-60),
        KeyCode::Char('>') => Action::Rewind(60),
        KeyCode::Char('p') => Action::Preset(1),
        KeyCode::Char('P') => Action::Preset(-1),
        KeyCode::Char('+') => Action::Interval(1),
        KeyCode::Char('-') => Action::Interval(-1),
        KeyCode::Char(digit @ '1'..='7') => {
            Action::TogglePanel(Panel::ALL[digit as usize - '1' as usize])
        }
        KeyCode::Esc => Action::Cancel,
        _ => return None,
    })
}

fn mouse_action(mouse: MouseEvent, mode: Mode, areas: &Areas) -> Option<Action> {
    let wheel = match mouse.kind {
        MouseEventKind::ScrollUp => -1,
        MouseEventKind::ScrollDown => 1,
        MouseEventKind::Down(MouseButton::Left) => 0,
        _ => return None,
    };
    if mode != Mode::Normal {
        // A click must never answer a question by accident.
        return (wheel != 0 && mode != Mode::Confirm).then_some(Action::Move(wheel));
    }
    let hit = areas.hit(mouse.column, mouse.row)?;
    if wheel != 0 {
        let panel = match hit {
            Hit::Column(_) | Hit::Row(_) => Panel::Processes,
            Hit::Panel(panel) => panel,
        };
        return Some(Action::Scroll(panel, wheel * WHEEL));
    }
    match hit {
        Hit::Column(key) => Some(Action::Sort(key)),
        Hit::Row(row) => Some(Action::SelectRow(row)),
        Hit::Panel(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(code: KeyCode, mode: Mode) -> Option<Action> {
        key_action(KeyEvent::new(code, KeyModifiers::NONE), mode)
    }

    #[test]
    fn letters_are_text_while_filtering() {
        assert_eq!(
            press(KeyCode::Char('q'), Mode::Filter),
            Some(Action::Type('q'))
        );
        assert_eq!(press(KeyCode::Char('q'), Mode::Normal), Some(Action::Quit));
    }

    #[test]
    fn ctrl_c_always_quits() {
        let key = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        for mode in [
            Mode::Normal,
            Mode::Filter,
            Mode::Help,
            Mode::Details,
            Mode::Options,
            Mode::Signals,
            Mode::Priority,
            Mode::Confirm,
        ] {
            assert_eq!(key_action(key, mode), Some(Action::Quit));
        }
    }

    #[test]
    fn click_does_not_answer_a_question() {
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 1,
            row: 1,
            modifiers: KeyModifiers::NONE,
        };
        assert_eq!(mouse_action(click, Mode::Confirm, &Areas::default()), None);
    }
}
