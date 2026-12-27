//! Changes other processes. Every call checks that the PID still means the same process.

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use procfs::process::Process;
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};

use crate::model::ProcessId;

pub fn send_signal(proc: &Path, id: ProcessId, number: i32) -> Result<()> {
    let signal = Signal::from_named_raw(number).context("unknown signal")?;
    let pid = Pid::from_raw(id.pid)
        .filter(|_| id.pid > 0)
        .context("invalid PID")?;
    // The descriptor stays bound to this process, even if the PID is reused later. So the
    // start time has to be compared after opening it.
    let process = match pidfd_open(pid, PidfdFlags::empty()) {
        Ok(process) => process,
        Err(Errno::SRCH) => bail!("the process has already ended"),
        Err(error) => return Err(error.into()),
    };
    let stat = Process::new_with_root(proc.join(id.pid.to_string())).and_then(|p| p.stat());
    let start_time = stat.ok().map(|stat| stat.starttime);
    ensure!(
        start_time == Some(id.start_time),
        "the process has already ended"
    );
    match pidfd_send_signal(&process, signal) {
        Ok(()) => Ok(()),
        Err(Errno::PERM) => bail!("not permitted, it belongs to another user"),
        Err(Errno::SRCH) => bail!("the process has already ended"),
        Err(error) => Err(error.into()),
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
}
