//! Plain data. Everything that can be missing is an `Option`; nothing here does I/O.

mod plugin;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use serde::Deserialize;

pub use plugin::{Plugin, PluginReport, PluginRow, PluginState};

/// The panels in the order of their keys 1 to 7.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Panel {
    Cpu,
    Memory,
    Disks,
    Network,
    Gpu,
    Processes,
    /// All of them together.
    Plugins,
}

impl Panel {
    pub const ALL: [Self; 7] = [
        Self::Cpu,
        Self::Memory,
        Self::Disks,
        Self::Network,
        Self::Gpu,
        Self::Processes,
        Self::Plugins,
    ];
}

/// One part of a snapshot. Parts are collected by different threads, so each has its age.
#[derive(Debug)]
pub enum Sample<T> {
    /// Nothing has arrived yet.
    Pending,
    Ready {
        at: Instant,
        data: Arc<T>,
    },
    /// The source does not exist or its collector failed.
    Unavailable,
}

impl<T> Clone for Sample<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Pending => Self::Pending,
            Self::Ready { at, data } => Self::Ready {
                at: *at,
                data: Arc::clone(data),
            },
            Self::Unavailable => Self::Unavailable,
        }
    }
}

impl<T> Sample<T> {
    pub fn new(at: Instant, data: Option<T>) -> Self {
        match data {
            Some(data) => Self::Ready {
                at,
                data: Arc::new(data),
            },
            None => Self::Unavailable,
        }
    }

    pub fn get(&self) -> Option<&T> {
        match self {
            Self::Ready { data, .. } => Some(data),
            _ => None,
        }
    }

    pub fn at(&self) -> Option<Instant> {
        match self {
            Self::Ready { at, .. } => Some(*at),
            _ => None,
        }
    }
}

/// The state of the whole system at one moment. Cloning is cheap.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub cpu: Sample<Cpu>,
    pub memory: Sample<Memory>,
    pub pressure: Sample<Pressure>,
    pub disks: Sample<Vec<Disk>>,
    pub filesystems: Sample<Vec<Filesystem>>,
    pub network: Sample<Vec<Interface>>,
    pub tcp: Sample<Tcp>,
    pub sensors: Sample<Sensors>,
    pub battery: Sample<Battery>,
    pub gpus: Sample<Vec<Gpu>>,
    pub processes: Sample<Vec<Process>>,
    /// In the order of the config.
    pub plugins: Vec<Plugin>,
    /// The list of a recorded snapshot is shorter than that.
    pub process_count: Option<usize>,
    /// Those that were on at this moment.
    pub alarms: Vec<Alarm>,
}

impl Snapshot {
    /// Takes over a new process list and adds what the GPU collector knows about it.
    pub fn set_processes(&mut self, mut processes: Sample<Vec<Process>>) {
        let gpus = self.gpus.get().map_or(&[][..], Vec::as_slice);
        let mut usage: HashMap<ProcessId, f64> = HashMap::new();
        for (id, percent) in gpus.iter().flat_map(|gpu| &gpu.processes) {
            let highest = usage.entry(*id).or_default();
            *highest = highest.max(*percent);
        }
        if let Sample::Ready { data, .. } = &mut processes
            && let Some(list) = Arc::get_mut(data)
        {
            for process in list {
                process.gpu = usage.get(&process.id).copied();
            }
        }
        self.process_count = processes.get().map(Vec::len);
        self.processes = processes;
    }

    pub fn set_plugin(&mut self, new: Plugin) {
        match self
            .plugins
            .binary_search_by_key(&new.index, |old| old.index)
        {
            Ok(place) => self.plugins[place] = new,
            Err(place) => self.plugins.insert(place, new),
        }
    }

    /// Whether any graphics card tells which process uses it.
    pub fn has_gpu_processes(&self) -> bool {
        let gpus = self.gpus.get().map_or(&[][..], Vec::as_slice);
        gpus.iter().any(|gpu| !gpu.processes.is_empty())
    }
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            cpu: Sample::Pending,
            memory: Sample::Pending,
            pressure: Sample::Pending,
            disks: Sample::Pending,
            filesystems: Sample::Pending,
            network: Sample::Pending,
            tcp: Sample::Pending,
            sensors: Sample::Pending,
            battery: Sample::Pending,
            gpus: Sample::Pending,
            processes: Sample::Pending,
            plugins: Vec::new(),
            process_count: None,
            alarms: Vec::new(),
        }
    }
}

/// What an alarm can watch. The names are those of the config file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlarmMetric {
    Cpu,
    Memory,
    Swap,
    Temperature,
    Gpu,
    DiskSpace,
    PressureCpu,
    PressureMemory,
    PressureIo,
    Battery,
}

impl AlarmMetric {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "memory",
            Self::Swap => "swap",
            Self::Temperature => "temperature",
            Self::Gpu => "GPU",
            Self::DiskSpace => "disk",
            Self::PressureCpu => "CPU stall",
            Self::PressureMemory => "memory stall",
            Self::PressureIo => "disk stall",
            Self::Battery => "battery",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::Temperature => "°C",
            _ => "%",
        }
    }

    /// A battery is a problem when it is low.
    pub fn counts_down(self) -> bool {
        self == Self::Battery
    }

    pub fn panel(self) -> Option<Panel> {
        match self {
            Self::Cpu | Self::Temperature | Self::PressureCpu => Some(Panel::Cpu),
            Self::Memory | Self::Swap | Self::PressureMemory => Some(Panel::Memory),
            Self::DiskSpace | Self::PressureIo => Some(Panel::Disks),
            Self::Gpu => Some(Panel::Gpu),
            Self::Battery => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Alarm {
    pub metric: AlarmMetric,
    /// Mount point or graphics card.
    pub name: Option<Arc<str>>,
    pub value: f64,
    /// When the limit was exceeded, which is before the alarm began.
    pub since: Instant,
}

impl Alarm {
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// `CPU 97%` or `disk /home 96%`
    pub fn text(&self) -> String {
        let label = self.metric.label();
        let name = self.name().map_or(String::new(), |name| format!(" {name}"));
        format!("{label}{name} {:.0}{}", self.value, self.metric.unit())
    }

    pub fn is_same(&self, other: &Self) -> bool {
        (self.metric, &self.name) == (other.metric, &other.name)
    }
}

/// Past snapshots, oldest first. Graphs are derived from it, so a panel can be drawn for
/// any moment by passing a shorter history.
#[derive(Clone, Debug)]
pub struct History {
    entries: VecDeque<Snapshot>,
    capacity: usize,
}

impl History {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: VecDeque::with_capacity(capacity),
            capacity: capacity.max(1),
        }
    }

    /// Stores a snapshot without its process list, which would need most of the memory.
    pub fn push(&mut self, snapshot: &Snapshot) {
        if self.entries.len() == self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(Snapshot {
            processes: Sample::Pending,
            ..snapshot.clone()
        });
    }

    /// Newest first.
    pub fn newest(&self) -> impl Iterator<Item = &Snapshot> {
        self.entries.iter().rev()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cpu {
    pub name: Option<Arc<str>>,
    /// Percent, like every other usage value.
    pub usage: Option<f64>,
    pub shares: Option<CpuShares>,
    pub cores: Vec<Core>,
    /// Average over all cores.
    pub mhz: Option<u32>,
    pub load: Option<[f32; 3]>,
    /// All packages together.
    pub watts: Option<f64>,
    /// Seconds since boot.
    pub uptime: Option<f64>,
    pub throttle: Option<Throttle>,
    pub governor: Option<Governor>,
}

/// How often the CPU became slower because of heat, since boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Throttle {
    /// Sum of all cores.
    pub core: u64,
    pub package: u64,
}

impl Throttle {
    /// Both sensors often react to the same heat, so the sum would be too high.
    pub fn since(self, old: Self) -> u64 {
        let core = self.core.saturating_sub(old.core);
        core.max(self.package.saturating_sub(old.package))
    }
}

/// How the kernel chooses the clock of the CPU.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Governor {
    pub name: Arc<str>,
    /// What the CPU should prefer when it chooses the clock on its own.
    pub preference: Option<Arc<str>>,
}

impl Governor {
    pub fn text(&self) -> String {
        match &self.preference {
            Some(preference) => format!("{}/{preference}", self.name),
            None => self.name.to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CpuShares {
    pub user: f64,
    pub system: f64,
    pub iowait: f64,
    pub steal: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Core {
    /// Logical CPU number of the kernel.
    pub id: usize,
    pub usage: Option<f64>,
    pub mhz: Option<u32>,
    pub location: Option<CoreLocation>,
}

/// Physical position, used to find the temperature sensor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CoreLocation {
    pub package: u32,
    pub core: u32,
}

/// Bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub available: Option<u64>,
    pub cached: Option<u64>,
    pub swap_total: u64,
    pub swap_free: u64,
    pub zram: Option<Zram>,
    /// ZFS cache. The kernel counts it as used.
    pub arc: Option<u64>,
}

impl Memory {
    pub fn used(&self) -> Option<u64> {
        Some(self.total.saturating_sub(self.available?))
    }

    pub fn used_percent(&self) -> Option<f64> {
        percent(self.used()?, self.total)
    }

    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }

    pub fn swap_percent(&self) -> Option<f64> {
        percent(self.swap_used(), self.swap_total)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Zram {
    pub original: u64,
    pub stored: u64,
}

/// How much of the time tasks had to wait for a resource. A busy resource alone is no
/// problem, waiting is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pressure {
    pub cpu: Stall,
    pub memory: Stall,
    pub io: Stall,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stall {
    /// At least one task was waiting.
    pub some: Option<f64>,
    /// All tasks were waiting at the same time.
    pub full: Option<f64>,
}

/// A whole block device. Rates are bytes per second.
#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    pub name: Arc<str>,
    pub read: Option<f64>,
    pub write: Option<f64>,
    /// Share of time with at least one request in flight.
    pub busy: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Filesystem {
    /// Name of the disk, ZFS pool or server this file system belongs to.
    pub disk: Arc<str>,
    pub mount: String,
    /// Further mounts of the same device, such as Btrfs subvolumes.
    pub more_mounts: usize,
    pub usage: Option<Usage>,
    /// The file system does not answer; `usage` is an old value.
    pub stalled: bool,
}

/// Bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Usage {
    pub total: u64,
    pub used: u64,
    /// Available to normal users.
    pub available: u64,
}

impl Usage {
    /// Like `df`: space reserved for root does not count as available.
    pub fn percent(&self) -> Option<f64> {
        percent(self.used, self.used + self.available)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Interface {
    pub name: Arc<str>,
    pub physical: bool,
    pub up: bool,
    /// Bytes per second.
    pub link_speed: Option<f64>,
    pub down: Option<f64>,
    pub up_rate: Option<f64>,
}

/// All TCP connections of the system together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tcp {
    /// Percent of the segments of the last seconds that were sent again. `None` with little
    /// traffic.
    pub retransmitted: Option<f64>,
    pub connections: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sensors {
    pub package: Option<Temperature>,
    pub cores: HashMap<CoreLocation, Temperature>,
    pub fans: Vec<Fan>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fan {
    /// Empty if the driver gives no name.
    pub name: String,
    pub rpm: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: Option<f64>,
    pub state: BatteryState,
    pub watts: Option<f64>,
    /// Until empty or full.
    pub seconds: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryState {
    Discharging,
    Charging,
    /// Full, or held at a charge limit.
    Idle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Temperature {
    pub celsius: f64,
    pub critical: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuSource {
    /// All engines, through the performance counters of the kernel.
    Pmu,
    /// Only processes of the current user, through `fdinfo`.
    OwnProcesses,
    Sysfs,
    #[cfg_attr(not(feature = "nvidia"), allow(dead_code))]
    Nvml,
}

impl GpuSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pmu => "i915 PMU",
            Self::OwnProcesses => "fdinfo, own processes",
            Self::Sysfs => "sysfs",
            Self::Nvml => "NVML",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    pub name: Arc<str>,
    pub source: GpuSource,
    /// Usage of the busiest engine.
    pub usage: Option<f64>,
    pub engines: Vec<Engine>,
    pub mhz: Option<u32>,
    pub max_mhz: Option<u32>,
    pub temperature: Option<Temperature>,
    pub watts: Option<f64>,
    /// Dedicated memory, used and total. Integrated GPUs have none.
    pub memory: Option<(u64, u64)>,
    /// Usage per process, as far as it can be read.
    pub processes: Vec<(ProcessId, f64)>,
    pub hint: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Engine {
    pub name: Arc<str>,
    pub usage: Option<f64>,
}

/// A PID alone can be reused; together with the start time it is unique.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcessId {
    pub pid: i32,
    /// Clock ticks since boot.
    pub start_time: u64,
}

/// What a process belongs to, according to its cgroup.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Group {
    pub kind: GroupKind,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GroupKind {
    Vm,
    Lxc,
    Docker,
    Podman,
    /// Another container runtime.
    Container,
    Service,
    App,
    Session,
    Kernel,
    Other,
}

impl GroupKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Vm => "vm",
            Self::Lxc => "lxc",
            Self::Docker => "docker",
            Self::Podman => "podman",
            Self::Container => "container",
            Self::Service => "service",
            Self::App => "app",
            Self::Session => "session",
            Self::Kernel => "kernel",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub id: ProcessId,
    pub parent: i32,
    pub name: Arc<str>,
    pub command: Arc<str>,
    pub user: Arc<str>,
    pub group: Arc<Group>,
    pub state: char,
    pub nice: i64,
    /// Percent of one core.
    pub cpu: Option<f64>,
    /// Seconds.
    pub cpu_time: f64,
    /// Seconds since it was started.
    pub age: Option<f64>,
    pub memory: u64,
    /// Bytes per second from and to disks. `None` without the rights to read it.
    pub io: Option<f64>,
    /// Percent of the busiest GPU engine. `None` if the process is not known to use one.
    pub gpu: Option<f64>,
}

/// Values of a single process that are read only on demand. Bytes and bytes per second.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessDetails {
    pub id: ProcessId,
    /// Complete, unlike in the process list.
    pub command: String,
    pub threads: Option<u32>,
    pub swap: Option<u64>,
    /// Memory with shared pages divided among their users.
    pub proportional: Option<u64>,
    pub read_rate: Option<f64>,
    pub write_rate: Option<f64>,
    pub read_total: Option<u64>,
    pub written_total: Option<u64>,
    pub files: Option<usize>,
    pub executable: Option<String>,
    pub cgroup: Option<String>,
}

/// How the kernel orders the disk requests of a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IoPriority {
    /// Follows the nice value.
    Automatic,
    /// 0 is the highest.
    Realtime(u8),
    BestEffort(u8),
    Idle,
}

impl IoPriority {
    /// What can be chosen. Realtime needs root and can block all others, so it is only
    /// shown if something else has set it.
    pub const CHOICES: [Self; 10] = [
        Self::Automatic,
        Self::BestEffort(0),
        Self::BestEffort(1),
        Self::BestEffort(2),
        Self::BestEffort(3),
        Self::BestEffort(4),
        Self::BestEffort(5),
        Self::BestEffort(6),
        Self::BestEffort(7),
        Self::Idle,
    ];

    pub fn text(self) -> String {
        match self {
            Self::Automatic => "automatic".into(),
            Self::Realtime(level) => format!("realtime {level}"),
            Self::BestEffort(level) => format!("best effort {level}"),
            Self::Idle => "idle".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Priority {
    /// -20 to 19, the lowest number is the highest priority.
    pub nice: i32,
    /// `None` if it could not be read.
    pub io: Option<IoPriority>,
}

pub fn percent(part: u64, total: u64) -> Option<f64> {
    (total > 0).then_some(part as f64 / total as f64 * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_counts_cache_as_available() {
        let memory = Memory {
            total: 1000,
            available: Some(750),
            cached: Some(500),
            ..Memory::default()
        };
        assert_eq!(memory.used_percent(), Some(25.0));
        assert_eq!(memory.swap_percent(), None, "no swap is not 0 %");
    }

    #[test]
    fn missing_available_memory_is_not_zero() {
        let memory = Memory {
            total: 1000,
            ..Memory::default()
        };
        assert_eq!(memory.used_percent(), None);
    }

    #[test]
    fn history_drops_the_oldest() {
        let mut history = History::new(2);
        for mhz in 1..=3 {
            let cpu = Cpu {
                mhz: Some(mhz),
                ..Cpu::default()
            };
            history.push(&Snapshot {
                cpu: Sample::new(Instant::now(), Some(cpu)),
                ..Snapshot::default()
            });
        }
        let values: Vec<_> = history.newest().map(|s| s.cpu.get().unwrap().mhz).collect();
        assert_eq!(values, [Some(3), Some(2)]);
    }
}
