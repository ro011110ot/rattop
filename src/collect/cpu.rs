use std::collections::HashMap;
use std::sync::Arc;

use super::throttle::ThrottleCollector;
use super::{Roots, read_number, read_text};
use crate::model::{Core, CoreLocation, Cpu, CpuShares};

/// user, nice, system, idle, iowait, irq, softirq, steal. The two guest fields that
/// follow are already part of user and nice.
type Times = [u64; 8];

pub struct CpuCollector {
    roots: Roots,
    previous_total: Option<Times>,
    previous: HashMap<usize, Times>,
    info: Info,
    /// Number of cores for which `info` was read.
    info_cores: usize,
    throttle: ThrottleCollector,
}

impl CpuCollector {
    pub fn new(roots: &Roots) -> Self {
        Self {
            roots: roots.clone(),
            previous_total: None,
            previous: HashMap::new(),
            info: Info::default(),
            info_cores: 0,
            throttle: ThrottleCollector::new(roots),
        }
    }

    /// `continuous` is false if the last sample is no valid base.
    pub fn sample(&mut self, continuous: bool) -> Option<Cpu> {
        let text = read_text(self.roots.proc.join("stat"))?;
        let (total, cores) = parse_stat(&text)?;
        if !continuous {
            self.previous_total = None;
            self.previous.clear();
        }
        if self.info_cores != cores.len() {
            self.info = self.read_info();
            self.info_cores = cores.len();
        }
        let shares = self.previous_total.and_then(|old| shares(&old, &total));
        let mut frequencies = Frequencies::new(&self.roots);
        let result: Vec<Core> = cores
            .iter()
            .map(|(id, times)| Core {
                id: *id,
                usage: self.previous.get(id).and_then(|old| usage(old, times)),
                mhz: frequencies.mhz(*id),
                location: self.info.locations.get(id).copied(),
            })
            .collect();
        let usage = self.previous_total.and_then(|old| usage(&old, &total));
        self.previous_total = Some(total);
        self.previous = cores.into_iter().collect();
        Some(Cpu {
            name: self.info.name.clone(),
            usage,
            shares,
            throttle: self
                .throttle
                .events(result.iter().map(|core| (core.id, core.location))),
            governor: self.throttle.governor(),
            mhz: average(result.iter().filter_map(|core| core.mhz)),
            cores: result,
            load: self.load(),
            watts: None,
            uptime: uptime(&self.roots),
        })
    }

    fn load(&self) -> Option<[f32; 3]> {
        let text = read_text(self.roots.proc.join("loadavg"))?;
        let mut values = text.split_whitespace().map(str::parse);
        let mut next = || values.next()?.ok();
        Some([next()?, next()?, next()?])
    }

    fn read_info(&self) -> Info {
        read_text(self.roots.proc.join("cpuinfo")).map_or_else(Info::default, |t| Info::parse(&t))
    }
}

pub fn uptime(roots: &Roots) -> Option<f64> {
    let text = read_text(roots.proc.join("uptime"))?;
    text.split_whitespace().next()?.parse().ok()
}

fn average(values: impl Iterator<Item = u32>) -> Option<u32> {
    let (count, sum) = values.fold((0_u64, 0_u64), |(n, sum), v| (n + 1, sum + u64::from(v)));
    u32::try_from(sum.checked_div(count)?).ok()
}

fn parse_stat(text: &str) -> Option<(Times, Vec<(usize, Times)>)> {
    let mut total = None;
    let mut cores = Vec::new();
    for line in text.lines().take_while(|line| line.starts_with("cpu")) {
        let mut fields = line.split_ascii_whitespace();
        let name = fields.next()?.strip_prefix("cpu")?;
        let mut times = Times::default();
        for (time, field) in times.iter_mut().zip(fields) {
            *time = field.parse().ok()?;
        }
        if name.is_empty() {
            total = Some(times);
        } else {
            cores.push((name.parse().ok()?, times));
        }
    }
    Some((total?, cores))
}

/// Growth per field. The kernel may correct single fields downwards; that counts as 0.
fn growth(old: &Times, new: &Times) -> Option<(Times, f64)> {
    let mut grown = Times::default();
    for (grown, (old, new)) in grown.iter_mut().zip(old.iter().zip(new)) {
        *grown = new.saturating_sub(*old);
    }
    let sum: f64 = grown.iter().map(|time| *time as f64).sum();
    (sum > 0.0).then_some((grown, sum))
}

fn usage(old: &Times, new: &Times) -> Option<f64> {
    let (grown, sum) = growth(old, new)?;
    let idle = grown[3] as f64 + grown[4] as f64;
    Some((sum - idle) / sum * 100.0)
}

fn shares(old: &Times, new: &Times) -> Option<CpuShares> {
    let (grown, sum) = growth(old, new)?;
    let share = |fields: &[usize]| {
        fields.iter().map(|&field| grown[field] as f64).sum::<f64>() / sum * 100.0
    };
    Some(CpuShares {
        user: share(&[0, 1]),
        system: share(&[2, 5, 6]),
        iowait: share(&[4]),
        steal: share(&[7]),
    })
}

#[derive(Default)]
struct Info {
    name: Option<Arc<str>>,
    locations: HashMap<usize, CoreLocation>,
}

impl Info {
    fn parse(text: &str) -> Self {
        let mut info = Self::default();
        for block in text.split("\n\n") {
            let fields = fields(block);
            let number = |key: &str| fields.get(key)?.parse::<u32>().ok();
            if info.name.is_none() {
                info.name = fields.get("model name").map(|name| short_name(name).into());
            }
            if let (Some(id), Some(package), Some(core)) = (
                number("processor"),
                number("physical id"),
                number("core id"),
            ) {
                info.locations
                    .insert(id as usize, CoreLocation { package, core });
            }
        }
        info
    }
}

fn fields(block: &str) -> HashMap<&str, &str> {
    block
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect()
}

fn short_name(name: &str) -> String {
    let name = name.split('@').next().unwrap_or(name);
    name.replace("(R)", "")
        .replace("(TM)", "")
        .split_whitespace()
        .filter(|word| *word != "CPU")
        .collect::<Vec<_>>()
        .join(" ")
}

struct Frequencies<'a> {
    roots: &'a Roots,
    /// Read only if a core has no `cpufreq` directory, as in most virtual machines.
    cpuinfo: Option<HashMap<usize, u32>>,
}

impl<'a> Frequencies<'a> {
    fn new(roots: &'a Roots) -> Self {
        Self {
            roots,
            cpuinfo: None,
        }
    }

    fn mhz(&mut self, id: usize) -> Option<u32> {
        let path = format!("devices/system/cpu/cpu{id}/cpufreq/scaling_cur_freq");
        if let Some(khz) = read_number::<u32>(self.roots.sys.join(path)) {
            return Some(khz / 1000);
        }
        let roots = self.roots;
        self.cpuinfo
            .get_or_insert_with(|| {
                let text = read_text(roots.proc.join("cpuinfo")).unwrap_or_default();
                text.split("\n\n").filter_map(block_mhz).collect()
            })
            .get(&id)
            .copied()
    }
}

fn block_mhz(block: &str) -> Option<(usize, u32)> {
    let fields = fields(block);
    let mhz: f64 = fields.get("cpu MHz")?.parse().ok()?;
    Some((fields.get("processor")?.parse().ok()?, mhz.round() as u32))
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    const CPUINFO: &str = "processor\t: 0\nmodel name\t: Intel(R) Core(TM) i5-7300U CPU @ 2.60GHz\n\
        cpu MHz\t\t: 1234.567\nphysical id\t: 0\ncore id\t\t: 0\n\n\
        processor\t: 2\ncpu MHz\t\t: 800.0\nphysical id\t: 0\ncore id\t\t: 1\n";

    #[test]
    fn usage_excludes_idle_and_guest() {
        let tree = Tree::new();
        tree.file(
            "proc/stat",
            "cpu 100 0 0 100 0 0 0 0 50 0\ncpu0 100 0 0 100 0 0 0 0 50 0\n",
        );
        let mut cpu = CpuCollector::new(&tree.roots());
        assert_eq!(
            cpu.sample(true).unwrap().usage,
            None,
            "one sample is no rate"
        );
        tree.file(
            "proc/stat",
            "cpu 120 0 10 160 10 0 0 0 70 0\ncpu0 100 0 0 200 0 0 0 0 50 0\n",
        );
        let sample = cpu.sample(true).unwrap();
        assert_eq!(sample.usage, Some(30.0));
        assert_eq!(sample.cores[0].usage, Some(0.0));
        let shares = sample.shares.unwrap();
        assert_eq!(
            (shares.user, shares.system, shares.iowait),
            (20.0, 10.0, 10.0)
        );
    }

    #[test]
    fn offline_core_keeps_the_numbering() {
        let tree = Tree::new();
        tree.file("proc/stat", "cpu 1 0 0 1\ncpu0 1 0 0 1\ncpu2 1 0 0 1\n")
            .file("proc/cpuinfo", CPUINFO)
            .file(
                "sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq",
                "2400000\n",
            );
        let sample = CpuCollector::new(&tree.roots()).sample(false).unwrap();
        assert_eq!(sample.name.as_deref(), Some("Intel Core i5-7300U"));
        let core = sample.cores[1];
        assert_eq!((core.id, core.mhz), (2, Some(800)), "falls back to cpuinfo");
        assert_eq!(
            core.location,
            Some(CoreLocation {
                package: 0,
                core: 1
            })
        );
        assert_eq!(sample.mhz, Some(1600));
    }

    #[test]
    fn suspend_drops_the_old_base() {
        let tree = Tree::new();
        tree.file("proc/stat", "cpu 1 0 0 1\n");
        let mut cpu = CpuCollector::new(&tree.roots());
        cpu.sample(true);
        tree.file("proc/stat", "cpu 9 0 0 9\n");
        assert_eq!(cpu.sample(false).unwrap().usage, None);
    }

    #[test]
    fn broken_files_do_not_panic() {
        let tree = Tree::new();
        for content in ["", "cpu\n", "cpu x y z\n", "cpuX 1 2 3\n", "intr 1\n"] {
            tree.file("proc/stat", content)
                .file("proc/loadavg", content);
            let _ = CpuCollector::new(&tree.roots()).sample(true);
        }
        tree.remove("proc/stat");
        assert_eq!(CpuCollector::new(&tree.roots()).sample(true), None);
    }
}
