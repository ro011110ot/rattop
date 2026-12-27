use std::collections::HashMap;
use std::fs;
use std::path::Path;

use super::rate::{delta_u32, per_second};
use super::{Roots, list, read_number, read_text};
use crate::model::Disk;

/// The kernel counts in sectors of 512 bytes, whatever the disk uses.
const SECTOR: u64 = 512;
const IGNORED: [&str; 5] = ["loop", "ram", "zram", "fd", "sr"];

#[derive(Clone, Copy)]
struct Counters {
    read: u64,
    written: u64,
    busy_ms: u64,
}

pub struct DiskCollector {
    roots: Roots,
    previous: HashMap<String, Counters>,
}

impl DiskCollector {
    pub fn new(roots: &Roots) -> Self {
        Self {
            roots: roots.clone(),
            previous: HashMap::new(),
        }
    }

    pub fn sample(&mut self, seconds: Option<f64>) -> Option<Vec<Disk>> {
        let block = self.roots.sys.join("block");
        if !block.is_dir() {
            return None;
        }
        let mut counters = HashMap::new();
        let mut disks = Vec::new();
        for name in list(&block) {
            let path = block.join(&name);
            if !is_shown(&name, &path) {
                continue;
            }
            let Some(new) = read_counters(&path) else {
                continue;
            };
            let old = self.previous.get(&name);
            let busy = old.zip(seconds).and_then(|(old, seconds)| {
                let busy = delta_u32(old.busy_ms, new.busy_ms)? as f64;
                Some((busy / (seconds * 1000.0) * 100.0).min(100.0))
            });
            disks.push(Disk {
                name: name.as_str().into(),
                read: per_second(old.map(|old| old.read), new.read, seconds),
                write: per_second(old.map(|old| old.written), new.written, seconds),
                busy,
            });
            counters.insert(name, new);
        }
        self.previous = counters;
        Some(disks)
    }
}

fn is_shown(name: &str, path: &Path) -> bool {
    let kind = name.trim_end_matches(|c: char| c.is_ascii_digit());
    if IGNORED.contains(&kind) || read_number::<u64>(path.join("size")).unwrap_or(0) == 0 {
        return false;
    }
    // An encrypted or logical volume on one disk would count everything twice.
    !(kind == "dm-" && list(path.join("slaves")).len() == 1)
}

fn read_counters(path: &Path) -> Option<Counters> {
    let text = read_text(path.join("stat"))?;
    let values: Vec<u64> = text
        .split_whitespace()
        .map_while(|value| value.parse().ok())
        .collect();
    Some(Counters {
        read: values.get(2)?.wrapping_mul(SECTOR),
        written: values.get(6)?.wrapping_mul(SECTOR),
        busy_ms: *values.get(9)?,
    })
}

/// Name of the whole disk below a partition, an encrypted volume or a logical volume.
pub fn whole_disk(sys: &Path, device: &str) -> String {
    let mut name = device.to_owned();
    // The limit only protects against a loop in broken data.
    for _ in 0..8 {
        let path = sys.join("class/block").join(&name);
        let next = if path.join("partition").exists() {
            fs::canonicalize(&path).ok().and_then(|path| {
                let parent = path.parent()?.file_name()?;
                Some(parent.to_str()?.to_owned())
            })
        } else {
            let mut slaves = list(path.join("slaves"));
            (slaves.len() == 1).then(|| slaves.remove(0))
        };
        match next {
            Some(next) => name = next,
            None => break,
        }
    }
    name
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    fn stat(read: u64, written: u64, busy: u64) -> String {
        format!("   10 0 {read} 5   20 0 {written} 7   0 {busy} 30 0 0 0 0 0 0\n")
    }

    #[test]
    fn rates_are_per_second() {
        let tree = Tree::new();
        tree.file("sys/block/sda/size", "1000\n")
            .file("sys/block/sda/stat", &stat(0, 0, 0))
            .file("sys/block/loop0/size", "8\n")
            .file("sys/block/loop0/stat", &stat(0, 0, 0))
            .file("sys/block/sdb/size", "0\n")
            .file("sys/block/sdb/stat", &stat(0, 0, 0));
        let mut disks = DiskCollector::new(&tree.roots());
        let first = disks.sample(None).unwrap();
        assert_eq!(first.len(), 1, "loop devices and empty readers are hidden");
        assert_eq!((first[0].read, first[0].busy), (None, None));
        tree.file("sys/block/sda/stat", &stat(4, 8, 500));
        let disk = &disks.sample(Some(2.0)).unwrap()[0];
        assert_eq!(disk.read, Some(1024.0));
        assert_eq!(disk.write, Some(2048.0));
        assert_eq!(disk.busy, Some(25.0));
    }

    #[test]
    fn replaced_disk_has_no_rate() {
        let tree = Tree::new();
        tree.file("sys/block/sda/size", "1000\n")
            .file("sys/block/sda/stat", &stat(900, 900, 900));
        let mut disks = DiskCollector::new(&tree.roots());
        disks.sample(None);
        tree.file("sys/block/sda/stat", &stat(1, 1, 1));
        let disk = &disks.sample(Some(1.0)).unwrap()[0];
        assert_eq!((disk.read, disk.write, disk.busy), (None, None, None));
        tree.remove("sys/block/sda");
        assert_eq!(disks.sample(Some(1.0)), Some(Vec::new()));
    }

    #[test]
    fn finds_the_disk_below_encryption() {
        let tree = Tree::new();
        let base = "sys/devices/nvme0n1/nvme0n1p2";
        tree.file(&format!("{base}/partition"), "2\n")
            .file("sys/devices/dm-0/slaves/nvme0n1p2", "")
            .link("sys/class/block/nvme0n1p2", base)
            .link("sys/class/block/dm-0", "sys/devices/dm-0");
        assert_eq!(whole_disk(&tree.roots().sys, "dm-0"), "nvme0n1");
        assert_eq!(whole_disk(&tree.roots().sys, "vda"), "vda");
    }

    #[test]
    fn broken_stat_is_skipped() {
        let tree = Tree::new();
        tree.file("sys/block/sda/size", "1\n")
            .file("sys/block/sda/stat", "1 2 x\n");
        let mut disks = DiskCollector::new(&tree.roots());
        assert_eq!(disks.sample(Some(1.0)), Some(Vec::new()));
    }
}
