use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use procfs::FromRead;
use procfs::process::Stat;

use super::containers::Names;
use super::cpu::uptime;
use super::rate::{Now, RateClock, delta, per_second};
use super::{Collector, Roots, Update, cgroup, read_text};
use crate::model::{Group, GroupKind, Process, ProcessId, Sample};

/// Some programs have command lines of several megabytes.
const MAX_COMMAND: u64 = 4096;

/// Owner and command line can change, but rarely do. They are read again every so many
/// rounds, for a part of the processes at a time.
const REFRESH_ROUNDS: u32 = 16;

struct Known {
    ticks: u64,
    /// Bytes read and written. `None` if we may not know.
    io: Option<u64>,
    name: Arc<str>,
    command: Arc<str>,
    user: Arc<str>,
    group: Arc<Group>,
}

impl Known {
    fn is_container(&self) -> bool {
        matches!(self.group.kind, GroupKind::Docker | GroupKind::Podman)
    }
}

pub struct ProcessCollector {
    proc: PathBuf,
    users: Users,
    containers: Names,
    /// Those of this round.
    names: Arc<HashMap<String, String>>,
    names_changed: bool,
    known: HashMap<ProcessId, Known>,
    clock: RateClock,
    round: u32,
    buffer: Vec<u8>,
    ticks_per_second: f64,
    page_size: u64,
    roots: Roots,
}

impl ProcessCollector {
    pub fn new(roots: &Roots) -> Self {
        Self {
            roots: roots.clone(),
            proc: roots.proc.clone(),
            users: Users::new(roots),
            containers: Names::start(&roots.sockets),
            names: Arc::default(),
            names_changed: false,
            known: HashMap::new(),
            clock: RateClock::default(),
            round: 0,
            buffer: vec![0; 4096],
            ticks_per_second: rustix::param::clock_ticks_per_second() as f64,
            page_size: rustix::param::page_size() as u64,
        }
    }

    fn sample(&mut self, now: Now) -> Option<Vec<Process>> {
        let entries = match fs::read_dir(&self.proc) {
            Ok(entries) => entries,
            Err(error) => {
                tracing::warn!(%error, "cannot list processes");
                return None;
            }
        };
        let seconds = self.clock.tick(now);
        let uptime = uptime(&self.roots);
        self.round = self.round.wrapping_add(1);
        self.users.next_round();
        let names = self.containers.get();
        self.names_changed = !Arc::ptr_eq(&names, &self.names);
        self.names = names;
        let mut known = HashMap::with_capacity(self.known.len());
        let mut processes = Vec::with_capacity(self.known.len());
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.as_encoded_bytes().iter().all(u8::is_ascii_digit) {
                continue;
            }
            // Processes that end while we read them are simply left out.
            let path = entry.path();
            if let Some((mut process, state)) = self.read(&path, seconds) {
                let start = process.id.start_time as f64 / self.ticks_per_second;
                process.age = uptime.map(|uptime| (uptime - start).max(0.0));
                known.insert(process.id, state);
                processes.push(process);
            }
        }
        self.known = known;
        Some(processes)
    }

    fn read(&mut self, path: &Path, seconds: Option<f64>) -> Option<(Process, Known)> {
        let stat = Stat::from_read(self.read_once(&path.join("stat"))?).ok()?;
        let id = ProcessId {
            pid: stat.pid,
            start_time: stat.starttime,
        };
        let ticks = stat.utime.saturating_add(stat.stime);
        let name = clean(&stat.comm);
        let old = self.known.remove(&id);
        let cpu = old.as_ref().zip(seconds).and_then(|(old, seconds)| {
            let used = delta(old.ticks, ticks)? as f64 / self.ticks_per_second;
            Some(used / seconds * 100.0)
        });
        let refresh = self.round.wrapping_add(stat.pid.unsigned_abs()) % REFRESH_ROUNDS == 0
            || self.names_changed && old.as_ref().is_some_and(Known::is_container);
        let io_before = old.as_ref().and_then(|old| old.io);
        // Most files belong to other users, so they are tried only now and then.
        let io = if old.is_none() || refresh || io_before.is_some() {
            self.io_total(path)
        } else {
            None
        };
        let known = match old {
            // After exec() the process has a new name and a new command line.
            Some(old) if *old.name == *name && !refresh => Known { ticks, io, ..old },
            old => Known {
                ticks,
                io,
                name: shared(old.as_ref().map(|old| &old.name), name),
                command: shared(old.as_ref().map(|old| &old.command), command_line(path)),
                user: self.users.name(fs::metadata(path).ok()?.uid()),
                group: {
                    let new = self.group(path, stat.pid, stat.ppid);
                    match old {
                        Some(old) if *old.group == new => old.group,
                        _ => new.into(),
                    }
                },
            },
        };
        let process = Process {
            id,
            parent: stat.ppid,
            name: Arc::clone(&known.name),
            command: Arc::clone(&known.command),
            user: Arc::clone(&known.user),
            group: Arc::clone(&known.group),
            state: stat.state,
            nice: stat.nice,
            cpu,
            cpu_time: ticks as f64 / self.ticks_per_second,
            age: None,
            memory: stat.rss.saturating_mul(self.page_size),
            io: io.and_then(|io| per_second(io_before, io, seconds)),
            gpu: None,
        };
        Some((process, known))
    }

    fn group(&self, path: &Path, pid: i32, parent: i32) -> Group {
        let mut group = group(path, pid, parent);
        if matches!(group.kind, GroupKind::Docker | GroupKind::Podman)
            && let Some(name) = self.names.get(&group.name)
        {
            group.name.clone_from(name);
        }
        group
    }

    /// These files come from the kernel in one piece and are far smaller than the buffer.
    /// `read_to_end` would need three more system calls for each of them.
    fn read_once(&mut self, path: &Path) -> Option<&[u8]> {
        let length = File::open(path).ok()?.read(&mut self.buffer).ok()?;
        self.buffer.get(..length)
    }

    /// Only what reached a disk, not what came from the cache.
    fn io_total(&mut self, path: &Path) -> Option<u64> {
        let text = std::str::from_utf8(self.read_once(&path.join("io"))?).ok()?;
        let value = |key: &str| {
            let line = text.lines().find_map(|line| line.strip_prefix(key))?;
            line.trim().parse::<u64>().ok()
        };
        value("read_bytes:")?.checked_add(value("write_bytes:")?)
    }
}

impl Collector for ProcessCollector {
    fn collect(&mut self, now: Now) -> Option<Update> {
        let processes = self.sample(now);
        Some(Update::Processes(Sample::new(Instant::now(), processes)))
    }
}

/// Keeps the old copy if nothing has changed. The recorded snapshots share it.
fn shared(old: Option<&Arc<str>>, new: String) -> Arc<str> {
    match old {
        Some(old) if **old == *new => Arc::clone(old),
        _ => new.into(),
    }
}

fn group(path: &Path, pid: i32, parent: i32) -> Group {
    // kthreadd and its children have no cgroup of their own.
    if pid == 2 || parent == 2 {
        return Group {
            kind: GroupKind::Kernel,
            name: "kernel".into(),
        };
    }
    let text = read_text(path.join("cgroup")).unwrap_or_default();
    cgroup::group(cgroup::path(&text).unwrap_or_default())
}

/// PID and start time of the process in `/proc/<pid>`.
pub fn read_id(path: &Path) -> Option<ProcessId> {
    let stat = fs::read(path.join("stat")).ok()?;
    let stat = Stat::from_read(stat.as_slice()).ok()?;
    Some(ProcessId {
        pid: stat.pid,
        start_time: stat.starttime,
    })
}

/// Empty for kernel threads.
fn command_line(process: &Path) -> String {
    let mut bytes = Vec::new();
    if let Ok(file) = File::open(process.join("cmdline")) {
        let _ = file.take(MAX_COMMAND).read_to_end(&mut bytes);
    }
    clean(&String::from_utf8_lossy(&bytes))
}

/// A process chooses its own name, so it must not reach the terminal as an escape code.
pub fn clean(text: &str) -> String {
    let text = text.replace(char::is_control, " ");
    text.trim_end().to_owned()
}

struct Users {
    path: PathBuf,
    names: HashMap<u32, Arc<str>>,
    /// Rounds until the file may be read again for an unknown user.
    wait: u32,
}

impl Users {
    fn new(roots: &Roots) -> Self {
        let mut users = Self {
            path: roots.etc.join("passwd"),
            names: HashMap::new(),
            wait: 0,
        };
        users.load();
        users
    }

    fn load(&mut self) {
        let text = read_text(&self.path).unwrap_or_default();
        for line in text.lines() {
            let mut fields = line.split(':');
            if let (Some(name), Some(Ok(id))) = (fields.next(), fields.nth(1).map(str::parse)) {
                self.names.insert(id, clean(name).into());
            }
        }
    }

    fn next_round(&mut self) {
        self.wait = self.wait.saturating_sub(1);
    }

    fn name(&mut self, id: u32) -> Arc<str> {
        if !self.names.contains_key(&id) && self.wait == 0 {
            self.load();
            self.wait = 60;
        }
        // Users of containers and directory services are not in the file.
        let name = self
            .names
            .entry(id)
            .or_insert_with(|| id.to_string().into());
        Arc::clone(name)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::testing::Tree;
    use super::*;

    fn at(seconds: u64) -> Now {
        let time = Duration::from_secs(seconds);
        Now {
            monotonic: time,
            boot: time,
        }
    }

    fn process(tree: &Tree, pid: i32, name: &str, ticks: u64, start: u64) {
        tree.stat(pid, name, ticks, start).file(
            &format!("proc/{pid}/cmdline"),
            &format!("/bin/{name}\0--flag\0"),
        );
    }

    #[test]
    fn cpu_usage_and_details() {
        let tree = Tree::new();
        process(&tree, 10, "web (x) server", 100, 5);
        let mut collector = ProcessCollector::new(&tree.roots());
        assert_eq!(collector.sample(at(1)).unwrap()[0].cpu, None);
        let second = collector.ticks_per_second as u64;
        process(&tree, 10, "web (x) server", 100 + second, 5);
        let sample = collector.sample(at(3)).unwrap();
        assert_eq!(sample[0].cpu, Some(50.0));
        assert_eq!(&*sample[0].name, "web (x) server");
        assert_eq!(&*sample[0].command, "/bin/web (x) server --flag");
        assert_eq!(sample[0].memory, 7 * collector.page_size);
        assert_eq!(sample[0].nice, -5);
    }

    #[test]
    fn disk_rate_only_where_it_can_be_read() {
        let tree = Tree::new();
        process(&tree, 10, "own", 1, 5);
        process(&tree, 11, "other", 1, 5);
        let io = |bytes: u64| format!("rchar: 9\nread_bytes: {bytes}\nwrite_bytes: 50\n");
        tree.file("proc/10/io", &io(100));
        let mut collector = ProcessCollector::new(&tree.roots());
        collector.sample(at(1));
        tree.file("proc/10/io", &io(4100));
        let sample = collector.sample(at(3)).unwrap();
        let rate = |pid| sample.iter().find(|p| p.id.pid == pid).unwrap().io;
        assert_eq!((rate(10), rate(11)), (Some(2000.0), None));
    }

    #[test]
    fn unchanged_text_is_stored_once() {
        let tree = Tree::new();
        process(&tree, 10, "a", 1, 5);
        let mut collector = ProcessCollector::new(&tree.roots());
        let first = collector.sample(at(1)).unwrap().remove(0);
        for second in 2..2 + u64::from(REFRESH_ROUNDS) {
            let next = collector.sample(at(second)).unwrap().remove(0);
            assert!(Arc::ptr_eq(&first.command, &next.command));
            assert!(Arc::ptr_eq(&first.name, &next.name));
            assert!(Arc::ptr_eq(&first.group, &next.group));
        }
    }

    #[test]
    fn containers_get_their_name_later() {
        let tree = Tree::new();
        let id = "0123456789abcdef".repeat(4);
        process(&tree, 10, "nginx", 1, 5);
        process(&tree, 11, "other", 1, 5);
        let path = format!("0::/system.slice/docker-{id}.scope\n");
        tree.file("proc/10/cgroup", &path);
        let mut collector = ProcessCollector::new(&tree.roots());
        let mut name = |second| {
            let sample = collector.sample(at(second)).unwrap();
            let process = sample.iter().find(|p| p.id.pid == 10).unwrap();
            let name = process.group.name.clone();
            let names = HashMap::from([("0123456789ab".into(), "web".into())]);
            collector.containers = Names::fixed(names);
            name
        };
        assert_eq!(name(1), "0123456789ab");
        assert_eq!(name(2), "web");
    }

    #[test]
    fn age_since_the_start() {
        let tree = Tree::new();
        process(&tree, 10, "a", 1, 500);
        tree.file("proc/uptime", "65.0 10.0\n");
        let mut collector = ProcessCollector::new(&tree.roots());
        let sample = collector.sample(at(1)).unwrap();
        let started = 500.0 / collector.ticks_per_second;
        assert_eq!(sample[0].age, Some(65.0 - started));
    }

    #[test]
    fn reused_pid_is_a_new_process() {
        let tree = Tree::new();
        process(&tree, 10, "old", 100, 5);
        let mut collector = ProcessCollector::new(&tree.roots());
        collector.sample(at(1));
        process(&tree, 10, "new", 900, 80);
        let sample = collector.sample(at(2)).unwrap();
        assert_eq!((sample[0].cpu, &*sample[0].name), (None, "new"));
        assert_eq!(collector.known.len(), 1);
    }

    #[test]
    fn exec_updates_name_and_command() {
        let tree = Tree::new();
        process(&tree, 10, "sh", 100, 5);
        let mut collector = ProcessCollector::new(&tree.roots());
        collector.sample(at(1));
        process(&tree, 10, "make", 100, 5);
        let sample = collector.sample(at(2)).unwrap();
        assert_eq!(&*sample[0].command, "/bin/make --flag");
        assert_eq!(sample[0].cpu, Some(0.0), "still the same process");
    }

    #[test]
    fn broken_and_vanished_processes_are_skipped() {
        let tree = Tree::new();
        process(&tree, 10, "ok", 1, 1);
        tree.file("proc/11/stat", "11 (cut")
            .file("proc/12/cmdline", "x");
        tree.file("proc/meminfo", "");
        let sample = ProcessCollector::new(&tree.roots()).sample(at(1)).unwrap();
        assert_eq!(sample.len(), 1);
    }

    #[test]
    fn names_cannot_contain_escape_codes() {
        assert_eq!(clean("a\u{1b}[31mb\nc\0"), "a [31mb c");
    }

    #[test]
    fn users_from_passwd() {
        let tree = Tree::new();
        tree.file("etc/passwd", "root:x:0:0::/root:/bin/sh\nbroken\n");
        let mut users = Users::new(&tree.roots());
        assert_eq!(&*users.name(0), "root");
        assert_eq!(&*users.name(100_000), "100000");
    }
}
