mod app;
mod cli;
mod collect;
mod config;
mod control;
mod export;
mod input;
mod logging;
mod manual;
mod model;
mod notify;
mod theme;
mod tui;
mod ui;

use std::io::{ErrorKind, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{CommandFactory, Parser};
use ratatui::crossterm::event::{self, Event};
use rustix::process::{Signal, kill_current_process_group};
use signal_hook::consts::{SIGCONT, SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;

use app::{App, Effect, Target};
use cli::Args;
use collect::{Pace, Roots, Update, Watched};
use config::{Config, Settings};
use export::Exporter;
use model::{Priority, Snapshot};
use notify::Notifier;
use theme::{Palette, Theme};
use tui::Tui;
use ui::{Areas, View};

/// How long updates are gathered before they are drawn.
const GATHER: Duration = Duration::from_millis(40);

/// Everything that can wake the main loop.
enum Message {
    Terminal(Event),
    InputFailed(std::io::Error),
    Update(Update),
    Signal(i32),
    /// Something for the user from another thread.
    Problem(String),
}

fn main() -> ExitCode {
    match run(&Args::parse()) {
        Ok(None) => ExitCode::SUCCESS,
        // The usual exit code of a program that was ended by a signal.
        Ok(Some(signal)) => ExitCode::from(u8::try_from(128 + signal).unwrap_or(1)),
        Err(error) => {
            eprintln!("rattop: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Returns the signal that ended the program, if there was one.
fn run(args: &Args) -> Result<Option<i32>> {
    if args.default_config {
        return print(config::TEMPLATE.as_bytes());
    }
    if args.list_themes {
        return print((theme::names().join("\n") + "\n").as_bytes());
    }
    if let Some(shell) = args.completions {
        let mut command = Args::command();
        let mut script = Vec::new();
        clap_complete::generate(shell, &mut command, "rattop", &mut script);
        return print(&script);
    }
    if args.man {
        return print(&manual::page()?);
    }
    let config = Config::load(args.config.as_deref())?;
    if let Err(error) = logging::start(args.log_level) {
        eprintln!("rattop: no log file: {error:#}");
    }
    let settings = args.apply(config.settings.clone());
    if !config
        .presets
        .iter()
        .any(|preset| preset.name == settings.preset)
    {
        let names: Vec<_> = config.presets.iter().map(|preset| &*preset.name).collect();
        bail!(
            "there is no preset \"{}\", only: {}",
            settings.preset,
            names.join(", ")
        );
    }
    if args.once {
        let roots = roots(&config);
        let snapshot = export::measure(&roots, settings.interval)?;
        let text = export::json(&snapshot, &host_name(&roots.proc), settings.interval)?;
        return print(format!("{text}\n").as_bytes());
    }
    if args.serve {
        return serve(&config, &settings).map(|()| None);
    }
    let palette = theme::load(&settings.theme);
    let (palette, warning) = match palette {
        Ok(palette) => (palette, None),
        Err(error) if args.theme.is_some() => return Err(error),
        // The same config file is also used on computers without btop's themes.
        Err(error) => (
            Palette::default(),
            Some(format!("Default theme: {error:#}")),
        ),
    };
    let theme = new_theme(&config, &settings, &palette);
    let roots = roots(&config);
    let host = host_name(&roots.proc);
    let mut app = App::new(host, config, settings.clone(), theme::names());
    if let Some(warning) = warning {
        app.show_message(warning, true, Instant::now());
    }
    let mut exporter = None;
    if app.config.prometheus.enabled {
        // A second rattop at the same time is normal, and only one can have the port.
        match Exporter::start(app.config.prometheus.address) {
            Ok((started, _)) => exporter = Some(started),
            Err(error) => app.show_message(format!("{error:#}"), true, Instant::now()),
        }
    }
    let pace = Pace::new(settings.interval);
    let watched = Watched::default();

    let (sender, receiver) = sync_channel(64);
    spawn_signals(sender.clone())?;
    let tui = Tui::new().context("cannot use the terminal")?;
    spawn_input(sender.clone())?;
    // Ends them after the terminal is restored, because it is dropped later.
    let _plugins = collect::start(&roots, &pace, &watched, &sender, Message::Update)?;
    let report = sender.clone();
    let notifier = Notifier::start(move |text| {
        let _ = report.try_send(Message::Problem(text));
    })?;
    drop(sender);
    Program {
        app,
        theme,
        palette,
        used: settings,
        config_path: args.config.clone().or_else(config::default_path),
        pace,
        watched,
        roots,
        notifier,
        exporter,
        tui,
        areas: Areas::default(),
    }
    .run(&receiver)
}

fn roots(config: &Config) -> Roots {
    let mut roots = Roots {
        plugins: config.plugins.clone(),
        ..Roots::default()
    };
    if config.container_names {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        roots.sockets = collect::default_sockets(runtime.as_deref());
    }
    roots
}

fn print(bytes: &[u8]) -> Result<Option<i32>> {
    let mut out = std::io::stdout();
    match out.write_all(bytes).and_then(|()| out.flush()) {
        // The reader, such as `head`, has seen enough.
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(None),
        result => Ok(result.map(|()| None)?),
    }
}

/// Runs until a signal ends it, which is no error for a service.
fn serve(config: &Config, settings: &Settings) -> Result<()> {
    let (exporter, address) = Exporter::start(config.prometheus.address)?;
    let (sender, receiver) = sync_channel(64);
    spawn_signals(sender.clone())?;
    let (pace, watched) = (Pace::new(settings.interval), Watched::default());
    // The metrics contain nothing from plugins.
    let roots = Roots {
        plugins: Vec::new(),
        ..roots(config)
    };
    let _plugins = collect::start(&roots, &pace, &watched, &sender, Message::Update)?;
    drop(sender);
    println!("Metrics at http://{address}/metrics");
    let mut snapshot = Snapshot::default();
    for message in receiver {
        match message {
            Message::Update(update) => {
                update.store(&mut snapshot);
                exporter.set(&snapshot);
            }
            Message::Signal(SIGCONT) => {}
            Message::Signal(_) => return Ok(()),
            _ => {}
        }
    }
    bail!("all collectors have stopped")
}

fn new_theme(config: &Config, settings: &Settings, palette: &Palette) -> Theme {
    let no_color = std::env::var_os("NO_COLOR");
    let depth = theme::depth(settings.color.depth(), no_color.as_deref());
    let gradients = config.gradients(&palette.gradients());
    Theme::new(depth, palette, gradients, settings.theme_background)
}

struct Program {
    app: App,
    theme: Theme,
    palette: Palette,
    /// The settings for which `theme` and `pace` were made.
    used: Settings,
    config_path: Option<PathBuf>,
    pace: Pace,
    watched: Watched,
    roots: Roots,
    notifier: Notifier,
    exporter: Option<Exporter>,
    tui: Tui,
    areas: Areas,
}

impl Program {
    fn run(&mut self, receiver: &Receiver<Message>) -> Result<Option<i32>> {
        loop {
            self.draw()?;
            // Without news, the screen still has to show that values are getting old.
            let mut next = receiver.recv_timeout(Duration::from_secs(1));
            let deadline = Instant::now() + GATHER;
            // Handle everything that is waiting, then draw once.
            loop {
                let is_update = match next {
                    Ok(message) => {
                        let is_update = matches!(message, Message::Update(_));
                        if let ControlFlow::Break(signal) = self.handle(message, receiver)? {
                            return Ok(signal);
                        }
                        is_update
                    }
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return Ok(None),
                };
                if Instant::now() >= deadline {
                    break;
                }
                // The collectors run at the same time, so their results arrive together.
                // A key gets its answer at once.
                let wait = if is_update {
                    deadline.saturating_duration_since(Instant::now())
                } else {
                    Duration::ZERO
                };
                next = receiver.recv_timeout(wait);
            }
            self.app.expire_message(Instant::now());
        }
    }

    /// `Break` ends the program, with the signal that was the reason.
    fn handle(
        &mut self,
        message: Message,
        receiver: &Receiver<Message>,
    ) -> Result<ControlFlow<Option<i32>>> {
        match message {
            Message::Terminal(event) => {
                let action = input::action(&event, self.app.mode(), &self.areas);
                match action.and_then(|action| self.app.update(action, Instant::now())) {
                    Some(Effect::Quit) => return Ok(ControlFlow::Break(None)),
                    Some(Effect::Suspend) => return self.suspend(receiver),
                    Some(Effect::Signal(target, signal)) => self.signal(&target, signal),
                    Some(Effect::ReadPriority(target)) => self.read_priority(target),
                    Some(Effect::SetPriority(target, old, new)) => {
                        self.set_priority(&target, old, new);
                    }
                    Some(Effect::Save(settings, keys)) => self.save(settings, &keys),
                    None => {}
                }
                self.use_settings();
            }
            Message::Update(update) => self.apply(update),
            Message::Problem(text) => self.app.show_message(text, true, Instant::now()),
            // Somebody else has stopped and continued us.
            Message::Signal(SIGCONT) => self.tui.enter_again()?,
            Message::Signal(signal) => return Ok(ControlFlow::Break(Some(signal))),
            Message::InputFailed(error) => {
                return Err(error).context("cannot read from the terminal");
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    fn apply(&mut self, update: Update) {
        self.app.apply(update);
        if let Some(exporter) = &self.exporter {
            exporter.set(self.app.live());
        }
        for notice in self.app.take_notices() {
            tracing::warn!("{}", notice.text);
            if self.app.settings().notifications {
                self.notifier.send(notice.text);
            }
        }
    }

    /// Brings everything outside of the app in line with it.
    fn use_settings(&mut self) {
        self.watched.set(self.app.watched());
        let settings = self.app.settings();
        if settings == self.used {
            return;
        }
        if settings.interval != self.used.interval {
            self.pace.set(settings.interval);
        }
        if settings.theme != self.used.theme {
            match theme::load(&settings.theme) {
                Ok(palette) => self.palette = palette,
                Err(error) => {
                    let text = format!("{error:#}");
                    self.app.show_message(text, true, Instant::now());
                }
            }
        }
        self.theme = new_theme(&self.app.config, &settings, &self.palette);
        self.used = settings;
    }

    fn save(&mut self, settings: Settings, keys: &[&str]) {
        let result = match &self.config_path {
            Some(path) => config::save(path, &settings, keys).map(|()| path.display()),
            None => Err(anyhow::anyhow!("no home directory")),
        };
        let (text, is_error) = match result {
            Ok(path) => (format!("Saved in {path}"), false),
            Err(error) => (format!("Not saved: {error:#}"), true),
        };
        if !is_error {
            self.app.saved(settings);
        }
        self.app.show_message(text, is_error, Instant::now());
    }

    fn draw(&mut self) -> Result<()> {
        let (app, areas) = (&mut self.app, &mut self.areas);
        let theme = &self.theme;
        let term = std::env::var_os("TERM");
        let symbols = self.used.symbols.choose(term.as_deref());
        let now = Instant::now();
        self.tui.draw(|frame| {
            *areas = Areas::new(frame.area(), app);
            areas.limit(app);
            let view = View {
                app,
                theme,
                symbols,
                now: app.stopped_at().unwrap_or(now),
                real_now: now,
            };
            ui::draw(frame, areas, &view);
        })?;
        Ok(())
    }

    fn signal(&mut self, target: &Target, signal: app::Signal) {
        let result = control::send_signal(&self.roots.proc, target.id, signal.number);
        let who = who(target);
        let (text, is_error) = match result {
            Ok(()) => (format!("{} sent to {who}", signal.name), false),
            Err(error) => (
                format!("{} not sent to {who}: {error:#}", signal.name),
                true,
            ),
        };
        self.app.show_message(text, is_error, Instant::now());
    }

    fn read_priority(&mut self, target: Target) {
        match control::priority(&self.roots.proc, target.id) {
            Ok(priority) => self.app.show_priority(target, priority),
            Err(error) => {
                let text = format!("Priority of {}: {error:#}", who(&target));
                self.app.show_message(text, true, Instant::now());
            }
        }
    }

    fn set_priority(&mut self, target: &Target, old: Priority, new: Priority) {
        let nice = (old.nice != new.nice).then_some(new.nice);
        let io = new.io.filter(|_| old.io != new.io);
        let proc = &self.roots.proc;
        let mut done = Vec::new();
        let mut result = Ok(());
        if let Some(nice) = nice {
            result = control::set_nice(proc, target.id, nice);
            if result.is_ok() {
                done.push(format!("nice {nice}"));
            }
        }
        if let (Some(io), Ok(())) = (io, &result) {
            result = control::set_io_priority(proc, target.id, io);
            if result.is_ok() {
                done.push(format!("disk {}", io.text()));
            }
        }
        let who = who(target);
        let mut text = format!("{who}: {}", done.join(", "));
        if let Err(error) = &result {
            let kept = if done.is_empty() {
                ""
            } else {
                ", the rest failed: "
            };
            text = format!("{text}{kept}{error:#}");
        }
        self.app.show_message(text, result.is_err(), Instant::now());
    }

    fn suspend(&mut self, receiver: &Receiver<Message>) -> Result<ControlFlow<Option<i32>>> {
        self.tui.leave()?;
        kill_current_process_group(Signal::TSTP)?;
        // The stop can reach us a moment later. If there is no shell to continue us, the
        // kernel ignores it, so there must be a limit.
        let deadline = Instant::now() + Duration::from_millis(500);
        while let Ok(message) =
            receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            match message {
                Message::Signal(SIGCONT) => break,
                Message::Signal(signal) => return Ok(ControlFlow::Break(Some(signal))),
                Message::Update(update) => self.apply(update),
                _ => {}
            }
        }
        self.tui.enter_again()?;
        Ok(ControlFlow::Continue(()))
    }
}

fn who(target: &Target) -> String {
    format!("{} (PID {})", target.name, target.id.pid)
}

fn spawn_input(sender: SyncSender<Message>) -> std::io::Result<()> {
    let read = move || {
        loop {
            let (message, failed) = match event::read() {
                Ok(event) => (Message::Terminal(event), false),
                Err(error) => (Message::InputFailed(error), true),
            };
            if sender.send(message).is_err() || failed {
                return;
            }
        }
    };
    thread::Builder::new().name("input".into()).spawn(read)?;
    Ok(())
}

fn spawn_signals(sender: SyncSender<Message>) -> std::io::Result<()> {
    let mut signals = Signals::new([SIGTERM, SIGHUP, SIGINT, SIGCONT])?;
    let wait = move || {
        for signal in signals.forever() {
            if sender.send(Message::Signal(signal)).is_err() {
                return;
            }
        }
    };
    thread::Builder::new().name("signals".into()).spawn(wait)?;
    Ok(())
}

fn host_name(proc: &Path) -> String {
    let name = std::fs::read_to_string(proc.join("sys/kernel/hostname")).unwrap_or_default();
    name.trim().replace(char::is_control, "")
}
