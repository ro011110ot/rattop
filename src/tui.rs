//! Owns the terminal and gives it back in every case.

use std::io::{self, BufWriter, Stdout, Write, stdout};
use std::panic;
use std::thread::{self, ThreadId};

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use ratatui::crossterm::terminal::{
    BeginSynchronizedUpdate, EndSynchronizedUpdate, EnterAlternateScreen, LeaveAlternateScreen,
    disable_raw_mode, enable_raw_mode,
};
use ratatui::crossterm::{execute, queue};

type Screen = Terminal<CrosstermBackend<BufWriter<Stdout>>>;

pub struct Tui {
    screen: Screen,
}

impl Tui {
    /// Ratatui's own `init` is not used, because its panic hook would also restore the
    /// terminal when only a collector thread panics.
    pub fn new() -> io::Result<Self> {
        restore_on_panic(thread::current().id());
        let writer = BufWriter::with_capacity(64 * 1024, stdout());
        let screen = Terminal::new(CrosstermBackend::new(writer))?;
        let tui = Self { screen };
        // From here on, dropping `tui` restores the terminal.
        enter()?;
        Ok(tui)
    }

    pub fn draw(&mut self, render: impl FnOnce(&mut ratatui::Frame)) -> io::Result<()> {
        queue!(self.screen.backend_mut(), BeginSynchronizedUpdate)?;
        self.screen.draw(render)?;
        execute!(self.screen.backend_mut(), EndSynchronizedUpdate)
    }

    pub fn leave(&mut self) -> io::Result<()> {
        self.screen.backend_mut().flush()?;
        restore()
    }

    /// Takes the terminal over again and draws everything new.
    pub fn enter_again(&mut self) -> io::Result<()> {
        // The shell has changed the mode, which crossterm notices only this way.
        disable_raw_mode()?;
        enter()?;
        let size = self.screen.size()?;
        self.screen.resize(size.into())
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        let _ = self.leave();
    }
}

fn enter() -> io::Result<()> {
    enable_raw_mode()?;
    execute!(stdout(), EnterAlternateScreen, EnableMouseCapture)
}

fn restore() -> io::Result<()> {
    let screen = execute!(
        stdout(),
        EndSynchronizedUpdate,
        DisableMouseCapture,
        LeaveAlternateScreen,
        Show
    );
    disable_raw_mode().and(screen)
}

fn restore_on_panic(ui: ThreadId) {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        tracing::error!("{info}");
        // Text from other threads would destroy the screen; it is in the log.
        if thread::current().id() == ui {
            let _ = restore();
            previous(info);
        }
    }));
}
