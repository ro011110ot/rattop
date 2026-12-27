//! Intel. With `cap_perfmon`, the performance counters of `i915` show all engines.
//! Without it, only the processes of the current user can be added up through `fdinfo`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use perf_event_open_sys::bindings::{PERF_FLAG_FD_CLOEXEC, perf_event_attr};

use super::super::rate::delta;
use super::super::{Roots, list, read_number, read_text};
use super::{Card, GpuBackend};
use crate::model::{Engine, Gpu, GpuSource};

const HINT: &str = "all processes: sudo setcap cap_perfmon+ep <path to rstop>";
/// Samples between two searches for new GPU clients, which open every process.
const SEARCH_EVERY: u32 = 10;

/// Nanoseconds of work per engine.
type Times = BTreeMap<Arc<str>, u64>;

pub struct Intel {
    card: Card,
    counters: Counters,
}

enum Counters {
    Pmu(Pmu),
    Clients(Clients),
}

impl Intel {
    pub fn new(roots: &Roots, card: Card) -> Self {
        let counters = match Pmu::open(&roots.sys, &card.address) {
            Ok(pmu) => Counters::Pmu(pmu),
            Err(error) => {
                tracing::info!(%error, "i915 PMU not available, using fdinfo");
                Counters::Clients(Clients::new(&roots.proc, &card.address))
            }
        };
        Self { card, counters }
    }
}

impl GpuBackend for Intel {
    fn sample(&mut self, seconds: Option<f64>) -> Vec<Gpu> {
        let (source, engines, hint) = match &mut self.counters {
            Counters::Pmu(pmu) => (GpuSource::Pmu, pmu.sample(seconds), None),
            Counters::Clients(clients) => {
                (GpuSource::OwnProcesses, clients.sample(seconds), Some(HINT))
            }
        };
        let clock = |file: &str| read_number(self.card.path.join(file));
        vec![Gpu {
            name: self.card.name.clone(),
            source,
            usage: engines
                .iter()
                .filter_map(|engine| engine.usage)
                .reduce(f64::max),
            engines,
            mhz: clock("gt_act_freq_mhz"),
            max_mhz: clock("gt_max_freq_mhz"),
            temperature: None,
            watts: None,
            memory: None,
            hint,
        }]
    }
}

fn busy_percent(old: u64, new: u64, seconds: f64) -> Option<f64> {
    Some((delta(old, new)? as f64 / (seconds * 1e9) * 100.0).min(100.0))
}

struct Pmu {
    engines: Vec<PmuEngine>,
}

struct PmuEngine {
    name: Arc<str>,
    file: File,
    last: Option<u64>,
}

impl Pmu {
    fn open(sys: &Path, address: &str) -> io::Result<Self> {
        let devices = sys.join("bus/event_source/devices");
        // The integrated GPU is `i915`, further cards carry their address.
        let card = devices.join(format!("i915_{}", address.replace(':', "_")));
        let base = if card.is_dir() {
            card
        } else {
            devices.join("i915")
        };
        let missing = || io::Error::from(io::ErrorKind::NotFound);
        let kind = read_number(base.join("type")).ok_or_else(missing)?;
        let cpu = read_text(base.join("cpumask"))
            .and_then(|mask| mask.split([',', '-']).next()?.parse().ok())
            .unwrap_or(0);
        let mut engines = Vec::new();
        for event in list(base.join("events")) {
            let Some(engine) = event.strip_suffix("-busy") else {
                continue;
            };
            let config = read_text(base.join("events").join(&event))
                .and_then(|text| parse_config(&text))
                .ok_or_else(missing)?;
            engines.push(PmuEngine {
                name: engine_name(engine).into(),
                file: open_event(kind, config, cpu)?,
                last: None,
            });
        }
        if engines.is_empty() {
            return Err(missing());
        }
        Ok(Self { engines })
    }

    fn sample(&mut self, seconds: Option<f64>) -> Vec<Engine> {
        let mut result = Vec::with_capacity(self.engines.len());
        for engine in &mut self.engines {
            let mut bytes = [0; 8];
            let read = engine.file.read_exact(&mut bytes);
            let value = read.ok().map(|()| u64::from_ne_bytes(bytes));
            let last = std::mem::replace(&mut engine.last, value);
            result.push(Engine {
                name: Arc::clone(&engine.name),
                usage: last
                    .zip(value)
                    .zip(seconds)
                    .and_then(|((old, new), seconds)| busy_percent(old, new, seconds)),
            });
        }
        result
    }
}

/// `config=0x10000`
fn parse_config(text: &str) -> Option<u64> {
    let value = text.trim().strip_prefix("config=")?;
    match value.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => value.parse().ok(),
    }
}

fn engine_name(short: &str) -> String {
    let kind = short.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = &short[kind.len()..];
    let name = match kind {
        "rcs" => "render",
        "bcs" => "copy",
        "vcs" => "video",
        "vecs" => "enhance",
        "ccs" => "compute",
        other => other,
    };
    match number {
        "" | "0" => name.to_owned(),
        number => format!("{name} {number}"),
    }
}

fn open_event(kind: u32, config: u64, cpu: i32) -> io::Result<File> {
    let mut attributes = perf_event_attr {
        size: size_of::<perf_event_attr>() as u32,
        type_: kind,
        config,
        ..perf_event_attr::default()
    };
    // SAFETY: `attributes` is a valid, initialized struct with its real size, and it
    // lives until the call returns. The kernel does not keep the pointer.
    let fd = unsafe {
        perf_event_open_sys::perf_event_open(
            &mut attributes,
            -1,
            cpu,
            -1,
            PERF_FLAG_FD_CLOEXEC.into(),
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so `fd` is a new descriptor that nobody else owns.
    Ok(unsafe { File::from_raw_fd(fd) })
}

struct Clients {
    proc: PathBuf,
    address: String,
    /// Processes that have the card open.
    users: Vec<String>,
    until_search: u32,
    last: HashMap<u64, Times>,
}

impl Clients {
    fn new(proc: &Path, address: &str) -> Self {
        Self {
            proc: proc.to_owned(),
            address: address.to_owned(),
            users: Vec::new(),
            until_search: 0,
            last: HashMap::new(),
        }
    }

    fn sample(&mut self, seconds: Option<f64>) -> Vec<Engine> {
        if self.until_search == 0 {
            self.users = list(&self.proc);
            self.users.retain(|name| name.parse::<u32>().is_ok());
            self.until_search = SEARCH_EVERY;
        }
        self.until_search -= 1;
        let mut clients = HashMap::new();
        let (proc, address) = (&self.proc, &self.address);
        self.users
            .retain(|pid| read_clients(&proc.join(pid), address, &mut clients));
        let mut sums: BTreeMap<Arc<str>, u64> = BTreeMap::new();
        for (id, times) in &clients {
            for (engine, new) in times {
                let sum = sums.entry(Arc::clone(engine)).or_default();
                // A new client has no base yet; its first value is its whole life.
                let old = self.last.get(id).and_then(|old| old.get(engine));
                *sum += old.and_then(|old| delta(*old, *new)).unwrap_or(0);
            }
        }
        self.last = clients;
        sums.into_iter()
            .map(|(name, sum)| Engine {
                name,
                usage: seconds.and_then(|seconds| busy_percent(0, sum, seconds)),
            })
            .collect()
    }
}

/// Adds the GPU clients of one process. Returns whether it has the card open.
fn read_clients(process: &Path, address: &str, clients: &mut HashMap<u64, Times>) -> bool {
    let Ok(files) = fs::read_dir(process.join("fd")) else {
        return false;
    };
    let mut seen = HashSet::new();
    for file in files.flatten() {
        let is_gpu = fs::read_link(file.path()).is_ok_and(|to| to.starts_with("/dev/dri"));
        if !is_gpu {
            continue;
        }
        let info = process.join("fdinfo").join(file.file_name());
        let client = read_text(info).and_then(|text| parse_client(&text, address));
        // The same client can be open several times, even in different processes.
        if let Some((id, times)) = client {
            seen.insert(id);
            clients.insert(id, times);
        }
    }
    !seen.is_empty()
}

fn parse_client(text: &str, address: &str) -> Option<(u64, Times)> {
    let mut id = None;
    let mut times = Times::new();
    for (key, value) in text.lines().filter_map(|line| line.split_once(':')) {
        let value = value.trim();
        match key {
            "drm-pdev" if value != address => return None,
            "drm-client-id" => id = value.parse().ok(),
            _ => {
                let engine = key.strip_prefix("drm-engine-");
                let time = value.strip_suffix(" ns").and_then(|time| time.parse().ok());
                if let (Some(engine), Some(time)) = (engine, time) {
                    let name = match engine {
                        "video-enhance" => "enhance",
                        other => other,
                    };
                    times.insert(name.into(), time);
                }
            }
        }
    }
    Some((id?, times))
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::Tree;
    use super::*;

    const ADDRESS: &str = "0000:00:02.0";

    fn info(client: u64, render: u64) -> String {
        format!(
            "pos:\t0\ndrm-driver:\ti915\ndrm-client-id:\t{client}\ndrm-pdev:\t{ADDRESS}\n\
             drm-engine-render:\t{render} ns\ndrm-engine-video-enhance:\t0 ns\n\
             drm-engine-capacity-video:\t2\n"
        )
    }

    fn client(tree: &Tree, pid: u32, fd: u32, content: &str) {
        let link = tree.roots().proc.join(format!("{pid}/fd/{fd}"));
        if !link.is_symlink() {
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink("/dev/dri/renderD128", link).unwrap();
        }
        tree.file(&format!("proc/{pid}/fdinfo/{fd}"), content);
    }

    #[test]
    fn duplicate_clients_count_once() {
        let tree = Tree::new();
        client(&tree, 10, 3, &info(1, 1_000_000_000));
        client(&tree, 10, 4, &info(1, 1_000_000_000));
        client(&tree, 11, 3, &info(1, 1_000_000_000));
        let mut clients = Clients::new(&tree.roots().proc, ADDRESS);
        let first = clients.sample(None);
        assert!(first.iter().all(|engine| engine.usage.is_none()));
        for (pid, fd) in [(10, 3), (10, 4), (11, 3)] {
            client(&tree, pid, fd, &info(1, 1_500_000_000));
        }
        // A client that appears later must not add its whole past.
        client(&tree, 11, 5, &info(2, 900_000_000_000));
        let engines = clients.sample(Some(2.0));
        assert_eq!(&*engines[1].name, "render");
        assert_eq!(engines[1].usage, Some(25.0));
        assert_eq!(
            (&*engines[0].name, engines[0].usage),
            ("enhance", Some(0.0))
        );
    }

    #[test]
    fn other_cards_are_ignored() {
        assert_eq!(parse_client(&info(1, 5), "0000:03:00.0"), None);
        assert_eq!(parse_client("pos:\t0\n", ADDRESS), None);
    }

    #[test]
    fn event_files() {
        assert_eq!(parse_config("config=0x100001\n"), Some(0x10_0001));
        assert_eq!(parse_config("event=0x02"), None);
        assert_eq!(engine_name("vcs1"), "video 1");
        assert_eq!(engine_name("vecs0"), "enhance");
    }

    #[test]
    fn missing_pmu_is_an_error() {
        assert!(Pmu::open(&Tree::new().roots().sys, ADDRESS).is_err());
    }
}
