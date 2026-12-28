//! Starts a program, reads what it prints, and makes sure that nothing of it is left.

use std::io::{self, Read};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{
    Pid, PidfdFlags, Signal, kill_process_group, pidfd_open, set_parent_process_death_signal,
    setsid,
};

/// Between the request to end and the end by force.
const GRACE: Duration = Duration::from_secs(1);
/// The same when rattop itself ends, where the user waits for the prompt.
const LAST_GRACE: Duration = Duration::from_millis(500);
/// The largest output of one report.
pub const MAX_OUTPUT: usize = 64 * 1024;
const CHUNK: usize = 16 * 1024;

/// All programs that run now, so that they can be ended together.
#[derive(Clone, Default)]
pub struct Children(Arc<Mutex<Running>>);

#[derive(Default)]
struct Running {
    /// Nothing may be started any more.
    closed: bool,
    /// Every program is the leader of its own group. It stays here until it is reaped, so
    /// the number cannot belong to somebody else.
    groups: Vec<Pid>,
}

impl Running {
    fn signal(&self, signal: Signal) {
        for group in &self.groups {
            let _ = kill_process_group(*group, signal);
        }
    }
}

impl Children {
    fn lock(&self) -> MutexGuard<'_, Running> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starting a program from a dead network drive holds the lock for a long time.
    fn lock_until(&self, deadline: Instant) -> Option<MutexGuard<'_, Running>> {
        loop {
            match self.0.try_lock() {
                Ok(guard) => return Some(guard),
                Err(TryLockError::Poisoned(error)) => return Some(error.into_inner()),
                Err(TryLockError::WouldBlock) if Instant::now() >= deadline => return None,
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// Ends everything. Other threads reap the programs in the meantime.
    pub fn stop(&self) {
        let deadline = Instant::now() + LAST_GRACE;
        if let Some(mut running) = self.lock_until(deadline) {
            running.closed = true;
            running.signal(Signal::TERM);
        }
        while let Some(running) = self.lock_until(deadline) {
            if running.groups.is_empty() {
                return;
            }
            if Instant::now() >= deadline {
                running.signal(Signal::KILL);
                return;
            }
            drop(running);
            thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn start(&self, command: &[String]) -> io::Result<Program> {
        let (program, arguments) = command
            .split_first()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let mut command = Command::new(program);
        command
            .args(arguments)
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // SAFETY: Between fork and exec only async-signal-safe functions are allowed. These
        // are two plain system calls, and turning their error into an `io::Error` does not
        // allocate.
        unsafe {
            command.pre_exec(|| {
                // Without our terminal it cannot ask for a password on our screen, and it
                // gets a group of its own.
                setsid()?;
                // For the case that we are killed.
                set_parent_process_death_signal(Some(Signal::KILL))?;
                Ok(())
            });
        }
        let mut running = self.lock();
        if running.closed {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        let mut child = command.spawn()?;
        let pid = Pid::from_child(&child);
        running.groups.push(pid);
        drop(running);
        let parts = pidfd_open(pid, PidfdFlags::empty())
            .ok()
            .zip(child.stdout.take())
            .zip(child.stderr.take());
        let Some(((exit, stdout), stderr)) = parts else {
            let _ = kill_process_group(pid, Signal::KILL);
            self.reap(&mut child)?;
            return Err(io::Error::other("cannot watch the program"));
        };
        Ok(Program {
            children: self.clone(),
            child,
            exit,
            stdout: Some(stdout),
            stderr: Some(stderr),
            output: Vec::new(),
            errors: Vec::new(),
            status: None,
        })
    }

    /// The program must have ended, or be about to.
    fn reap(&self, child: &mut Child) -> io::Result<ExitStatus> {
        let mut running = self.lock();
        let pid = Pid::from_child(child);
        // What it has left behind in the background.
        let _ = kill_process_group(pid, Signal::KILL);
        let status = child.wait();
        running.groups.retain(|group| *group != pid);
        status
    }
}

pub enum Step {
    /// There is something new in `output` or `errors`.
    Printed,
    Ended(ExitStatus),
    TimedOut,
}

pub struct Program {
    children: Children,
    child: Child,
    /// Becomes readable when the program ends.
    exit: OwnedFd,
    stdout: Option<ChildStdout>,
    stderr: Option<ChildStderr>,
    pub output: Vec<u8>,
    pub errors: Vec<u8>,
    status: Option<ExitStatus>,
}

impl Program {
    /// Waits until something happens.
    pub fn step(&mut self, deadline: Option<Instant>) -> io::Result<Step> {
        if self.wait(deadline)? {
            return Ok(Step::Printed);
        }
        if !is_readable(&self.exit, Some(Duration::ZERO))? {
            return Ok(Step::TimedOut);
        }
        let status = self.reap()?;
        // The last words. Nobody else should be able to write any more, but a program that
        // has left the group could, so there is a limit.
        while self.output.len() <= MAX_OUTPUT && self.wait(Some(Instant::now()))? {}
        Ok(Step::Ended(status))
    }

    /// Reads what is there. False if the program has ended or the time is up.
    fn wait(&mut self, deadline: Option<Instant>) -> io::Result<bool> {
        loop {
            let left = deadline.map(|at| at.saturating_duration_since(Instant::now()));
            let mut fds = vec![PollFd::new(&self.exit, PollFlags::IN)];
            fds.extend(
                self.stdout
                    .iter()
                    .map(|pipe| PollFd::new(pipe, PollFlags::IN)),
            );
            fds.extend(
                self.stderr
                    .iter()
                    .map(|pipe| PollFd::new(pipe, PollFlags::IN)),
            );
            wait_for(&mut fds, left)?;
            let mut ready = fds.iter().map(|fd| !fd.revents().is_empty());
            let ended = ready.next() == Some(true);
            let out = self.stdout.is_some() && ready.next() == Some(true);
            let err = self.stderr.is_some() && ready.next() == Some(true);
            drop(ready);
            drop(fds);
            let printed = out && read(&mut self.stdout, &mut self.output)?;
            if (err && read(&mut self.stderr, &mut self.errors)?) || printed {
                return Ok(true);
            }
            // A closed pipe is news for nobody.
            if (!out && !err) && (ended || left.is_some_and(|left| left.is_zero())) {
                return Ok(false);
            }
        }
    }

    fn reap(&mut self) -> io::Result<ExitStatus> {
        if let Some(status) = self.status {
            return Ok(status);
        }
        let status = self.children.reap(&mut self.child)?;
        self.status = Some(status);
        Ok(status)
    }
}

impl Drop for Program {
    /// Asks politely first.
    fn drop(&mut self) {
        if self.status.is_some() {
            return;
        }
        let pid = Pid::from_child(&self.child);
        let _ = kill_process_group(pid, Signal::TERM);
        if !is_readable(&self.exit, Some(GRACE)).unwrap_or(false) {
            let _ = kill_process_group(pid, Signal::KILL);
            // Without the lock, because this can take long if the disk hangs.
            let _ = is_readable(&self.exit, None);
        }
        let _ = self.reap();
    }
}

/// False if the pipe was closed.
fn read(pipe: &mut Option<impl Read>, target: &mut Vec<u8>) -> io::Result<bool> {
    let Some(source) = pipe else {
        return Ok(false);
    };
    let mut buffer = [0; CHUNK];
    let count = source.read(&mut buffer)?;
    target.extend_from_slice(&buffer[..count]);
    if count == 0 {
        *pipe = None;
    }
    Ok(count > 0)
}

fn is_readable(fd: &impl AsFd, timeout: Option<Duration>) -> io::Result<bool> {
    let mut fds = [PollFd::new(fd, PollFlags::IN)];
    wait_for(&mut fds, timeout)?;
    Ok(!fds[0].revents().is_empty())
}

fn wait_for(fds: &mut [PollFd<'_>], timeout: Option<Duration>) -> io::Result<()> {
    let deadline = timeout.map(|timeout| Instant::now() + timeout);
    loop {
        let left = deadline.map(|at| at.saturating_duration_since(Instant::now()));
        let left = left.and_then(|left| Timespec::try_from(left).ok());
        match poll(fds, left.as_ref()) {
            Err(rustix::io::Errno::INTR) => {}
            result => return result.map(|_| ()).map_err(Into::into),
        }
    }
}
