//! GPU time per process through `fdinfo`, the same format for all DRM drivers. Without
//! rights for other users, only the processes of the current user can be read.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::super::process::read_id;
use super::super::rate::delta;
use super::super::{list, read_text};
use crate::model::{Engine, ProcessId};

/// Samples between two searches for new GPU clients, which open every process.
const SEARCH_EVERY: u32 = 10;

/// Nanoseconds of work per engine.
type Times = BTreeMap<Arc<str>, u64>;

pub struct Clients {
    proc: PathBuf,
    address: String,
    /// One `fdinfo` file per client. Finding them is expensive, reading them is not.
    files: HashMap<u64, Client>,
    until_search: u32,
    last: HashMap<u64, Times>,
}

struct Client {
    owner: ProcessId,
    path: PathBuf,
}

/// The work of all readable clients since the last sample.
#[derive(Default)]
pub struct Work {
    pub engines: Vec<Engine>,
    /// Percent of the busiest engine for every process that uses the card.
    pub processes: Vec<(ProcessId, f64)>,
}

impl Clients {
    /// `address` is the PCI address of the card.
    pub fn new(proc: &Path, address: &str) -> Self {
        Self {
            proc: proc.to_owned(),
            address: address.to_owned(),
            files: HashMap::new(),
            until_search: 0,
            last: HashMap::new(),
        }
    }

    pub fn sample(&mut self, seconds: Option<f64>) -> Work {
        if self.until_search == 0 {
            self.search();
            self.until_search = SEARCH_EVERY;
        }
        self.until_search -= 1;
        let mut clients = HashMap::new();
        for (id, file) in &self.files {
            match self.read(&file.path) {
                Some((found, times)) if found == *id => {
                    clients.insert(found, times);
                }
                // The same client may still be open in another process.
                _ => self.until_search = 0,
            }
        }
        self.files.retain(|id, _| clients.contains_key(id));
        let mut total = Times::new();
        let mut owners: HashMap<ProcessId, Times> = HashMap::new();
        for (id, times) in &clients {
            let Some(file) = self.files.get(id) else {
                continue;
            };
            let own = owners.entry(file.owner).or_default();
            for (engine, new) in times {
                // A new client has no base yet; its first value is its whole life.
                let old = self.last.get(id).and_then(|old| old.get(engine));
                let used = old.and_then(|old| delta(*old, *new)).unwrap_or(0);
                *total.entry(Arc::clone(engine)).or_default() += used;
                *own.entry(Arc::clone(engine)).or_default() += used;
            }
        }
        self.last = clients;
        let percent = |time: u64| busy_percent(0, time, seconds?);
        let engine = |(name, time)| Engine {
            name,
            usage: percent(time),
        };
        let busiest = |(id, times): (ProcessId, Times)| {
            let busiest = times.into_values().max().unwrap_or(0);
            Some((id, percent(busiest)?))
        };
        Work {
            engines: total.into_iter().map(engine).collect(),
            processes: owners.into_iter().filter_map(busiest).collect(),
        }
    }

    fn read(&self, file: &Path) -> Option<(u64, Times)> {
        parse_client(&read_text(file)?, &self.address)
    }

    /// Looks through the open files of all processes that we may read.
    fn search(&mut self) {
        self.files.clear();
        let mut processes = list(&self.proc);
        processes.retain(|name| name.parse::<u32>().is_ok());
        for process in processes {
            let process = self.proc.join(process);
            let Ok(files) = fs::read_dir(process.join("fd")) else {
                continue;
            };
            let mut owner = None;
            for file in files.flatten() {
                if !fs::read_link(file.path()).is_ok_and(|to| to.starts_with("/dev/dri")) {
                    continue;
                }
                let path = process.join("fdinfo").join(file.file_name());
                owner = owner.or_else(|| read_id(&process));
                // The same client can be open several times, even in different processes.
                if let (Some(owner), Some((id, _))) = (owner, self.read(&path)) {
                    self.files.entry(id).or_insert(Client { owner, path });
                }
            }
        }
    }
}

pub fn busy_percent(old: u64, new: u64, seconds: f64) -> Option<f64> {
    Some((delta(old, new)? as f64 / (seconds * 1e9) * 100.0).min(100.0))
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
        tree.stat(pid as i32, "app", 0, 7);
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
        assert!(first.engines.iter().all(|engine| engine.usage.is_none()));
        assert!(first.processes.is_empty());
        for (pid, fd) in [(10, 3), (10, 4), (11, 3)] {
            client(&tree, pid, fd, &info(1, 1_500_000_000));
        }
        // A client that appears later must not add its whole past.
        client(&tree, 11, 5, &info(2, 900_000_000_000));
        clients.until_search = 0;
        let work = clients.sample(Some(2.0));
        assert_eq!(&*work.engines[1].name, "render");
        assert_eq!(work.engines[1].usage, Some(25.0));
        assert_eq!(&*work.engines[0].name, "enhance");
        assert_eq!(work.engines[0].usage, Some(0.0));
        let mut processes = work.processes;
        processes.sort_by_key(|(id, _)| *id);
        let usage: Vec<_> = processes.iter().map(|(id, u)| (id.pid, *u)).collect();
        assert_eq!(usage, [(10, 25.0), (11, 0.0)]);
    }

    #[test]
    fn client_survives_in_another_process() {
        let tree = Tree::new();
        client(&tree, 10, 3, &info(1, 1_000_000_000));
        client(&tree, 11, 3, &info(1, 1_000_000_000));
        let mut clients = Clients::new(&tree.roots().proc, ADDRESS);
        clients.sample(None);
        tree.remove("proc/10");
        clients.sample(Some(1.0));
        assert_eq!(clients.until_search, 0, "a new search follows");
        assert!(!clients.sample(Some(1.0)).engines.is_empty());
    }

    #[test]
    fn other_cards_are_ignored() {
        assert_eq!(parse_client(&info(1, 5), "0000:03:00.0"), None);
        assert_eq!(parse_client("pos:\t0\n", ADDRESS), None);
    }
}
