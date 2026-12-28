//! Programs of the user that print JSON, see `docs/plugins.md`. Each one has a thread, so
//! a slow program delays nobody else.

mod child;
mod output;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitStatus;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::model::{Plugin, PluginReport, Sample};
use child::{Children, MAX_OUTPUT, Program, Step};
use output::{parse, short};

/// Even with a shorter interval, a program has this much time.
const MIN_TIMEOUT: Duration = Duration::from_secs(10);
/// Pauses before a program that should keep running is started again.
const FIRST_BREAK: Duration = Duration::from_secs(5);
const LONGEST_BREAK: Duration = Duration::from_secs(300);
/// A program that prints without a pause must not keep us busy.
const SHORTEST_STEP: Duration = Duration::from_millis(100);
/// Lines of the error output that go to the log.
const LINES_PER_RUN: usize = 20;
const LINES_IN_ALL: usize = 1000;

/// A `[[plugins]]` section of the config.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginCommand {
    /// Different for every plugin.
    pub name: String,
    /// The program with its full path, and its arguments.
    pub command: Vec<String>,
    /// `None` for a program that keeps running.
    pub interval: Option<Duration>,
}

/// Ends all plugins when it is dropped.
#[must_use]
pub struct Plugins(Children);

impl Drop for Plugins {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// `send` returns false when nobody listens any more.
pub fn start(
    commands: &[PluginCommand],
    send: impl Fn(Plugin) -> bool + Clone + Send + 'static,
) -> std::io::Result<Plugins> {
    let plugins = Plugins(Children::default());
    for (index, command) in commands.iter().enumerate() {
        let mut worker = Worker {
            index,
            name: command.name.as_str().into(),
            command: command.clone(),
            children: plugins.0.clone(),
            send: send.clone(),
            log: Log::default(),
            last_error: None,
        };
        thread::Builder::new()
            .name(format!("plugin-{index}"))
            .spawn(move || {
                if catch_unwind(AssertUnwindSafe(|| worker.run())).is_err() {
                    worker.report(Err("error in rattop, see the log".into()));
                }
            })?;
    }
    Ok(plugins)
}

struct Worker<S> {
    index: usize,
    name: Arc<str>,
    command: PluginCommand,
    children: Children,
    send: S,
    log: Log,
    last_error: Option<Arc<str>>,
}

impl<S: Fn(Plugin) -> bool> Worker<S> {
    fn run(&mut self) {
        // Shows the panel from the beginning, whatever the program does.
        (self.send)(self.plugin(Sample::Pending));
        match self.command.interval {
            Some(interval) => self.repeat(interval),
            None => self.follow(),
        }
    }

    fn repeat(&mut self, interval: Duration) {
        loop {
            let start = Instant::now();
            let result = self.run_once(start, interval.max(MIN_TIMEOUT));
            if self.children.is_closed() || !self.report(result) {
                return;
            }
            thread::sleep(interval.saturating_sub(start.elapsed()));
        }
    }

    fn run_once(&mut self, start: Instant, limit: Duration) -> Result<PluginReport, String> {
        let mut program = self.start()?;
        loop {
            match program.step(Some(start + limit)).map_err(failed)? {
                Step::Printed => {
                    self.log.take(&self.name, &mut program.errors, false);
                    if program.output.len() > MAX_OUTPUT {
                        return Err(too_much());
                    }
                }
                Step::TimedOut => {
                    return Err(format!("not finished after {} s", limit.as_secs()));
                }
                Step::Ended(status) => {
                    self.log.take(&self.name, &mut program.errors, true);
                    if !status.success() {
                        return Err(self.reason(status));
                    }
                    if program.output.len() > MAX_OUTPUT {
                        return Err(too_much());
                    }
                    return parse(&program.output);
                }
            }
        }
    }

    /// For a program that should never end.
    fn follow(&mut self) {
        let mut pause = FIRST_BREAK;
        loop {
            let start = Instant::now();
            let Some(error) = self.read_lines() else {
                return;
            };
            if self.children.is_closed() || !self.report(Err(error)) {
                return;
            }
            if start.elapsed() > LONGEST_BREAK {
                pause = FIRST_BREAK;
            }
            thread::sleep(pause);
            pause = (pause * 2).min(LONGEST_BREAK);
        }
    }

    /// Returns why it has ended, or `None` if nobody listens any more.
    fn read_lines(&mut self) -> Option<String> {
        let mut program = match self.start() {
            Ok(program) => program,
            Err(error) => return Some(error),
        };
        loop {
            let step = match program.step(None) {
                Ok(step) => step,
                Err(error) => return Some(failed(error)),
            };
            let status = match step {
                Step::Ended(status) => Some(status),
                _ => None,
            };
            self.log
                .take(&self.name, &mut program.errors, status.is_some());
            if let Some(line) = newest_line(&mut program.output)
                && !self.report(parse(&line))
            {
                return None;
            }
            if let Some(status) = status {
                return Some(format!("has ended, {}", self.reason(status)));
            }
            if program.output.len() > MAX_OUTPUT {
                return Some(too_much());
            }
            // Until then, the program waits as soon as the pipe is full.
            thread::sleep(SHORTEST_STEP);
        }
    }

    fn start(&mut self) -> Result<Program, String> {
        self.log.next_run();
        let result = self.children.start(&self.command.command);
        result.map_err(|error| short(&format!("cannot start: {error}")))
    }

    /// The program itself knows best what went wrong.
    fn reason(&self, status: ExitStatus) -> String {
        match &self.log.last {
            Some(line) if !status.success() => short(&format!("{status}: {line}")),
            _ => status.to_string(),
        }
    }

    fn report(&mut self, result: Result<PluginReport, String>) -> bool {
        let (report, error) = match result {
            Ok(report) => (Some(report), None),
            Err(error) => (None, Some(Arc::from(error))),
        };
        if let Some(error) = error
            .as_ref()
            .filter(|new| self.last_error.as_ref() != Some(new))
        {
            tracing::warn!("plugin {}: {error}", self.name);
        }
        self.last_error = error;
        (self.send)(self.plugin(Sample::new(Instant::now(), report)))
    }

    fn plugin(&self, report: Sample<PluginReport>) -> Plugin {
        let interval = self.command.interval;
        Plugin {
            index: self.index,
            name: Arc::clone(&self.name),
            report,
            error: self.last_error.clone(),
            fresh: interval.map(|interval| interval + interval.max(MIN_TIMEOUT)),
        }
    }
}

fn failed(error: std::io::Error) -> String {
    short(&format!("cannot read the output: {error}"))
}

fn too_much() -> String {
    format!("more than {} KiB of output", MAX_OUTPUT / 1024)
}

/// Removes all complete lines and returns the last one that is not empty.
fn newest_line(output: &mut Vec<u8>) -> Option<Vec<u8>> {
    let end = output.iter().rposition(|byte| *byte == b'\n')?;
    let rest = output.split_off(end + 1);
    let lines = std::mem::replace(output, rest);
    let mut lines = lines.split(|byte| *byte == b'\n').rev();
    let line = lines.find(|line| !line.trim_ascii().is_empty())?;
    Some(line.to_vec())
}

/// The error output of a plugin. A script that complains in every run fills no disk.
#[derive(Default)]
struct Log {
    /// The newest line of this run.
    last: Option<String>,
    run: Vec<String>,
    before: Vec<String>,
    written: usize,
}

impl Log {
    fn next_run(&mut self) {
        self.before = std::mem::take(&mut self.run);
        self.last = None;
    }

    /// Takes complete lines, or everything at the end of the program.
    fn take(&mut self, name: &str, errors: &mut Vec<u8>, all: bool) {
        let end = errors.iter().rposition(|byte| *byte == b'\n');
        let end = match end {
            _ if all || errors.len() > MAX_OUTPUT => errors.len(),
            Some(end) => end + 1,
            None => return,
        };
        let text: Vec<u8> = errors.drain(..end).collect();
        for line in String::from_utf8_lossy(&text).lines() {
            let line = short(line);
            if line.trim().is_empty() {
                continue;
            }
            self.last = Some(line.clone());
            if self.run.len() < LINES_PER_RUN {
                let is_new = self.before.get(self.run.len()) != Some(&line);
                if is_new && self.written < LINES_IN_ALL {
                    self.written += 1;
                    tracing::warn!("plugin {name} says: {line}");
                }
                self.run.push(line);
            }
        }
    }
}

#[cfg(test)]
mod tests;
