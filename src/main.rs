mod app;
mod cli;
mod collect;
mod config;
mod control;
mod input;
mod logging;
mod model;
mod theme;
mod tui;
mod ui;

use std::ops::ControlFlow;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use ratatui::crossterm::event::{self, Event};
use rustix::process::{Signal, kill_current_process_group};
use signal_hook::consts::{SIGCONT, SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;

use app::{App, Effect, Target};
use cli::Args;
use collect::{Roots, Update};
use config::Config;
use theme::Theme;
use tui::Tui;
use ui::{Areas, Symbols, View};

/// How long updates are gathered before they are drawn.
const GATHER: Duration = Duration::from_millis(40);

/// Everything that can wake the main loop.
enum Message {
    Terminal(Event),
    InputFailed(std::io::Error),
    Update(Update),
    Signal(i32),
}

fn main() -> ExitCode {
    match run(&Args::parse()) {
        Ok(None) => ExitCode::SUCCESS,
        // The usual exit code of a program that was ended by a signal.
        Ok(Some(signal)) => ExitCode::from(u8::try_from(128 + signal).unwrap_or(1)),
        Err(error) => {
            eprintln!("rstop: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Returns the signal that ended the program, if there was one.
fn run(args: &Args) -> Result<Option<i32>> {
    let config = Config::load(args.config.as_deref())?;
    if let Err(error) = logging::start(args.log_level) {
        eprintln!("rstop: no log file: {error:#}");
    }
    let depth = theme::depth(args.color.depth(), std::env::var_os("NO_COLOR").as_deref());
    let theme = Theme::new(depth, config.gradients()?);
    let roots = Roots::default();
    let host = host_name(&roots.proc);
    let mut app = App::new(host, args.interval, config);
    app.processes.tree = args.tree;

    let (sender, receiver) = sync_channel(64);
    spawn_signals(sender.clone())?;
    let tui = Tui::new().context("cannot use the terminal")?;
    spawn_input(sender.clone())?;
    collect::start(&roots, args.interval, &sender, Message::Update)?;
    drop(sender);
    Program {
        app,
        theme,
        symbols: args.symbols.choose(),
        roots,
        tui,
        areas: Areas::default(),
    }
    .run(&receiver)
}

struct Program {
    app: App,
    theme: Theme,
    symbols: Symbols,
    roots: Roots,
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
                    None => {}
                }
            }
            Message::Update(update) => self.app.apply(update),
            // Somebody else has stopped and continued us.
            Message::Signal(SIGCONT) => self.tui.enter_again()?,
            Message::Signal(signal) => return Ok(ControlFlow::Break(Some(signal))),
            Message::InputFailed(error) => {
                return Err(error).context("cannot read from the terminal");
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    fn draw(&mut self) -> Result<()> {
        let (app, areas) = (&mut self.app, &mut self.areas);
        let (theme, symbols) = (&self.theme, self.symbols);
        self.tui.draw(|frame| {
            *areas = Areas::new(frame.area(), app);
            app.processes
                .set_height(usize::from(areas.process_rows().height));
            let view = View {
                app,
                theme,
                symbols,
                now: Instant::now(),
            };
            ui::draw(frame, areas, &view);
        })?;
        Ok(())
    }

    fn signal(&mut self, target: &Target, signal: app::Signal) {
        let result = control::send_signal(&self.roots.proc, target.id, signal.number);
        let who = format!("{} (PID {})", target.name, target.id.pid);
        let (text, is_error) = match result {
            Ok(()) => (format!("{} sent to {who}", signal.name), false),
            Err(error) => (
                format!("{} not sent to {who}: {error:#}", signal.name),
                true,
            ),
        };
        self.app.show_message(text, is_error, Instant::now());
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
                Message::Update(update) => self.app.apply(update),
                _ => {}
            }
        }
        self.tui.enter_again()?;
        Ok(ControlFlow::Continue(()))
    }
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
