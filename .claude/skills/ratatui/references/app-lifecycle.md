# App lifecycle (Ratatui 0.30.2)

Every `rust` block in this skill is a standalone module that compiles on its own.

## Choosing a setup path
| Function | Alternate screen | Raw mode | On failure |
| :--- | :--- | :--- | :--- |
| `ratatui::run(closure)` | yes | yes | panics on init, restores afterwards |
| `init()` / `restore()` | yes | yes | panics / prints to stderr |
| `try_init()` / `try_restore()` | yes | yes | returns `io::Result` |
| `init_with_options()` / `try_init_with_options()` | **no** | yes | panics / `io::Result` |

- All of them install a panic hook that restores the terminal and then calls the
  previous hook. Install your own hook (such as color-eyre) **before** calling them.
- They do **not** enable mouse capture, and `restore()` does not disable it. Whoever
  enables it must disable it on every exit path, including the panic hook.
- `DefaultTerminal` is `Terminal<CrosstermBackend<Stdout>>`.
- Nothing here handles SIGTERM or Ctrl-Z; the application must.

```rust
use std::io::{self, stdout};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind,
};
use ratatui::crossterm::execute;
use ratatui::{DefaultTerminal, Frame};

pub fn start() -> io::Result<()> {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(stdout(), DisableMouseCapture);
        previous(info);
    }));
    let mut terminal = ratatui::try_init()?;
    let result = execute!(stdout(), EnableMouseCapture).and_then(|()| run(&mut terminal));
    let _ = execute!(stdout(), DisableMouseCapture);
    ratatui::restore();
    result
}

fn run(terminal: &mut DefaultTerminal) -> io::Result<()> {
    let tick = Duration::from_secs(1);
    let mut last_tick = Instant::now();
    loop {
        terminal.draw(render)?;
        if event::poll(tick.saturating_sub(last_tick.elapsed()))? {
            match event::read()? {
                Event::Key(key)
                    if key.kind == KeyEventKind::Press && key.code == KeyCode::Char('q') =>
                {
                    return Ok(());
                }
                // The next draw picks up the new size by itself.
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
        if last_tick.elapsed() >= tick {
            last_tick = Instant::now();
        }
    }
}

fn render(frame: &mut Frame) {
    frame.render_widget("press q to quit", frame.area());
}
```

## Render pass
`draw` runs: autoresize, callback, diff and write, cursor, swap buffers, flush.

- Each pass starts with an **empty** buffer. Render everything, every time; anything
  left out is erased. Only changed cells reach the terminal.
- `frame.area()` is the only valid size. Ignore the dimensions in `Event::Resize`.
- The cursor is hidden unless the callback calls `frame.set_cursor_position(..)`.
- `try_draw` takes a callback returning `Result`. If the callback fails, nothing is
  written. If the backend fails, treat it as fatal and restore the terminal.
- After writing to the screen outside Ratatui (such as after Ctrl-Z and `fg`), force a
  full redraw with `terminal.resize(terminal.size()?.into())`.
- Avoid `terminal.clear()`: it asks the terminal for the cursor position and waits for the
  answer on stdin. With a thread blocked in `event::read`, it fails after 2 seconds.
- `Viewport::Fixed` is not resized automatically; fullscreen and inline are.
- With inline and fixed viewports, `frame.area()` may not start at (0, 0).
- Ratatui has no input handling; use `ratatui::crossterm::event` directly.

## Loop with worker threads
One channel carries input, ticks and snapshots; only the UI thread draws. The channel
is bounded, and a worker drops its message when the UI is behind instead of blocking.

```rust
use std::io;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread;
use std::time::Duration;

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode};

pub enum Message {
    Terminal(Event),
    Snapshot(u64),
    InputFailed(io::Error),
}

pub fn channel() -> (SyncSender<Message>, Receiver<Message>) {
    sync_channel(64)
}

pub fn spawn_input(tx: SyncSender<Message>) {
    thread::spawn(move || {
        loop {
            let (message, failed) = match event::read() {
                Ok(event) => (Message::Terminal(event), false),
                Err(error) => (Message::InputFailed(error), true),
            };
            if tx.send(message).is_err() || failed {
                return;
            }
        }
    });
}

pub fn spawn_collector(tx: SyncSender<Message>, interval: Duration) {
    thread::spawn(move || {
        for sample in 0_u64.. {
            if let Err(TrySendError::Disconnected(_)) = tx.try_send(Message::Snapshot(sample)) {
                return;
            }
            thread::sleep(interval);
        }
    });
}

pub fn run(terminal: &mut DefaultTerminal, rx: &Receiver<Message>) -> io::Result<()> {
    let mut latest = None;
    loop {
        terminal.draw(|frame| frame.render_widget(format!("{latest:?}"), frame.area()))?;
        let Ok(first) = rx.recv() else {
            return Ok(());
        };
        // Handle everything that is waiting, then draw once.
        for message in std::iter::once(first).chain(rx.try_iter().take(64)) {
            match message {
                Message::Terminal(event) => {
                    let quit = event
                        .as_key_press_event()
                        .is_some_and(|key| key.code == KeyCode::Char('q'));
                    if quit {
                        return Ok(());
                    }
                }
                Message::Snapshot(sample) => latest = Some(sample),
                Message::InputFailed(error) => return Err(error),
            }
        }
    }
}
```

## What not to copy from the official examples
- `demo`, `chart` and `canvas` tick only when `poll` times out, so constant input (mouse
  movement, a held key) stops the clock. Check the elapsed time after **every** event.
- `mouse-drawing` and `canvas` leave mouse capture on after an error or a panic.
- `tracing` returns with `?` between `init` and `restore`, which skips the restore.
- `inline` calls `unwrap` in its threads and uses an unbounded channel.
- Many subtract sizes unchecked (`area.height - 3`) and panic in a tiny terminal. Use
  `saturating_sub` or `inner`.

Worth copying: print results only after the terminal is restored, and with
`tracing_appender::non_blocking` keep the `WorkerGuard` alive until the end, or the last
log lines are lost.

## Leaving the screen for a moment (Ctrl-Z, external program)
Do not call `init` again to come back: every call adds another panic hook. Re-enter by
hand and clear, because Ratatui does not know that the screen has changed.

```rust
use std::io::{self, stdout};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{EnterAlternateScreen, enable_raw_mode};

/// `action` stops the process or runs the other program.
pub fn suspended<T>(
    terminal: &mut DefaultTerminal,
    action: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    execute!(stdout(), DisableMouseCapture)?;
    terminal.show_cursor()?;
    ratatui::try_restore()?;
    let result = action();
    // Come back even if the action failed.
    enable_raw_mode()?;
    execute!(stdout(), EnterAlternateScreen, EnableMouseCapture)?;
    // Clears and redraws everything, unlike `clear` without asking for the cursor.
    let size = terminal.size()?;
    terminal.resize(size.into())?;
    result
}
```

An input thread that blocks in `event::read` keeps reading while an external program
runs and steals its keys. Stop it first. Ctrl-Z stops all threads, so it has no such
problem. In raw mode Ctrl-Z and Ctrl-C arrive as key events, not as signals.

## Panics and exits
- `restore()` does not show the cursor. `Terminal` does that when it is dropped, so
  `panic = "abort"`, `process::exit` or a leaked terminal leaves the cursor hidden.
- The panic hook is global. A panic in **any** thread restores the terminal, while the
  UI thread keeps drawing on the normal screen. Report the end of a worker through the
  channel and leave the main loop, or re-enter the screen.
- Never panic inside the hook (no `unwrap`), or the original message is lost.

## Structure
The Elm pattern fits a monitor: events become messages, `update(&mut model, message)`
changes the state without I/O, `view(&model, frame)` only draws. Returning a follow-up
message from `update` is optional. The component pattern (every panel handles its own
events, state and drawing) mixes what rattop keeps apart.
