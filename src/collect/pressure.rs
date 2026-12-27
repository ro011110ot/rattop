//! Pressure stall information: how long tasks had to wait for CPU, memory and disks.

use std::path::PathBuf;

use super::rate::per_second;
use super::{Roots, read_text};
use crate::model::{Pressure, Stall};

/// Microseconds since boot, `some` and `full`.
type Totals = [Option<u64>; 2];

pub struct PressureCollector {
    directory: PathBuf,
    last: [Totals; 3],
}

impl PressureCollector {
    pub fn new(roots: &Roots) -> Self {
        Self {
            directory: roots.proc.join("pressure"),
            last: [[None; 2]; 3],
        }
    }

    /// `None` if the kernel has no PSI or it is switched off (`psi=0`).
    pub fn sample(&mut self, seconds: Option<f64>) -> Option<Pressure> {
        let mut stalls = [Stall::default(); 3];
        let mut found = false;
        for (index, name) in ["cpu", "memory", "io"].into_iter().enumerate() {
            let text = read_text(self.directory.join(name)).unwrap_or_default();
            let totals = ["some", "full"].map(|kind| total(&text, kind));
            found |= totals[0].is_some();
            let last = std::mem::replace(&mut self.last[index], totals);
            let share = |kind: usize| {
                let micros = per_second(last[kind], totals[kind]?, seconds)?;
                Some((micros / 1e6 * 100.0).min(100.0))
            };
            stalls[index] = Stall {
                some: share(0),
                full: share(1),
            };
        }
        let [cpu, memory, io] = stalls;
        found.then_some(Pressure { cpu, memory, io })
    }
}

fn total(text: &str, kind: &str) -> Option<u64> {
    let line = text.lines().find_map(|line| line.strip_prefix(kind))?;
    let mut fields = line.split_whitespace();
    fields.find_map(|field| field.strip_prefix("total=")?.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    fn write(tree: &Tree, name: &str, some: u64, full: u64) {
        let average = "avg10=99.00 avg60=0.00 avg300=0.00";
        let text = format!("some {average} total={some}\nfull {average} total={full}\n");
        tree.file(&format!("proc/pressure/{name}"), &text);
    }

    #[test]
    fn share_of_the_interval() {
        let tree = Tree::new();
        write(&tree, "io", 1_000_000, 0);
        let mut pressure = PressureCollector::new(&tree.roots());
        assert_eq!(pressure.sample(None).unwrap().io, Stall::default());
        write(&tree, "io", 1_500_000, 200_000);
        let sample = pressure.sample(Some(2.0)).unwrap();
        assert_eq!(sample.io.some, Some(25.0));
        assert_eq!(sample.io.full, Some(10.0));
        assert_eq!(sample.cpu, Stall::default(), "missing file");
    }

    #[test]
    fn kernel_without_psi() {
        let tree = Tree::new();
        assert_eq!(
            PressureCollector::new(&tree.roots()).sample(Some(1.0)),
            None
        );
        tree.file("proc/pressure/cpu", "");
        assert_eq!(
            PressureCollector::new(&tree.roots()).sample(Some(1.0)),
            None
        );
    }
}
