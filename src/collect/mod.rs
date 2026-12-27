//! Reads the system. Every collector runs in its own thread and sends finished samples.

mod cpu;
mod disk;
mod gpu;
mod memory;
mod mounts;
mod network;
mod process;
mod rate;
mod sensors;
#[cfg(test)]
mod testing;

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::mpsc::{SyncSender, TrySendError};
use std::thread;
use std::time::{Duration, Instant};

use crate::model::{Cpu, Disk, Filesystem, Gpu, Interface, Memory, Process, Sample, Sensors};
use rate::Now;

/// Where the system is read from. Tests point this at a directory with fixtures.
#[derive(Clone, Debug)]
pub struct Roots {
    pub proc: PathBuf,
    pub sys: PathBuf,
    pub etc: PathBuf,
}

impl Default for Roots {
    fn default() -> Self {
        Self {
            proc: "/proc".into(),
            sys: "/sys".into(),
            etc: "/etc".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    System,
    Processes,
    Sensors,
    Gpus,
    Filesystems,
}

/// What a collector sends to the app.
#[derive(Debug)]
pub enum Update {
    /// Arrives once per interval and drives the graphs.
    System {
        cpu: Sample<Cpu>,
        memory: Sample<Memory>,
        disks: Sample<Vec<Disk>>,
        network: Sample<Vec<Interface>>,
    },
    Processes(Sample<Vec<Process>>),
    Sensors(Sample<Sensors>),
    Gpus(Sample<Vec<Gpu>>),
    Filesystems(Sample<Vec<Filesystem>>),
    /// The collector crashed and will send nothing more.
    Failed(Source),
}

trait Collector {
    /// `None` ends the thread, because there is nothing to watch.
    fn collect(&mut self, now: Now) -> Option<Update>;
}

/// Starts all collectors. `wrap` turns an update into the message type of the main loop.
pub fn start<M: Send + 'static>(
    roots: &Roots,
    interval: Duration,
    sender: &SyncSender<M>,
    wrap: fn(Update) -> M,
) -> std::io::Result<()> {
    let slow = interval.max(Duration::from_secs(1));
    let start = Start {
        roots,
        sender,
        wrap,
    };
    start.thread(Source::System, interval, |roots| System::new(&roots))?;
    start.thread(Source::Processes, interval, |roots| {
        process::ProcessCollector::new(&roots)
    })?;
    start.thread(Source::Sensors, slow, |roots| {
        sensors::SensorCollector::new(&roots)
    })?;
    start.thread(Source::Gpus, interval, |roots| {
        gpu::GpuCollector::new(&roots)
    })?;
    start.thread(Source::Filesystems, Duration::from_secs(5), |roots| {
        mounts::MountCollector::new(&roots)
    })
}

struct Start<'a, M> {
    roots: &'a Roots,
    sender: &'a SyncSender<M>,
    wrap: fn(Update) -> M,
}

impl<M: Send + 'static> Start<'_, M> {
    fn thread<C: Collector + 'static>(
        &self,
        source: Source,
        interval: Duration,
        create: fn(Roots) -> C,
    ) -> std::io::Result<()> {
        let roots = self.roots.clone();
        let sender = self.sender.clone();
        let wrap = self.wrap;
        thread::Builder::new()
            .name(format!("{source:?}").to_lowercase())
            .spawn(move || {
                let run = || repeat(create(roots), interval, &sender, wrap);
                if catch_unwind(AssertUnwindSafe(run)).is_err() {
                    // The panic hook has already written the details to the log.
                    let _ = sender.send(wrap(Update::Failed(source)));
                }
            })?;
        Ok(())
    }
}

fn repeat<M>(
    mut collector: impl Collector,
    interval: Duration,
    sender: &SyncSender<M>,
    wrap: fn(Update) -> M,
) {
    let mut next = Instant::now();
    while let Some(update) = collector.collect(Now::read()) {
        // A full channel means that the UI is behind. The next sample is as good.
        if let Err(TrySendError::Disconnected(_)) = sender.try_send(wrap(update)) {
            return;
        }
        next += interval;
        let now = Instant::now();
        if next < now {
            next = now + interval;
        }
        thread::sleep(next - now);
    }
}

/// The cheap sources that belong together, read in one go.
struct System {
    cpu: cpu::CpuCollector,
    memory: memory::MemoryCollector,
    disks: disk::DiskCollector,
    network: network::NetworkCollector,
    clock: rate::RateClock,
}

impl System {
    fn new(roots: &Roots) -> Self {
        Self {
            cpu: cpu::CpuCollector::new(roots),
            memory: memory::MemoryCollector::new(roots),
            disks: disk::DiskCollector::new(roots),
            network: network::NetworkCollector::new(roots),
            clock: rate::RateClock::default(),
        }
    }
}

impl Collector for System {
    fn collect(&mut self, now: Now) -> Option<Update> {
        let seconds = self.clock.tick(now);
        let at = Instant::now();
        Some(Update::System {
            cpu: Sample::new(at, self.cpu.sample(seconds.is_some())),
            memory: Sample::new(at, self.memory.sample()),
            disks: Sample::new(at, self.disks.sample(seconds)),
            network: Sample::new(at, self.network.sample(seconds)),
        })
    }
}

fn read_text(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_owned())
}

fn read_number<T: FromStr>(path: impl AsRef<Path>) -> Option<T> {
    read_text(path)?.parse().ok()
}

/// Names of all entries in a directory, sorted. Empty if the directory is missing.
fn list(path: impl AsRef<Path>) -> Vec<String> {
    let Ok(entries) = fs::read_dir(path) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}
