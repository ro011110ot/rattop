//! State of the program and all changes to it. No I/O and no drawing here.

mod alarms;
mod details;
mod options;
mod processes;
mod recorder;
mod signals;

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::collect::{Source, Update};
use crate::config::{Config, Settings};
use crate::model::{History, IoPriority, Panel, Priority, Process, ProcessId, Sample, Snapshot};
use alarms::Alarms;
use options::{step, step_interval};
use recorder::Recorder;

pub use alarms::{Notice, Rule};
pub use details::Details;
pub use options::Setting;
pub use processes::{GroupRow, ProcessView, Row, SortKey};
use signals::{CONTINUE, FREEZE};
pub use signals::{SIGNALS, Signal};

/// Enough for a graph of 400 columns with two samples each.
const HISTORY: usize = 1000;
const MESSAGE_TIME: Duration = Duration::from_secs(6);
const PAST: &str = "Not possible in the past, Space returns to live";
const HIDDEN: &str = "The process list is hidden, 6 shows it";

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
    ToggleGroups,
    Collapse,
    Expand,
    EditFilter,
    Type(char),
    Backspace,
    Accept,
    Cancel,
    ClearFilter,
    ChooseSignal,
    /// Freeze the process, or continue it if it is frozen.
    Freeze,
    Priority,
    Details,
    Follow,
    Pause,
    /// Seconds back (negative) or forward in the recorded time.
    Rewind(i64),
    TogglePanel(Panel),
    Preset(isize),
    /// Longer or shorter.
    Interval(isize),
    Options,
    /// Next or previous value of the selected option.
    Change(isize),
    Save,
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
    /// Read the priority and pass it to `App::show_priority`.
    ReadPriority(Target),
    /// Change it from the first to the second.
    SetPriority(Target, Priority, Priority),
    /// Write these settings into the config file.
    Save(Settings, Vec<&'static str>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub id: ProcessId,
    pub name: Arc<str>,
}

/// What a question is about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Signal(Signal),
    Priority { old: Priority, new: Priority },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    Help {
        offset: usize,
    },
    /// Shows `App::details`.
    Details {
        offset: usize,
    },
    Options {
        selected: usize,
    },
    Signals {
        target: Target,
        selected: usize,
    },
    Priority {
        target: Target,
        old: Priority,
        new: Priority,
        /// The disk instead of the nice value.
        io_selected: bool,
    },
    Confirm {
        target: Target,
        change: Change,
        yes: bool,
    },
}

/// Decides what a key means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Filter,
    Help,
    Details,
    Options,
    Signals,
    Priority,
    Confirm,
}

#[derive(Debug)]
pub struct Message {
    pub text: String,
    pub is_error: bool,
    until: Instant,
}

/// The newest data while the screen stands still.
#[derive(Debug)]
struct Paused {
    since: Instant,
    snapshot: Snapshot,
    history: History,
    /// The recorded moment on the screen, if it was rewound.
    position: Option<Instant>,
}

#[derive(Debug)]
pub struct App {
    pub host: String,
    pub config: Config,
    /// What is in use now. `config.settings` is what the file contains.
    settings: Settings,
    /// Names for the options menu.
    themes: Vec<String>,
    /// The visible panels.
    panels: Vec<Panel>,
    paused: Option<Paused>,
    pub recorder: Recorder,
    pub details: Option<Details>,
    /// What the panels show. Stands still while the display is paused.
    pub snapshot: Snapshot,
    history: History,
    pub processes: ProcessView,
    pub focus: Panel,
    pub disk_offset: usize,
    pub network_offset: usize,
    pub dialog: Option<Dialog>,
    pub message: Option<Message>,
    alarms: Alarms,
    /// Not yet fetched by the caller.
    notices: Vec<Notice>,
}

impl App {
    /// `settings` are those of the config with the changes from the command line.
    pub fn new(host: String, config: Config, settings: Settings, themes: Vec<String>) -> Self {
        let recorder = Recorder::new(config.history);
        let alarms = Alarms::new(config.alarms.clone());
        let mut app = Self {
            host,
            config,
            settings: settings.clone(),
            themes,
            panels: Vec::new(),
            paused: None,
            recorder,
            details: None,
            snapshot: Snapshot::default(),
            history: History::new(HISTORY),
            processes: ProcessView::default(),
            focus: Panel::Processes,
            disk_offset: 0,
            network_offset: 0,
            dialog: None,
            message: None,
            alarms,
            notices: Vec::new(),
        };
        if !app.themes.contains(&settings.theme) {
            app.themes.push(settings.theme.clone());
        }
        app.use_settings(settings);
        app
    }

    /// The settings in use, including what was changed with keys.
    pub fn settings(&self) -> Settings {
        Settings {
            tree: self.processes.tree,
            groups: self.processes.groups,
            sort: self.processes.sort,
            ..self.settings.clone()
        }
    }

    pub fn interval(&self) -> Duration {
        self.settings.interval
    }

    fn use_settings(&mut self, new: Settings) {
        self.processes.tree = new.tree;
        self.processes.groups = new.groups;
        if self.processes.sort != new.sort {
            self.processes.sort = new.sort;
            self.processes.reverse = false;
        }
        if self.settings.preset != new.preset || self.panels.is_empty() {
            let mut presets = self.config.presets.iter();
            if let Some(preset) = presets.find(|preset| preset.name == new.preset) {
                self.panels = preset.panels.clone();
            }
        }
        self.settings = new;
        self.check_focus();
    }

    pub fn shows(&self, panel: Panel) -> bool {
        self.panels.contains(&panel)
    }

    /// The moment on the screen, if it is not live.
    pub fn stopped_at(&self) -> Option<Instant> {
        let paused = self.paused.as_ref()?;
        Some(paused.position.unwrap_or(paused.since))
    }

    /// The recorded moment on the screen, if it was rewound.
    pub fn rewound_to(&self) -> Option<Instant> {
        self.paused.as_ref()?.position
    }

    /// Snapshots up to the moment on the screen, newest first. The source of all graphs.
    pub fn past(&self) -> Box<dyn Iterator<Item = &Snapshot> + '_> {
        match self.rewound_to() {
            Some(at) => Box::new(self.recorder.until(at)),
            None => Box::new(self.history.newest()),
        }
    }

    /// The process whose details have to be collected.
    pub fn watched(&self) -> Option<ProcessId> {
        let open = matches!(self.dialog, Some(Dialog::Details { .. }));
        let open = open && self.rewound_to().is_none();
        let details = self
            .details
            .as_ref()
            .filter(|details| open && !details.ended);
        details.map(|details| details.target.id)
    }

    pub fn mode(&self) -> Mode {
        match self.dialog {
            Some(Dialog::Help { .. }) => Mode::Help,
            Some(Dialog::Details { .. }) => Mode::Details,
            Some(Dialog::Options { .. }) => Mode::Options,
            Some(Dialog::Signals { .. }) => Mode::Signals,
            Some(Dialog::Priority { .. }) => Mode::Priority,
            Some(Dialog::Confirm { .. }) => Mode::Confirm,
            None if self.processes.is_editing() => Mode::Filter,
            None => Mode::Normal,
        }
    }

    /// Takes over new data from a collector.
    pub fn apply(&mut self, update: Update) {
        let paused = self.paused.is_some();
        // The collectors go on, so that the graphs have no gap after a pause.
        let (snapshot, history) = match &mut self.paused {
            Some(paused) => (&mut paused.snapshot, &mut paused.history),
            None => (&mut self.snapshot, &mut self.history),
        };
        match update {
            Update::System {
                cpu,
                memory,
                pressure,
                disks,
                network,
            } => {
                snapshot.cpu = cpu;
                snapshot.memory = memory;
                snapshot.pressure = pressure;
                snapshot.disks = disks;
                snapshot.network = network;
                let at = snapshot.cpu.at();
                let notices = at.map(|at| self.alarms.update(snapshot, at));
                snapshot.alarms = self.alarms.active();
                history.push(snapshot);
                self.recorder.record(snapshot);
                self.follow_recorder();
                if let (Some(at), Some(notices)) = (at, notices) {
                    for notice in notices {
                        self.show_message(notice.text.clone(), notice.started, at);
                        self.notices.push(notice);
                    }
                }
            }
            Update::Processes(processes) => {
                snapshot.set_processes(processes);
                if !paused {
                    self.refresh_processes();
                    self.refresh_details();
                }
            }
            Update::Details(data) => {
                let details = self.details.as_mut();
                let is_live = !paused
                    || self
                        .paused
                        .as_ref()
                        .is_some_and(|paused| paused.position.is_none());
                if let Some(details) = details.filter(|open| open.target.id == data.id)
                    && is_live
                    && (!paused || details.data.is_none())
                {
                    details.data = Some(*data);
                }
            }
            Update::Sensors { sensors, battery } => {
                snapshot.sensors = sensors;
                snapshot.battery = battery;
            }
            Update::Gpus(gpus) => snapshot.gpus = gpus,
            Update::Filesystems(filesystems) => snapshot.filesystems = filesystems,
            Update::Failed(source) => {
                fail(snapshot, source);
                if !paused {
                    self.refresh_processes();
                }
            }
        }
    }

    /// Alarms that have started or ended since the last call.
    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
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
        let complete = self.rewound_to().is_none();
        self.processes
            .rebuild(processes.map_or(&[], Vec::as_slice), complete);
    }

    /// Shows a recorded moment. The collectors go on in the background.
    fn rewind(&mut self, seconds: i64, now: Instant) {
        let from = self.stopped_at().unwrap_or(now);
        if self.recorder.newest().is_none() || (seconds > 0 && self.paused.is_none()) {
            return;
        }
        match self.recorder.step(from, seconds) {
            Some(at) => {
                if self.paused.is_none() {
                    self.toggle_pause(now);
                }
                self.show_recorded(at);
            }
            // Beyond the newest entry is the present.
            None => self.toggle_pause(now),
        }
    }

    fn show_recorded(&mut self, at: Instant) {
        if let (Some(paused), Some(snapshot)) = (&mut self.paused, self.recorder.get(at)) {
            paused.position = Some(at);
            self.snapshot = snapshot.clone();
        }
    }

    /// The oldest entries disappear, even while one of them is on the screen.
    fn follow_recorder(&mut self) {
        if let (Some(at), Some(oldest)) = (self.rewound_to(), self.recorder.oldest())
            && at < oldest
        {
            self.show_recorded(oldest);
            self.refresh_processes();
        }
    }

    fn refresh_details(&mut self) {
        if let (Some(details), Some(processes)) = (&mut self.details, self.snapshot.processes.get())
        {
            details.update(processes);
        }
    }

    fn toggle_pause(&mut self, now: Instant) {
        match self.paused.take() {
            Some(paused) => {
                self.snapshot = paused.snapshot;
                self.history = paused.history;
                self.refresh_details();
            }
            None => {
                self.paused = Some(Paused {
                    since: now,
                    snapshot: self.snapshot.clone(),
                    history: self.history.clone(),
                    position: None,
                });
            }
        }
    }

    fn toggle_panel(&mut self, panel: Panel, now: Instant) {
        if !self.shows(panel) {
            self.panels.push(panel);
        } else if self.panels.len() > 1 {
            self.panels.retain(|shown| *shown != panel);
        } else {
            self.show_message("The last panel stays visible".into(), false, now);
        }
        self.check_focus();
    }

    /// The panels that can be scrolled, as far as they are visible.
    fn check_focus(&mut self) {
        if !self.shows(self.focus) {
            let mut panels = [Panel::Processes, Panel::Disks, Panel::Network].into_iter();
            if let Some(panel) = panels.find(|panel| self.shows(*panel)) {
                self.focus = panel;
            }
        }
    }

    fn preset_names(&self) -> Vec<String> {
        let presets = self.config.presets.iter();
        presets.map(|preset| preset.name.clone()).collect()
    }

    fn change(&mut self, setting: Setting, by: isize) {
        let mut settings = self.settings();
        setting.change(&mut settings, by, &self.themes, &self.preset_names());
        self.use_settings(settings);
    }

    /// Settings that differ from the config file.
    pub fn unsaved(&self) -> Vec<Setting> {
        let (now, saved) = (self.settings(), &self.config.settings);
        let differs = |setting: &Setting| setting.text(&now) != setting.text(saved);
        Setting::ALL.into_iter().filter(differs).collect()
    }

    pub fn saved(&mut self, settings: Settings) {
        self.config.settings = settings;
    }

    pub fn update(&mut self, action: Action, now: Instant) -> Option<Effect> {
        match action {
            Action::Quit => return Some(Effect::Quit),
            Action::Suspend => return Some(Effect::Suspend),
            _ => {}
        }
        if self.dialog.is_some() {
            return self.update_dialog(action, now);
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
                let mut panels = vec![Panel::Processes, Panel::Disks, Panel::Network];
                panels.retain(|panel| self.shows(*panel));
                self.focus = step(&panels, &self.focus, 1);
            }
            Action::Scroll(panel, by) => self.scroll(panel, by),
            Action::SelectRow(row) => {
                self.focus = Panel::Processes;
                self.processes.select_row(row);
            }
            Action::Sort(key) => self.processes.sort_by(key),
            Action::SortStep(by) => self.processes.sort_step(by),
            Action::ReverseSort => self.processes.reverse = !self.processes.reverse,
            Action::ToggleTree => {
                self.processes.tree = !self.processes.tree || self.processes.groups;
                self.processes.groups = false;
            }
            Action::ToggleGroups => self.processes.groups = !self.processes.groups,
            Action::Details if self.processes.toggle_group() => {}
            Action::Collapse => self.processes.set_collapsed(true),
            Action::Expand => self.processes.set_collapsed(false),
            Action::EditFilter if self.shows(Panel::Processes) => self.processes.edit_filter(),
            Action::EditFilter => self.show_message(HIDDEN.into(), false, now),
            Action::Type(c) => self.processes.type_filter(c),
            Action::Backspace => self.processes.delete_filter_char(),
            Action::Accept => self.processes.accept_filter(),
            Action::Cancel => self.processes.cancel(),
            Action::ClearFilter => self.processes.clear_filter(),
            Action::Help => self.dialog = Some(Dialog::Help { offset: 0 }),
            Action::ChooseSignal | Action::Freeze | Action::Priority => {
                if self.rewound_to().is_some() {
                    self.show_message(PAST.into(), false, now);
                } else if let Some((target, process)) = self.selected(now) {
                    return self.control(action, target, process.state);
                }
            }
            Action::Details => {
                if let Some((target, process)) = self.selected(now) {
                    self.details = Some(Details::new(target, &process));
                    self.dialog = Some(Dialog::Details { offset: 0 });
                }
            }
            Action::Follow => {
                if let Some((target, _)) = self.selected(now) {
                    self.processes.toggle_follow(target.id, &target.name);
                }
            }
            Action::Pause => self.toggle_pause(now),
            Action::Rewind(seconds) => self.rewind(seconds, now),
            Action::TogglePanel(panel) => self.toggle_panel(panel, now),
            Action::Preset(by) => {
                self.change(Setting::Preset, by);
                let text = format!("Preset: {}", self.settings.preset);
                self.show_message(text, false, now);
            }
            Action::Interval(by) => {
                self.settings.interval = step_interval(self.settings.interval, by);
            }
            Action::Options => self.dialog = Some(Dialog::Options { selected: 0 }),
            Action::Answer(_)
            | Action::ToggleAnswer
            | Action::Change(_)
            | Action::Save
            | Action::Quit
            | Action::Suspend => {}
        }
        self.refresh_processes();
        None
    }

    fn scroll(&mut self, panel: Panel, by: isize) {
        // The upper limit depends on the size of the panel and is applied when it is known.
        match panel {
            Panel::Processes => self.processes.scroll(by),
            Panel::Cpu | Panel::Memory | Panel::Gpu => {}
            Panel::Disks => self.disk_offset = self.disk_offset.saturating_add_signed(by),
            Panel::Network => self.network_offset = self.network_offset.saturating_add_signed(by),
        }
    }

    /// The selected process, or a message why there is none.
    fn selected(&mut self, now: Instant) -> Option<(Target, Process)> {
        if !self.shows(Panel::Processes) {
            self.show_message(HIDDEN.into(), false, now);
            return None;
        }
        let processes = self.snapshot.processes.get().map_or(&[][..], Vec::as_slice);
        let Some(process) = self.processes.selected(processes).cloned() else {
            let text = if self.processes.group_is_selected() {
                "Select a process, not a group"
            } else {
                "Select a process first"
            };
            self.show_message(text.into(), false, now);
            return None;
        };
        let target = Target {
            id: process.id,
            name: Arc::clone(&process.name),
        };
        Some((target, process))
    }

    fn update_dialog(&mut self, action: Action, now: Instant) -> Option<Effect> {
        let mut dialog = self.dialog.take()?;
        match (&mut dialog, action) {
            (Dialog::Details { .. }, Action::Pause) => self.toggle_pause(now),
            (_, Action::Cancel) => {
                self.details = None;
                return None;
            }
            (Dialog::Details { offset }, Action::Move(by)) => {
                *offset = offset.saturating_add_signed(by);
            }
            (Dialog::Details { offset }, Action::Page(pages)) => {
                *offset = offset.saturating_add_signed(pages * 10);
            }
            (Dialog::Details { .. }, Action::ChooseSignal | Action::Freeze | Action::Priority) => {
                if self.rewound_to().is_none() {
                    let details = self.details.take()?;
                    return self.control(action, details.target, details.process.state);
                }
                self.show_message(PAST.into(), false, now);
            }
            (Dialog::Details { .. }, Action::Follow) => {
                let target = self.details.take()?.target;
                self.processes.toggle_follow(target.id, &target.name);
                return None;
            }
            (Dialog::Options { selected }, Action::Move(by)) => {
                let last = Setting::ALL.len() - 1;
                *selected = selected.saturating_add_signed(by).min(last);
            }
            (Dialog::Options { selected }, Action::Change(by)) => {
                self.change(Setting::ALL[*selected], by);
                self.refresh_processes();
            }
            (Dialog::Options { .. }, Action::Save) => {
                let keys: Vec<_> = self.unsaved().into_iter().map(Setting::key).collect();
                if keys.is_empty() {
                    self.show_message("Nothing has changed".into(), false, now);
                } else {
                    self.dialog = Some(dialog);
                    return Some(Effect::Save(self.settings(), keys));
                }
            }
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
                    change: Change::Signal(SIGNALS[*selected]),
                    yes: false,
                };
            }
            (Dialog::Priority { io_selected, .. }, Action::Move(by)) => *io_selected = by > 0,
            (
                Dialog::Priority {
                    new, io_selected, ..
                },
                Action::Change(by),
            ) => match &mut new.io {
                Some(io) if *io_selected => *io = step(&IoPriority::CHOICES, io, by),
                None if *io_selected => {}
                _ => new.nice = new.nice.saturating_add(by.signum() as i32).clamp(-20, 19),
            },
            (
                Dialog::Priority {
                    target, old, new, ..
                },
                Action::Accept,
            ) => {
                if old == new {
                    self.show_message("Nothing has changed".into(), false, now);
                    return None;
                }
                dialog = Dialog::Confirm {
                    target: target.clone(),
                    change: Change::Priority {
                        old: *old,
                        new: *new,
                    },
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

    /// Opens the right dialog, or asks for the data that it needs.
    fn control(&mut self, action: Action, target: Target, state: char) -> Option<Effect> {
        self.dialog = Some(match action {
            Action::Priority => return Some(Effect::ReadPriority(target)),
            Action::Freeze => Dialog::Confirm {
                target,
                change: Change::Signal(if state == 'T' { CONTINUE } else { FREEZE }),
                yes: false,
            },
            _ => Dialog::Signals {
                target,
                selected: 0,
            },
        });
        None
    }

    /// The answer to `Effect::ReadPriority`.
    pub fn show_priority(&mut self, target: Target, priority: Priority) {
        self.dialog = Some(Dialog::Priority {
            target,
            old: priority,
            new: priority,
            io_selected: false,
        });
    }

    /// Closes the question. Only a clear yes has an effect.
    fn answer(&mut self, dialog: Dialog) -> Option<Effect> {
        match dialog {
            Dialog::Confirm {
                target,
                change,
                yes: true,
            } if self.rewound_to().is_none() => Some(match change {
                Change::Signal(signal) => Effect::Signal(target, signal),
                Change::Priority { old, new } => Effect::SetPriority(target, old, new),
            }),
            _ => None,
        }
    }
}

/// A crashed collector must not leave old values behind.
fn fail(snapshot: &mut Snapshot, source: Source) {
    match source {
        Source::System => {
            snapshot.cpu = Sample::Unavailable;
            snapshot.memory = Sample::Unavailable;
            snapshot.pressure = Sample::Unavailable;
            snapshot.disks = Sample::Unavailable;
            snapshot.network = Sample::Unavailable;
            // They are checked with every sample of this source.
            snapshot.alarms = Vec::new();
        }
        Source::Processes => snapshot.processes = Sample::Unavailable,
        Source::Sensors => {
            snapshot.sensors = Sample::Unavailable;
            snapshot.battery = Sample::Unavailable;
        }
        Source::Gpus => snapshot.gpus = Sample::Unavailable,
        Source::Filesystems => snapshot.filesystems = Sample::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::processes::tests::process;
    use super::*;
    use crate::model::AlarmMetric;

    fn app() -> App {
        let mut app = test_app(Config::default());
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
    fn freeze_and_continue_ask_first() {
        for (state, name) in [('S', "SIGSTOP"), ('T', "SIGCONT")] {
            let mut app = app();
            let mut web = process(7, 1, "web", 9.0);
            web.state = state;
            app.apply(list(vec![web]));
            assert_eq!(run(&mut app, &[Action::Move(1), Action::Freeze]), None);
            assert_eq!(app.mode(), Mode::Confirm);
            let effect = run(&mut app, &[Action::Answer(true)]);
            assert!(matches!(effect, Some(Effect::Signal(_, signal)) if signal.name == name));
        }
    }

    #[test]
    fn priority_is_read_changed_and_confirmed() {
        let mut app = app();
        let effect = run(&mut app, &[Action::Move(1), Action::Priority]);
        let Some(Effect::ReadPriority(target)) = effect else {
            panic!("nothing to read: {effect:?}");
        };
        let old = Priority {
            nice: 0,
            io: Some(IoPriority::Automatic),
        };
        app.show_priority(target.clone(), old);
        run(&mut app, &[Action::Accept]);
        assert_eq!(app.mode(), Mode::Normal, "nothing to confirm");

        app.show_priority(target.clone(), old);
        run(&mut app, &[Action::Change(1), Action::Change(1)]);
        let accept = [Action::Move(1), Action::Change(-1), Action::Accept];
        assert_eq!(run(&mut app, &accept), None);
        assert_eq!(app.mode(), Mode::Confirm);
        let new = Priority {
            nice: 2,
            io: Some(IoPriority::Idle),
        };
        let effect = run(&mut app, &[Action::Answer(true)]);
        assert_eq!(effect, Some(Effect::SetPriority(target, old, new)));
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

    fn test_app(config: Config) -> App {
        let settings = config.settings.clone();
        App::new(
            "host".into(),
            config,
            settings,
            vec!["default".into(), "nord".into()],
        )
    }

    fn list(processes: Vec<Process>) -> Update {
        Update::Processes(Sample::new(Instant::now(), Some(processes)))
    }

    #[test]
    fn pause_keeps_the_picture_and_collects_on() {
        let mut app = app();
        run(&mut app, &[Action::Pause]);
        app.apply(list(vec![process(8, 1, "new", 5.0)]));
        app.apply(Update::Failed(Source::System));
        assert_eq!(app.processes.rows().len(), 2);
        assert!(matches!(app.snapshot.cpu, Sample::Pending));
        run(&mut app, &[Action::Pause]);
        assert_eq!(app.processes.rows().len(), 1);
        assert!(matches!(app.snapshot.cpu, Sample::Unavailable));
    }

    #[test]
    fn details_follow_one_process_to_its_end() {
        let mut app = app();
        run(&mut app, &[Action::Move(1), Action::Details]);
        assert_eq!(app.watched().unwrap().pid, 7);
        app.apply(list(vec![
            process(7, 1, "web", 40.0),
            process(9, 1, "a", 99.0),
        ]));
        let details = app.details.as_ref().unwrap();
        assert_eq!((details.process.cpu, details.cpu.len()), (Some(40.0), 2));
        app.apply(list(vec![process(9, 1, "a", 99.0)]));
        assert!(app.details.as_ref().unwrap().ended);
        assert_eq!(app.watched(), None);
        run(&mut app, &[Action::Cancel]);
        assert_eq!((app.mode(), app.details.is_none()), (Mode::Normal, true));
    }

    #[test]
    fn signal_from_the_details() {
        let mut app = app();
        run(
            &mut app,
            &[
                Action::Move(1),
                Action::Details,
                Action::ChooseSignal,
                Action::Accept,
            ],
        );
        let effect = run(&mut app, &[Action::Answer(true)]);
        assert!(matches!(effect, Some(Effect::Signal(target, _)) if target.id.pid == 7));
    }

    #[test]
    fn followed_process_stays_selected() {
        let mut app = app();
        run(&mut app, &[Action::Move(1), Action::Follow]);
        app.apply(list(vec![
            process(7, 1, "web", 0.0),
            process(9, 1, "a", 99.0),
        ]));
        assert!(app.processes.is_selected(&app.processes.rows()[1]));
        app.apply(list(vec![process(9, 1, "a", 99.0)]));
        assert!(app.processes.followed().unwrap().ended);
        run(&mut app, &[Action::Move(1)]);
        assert!(app.processes.followed().is_none());
    }

    #[test]
    fn panels_and_presets() {
        let mut app = app();
        run(
            &mut app,
            &[Action::Move(1), Action::TogglePanel(Panel::Processes)],
        );
        assert_eq!(app.focus, Panel::Disks);
        run(&mut app, &[Action::ChooseSignal]);
        assert_eq!(app.mode(), Mode::Normal, "no signal to something invisible");
        for panel in Panel::ALL {
            if app.shows(panel) {
                run(&mut app, &[Action::TogglePanel(panel)]);
            }
        }
        assert_eq!(app.panels.len(), 1, "one always stays");
        run(&mut app, &[Action::Preset(1)]);
        assert_eq!(app.settings().preset, "processes");
        assert_eq!(app.panels, [Panel::Cpu, Panel::Processes]);
    }

    #[test]
    fn options_are_used_at_once_and_saved_on_request() {
        let mut app = app();
        // Interval, then theme.
        let actions = [
            Action::Options,
            Action::Change(1),
            Action::Move(1),
            Action::Change(1),
        ];
        run(&mut app, &actions);
        assert_eq!(app.interval(), Duration::from_secs(2));
        let Some(Effect::Save(settings, keys)) = run(&mut app, &[Action::Save]) else {
            panic!("nothing to save");
        };
        assert_eq!(
            (&*settings.theme, keys),
            ("nord", vec!["interval", "theme"])
        );
        app.saved(settings);
        assert_eq!(run(&mut app, &[Action::Save]), None);
        assert_eq!(app.mode(), Mode::Options);
    }

    #[test]
    fn a_group_opens_but_gets_no_signal() {
        let mut app = app();
        run(&mut app, &[Action::ToggleGroups, Action::Move(1)]);
        run(&mut app, &[Action::ChooseSignal]);
        assert_eq!(app.mode(), Mode::Normal);
        run(&mut app, &[Action::Details]);
        assert_eq!((app.mode(), app.processes.rows().len()), (Mode::Normal, 3));
        run(&mut app, &[Action::Move(1), Action::Details]);
        assert_eq!(app.watched().unwrap().pid, 7);
    }

    /// One second per step, and a different process list each time.
    fn recorded(seconds: u32) -> (App, Instant) {
        let mut app = app();
        let start = Instant::now();
        for second in 0..seconds {
            let at = start + Duration::from_secs(1) * second;
            let mut processes = vec![process(1, 0, "init", 1.0)];
            if second < 5 {
                processes.push(process(7, 1, "web", 9.0));
            }
            app.apply(list(processes));
            app.apply(system(at, f64::from(second)));
        }
        (app, start + Duration::from_secs(seconds.into()))
    }

    fn system(at: Instant, usage: f64) -> Update {
        let cpu = crate::model::Cpu {
            usage: Some(usage),
            ..Default::default()
        };
        Update::System {
            cpu: Sample::new(at, Some(cpu)),
            memory: Sample::Unavailable,
            pressure: Sample::Unavailable,
            disks: Sample::Unavailable,
            network: Sample::Unavailable,
        }
    }

    fn usage(app: &App) -> f64 {
        app.snapshot.cpu.get().unwrap().usage.unwrap()
    }

    #[test]
    fn rewind_shows_the_past_and_returns() {
        let (mut app, now) = recorded(20);
        assert_eq!((usage(&app), app.processes.rows().len()), (19.0, 1));
        app.update(Action::Rewind(1), now);
        assert!(app.stopped_at().is_none(), "nothing after the present");
        app.update(Action::Rewind(-10), now);
        app.update(Action::Rewind(-1), now);
        assert_eq!(usage(&app), 8.0);
        assert_eq!(app.past().count(), 9);
        app.update(Action::Rewind(-10), now);
        assert_eq!((usage(&app), app.processes.rows().len()), (0.0, 2));

        // Collecting goes on without changing the picture.
        app.apply(system(now, 77.0));
        assert_eq!(usage(&app), 0.0);
        app.update(Action::Rewind(10), now);
        assert_eq!(usage(&app), 10.0);
        app.update(Action::Rewind(60), now);
        assert_eq!((usage(&app), app.stopped_at()), (77.0, None));
    }

    #[test]
    fn alarms_belong_to_their_moment() {
        let mut config = Config::default();
        config.alarms = vec![Rule::new(AlarmMetric::Cpu, 90.0, 5)];
        let mut app = test_app(config);
        let start = Instant::now();
        for second in 0..60 {
            let usage = if (20..40).contains(&second) {
                99.0
            } else {
                9.0
            };
            app.apply(system(start + Duration::from_secs(second), usage));
        }
        let now = start + Duration::from_secs(60);
        let started: Vec<_> = app.take_notices().iter().map(|n| n.started).collect();
        assert_eq!((started, app.take_notices()), (vec![true, false], vec![]));
        assert!(app.snapshot.alarms.is_empty());
        app.update(Action::Rewind(-30), now);
        assert_eq!(app.snapshot.alarms[0].metric, AlarmMetric::Cpu);
        app.update(Action::Rewind(-10), now);
        assert!(app.snapshot.alarms.is_empty());
        let marks = app.recorder.alarm_starts(600);
        assert_eq!(marks.iter().filter(|mark| **mark).count(), 1);
    }

    #[test]
    fn no_signals_in_the_past() {
        let (mut app, now) = recorded(20);
        for action in [Action::Rewind(-60), Action::Move(1)] {
            app.update(action, now);
        }
        for action in [Action::ChooseSignal, Action::Freeze, Action::Priority] {
            assert_eq!(app.update(action, now), None);
            assert_eq!(app.mode(), Mode::Normal);
        }
        assert_eq!(app.message.as_ref().unwrap().text, PAST);
        app.update(Action::Details, now);
        assert_eq!((app.mode(), app.watched()), (Mode::Details, None));
        for action in [Action::ChooseSignal, Action::Freeze, Action::Priority] {
            assert_eq!(app.update(action, now), None);
            assert_eq!(app.mode(), Mode::Details);
        }
    }

    #[test]
    fn selection_survives_a_shortened_list() {
        let (mut app, now) = recorded(20);
        app.update(Action::Rewind(-60), now);
        app.update(Action::Move(1), now);
        app.update(Action::Follow, now);
        app.update(Action::Rewind(10), now);
        let followed = app.processes.followed().unwrap();
        assert_eq!((followed.id.pid, followed.ended), (7, false));
        app.update(Action::Rewind(-10), now);
        assert!(app.processes.is_selected(&app.processes.rows()[0]));
        app.update(Action::Pause, now);
        assert!(app.processes.followed().unwrap().ended);
    }

    #[test]
    fn oldest_moment_moves_on() {
        let (mut app, now) = recorded(600);
        app.update(Action::Rewind(-3600), now);
        assert_eq!(usage(&app), 0.0);
        for second in 0..10 {
            app.apply(system(now + Duration::from_secs(second), 50.0));
        }
        assert_eq!(usage(&app), 9.0);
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
