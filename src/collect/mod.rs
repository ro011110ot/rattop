//! Reads the system. Every collector runs in its own thread and sends finished samples.

mod battery;
mod cgroup;
mod containers;
mod cpu;
mod details;
mod disk;
mod gpu;
mod memory;
mod mounts;
mod network;
mod pace;
mod perf;
mod plugin;
mod power;
mod pressure;
mod process;
mod rate;
#[cfg(test)]
mod robustness;
mod sensors;
mod tcp;
#[cfg(test)]
mod testing;
mod throttle;

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::mpsc::{SyncSender, TrySendError};
use std::thread;
use std::time::{Duration, Instant};

use crate::model::{
    Battery, Cpu, Disk, Filesystem, Gpu, Interface, Memory, Plugin, Pressure, Process,
    ProcessDetails, Sample, Sensors, Snapshot, Tcp,
};
use rate::Now;

pub use containers::default_sockets;
pub use details::Watched;
pub use pace::Pace;
pub use plugin::{PluginCommand, Plugins};

/// Where the system is read from. Tests point this at a directory with fixtures.
#[derive(Clone, Debug)]
pub struct Roots {
    pub proc: PathBuf,
    pub sys: PathBuf,
    pub etc: PathBuf,
    /// Has the names of PCI devices.
    pub share: PathBuf,
    /// Docker and Podman are asked for the names of containers. Empty by default.
    pub sockets: Vec<PathBuf>,
    /// Programs of the user.
    pub plugins: Vec<PluginCommand>,
}

impl Default for Roots {
    fn default() -> Self {
        Self {
            proc: "/proc".into(),
            sys: "/sys".into(),
            etc: "/etc".into(),
            share: "/usr/share".into(),
            sockets: Vec::new(),
            plugins: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
        pressure: Sample<Pressure>,
        disks: Sample<Vec<Disk>>,
        network: Sample<Vec<Interface>>,
        tcp: Sample<Tcp>,
    },
    Processes(Sample<Vec<Process>>),
    /// More about the watched process.
    Details(Box<ProcessDetails>),
    Sensors {
        sensors: Sample<Sensors>,
        battery: Sample<Battery>,
    },
    Gpus(Sample<Vec<Gpu>>),
    Filesystems(Sample<Vec<Filesystem>>),
    Plugin(Plugin),
    /// The collector crashed and will send nothing more.
    Failed(Source),
}

impl Update {
    /// Puts the values into a snapshot. Details do not belong there.
    pub fn store(self, snapshot: &mut Snapshot) {
        match self {
            Self::System {
                cpu,
                memory,
                pressure,
                disks,
                network,
                tcp,
            } => {
                snapshot.cpu = cpu;
                snapshot.memory = memory;
                snapshot.pressure = pressure;
                snapshot.disks = disks;
                snapshot.network = network;
                snapshot.tcp = tcp;
            }
            Self::Processes(processes) => snapshot.set_processes(processes),
            Self::Details(_) => {}
            Self::Sensors { sensors, battery } => {
                snapshot.sensors = sensors;
                snapshot.battery = battery;
            }
            Self::Gpus(gpus) => snapshot.gpus = gpus,
            Self::Filesystems(filesystems) => snapshot.filesystems = filesystems,
            Self::Plugin(plugin) => snapshot.set_plugin(plugin),
            Self::Failed(source) => fail(snapshot, source),
        }
    }

    pub fn source(&self) -> Option<Source> {
        match self {
            Self::System { .. } => Some(Source::System),
            Self::Processes(_) => Some(Source::Processes),
            Self::Details(_) | Self::Plugin(_) => None,
            Self::Sensors { .. } => Some(Source::Sensors),
            Self::Gpus(_) => Some(Source::Gpus),
            Self::Filesystems(_) => Some(Source::Filesystems),
            Self::Failed(source) => Some(*source),
        }
    }
}

/// A crashed collector must not leave old values behind.
fn fail(snapshot: &mut Snapshot, source: Source) {
    match source {
        Source::System => {
            snapshot.cpu = Sample::Unavailable;
            snapshot.memory = Sample::Unavailable;
            snapshot.pressure = Sample::Unavailable;
            snapshot.disks = Sample::Unavailable;
            snapshot.network = Sample::Unavailable;
            snapshot.tcp = Sample::Unavailable;
            // They are checked with every sample of this source.
            snapshot.alarms = Vec::new();
        }
        Source::Processes => snapshot.processes = Sample::Unavailable,
        Source::Sensors => {
            snapshot.sensors = Sample::Unavailable;
            snapshot.battery = Sample::Unavailable;
        }
        Source::Gpus => snapshot.gpus = Sample::Unavailable,
        Source::Filesystems => snapshot.filesystems = Sample::Unavailable,
    }
}

trait Collector {
    /// `None` ends the thread, because there is nothing to watch.
    fn collect(&mut self, now: Now) -> Option<Update>;
}

/// Starts all collectors. `wrap` turns an update into the message type of the main loop.
/// The plugins end when the result is dropped.
pub fn start<M: Send + 'static>(
    roots: &Roots,
    pace: &Pace,
    watched: &Watched,
    sender: &SyncSender<M>,
    wrap: fn(Update) -> M,
) -> std::io::Result<Plugins> {
    let normal = |interval| interval;
    let slow = |interval: Duration| interval.max(Duration::from_secs(1));
    let start = Start {
        roots,
        pace,
        sender,
        wrap,
    };
    start.thread(Source::System, normal, |roots| System::new(&roots))?;
    start.thread(Source::Processes, normal, |roots| {
        process::ProcessCollector::new(&roots)
    })?;
    start.thread(Source::Sensors, slow, |roots| {
        sensors::SensorCollector::new(&roots)
    })?;
    start.thread(Source::Gpus, normal, |roots| gpu::GpuCollector::new(&roots))?;
    start.thread(
        Source::Filesystems,
        |_| Duration::from_secs(5),
        |roots| mounts::MountCollector::new(&roots),
    )?;
    let to_plugins = sender.clone();
    // They wait if the UI is behind, because some have news only once in a while.
    let plugins = plugin::start(&roots.plugins, move |plugin| {
        to_plugins.send(wrap(Update::Plugin(plugin))).is_ok()
    })?;
    let (proc, pace) = (roots.proc.clone(), pace.clone());
    let (watched, sender) = (watched.clone(), sender.clone());
    let send = move |details| {
        let result = sender.try_send(wrap(Update::Details(Box::new(details))));
        !matches!(result, Err(TrySendError::Disconnected(_)))
    };
    thread::Builder::new()
        .name("details".into())
        .spawn(move || details::watch(&proc, &pace, &watched, send))?;
    Ok(plugins)
}

struct Start<'a, M> {
    roots: &'a Roots,
    pace: &'a Pace,
    sender: &'a SyncSender<M>,
    wrap: fn(Update) -> M,
}

impl<M: Send + 'static> Start<'_, M> {
    fn thread<C: Collector + 'static>(
        &self,
        source: Source,
        limit: fn(Duration) -> Duration,
        create: impl FnOnce(Roots) -> C + Send + 'static,
    ) -> std::io::Result<()> {
        let roots = self.roots.clone();
        let pace = self.pace.clone();
        let sender = self.sender.clone();
        let wrap = self.wrap;
        thread::Builder::new()
            .name(format!("{source:?}").to_lowercase())
            .spawn(move || {
                let run = || repeat(create(roots), &pace, limit, &sender, wrap);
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
    pace: &Pace,
    limit: fn(Duration) -> Duration,
    sender: &SyncSender<M>,
    wrap: fn(Update) -> M,
) {
    // Counted from start to start, so that slow work does not stretch the interval.
    let mut start = Instant::now();
    while let Some(update) = collector.collect(Now::read()) {
        // A full channel means that the UI is behind. The next sample is as good.
        if let Err(TrySendError::Disconnected(_)) = sender.try_send(wrap(update)) {
            return;
        }
        pace.wait(start, limit);
        start = Instant::now();
    }
}

/// The cheap sources that belong together, read in one go.
struct System {
    cpu: cpu::CpuCollector,
    memory: memory::MemoryCollector,
    pressure: pressure::PressureCollector,
    disks: disk::DiskCollector,
    network: network::NetworkCollector,
    tcp: tcp::TcpCollector,
    power: power::PowerCollector,
    clock: rate::RateClock,
}

impl System {
    fn new(roots: &Roots) -> Self {
        Self {
            cpu: cpu::CpuCollector::new(roots),
            memory: memory::MemoryCollector::new(roots),
            pressure: pressure::PressureCollector::new(roots),
            disks: disk::DiskCollector::new(roots),
            network: network::NetworkCollector::new(roots),
            tcp: tcp::TcpCollector::new(roots),
            power: power::PowerCollector::new(roots),
            clock: rate::RateClock::default(),
        }
    }
}

impl Collector for System {
    fn collect(&mut self, now: Now) -> Option<Update> {
        let seconds = self.clock.tick(now);
        let at = Instant::now();
        let watts = self.power.sample(seconds);
        let cpu = self.cpu.sample(seconds.is_some());
        Some(Update::System {
            cpu: Sample::new(at, cpu.map(|cpu| Cpu { watts, ..cpu })),
            memory: Sample::new(at, self.memory.sample()),
            pressure: Sample::new(at, self.pressure.sample(seconds)),
            disks: Sample::new(at, self.disks.sample(seconds)),
            network: Sample::new(at, self.network.sample(seconds)),
            tcp: Sample::new(at, self.tcp.sample(seconds)),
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
