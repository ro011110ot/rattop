use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use procfs::process::MountInfo;

use super::disk::whole_disk;
use super::rate::Now;
use super::{Collector, Roots, Update};
use crate::model::{Filesystem, Sample, Usage};

/// File systems without a block device that still hold real data.
const NETWORK: [&str; 10] = [
    "nfs",
    "nfs4",
    "cifs",
    "smb3",
    "9p",
    "virtiofs",
    "ceph",
    "glusterfs",
    "fuse.sshfs",
    "fuse.rclone",
];
const IGNORED: [&str; 4] = ["squashfs", "iso9660", "udf", "erofs"];
/// How long to wait for slow file systems before the others are shown.
const PATIENCE: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq)]
struct Mount {
    source: String,
    path: PathBuf,
    disk: Arc<str>,
    more: usize,
}

type Answer = (PathBuf, Option<Usage>);

/// `statvfs` can block forever on a dead network mount. So every call has its own short
/// thread, and a mount that has not answered yet gets no second one.
pub struct MountCollector {
    roots: Roots,
    waiting: HashSet<PathBuf>,
    known: HashMap<PathBuf, Usage>,
    sender: Sender<Answer>,
    receiver: Receiver<Answer>,
    query: fn(&Path) -> Option<Usage>,
}

impl MountCollector {
    pub fn new(roots: &Roots) -> Self {
        let (sender, receiver) = channel();
        Self {
            roots: roots.clone(),
            waiting: HashSet::new(),
            known: HashMap::new(),
            sender,
            receiver,
            query: statvfs,
        }
    }

    fn sample(&mut self) -> Option<Vec<Filesystem>> {
        let text = std::fs::read_to_string(self.roots.proc.join("self/mountinfo")).ok()?;
        let mounts = parse(&text, &self.roots.sys);
        for mount in &mounts {
            self.ask(&mount.path);
        }
        let deadline = Instant::now() + PATIENCE;
        while !self.waiting.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok((path, usage)) = self.receiver.recv_timeout(left) else {
                break;
            };
            self.waiting.remove(&path);
            match usage {
                Some(usage) => self.known.insert(path, usage),
                None => self.known.remove(&path),
            };
        }
        self.known
            .retain(|path, _| mounts.iter().any(|mount| mount.path == *path));
        let filesystems = mounts.into_iter().map(|mount| Filesystem {
            usage: self.known.get(&mount.path).copied(),
            stalled: self.waiting.contains(&mount.path),
            mount: mount.path.to_string_lossy().into_owned(),
            disk: mount.disk,
            more_mounts: mount.more,
        });
        Some(filesystems.collect())
    }

    fn ask(&mut self, path: &Path) {
        if !self.waiting.insert(path.to_owned()) {
            return;
        }
        let (sender, query, owned) = (self.sender.clone(), self.query, path.to_owned());
        let started = thread::Builder::new()
            .name("statvfs".into())
            .spawn(move || {
                let usage = query(&owned);
                let _ = sender.send((owned, usage));
            });
        if let Err(error) = started {
            tracing::warn!(%error, "cannot start a thread for a mount");
            self.waiting.remove(path);
        }
    }
}

impl Collector for MountCollector {
    fn collect(&mut self, _now: Now) -> Option<Update> {
        let filesystems = self.sample();
        Some(Update::Filesystems(Sample::new(
            Instant::now(),
            filesystems,
        )))
    }
}

fn statvfs(path: &Path) -> Option<Usage> {
    let stat = rustix::fs::statvfs(path).ok()?;
    (stat.f_blocks > 0).then(|| Usage {
        total: stat.f_blocks.saturating_mul(stat.f_frsize),
        used: stat
            .f_blocks
            .saturating_sub(stat.f_bfree)
            .saturating_mul(stat.f_frsize),
        available: stat.f_bavail.saturating_mul(stat.f_frsize),
    })
}

/// One entry per device, with the shortest path of all its mounts.
fn parse(text: &str, sys: &Path) -> Vec<Mount> {
    let mut mounts: Vec<Mount> = Vec::new();
    for info in text
        .lines()
        .filter_map(|line| MountInfo::from_line(line).ok())
    {
        let Some((source, disk)) = classify(&info, sys) else {
            continue;
        };
        let path = PathBuf::from(unescape(&info.mount_point.to_string_lossy()));
        if let Some(known) = mounts.iter_mut().find(|mount| mount.source == source) {
            known.more += 1;
            if path.as_os_str().len() < known.path.as_os_str().len() {
                known.path = path;
            }
        } else {
            mounts.push(Mount {
                source,
                path,
                disk: disk.into(),
                more: 0,
            });
        }
    }
    mounts.sort_by(|a, b| (&a.disk, &a.path).cmp(&(&b.disk, &b.path)));
    mounts
}

/// The kernel writes space, tab, newline and backslash as `\\040` and so on.
fn unescape(text: &str) -> String {
    [
        ("\\040", " "),
        ("\\011", "\t"),
        ("\\012", "\n"),
        ("\\134", "\\"),
    ]
    .iter()
    .fold(text.to_owned(), |text, (code, plain)| {
        text.replace(code, plain)
    })
}

/// The source and the disk, pool or server it belongs to. `None` for virtual ones.
fn classify(info: &MountInfo, sys: &Path) -> Option<(String, String)> {
    let kind = info.fs_type.as_str();
    let source = unescape(info.mount_source.as_deref()?);
    if IGNORED.contains(&kind) {
        return None;
    }
    if kind == "zfs" {
        let pool = source.split('/').next()?.to_owned();
        return Some((source, pool));
    }
    if NETWORK.contains(&kind) {
        return Some((source, "network".into()));
    }
    let device = source.strip_prefix("/dev/")?;
    // Names below /dev/mapper are links to the real device.
    let real = std::fs::canonicalize(&source).ok();
    let real = real
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str());
    let disk = whole_disk(sys, real.unwrap_or(device));
    Some((source, disk))
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    const MOUNTS: &str = "\
        42 1 0:35 /@home /home rw shared:1 - btrfs /dev/test9p2 rw,subvol=/@home\n\
        41 1 0:35 /@ / rw shared:1 - btrfs /dev/test9p2 rw,subvol=/@\n\
        43 1 0:28 / /dev/shm rw shared:3 - tmpfs tmpfs rw\n\
        44 1 7:0 / /snap/x ro shared:4 - squashfs /dev/loop0 ro\n\
        45 1 0:50 / /tank rw shared:5 - zfs tank/data rw\n\
        46 1 0:51 / /mnt/dead\\040nas rw shared:6 - nfs4 nas:/export rw\n\
        broken line\n";

    #[test]
    fn groups_subvolumes_and_skips_virtual_file_systems() {
        let mounts = parse(MOUNTS, &Tree::new().roots().sys);
        let found: Vec<_> = mounts
            .iter()
            .map(|m| (&*m.disk, m.path.to_str().unwrap(), m.more))
            .collect();
        let expected = [
            ("network", "/mnt/dead nas", 0),
            ("tank", "/tank", 0),
            ("test9p2", "/", 1),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn dead_mount_does_not_block_the_others() {
        fn query(path: &Path) -> Option<Usage> {
            if path.starts_with("/mnt") {
                thread::sleep(Duration::from_secs(60));
            }
            Some(Usage {
                total: 100,
                used: 40,
                available: 60,
            })
        }
        let tree = Tree::new();
        tree.file("proc/self/mountinfo", MOUNTS);
        let mut collector = MountCollector::new(&tree.roots());
        collector.query = query;
        let start = Instant::now();
        let sample = collector.sample().unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!((sample[0].stalled, sample[0].usage), (true, None));
        assert_eq!(sample[2].usage.unwrap().percent(), Some(40.0));
        collector.sample();
        assert_eq!(
            collector.waiting.len(),
            1,
            "no second call for a waiting mount"
        );
    }

    #[test]
    fn missing_mountinfo() {
        assert_eq!(MountCollector::new(&Tree::new().roots()).sample(), None);
    }
}
