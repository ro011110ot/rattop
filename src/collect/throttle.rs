//! Why the CPU is slow: heat, or the settings of its clock.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use super::{Roots, list, read_number, read_text};
use crate::model::{CoreLocation, Governor, Throttle};

/// The governor changes rarely, for example when the charger is plugged in.
const GOVERNOR_ROUNDS: u32 = 10;

pub struct ThrottleCollector {
    roots: Roots,
    round: u32,
    governor: Option<Governor>,
}

impl ThrottleCollector {
    pub fn new(roots: &Roots) -> Self {
        Self {
            roots: roots.clone(),
            round: 0,
            governor: None,
        }
    }

    pub fn governor(&mut self) -> Option<Governor> {
        if self.round == 0 {
            self.governor = self.read_governor();
        }
        self.round = (self.round + 1) % GOVERNOR_ROUNDS;
        self.governor.clone()
    }

    fn read_governor(&self) -> Option<Governor> {
        let base = self.roots.sys.join("devices/system/cpu/cpufreq");
        let policies = list(&base);
        let read = |file: &str| {
            let values: BTreeSet<String> = policies
                .iter()
                .filter_map(|policy| read_text(base.join(policy).join(file)))
                .filter(|value| !value.is_empty())
                .collect();
            // Usually all cores have the same.
            let values: Vec<_> = values.into_iter().collect();
            (!values.is_empty()).then(|| Arc::from(values.join("+")))
        };
        Some(Governor {
            name: read("scaling_governor")?,
            preference: read("energy_performance_preference"),
        })
    }

    /// Only Intel CPUs count these events. All threads of a core show the counter of the
    /// core, and all cores that of the package.
    pub fn events(
        &self,
        cores: impl Iterator<Item = (usize, Option<CoreLocation>)>,
    ) -> Option<Throttle> {
        let mut by_core: HashMap<(u32, u32), u64> = HashMap::new();
        let mut by_package: HashMap<u32, u64> = HashMap::new();
        for (id, location) in cores {
            let path = format!("devices/system/cpu/cpu{id}/thermal_throttle");
            let path = self.roots.sys.join(path);
            // Without this file for the first core, the others have none either.
            let core: u64 = read_number(path.join("core_throttle_count"))?;
            let location = location.unwrap_or(CoreLocation {
                package: 0,
                core: id as u32,
            });
            let highest = by_core
                .entry((location.package, location.core))
                .or_default();
            *highest = core.max(*highest);
            if let Some(package) = read_number::<u64>(path.join("package_throttle_count")) {
                let highest = by_package.entry(location.package).or_default();
                *highest = package.max(*highest);
            }
        }
        (!by_core.is_empty()).then(|| Throttle {
            core: by_core.values().sum(),
            package: by_package.values().sum(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    #[test]
    fn shared_counters_count_once() {
        let tree = Tree::new();
        for (id, core, package) in [(0, 7, 9), (1, 2, 9), (2, 7, 9), (3, 2, 9)] {
            let base = format!("sys/devices/system/cpu/cpu{id}/thermal_throttle");
            tree.file(&format!("{base}/core_throttle_count"), &format!("{core}\n"));
            let package = format!("{package}\n");
            tree.file(&format!("{base}/package_throttle_count"), &package);
        }
        let collector = ThrottleCollector::new(&tree.roots());
        let location = |id: usize| CoreLocation {
            package: 0,
            core: id as u32 % 2,
        };
        let cores = (0..4).map(|id| (id, Some(location(id))));
        let events = collector.events(cores).unwrap();
        assert_eq!((events.core, events.package), (9, 9));
    }

    #[test]
    fn missing_is_not_zero() {
        let mut collector = ThrottleCollector::new(&Tree::new().roots());
        assert_eq!(collector.events([(0, None)].into_iter()), None);
        assert_eq!(collector.governor(), None);
    }

    #[test]
    fn governors() {
        let tree = Tree::new();
        let base = "sys/devices/system/cpu/cpufreq";
        tree.file(&format!("{base}/policy0/scaling_governor"), "powersave\n")
            .file(&format!("{base}/policy1/scaling_governor"), "powersave\n");
        let read = |tree: &Tree| ThrottleCollector::new(&tree.roots()).governor().unwrap();
        assert_eq!(read(&tree).text(), "powersave");
        tree.file(&format!("{base}/policy1/scaling_governor"), "performance\n")
            .file(
                &format!("{base}/policy0/energy_performance_preference"),
                "balance_power\n",
            );
        assert_eq!(read(&tree).text(), "performance+powersave/balance_power");
    }
}
