//! State of the program and all changes to it. No I/O and no drawing here.

mod processes;
mod signals;

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::collect::{Source, Update};
use crate::config::Config;
use crate::model::{History, ProcessId, Sample, Snapshot};

pub use processes::{ProcessView, SortKey};
pub use signals::{SIGNALS, Signal};

/// Enough for a graph of 400 columns with two samples each.
const HISTORY: usize = 1000;
const MESSAGE_TIME: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Processes,
    Disks,
    Network,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Quit,
    Suspend,
    Move(isize),
    Page(isize),
    First,
    Last,
    NextPanel,
    Scroll(Panel, isize),
    /// Select a visible row of the process list, counted from the top.
    SelectRow(usize),
    Sort(SortKey),
    SortStep(isize),
    ReverseSort,
    ToggleTree,
    Collapse,
    Expand,
    EditFilter,
    Type(char),
    Backspace,
    Accept,
    Cancel,
    ClearFilter,
    ChooseSignal,
    Answer(bool),
    ToggleAnswer,
    Help,
}

/// Work with side effects that the caller has to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Quit,
    Suspend,
    Signal(Target, Signal),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub id: ProcessId,
    pub name: Arc<str>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    Help {
        offset: usize,
    },
    Signals {
        target: Target,
        selected: usize,
    },
    Confirm {
        target: Target,
        signal: Signal,
        yes: bool,
    },
}

/// Decides what a key means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Filter,
    Help,
    Signals,
    Confirm,
}

#[derive(Debug)]
pub struct Message {
    pub text: String,
    pub is_error: bool,
    until: Instant,
}

#[derive(Debug)]
pub struct App {
    pub host: String,
    pub interval: Duration,
    pub config: Config,
    pub snapshot: Snapshot,
    pub history: History,
    pub processes: ProcessView,
    pub focus: Panel,
    pub disk_offset: usize,
    pub network_offset: usize,
    pub dialog: Option<Dialog>,
    pub message: Option<Message>,
}

impl App {
    pub fn new(host: String, interval: Duration, config: Config) -> Self {
        Self {
            host,
            interval,
            config,
            snapshot: Snapshot::default(),
            history: History::new(HISTORY),
            processes: ProcessView::default(),
            focus: Panel::Processes,
            disk_offset: 0,
            network_offset: 0,
            dialog: None,
            message: None,
        }
    }

    pub fn mode(&self) -> Mode {
        match self.dialog {
            Some(Dialog::Help { .. }) => Mode::Help,
            Some(Dialog::Signals { .. }) => Mode::Signals,
            Some(Dialog::Confirm { .. }) => Mode::Confirm,
            None if self.processes.is_editing() => Mode::Filter,
            None => Mode::Normal,
        }
    }

    /// Takes over new data from a collector.
    pub fn apply(&mut self, update: Update) {
        let snapshot = &mut self.snapshot;
        match update {
            Update::System {
                cpu,
                memory,
                disks,
                network,
            } => {
                snapshot.cpu = cpu;
                snapshot.memory = memory;
                snapshot.disks = disks;
                snapshot.network = network;
                self.history.push(snapshot);
            }
            Update::Processes(processes) => {
                snapshot.processes = processes;
                self.refresh_processes();
            }
            Update::Sensors(sensors) => snapshot.sensors = sensors,
            Update::Gpus(gpus) => snapshot.gpus = gpus,
            Update::Filesystems(filesystems) => snapshot.filesystems = filesystems,
            Update::Failed(source) => self.fail(source),
        }
    }

    fn fail(&mut self, source: Source) {
        let snapshot = &mut self.snapshot;
        match source {
            Source::System => {
                snapshot.cpu = Sample::Unavailable;
                snapshot.memory = Sample::Unavailable;
                snapshot.disks = Sample::Unavailable;
                snapshot.network = Sample::Unavailable;
            }
            Source::Processes => {
                snapshot.processes = Sample::Unavailable;
                self.refresh_processes();
            }
            Source::Sensors => snapshot.sensors = Sample::Unavailable,
            Source::Gpus => snapshot.gpus = Sample::Unavailable,
            Source::Filesystems => snapshot.filesystems = Sample::Unavailable,
        }
    }

    pub fn show_message(&mut self, text: String, is_error: bool, now: Instant) {
        self.message = Some(Message {
            text,
            is_error,
            until: now + MESSAGE_TIME,
        });
    }

    pub fn expire_message(&mut self, now: Instant) {
        self.message.take_if(|message| message.until <= now);
    }

    fn refresh_processes(&mut self) {
        let processes = self.snapshot.processes.get();
        self.processes.rebuild(processes.map_or(&[], Vec::as_slice));
    }

    pub fn update(&mut self, action: Action, now: Instant) -> Option<Effect> {
        match action {
            Action::Quit => return Some(Effect::Quit),
            Action::Suspend => return Some(Effect::Suspend),
            _ => {}
        }
        if self.dialog.is_some() {
            return self.update_dialog(action);
        }
        match action {
            Action::Move(by) if self.focus == Panel::Processes => self.processes.move_by(by),
            Action::Move(by) => self.scroll(self.focus, by),
            Action::Page(pages) => {
                let by = pages * self.processes.page();
                match self.focus {
                    Panel::Processes => self.processes.move_by(by),
                    panel => self.scroll(panel, by),
                }
            }
            Action::First => self.processes.move_by(isize::MIN),
            Action::Last => self.processes.move_by(isize::MAX),
            Action::NextPanel => {
                self.focus = match self.focus {
                    Panel::Processes => Panel::Disks,
                    Panel::Disks => Panel::Network,
                    Panel::Network => Panel::Processes,
                }
            }
            Action::Scroll(panel, by) => self.scroll(panel, by),
            Action::SelectRow(row) => {
                self.focus = Panel::Processes;
                self.processes.select_row(row);
            }
            Action::Sort(key) => self.processes.sort_by(key),
            Action::SortStep(by) => self.processes.sort_step(by),
            Action::ReverseSort => self.processes.reverse = !self.processes.reverse,
            Action::ToggleTree => self.processes.tree = !self.processes.tree,
            Action::Collapse => self.processes.set_collapsed(true),
            Action::Expand => self.processes.set_collapsed(false),
            Action::EditFilter => self.processes.edit_filter(),
            Action::Type(c) => self.processes.type_filter(c),
            Action::Backspace => self.processes.delete_filter_char(),
            Action::Accept => self.processes.accept_filter(),
            Action::Cancel => self.processes.cancel(),
            Action::ClearFilter => self.processes.clear_filter(),
            Action::Help => self.dialog = Some(Dialog::Help { offset: 0 }),
            Action::ChooseSignal => self.choose_signal(now),
            Action::Answer(_) | Action::ToggleAnswer | Action::Quit | Action::Suspend => {}
        }
        self.refresh_processes();
        None
    }

    fn scroll(&mut self, panel: Panel, by: isize) {
        // The upper limit depends on the size of the panel and is applied when it is known.
        match panel {
            Panel::Processes => self.processes.scroll(by),
            Panel::Disks => self.disk_offset = self.disk_offset.saturating_add_signed(by),
            Panel::Network => self.network_offset = self.network_offset.saturating_add_signed(by),
        }
    }

    fn choose_signal(&mut self, now: Instant) {
        let processes = self.snapshot.processes.get().map_or(&[][..], Vec::as_slice);
        let selected = self.processes.selected(processes);
        match selected {
            Some(process) => {
                let target = Target {
                    id: process.id,
                    name: Arc::clone(&process.name),
                };
                self.dialog = Some(Dialog::Signals {
                    target,
                    selected: 0,
                });
            }
            None => self.show_message("Select a process first".into(), false, now),
        }
    }

    fn update_dialog(&mut self, action: Action) -> Option<Effect> {
        let mut dialog = self.dialog.take()?;
        match (&mut dialog, action) {
            (_, Action::Cancel) => return None,
            (Dialog::Help { .. }, Action::Help) => return None,
            (Dialog::Help { offset }, Action::Move(by)) => {
                *offset = offset.saturating_add_signed(by);
            }
            (Dialog::Signals { selected, .. }, Action::Move(by)) => {
                *selected = selected.saturating_add_signed(by).min(SIGNALS.len() - 1);
            }
            (Dialog::Signals { target, selected }, Action::Accept) => {
                dialog = Dialog::Confirm {
                    target: target.clone(),
                    signal: SIGNALS[*selected],
                    yes: false,
                };
            }
            (Dialog::Confirm { yes, .. }, Action::ToggleAnswer) => *yes = !*yes,
            (Dialog::Confirm { yes, .. }, Action::Answer(answer)) => {
                *yes = answer;
                return self.answer(dialog);
            }
            (Dialog::Confirm { .. }, Action::Accept) => return self.answer(dialog),
            _ => {}
        }
        self.dialog = Some(dialog);
        None
    }

    /// Closes the question. Only a clear yes leads to a signal.
    fn answer(&mut self, dialog: Dialog) -> Option<Effect> {
        match dialog {
            Dialog::Confirm {
                target,
                signal,
                yes: true,
            } => Some(Effect::Signal(target, signal)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::processes::tests::process;
    use super::*;

    fn app() -> App {
        let mut app = App::new("host".into(), Duration::from_secs(1), Config::default());
        let list = vec![process(1, 0, "init", 1.0), process(7, 1, "web", 9.0)];
        app.processes.set_height(10);
        app.apply(Update::Processes(Sample::new(Instant::now(), Some(list))));
        app
    }

    fn run(app: &mut App, actions: &[Action]) -> Option<Effect> {
        actions
            .iter()
            .map(|action| app.update(*action, Instant::now()))
            .last()
            .flatten()
    }

    #[test]
    fn signal_needs_a_clear_yes() {
        let mut app = app();
        let open = [Action::Move(1), Action::ChooseSignal, Action::Accept];
        run(&mut app, &open);
        assert_eq!(app.mode(), Mode::Confirm);
        assert_eq!(run(&mut app, &[Action::Accept]), None, "No is the default");
        assert_eq!(app.mode(), Mode::Normal);

        run(&mut app, &open[1..]);
        let effect = run(&mut app, &[Action::Answer(true)]);
        let Some(Effect::Signal(target, signal)) = effect else {
            panic!("expected a signal, got {effect:?}");
        };
        assert_eq!(
            (target.id.pid, &*target.name, signal.name),
            (7, "web", "SIGTERM")
        );
    }

    #[test]
    fn dialog_keeps_its_target_when_the_list_changes() {
        let mut app = app();
        run(
            &mut app,
            &[Action::Move(1), Action::ChooseSignal, Action::Accept],
        );
        let list = vec![process(8, 1, "other", 50.0)];
        app.apply(Update::Processes(Sample::new(Instant::now(), Some(list))));
        let effect = run(&mut app, &[Action::Answer(true)]);
        assert!(matches!(effect, Some(Effect::Signal(target, _)) if target.id.pid == 7));
    }

    #[test]
    fn no_signal_without_selection() {
        let mut app = app();
        run(&mut app, &[Action::ChooseSignal]);
        assert_eq!(app.mode(), Mode::Normal);
        assert!(app.message.is_some());
        app.expire_message(Instant::now() + MESSAGE_TIME);
        assert!(app.message.is_none());
    }

    #[test]
    fn crashed_collector_shows_no_old_values() {
        let mut app = app();
        app.apply(Update::Failed(Source::Processes));
        assert!(app.snapshot.processes.get().is_none());
        assert!(app.processes.rows().is_empty());
    }
}
