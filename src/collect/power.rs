//! Power of the CPU packages from the RAPL energy counters.

use std::path::{Path, PathBuf};

use super::perf::{Counter, parse_cpus, parse_event};
use super::rate::delta;
use super::{Roots, list, read_number, read_text};

pub struct PowerCollector {
    packages: Vec<Package>,
}

struct Package {
    source: Source,
    last: Option<u64>,
}

enum Source {
    Pmu {
        counter: Counter,
        /// Joules per count.
        scale: f64,
    },
    /// Readable only for root on most systems.
    File {
        path: PathBuf,
        /// The counter starts again after this value.
        range: u64,
    },
}

impl PowerCollector {
    pub fn new(roots: &Roots) -> Self {
        let mut sources = pmu(&roots.sys).unwrap_or_default();
        if sources.is_empty() {
            sources = files(&roots.sys);
        }
        let package = |source| Package { source, last: None };
        Self {
            packages: sources.into_iter().map(package).collect(),
        }
    }

    /// Watts of all packages together.
    pub fn sample(&mut self, seconds: Option<f64>) -> Option<f64> {
        let mut sum = None;
        for package in &mut self.packages {
            let joules = package.used();
            if let (Some(joules), Some(seconds)) = (joules, seconds) {
                *sum.get_or_insert(0.0) += joules / seconds;
            }
        }
        sum
    }
}

impl Package {
    /// Joules since the last call.
    fn used(&mut self) -> Option<f64> {
        let (value, scale, range) = match &mut self.source {
            Source::Pmu { counter, scale } => (counter.read(), *scale, None),
            Source::File { path, range } => (read_number(path), 1e-6, Some(*range)),
        };
        let last = std::mem::replace(&mut self.last, value)?;
        let value = value?;
        let grown = delta(last, value).or_else(|| (range? + value).checked_sub(last))?;
        Some(grown as f64 * scale)
    }
}

fn pmu(sys: &Path) -> Option<Vec<Source>> {
    let base = sys.join("bus/event_source/devices/power");
    let kind = read_number(base.join("type"))?;
    let config = parse_event(&read_text(base.join("events/energy-pkg"))?)?;
    let scale = read_number(base.join("events/energy-pkg.scale"))?;
    let mut sources = Vec::new();
    // One CPU per package.
    for cpu in parse_cpus(&read_text(base.join("cpumask"))?) {
        match Counter::open(kind, config, cpu) {
            Ok(counter) => sources.push(Source::Pmu { counter, scale }),
            Err(error) => tracing::info!(%error, "RAPL PMU not available"),
        }
    }
    Some(sources)
}

fn files(sys: &Path) -> Vec<Source> {
    let base = sys.join("class/powercap");
    let zones = list(&base).into_iter().map(|zone| base.join(zone));
    zones
        .filter(|zone| {
            // Other zones, such as `psys` or `core`, are parts or supersets.
            read_text(zone.join("name")).is_some_and(|name| name.starts_with("package-"))
        })
        .filter_map(|zone| {
            let path = zone.join("energy_uj");
            read_number::<u64>(&path)?;
            let range = read_number(zone.join("max_energy_range_uj"))?;
            Some(Source::File { path, range })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    fn zone(tree: &Tree, zone: &str, name: &str, energy: u64) {
        let base = format!("sys/class/powercap/{zone}");
        tree.file(&format!("{base}/name"), name)
            .file(&format!("{base}/max_energy_range_uj"), "10000000\n")
            .file(&format!("{base}/energy_uj"), &energy.to_string());
    }

    #[test]
    fn adds_packages_and_survives_a_wrap() {
        let tree = Tree::new();
        zone(&tree, "intel-rapl:0", "package-0\n", 1_000_000);
        zone(&tree, "intel-rapl:1", "package-1\n", 9_000_000);
        zone(&tree, "intel-rapl:2", "psys\n", 0);
        let mut power = PowerCollector::new(&tree.roots());
        assert_eq!(power.sample(None), None);
        zone(&tree, "intel-rapl:0", "package-0\n", 5_000_000);
        zone(&tree, "intel-rapl:1", "package-1\n", 1_000_000);
        zone(&tree, "intel-rapl:2", "psys\n", 9_000_000);
        assert_eq!(power.sample(Some(2.0)), Some(3.0));
    }

    #[test]
    fn no_counter_no_value() {
        let mut power = PowerCollector::new(&Tree::new().roots());
        assert_eq!(power.sample(Some(1.0)), None);
    }
}
