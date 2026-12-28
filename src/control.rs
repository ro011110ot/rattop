//! Changes other processes. Every call checks that the PID still means the same process.

use std::fs;
use std::os::fd::OwnedFd;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail, ensure};
use procfs::process::{Process, Stat};
use rustix::io::Errno;
use rustix::process::{
    Pid, PidfdFlags, Signal, getpriority_process, pidfd_open, pidfd_send_signal,
    setpriority_process,
};

use crate::model::{IoPriority, Priority, ProcessId};

const ENDED: &str = "the process has already ended";

pub fn send_signal(proc: &Path, id: ProcessId, number: i32) -> Result<()> {
    let signal = Signal::from_named_raw(number).context("unknown signal")?;
    // Nobody could restore the terminal then.
    let is_self = i32::try_from(std::process::id()) == Ok(id.pid);
    ensure!(
        !(is_self && signal == Signal::STOP),
        "rattop cannot freeze itself, but Ctrl-Z works"
    );
    match pidfd_send_signal(&open(proc, id)?, signal) {
        Ok(()) => Ok(()),
        Err(Errno::PERM) => bail!("not permitted, it belongs to another user"),
        Err(Errno::SRCH) => bail!(ENDED),
        Err(error) => Err(error.into()),
    }
}

/// The descriptor stays bound to this process, even if the PID is reused later. So the
/// start time has to be compared after opening it.
fn open(proc: &Path, id: ProcessId) -> Result<OwnedFd> {
    let pid = pid(id.pid)?;
    let process = match pidfd_open(pid, PidfdFlags::empty()) {
        Ok(process) => process,
        Err(Errno::SRCH) => bail!(ENDED),
        Err(error) => return Err(error.into()),
    };
    stat(proc, id)?;
    Ok(process)
}

fn pid(number: i32) -> Result<Pid> {
    Pid::from_raw(number)
        .filter(|_| number > 0)
        .context("invalid PID")
}

fn stat(proc: &Path, id: ProcessId) -> Result<Stat> {
    let stat = Process::new_with_root(proc.join(id.pid.to_string())).and_then(|p| p.stat());
    let stat = stat.ok().filter(|stat| stat.starttime == id.start_time);
    stat.context(ENDED)
}

pub fn priority(proc: &Path, id: ProcessId) -> Result<Priority> {
    let nice = i32::try_from(stat(proc, id)?.nice)?;
    let io = ioprio::get(pid(id.pid)?).ok();
    Ok(Priority { nice, io })
}

pub fn set_nice(proc: &Path, id: ProcessId, nice: i32) -> Result<()> {
    let set = |thread| setpriority_process(Some(thread), nice);
    for_threads(proc, id, |thread| getpriority_process(Some(thread)), set)
}

pub fn set_io_priority(proc: &Path, id: ProcessId, priority: IoPriority) -> Result<()> {
    for_threads(proc, id, ioprio::get, |thread| {
        ioprio::set(thread, priority)
    })
}

/// In Linux, every thread has its own priority. Those that differ from the main thread
/// were set by the program itself, such as for audio, and keep theirs.
fn for_threads<T: PartialEq>(
    proc: &Path,
    id: ProcessId,
    get: impl Fn(Pid) -> Result<T, Errno>,
    set: impl Fn(Pid) -> Result<(), Errno>,
) -> Result<()> {
    // There is no variant of these calls for a pidfd. A very small gap remains between this
    // check and the change.
    let _process = open(proc, id)?;
    let main = pid(id.pid)?;
    let old = get(main).map_err(explain)?;
    set(main).map_err(explain)?;
    let threads = fs::read_dir(proc.join(id.pid.to_string()).join("task"))?;
    let numbers = threads.flatten().filter_map(|thread| {
        let number: i32 = thread.file_name().to_str()?.parse().ok()?;
        pid(number).ok().filter(|thread| *thread != main)
    });
    for thread in numbers {
        let result = match get(thread) {
            Ok(value) if value == old => set(thread),
            Ok(_) => Ok(()),
            Err(error) => Err(error),
        };
        // Threads come and go all the time.
        if let Err(error) = result
            && error != Errno::SRCH
        {
            return Err(explain(error));
        }
    }
    Ok(())
}

fn explain(error: Errno) -> anyhow::Error {
    match error {
        Errno::SRCH => anyhow!(ENDED),
        Errno::ACCESS => anyhow!("only root can raise this priority"),
        Errno::PERM => anyhow!("not permitted, it belongs to another user or needs root"),
        error => error.into(),
    }
}

/// Neither rustix nor libc have functions for these two system calls.
mod ioprio {
    use rustix::io::Errno;
    use rustix::process::Pid;

    use crate::model::IoPriority;

    // From linux/ioprio.h.
    const WHO_PROCESS: libc::c_int = 1;
    const CLASS_SHIFT: u32 = 13;

    pub fn get(thread: Pid) -> Result<IoPriority, Errno> {
        // SAFETY: the call takes two integers and touches no memory of ours.
        let value = unsafe {
            libc::syscall(
                libc::SYS_ioprio_get,
                WHO_PROCESS,
                thread.as_raw_nonzero().get(),
            )
        };
        let value = u32::try_from(value).map_err(|_| last_error())?;
        decode(value).ok_or(Errno::INVAL)
    }

    pub fn set(thread: Pid, priority: IoPriority) -> Result<(), Errno> {
        // SAFETY: the call takes three integers and touches no memory of ours.
        let result = unsafe {
            libc::syscall(
                libc::SYS_ioprio_set,
                WHO_PROCESS,
                thread.as_raw_nonzero().get(),
                encode(priority),
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(last_error())
        }
    }

    fn last_error() -> Errno {
        Errno::from_io_error(&std::io::Error::last_os_error()).unwrap_or(Errno::INVAL)
    }

    pub fn encode(priority: IoPriority) -> libc::c_int {
        let (class, level) = match priority {
            IoPriority::Automatic => (0, 0),
            IoPriority::Realtime(level) => (1, level),
            IoPriority::BestEffort(level) => (2, level),
            IoPriority::Idle => (3, 0),
        };
        (class << CLASS_SHIFT) | libc::c_int::from(level & 7)
    }

    pub fn decode(value: u32) -> Option<IoPriority> {
        let level = (value & 7) as u8;
        match value >> CLASS_SHIFT {
            0 => Some(IoPriority::Automatic),
            1 => Some(IoPriority::Realtime(level)),
            2 => Some(IoPriority::BestEffort(level)),
            3 => Some(IoPriority::Idle),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Child, Command};

    use super::*;

    fn child() -> (Child, ProcessId) {
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        let start_time = Process::new(pid).unwrap().stat().unwrap().starttime;
        (child, ProcessId { pid, start_time })
    }

    #[test]
    fn signal_reaches_the_process() {
        let (mut child, id) = child();
        send_signal(Path::new("/proc"), id, 15).unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(15));
        let error = send_signal(Path::new("/proc"), id, 15).unwrap_err();
        assert!(error.to_string().contains("already ended"));
    }

    #[test]
    fn reused_pid_gets_no_signal() {
        let (mut child, mut id) = child();
        id.start_time -= 1;
        assert!(send_signal(Path::new("/proc"), id, 9).is_err());
        assert!(child.try_wait().unwrap().is_none(), "must still run");
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn freeze_and_continue() {
        let (mut child, id) = child();
        let proc = Path::new("/proc");
        let wait_for = |state| {
            for _ in 0..200 {
                if stat(proc, id).unwrap().state == state {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("never in state {state}");
        };
        wait_for('S');
        send_signal(proc, id, 19).unwrap();
        wait_for('T');
        send_signal(proc, id, 18).unwrap();
        wait_for('S');
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn rattop_does_not_freeze_itself() {
        let pid = std::process::id() as i32;
        let start_time = Process::new(pid).unwrap().stat().unwrap().starttime;
        let id = ProcessId { pid, start_time };
        let error = send_signal(Path::new("/proc"), id, 19).unwrap_err();
        assert!(error.to_string().contains("Ctrl-Z"));
    }

    #[test]
    fn priorities_change() {
        let (mut child, id) = child();
        let proc = Path::new("/proc");
        let old = priority(proc, id).unwrap();
        // Lower is always allowed, and the tests may run with a nice value already.
        let nice = (old.nice + 3).min(19);
        set_nice(proc, id, nice).unwrap();
        for io in [IoPriority::BestEffort(6), IoPriority::Idle] {
            set_io_priority(proc, id, io).unwrap();
            let new = Priority { nice, io: Some(io) };
            assert_eq!(priority(proc, id).unwrap(), new);
        }
        let reused = ProcessId {
            start_time: id.start_time - 1,
            ..id
        };
        assert!(priority(proc, reused).is_err() && set_nice(proc, reused, 19).is_err());
        assert_eq!(priority(proc, id).unwrap().nice, nice);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(set_nice(proc, id, 19).is_err());
    }

    #[test]
    fn io_priorities_survive_encoding() {
        for priority in IoPriority::CHOICES {
            let value = ioprio::encode(priority) as u32;
            assert_eq!(ioprio::decode(value), Some(priority));
        }
        assert_eq!(ioprio::encode(IoPriority::BestEffort(4)), 0x4004);
        assert_eq!(ioprio::decode(7 << 13), None);
    }
}
