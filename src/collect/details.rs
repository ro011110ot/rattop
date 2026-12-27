//! More about a single process. Too expensive to read for all of them.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use procfs::FromRead;
use procfs::process::Stat;

use super::process::clean;
use super::rate::{Now, RateClock, per_second};
use super::{Pace, list, read_text};
use crate::model::{ProcessDetails, ProcessId};

/// Enough for almost everything; the kernel allows megabytes.
const MAX_COMMAND: u64 = 128 * 1024;

/// The process whose details are wanted, shared between the UI and the collector.
#[derive(Clone, Debug, Default)]
pub struct Watched(Arc<(Mutex<Option<ProcessId>>, Condvar)>);

impl Watched {
    pub fn set(&self, id: Option<ProcessId>) {
        let mut target = self.lock();
        if *target != id {
            *target = id;
            self.0.1.notify_all();
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<ProcessId>> {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sleeps until there is a process to watch.
    fn wait(&self) -> ProcessId {
        let mut target = self.lock();
        loop {
            if let Some(id) = *target {
                return id;
            }
            let result = self.0.1.wait(target);
            target = result.unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Sleeps for the interval, or until another process is wanted.
    fn wait_for_change(&self, id: ProcessId, start: Instant, pace: &Pace) {
        let mut target = self.lock();
        while *target == Some(id) {
            let left = (start + pace.interval()).saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            // Wakes up now and then, because the interval can change.
            let result = self
                .0
                .1
                .wait_timeout(target, left.min(Duration::from_secs(1)));
            target = result.unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

/// Has its own thread: the kernel can let us wait for the memory map of a busy process.
/// Ends when `send` returns false.
pub fn watch(proc: &Path, pace: &Pace, watched: &Watched, send: impl Fn(ProcessDetails) -> bool) {
    let mut reader = DetailsReader::default();
    let mut clock = RateClock::default();
    loop {
        let id = watched.wait();
        let start = Instant::now();
        let path = proc.join(id.pid.to_string());
        let details = reader.read(&path, id, clock.tick(Now::read()));
        // Checked last, so that nothing can come from a new process with the same PID.
        if start_time(&path) == Some(id.start_time) && !send(details) {
            return;
        }
        watched.wait_for_change(id, start, pace);
    }
}

fn start_time(path: &Path) -> Option<u64> {
    let stat = fs::read(path.join("stat")).ok()?;
    Some(Stat::from_read(&*stat).ok()?.starttime)
}

#[derive(Default)]
pub struct DetailsReader {
    /// Bytes read and written at the last sample.
    last: Option<(ProcessId, u64, u64)>,
}

impl DetailsReader {
    /// `path` is `/proc/<pid>` and must still belong to `id`.
    pub fn read(&mut self, path: &Path, id: ProcessId, seconds: Option<f64>) -> ProcessDetails {
        let status = read_text(path.join("status")).unwrap_or_default();
        let kib = |text: &str, key: &str| {
            Some(
                field(text, key)?
                    .strip_suffix(" kB")?
                    .trim()
                    .parse::<u64>()
                    .ok()?
                    * 1024,
            )
        };
        let io = read_text(path.join("io"));
        let total = |key: &str| field(io.as_deref()?, key)?.parse::<u64>().ok();
        let (read, written) = (total("read_bytes"), total("write_bytes"));
        let last = self.last.take().filter(|(last, ..)| *last == id);
        let rate = |last: Option<u64>, now: Option<u64>| per_second(last, now?, seconds);
        let details = ProcessDetails {
            id,
            command: command(path),
            threads: field(&status, "Threads").and_then(|value| value.parse().ok()),
            swap: kib(&status, "VmSwap"),
            proportional: read_text(path.join("smaps_rollup")).and_then(|text| kib(&text, "Pss")),
            read_rate: rate(last.map(|last| last.1), read),
            write_rate: rate(last.map(|last| last.2), written),
            read_total: read,
            written_total: written,
            files: path
                .join("fd")
                .read_dir()
                .is_ok()
                .then(|| list(path.join("fd")).len()),
            executable: fs::read_link(path.join("exe"))
                .ok()
                .map(|path| clean(&path.to_string_lossy())),
            cgroup: read_text(path.join("cgroup")).and_then(|text| cgroup(&text)),
        };
        self.last = read.zip(written).map(|(read, written)| (id, read, written));
        details
    }
}

fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
        .map(str::trim)
}

fn command(path: &Path) -> String {
    let mut bytes = Vec::new();
    if let Ok(file) = File::open(path.join("cmdline")) {
        let _ = file.take(MAX_COMMAND).read_to_end(&mut bytes);
    }
    clean(&String::from_utf8_lossy(&bytes))
}

/// The path in the unified hierarchy, or else the first one that says anything.
fn cgroup(text: &str) -> Option<String> {
    let unified = text.lines().find_map(|line| line.strip_prefix("0::"));
    let first = || {
        let mut paths = text.lines().filter_map(|line| line.splitn(3, ':').nth(2));
        paths.find(|path| *path != "/")
    };
    unified.or_else(first).map(clean)
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    const ID: ProcessId = ProcessId {
        pid: 10,
        start_time: 1,
    };

    #[test]
    fn rates_and_missing_rights() {
        let tree = Tree::new();
        tree.file(
            "proc/10/status",
            "Name:\tx\nVmSwap:\t  12 kB\nThreads:\t4\n",
        )
        .file("proc/10/cmdline", "prog\0--long\0")
        .file("proc/10/cgroup", "0::/system.slice/x.service\n")
        .file("proc/10/io", "rchar: 9\nread_bytes: 1000\nwrite_bytes: 0\n");
        let path = tree.roots().proc.join("10");
        let mut reader = DetailsReader::default();
        assert_eq!(reader.read(&path, ID, Some(1.0)).read_rate, None);
        tree.file("proc/10/io", "read_bytes: 5000\nwrite_bytes: 200\n");
        let details = reader.read(&path, ID, Some(2.0));
        assert_eq!(
            (details.read_rate, details.write_rate),
            (Some(2000.0), Some(100.0))
        );
        assert_eq!((details.threads, details.swap), (Some(4), Some(12 * 1024)));
        assert_eq!(details.command, "prog --long");
        assert_eq!(details.cgroup.as_deref(), Some("/system.slice/x.service"));
        assert_eq!((details.files, details.proportional), (None, None));

        tree.remove("proc/10/io");
        let details = reader.read(&path, ID, Some(2.0));
        assert_eq!((details.read_total, details.read_rate), (None, None));
    }

    #[test]
    fn another_process_starts_without_a_rate() {
        let tree = Tree::new();
        tree.file("proc/10/io", "read_bytes: 1000\nwrite_bytes: 1000\n");
        let path = tree.roots().proc.join("10");
        let mut reader = DetailsReader::default();
        reader.read(&path, ID, None);
        let other = ProcessId {
            start_time: 2,
            ..ID
        };
        assert_eq!(reader.read(&path, other, Some(1.0)).read_rate, None);
    }

    #[test]
    fn only_the_wanted_process_is_sent() {
        // The tests run in a process that certainly exists.
        let proc = Path::new("/proc");
        let pid = std::process::id() as i32;
        let start_time = start_time(&proc.join(pid.to_string())).unwrap();
        let watched = Watched::default();
        watched.set(Some(ProcessId { pid, start_time }));
        let (sender, receiver) = std::sync::mpsc::channel();
        let (pace, other) = (Pace::new(Duration::from_millis(1)), watched.clone());
        std::thread::spawn(move || {
            watch(proc, &pace, &other, |details| sender.send(details).is_ok());
        });
        let limit = Duration::from_secs(20);
        assert_eq!(receiver.recv_timeout(limit).unwrap().id.pid, pid);
        // The same PID with another start time is another process.
        watched.set(Some(ProcessId { pid, start_time: 0 }));
        while receiver.recv_timeout(Duration::from_millis(200)).is_ok() {}
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn old_cgroup_hierarchies() {
        assert_eq!(
            cgroup("3:cpu:/\n2:pids:/lxc/101\n").as_deref(),
            Some("/lxc/101")
        );
        assert_eq!(cgroup(""), None);
    }
}
