use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use procfs::FromRead;
use procfs::process::Stat;

use super::cpu::uptime;
use super::rate::{Now, RateClock, delta};
use super::{Collector, Roots, Update, read_text};
use crate::model::{Process, ProcessId, Sample};

/// Some programs have command lines of several megabytes.
const MAX_COMMAND: u64 = 4096;

/// Owner and command line can change, but rarely do. They are read again every so many
/// rounds, for a part of the processes at a time.
const REFRESH_ROUNDS: u32 = 16;

struct Known {
    ticks: u64,
    name: Arc<str>,
    command: Arc<str>,
    user: Arc<str>,
}

pub struct ProcessCollector {
    proc: PathBuf,
    users: Users,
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
            known: HashMap::new(),
            clock: RateClock::default(),
            round: 0,
            buffer: Vec::with_capacity(4096),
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
        self.buffer.clear();
        File::open(path.join("stat"))
            .ok()?
            .read_to_end(&mut self.buffer)
            .ok()?;
        let stat = Stat::from_read(self.buffer.as_slice()).ok()?;
        let id = ProcessId {
            pid: stat.pid,
            start_time: stat.starttime,
        };
        let ticks = stat.utime + stat.stime;
        let name = clean(&stat.comm);
        let old = self.known.remove(&id);
        let cpu = old.as_ref().zip(seconds).and_then(|(old, seconds)| {
            let used = delta(old.ticks, ticks)? as f64 / self.ticks_per_second;
            Some(used / seconds * 100.0)
        });
        let refresh = self.round.wrapping_add(stat.pid.unsigned_abs()) % REFRESH_ROUNDS == 0;
        let known = match old {
            // After exec() the process has a new name and a new command line.
            Some(old) if *old.name == *name && !refresh => Known { ticks, ..old },
            _ => Known {
                ticks,
                name: name.into(),
                command: command_line(path).into(),
                user: self.users.name(fs::metadata(path).ok()?.uid()),
            },
        };
        let process = Process {
            id,
            parent: stat.ppid,
            name: Arc::clone(&known.name),
            command: Arc::clone(&known.command),
            user: Arc::clone(&known.user),
            state: stat.state,
            nice: stat.nice,
            cpu,
            cpu_time: ticks as f64 / self.ticks_per_second,
            age: None,
            memory: stat.rss * self.page_size,
        };
        Some((process, known))
    }
}

impl Collector for ProcessCollector {
    fn collect(&mut self, now: Now) -> Option<Update> {
        let processes = self.sample(now);
        Some(Update::Processes(Sample::new(Instant::now(), processes)))
    }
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
        let stat = format!(
            "{pid} ({name}) S 1 1 1 0 -1 0 0 0 0 0 {ticks} 0 0 0 20 -5 3 0 {start} 1000 7 \
             18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n"
        );
        tree.file(&format!("proc/{pid}/stat"), &stat).file(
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
