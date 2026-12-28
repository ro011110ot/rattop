use std::collections::HashMap;

use super::{Roots, list, read_text};
use crate::model::{Memory, Zram};

pub struct MemoryCollector {
    roots: Roots,
}

impl MemoryCollector {
    pub fn new(roots: &Roots) -> Self {
        Self {
            roots: roots.clone(),
        }
    }

    pub fn sample(&mut self) -> Option<Memory> {
        // Containers may show only some of the fields, so none but the total is required.
        let text = read_text(self.roots.proc.join("meminfo"))?;
        let fields: HashMap<&str, u64> = text.lines().filter_map(parse_line).collect();
        let get = |key: &str| fields.get(key).copied();
        Some(Memory {
            total: get("MemTotal").filter(|total| *total > 0)?,
            available: get("MemAvailable"),
            cached: get("Cached"),
            swap_total: get("SwapTotal").unwrap_or(0),
            swap_free: get("SwapFree").unwrap_or(0),
            zram: self.zram(),
            arc: self.arc(),
        })
    }

    fn zram(&self) -> Option<Zram> {
        let block = self.roots.sys.join("block");
        let mut sum = Zram::default();
        for name in list(&block).iter().filter(|name| name.starts_with("zram")) {
            let Some(text) = read_text(block.join(name).join("mm_stat")) else {
                continue;
            };
            let mut values = text
                .split_whitespace()
                .map(|value| value.parse().unwrap_or(0));
            sum.original += values.next().unwrap_or(0);
            // The second value is the compressed size, the third includes overhead.
            sum.stored += values.nth(1).unwrap_or(0);
        }
        (sum.original > 0).then_some(sum)
    }

    fn arc(&self) -> Option<u64> {
        let text = read_text(self.roots.proc.join("spl/kstat/zfs/arcstats"))?;
        let line = text.lines().find(|line| line.starts_with("size "))?;
        let size = line.split_whitespace().last()?.parse().ok()?;
        (size >= SMALLEST_ARC).then_some(size)
    }
}

/// The ZFS module can be loaded without a pool, as on some Proxmox hosts. Its cache then
/// has only a few bytes.
const SMALLEST_ARC: u64 = 1 << 20;

/// `MemTotal:  32653560 kB` in bytes.
fn parse_line(line: &str) -> Option<(&str, u64)> {
    let (key, value) = line.split_once(':')?;
    let value: u64 = value.split_whitespace().next()?.parse().ok()?;
    Some((key, value.saturating_mul(1024)))
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    #[test]
    fn reads_all_sources() {
        let tree = Tree::new();
        tree.file(
            "proc/meminfo",
            "MemTotal: 1000 kB\nMemFree: 100 kB\nMemAvailable: 600 kB\nCached: 300 kB\n\
             SwapTotal: 200 kB\nSwapFree: 150 kB\n",
        )
        .file("sys/block/zram0/mm_stat", "4000 900 1000 0 0 0 0 0 0\n")
        .file(
            "proc/spl/kstat/zfs/arcstats",
            "name type data\nsize 4 7770000\n",
        );
        let memory = MemoryCollector::new(&tree.roots()).sample().unwrap();
        assert_eq!(memory.used_percent(), Some(40.0));
        assert_eq!(memory.swap_percent(), Some(25.0));
        let zram = Zram {
            original: 4000,
            stored: 1000,
        };
        assert_eq!(memory.zram, Some(zram));
        assert_eq!(memory.arc, Some(7_770_000));
    }

    #[test]
    fn zfs_without_a_pool_has_no_cache() {
        let tree = Tree::new();
        tree.file("proc/meminfo", "MemTotal: 1000 kB\n")
            .file("proc/spl/kstat/zfs/arcstats", "size 4 960\n");
        let memory = MemoryCollector::new(&tree.roots()).sample().unwrap();
        assert_eq!(memory.arc, None);
    }

    #[test]
    fn container_with_few_fields() {
        let tree = Tree::new();
        tree.file("proc/meminfo", "MemTotal: 1000 kB\nMemFree: 100 kB\n");
        let memory = MemoryCollector::new(&tree.roots()).sample().unwrap();
        assert_eq!((memory.used(), memory.zram, memory.arc), (None, None, None));
    }

    #[test]
    fn empty_and_broken_files() {
        let tree = Tree::new();
        for content in ["", "MemTotal: x kB", "MemTotal", "MemTotal: 0 kB"] {
            tree.file("proc/meminfo", content);
            assert_eq!(MemoryCollector::new(&tree.roots()).sample(), None);
        }
    }
}
