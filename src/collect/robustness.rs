//! Every file of a whole system goes missing, is empty or has nonsense in it, one after the
//! other. Nothing may crash, and no value may leave its range.

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::time::Duration;

use super::details::DetailsReader;
use super::rate::Now;
use super::testing::{Laptop, Tree};
use super::*;
use crate::model::ProcessId;

/// All collectors with their state, like in the real program but without threads.
struct Machine {
    collectors: Vec<Box<dyn Collector>>,
    details: DetailsReader,
    seconds: u64,
}

impl Machine {
    fn new(tree: &Tree) -> Self {
        let roots = &tree.roots();
        Self {
            collectors: vec![
                Box::new(System::new(roots)),
                Box::new(gpu::GpuCollector::new(roots)),
                Box::new(process::ProcessCollector::new(roots)),
                Box::new(sensors::SensorCollector::new(roots)),
                Box::new(mounts::MountCollector::new(roots)),
            ],
            details: DetailsReader::default(),
            seconds: 100,
        }
    }

    /// One second later.
    fn sample(&mut self, tree: &Tree) -> (Snapshot, ProcessDetails) {
        self.seconds += 1;
        let time = Duration::from_secs(self.seconds);
        let now = Now {
            monotonic: time,
            boot: time,
        };
        let mut snapshot = Snapshot::default();
        for collector in &mut self.collectors {
            if let Some(update) = collector.collect(now) {
                update.store(&mut snapshot);
            }
        }
        let id = ProcessId {
            pid: 100,
            start_time: 90_000,
        };
        let path = tree.roots().proc.join("100");
        (snapshot, self.details.read(&path, id, Some(1.0)))
    }
}

/// Every percentage that has a natural limit.
fn check(snapshot: &Snapshot) {
    let mut percents = Vec::new();
    if let Some(cpu) = snapshot.cpu.get() {
        percents.push(cpu.usage);
        percents.extend(cpu.cores.iter().map(|core| core.usage));
        assert!(cpu.watts.is_none_or(|watts| watts >= 0.0));
    }
    if let Some(memory) = snapshot.memory.get() {
        percents.extend([memory.used_percent(), memory.swap_percent()]);
    }
    if let Some(pressure) = snapshot.pressure.get() {
        for stall in [&pressure.cpu, &pressure.memory, &pressure.io] {
            percents.extend([stall.some, stall.full]);
        }
    }
    percents.push(snapshot.tcp.get().and_then(|tcp| tcp.retransmitted));
    if let Some(disks) = snapshot.disks.get() {
        percents.extend(disks.iter().map(|disk| disk.busy));
    }
    if let Some(battery) = snapshot.battery.get() {
        percents.push(battery.percent);
    }
    if let Some(gpus) = snapshot.gpus.get() {
        percents.extend(gpus.iter().map(|gpu| gpu.usage));
    }
    for percent in percents.into_iter().flatten() {
        assert!((0.0..=100.0).contains(&percent), "{percent} %");
    }
}

#[test]
fn complete_laptop() {
    let tree = Laptop::new().build();
    let mut machine = Machine::new(&tree);
    machine.sample(&tree);
    // Half of the time was idle.
    tree.file(
        "proc/stat",
        "cpu 1050 10 500 9050 100 20 30\ncpu0 1\ncpu1 1\n",
    );
    let (snapshot, details) = machine.sample(&tree);
    check(&snapshot);
    let cpu = snapshot.cpu.get().unwrap();
    assert_eq!((cpu.cores.len(), cpu.usage), (2, Some(50.0)));
    assert_eq!(cpu.watts, Some(0.0));
    let memory = snapshot.memory.get().unwrap();
    assert_eq!(memory.used_percent(), Some(37.5));
    assert!(memory.arc.is_some() && memory.zram.is_some());
    assert_eq!(
        snapshot.pressure.get().unwrap().memory.full,
        Some(0.0),
        "measured, not missing"
    );
    assert_eq!(snapshot.network.get().unwrap()[0].down, Some(0.0));
    assert_eq!(snapshot.tcp.get().unwrap().connections, Some(40));
    assert!(!snapshot.disks.get().unwrap().is_empty());
    let sensors = snapshot.sensors.get().unwrap();
    assert_eq!(sensors.package.unwrap().celsius, 54.0);
    assert_eq!(snapshot.battery.get().unwrap().percent, Some(80.0));
    let gpus = snapshot.gpus.get().unwrap();
    let names: Vec<_> = gpus.iter().map(|gpu| &*gpu.name).collect();
    assert_eq!(names, ["Intel ffff", "AMD ffff"]);
    assert_eq!((gpus[0].usage, gpus[1].usage), (Some(0.0), Some(37.0)));
    let processes = snapshot.processes.get().unwrap();
    assert_eq!(processes.len(), 2);
    assert!(processes.iter().any(|process| process.gpu == Some(0.0)));
    let filesystems = snapshot.filesystems.get().unwrap();
    assert_eq!(filesystems.len(), 1, "subvolumes are one entry");
    assert_eq!(details.threads, Some(5));
    assert_eq!(details.proportional, Some(80_000 * 1024));
}

fn overwrite(tree: &Tree, path: &str, content: Option<&[u8]>) {
    let root = tree.roots().proc;
    let path = root.parent().unwrap_or(Path::new("/")).join(path);
    match content {
        Some(content) => fs::write(path, content).unwrap(),
        None => {
            // Writing the good content again brings it back.
            let _ = fs::remove_file(path);
        }
    }
}

/// The same text with other numbers.
fn numbers(text: &str, new: &str) -> Vec<u8> {
    let words = text.split_inclusive(char::is_whitespace);
    let replace = |word: &str| match word.trim().parse::<f64>() {
        Ok(_) => word.replace(word.trim(), new),
        Err(_) => word.to_owned(),
    };
    words.map(replace).collect::<String>().into_bytes()
}

#[test]
fn broken_files_never_crash() {
    let laptop = &Laptop::new();
    let problems: Vec<String> = thread::scope(|scope| {
        // Every part has its own files, so they can run at the same time.
        let parts = laptop.files.chunks(laptop.files.len().div_ceil(4));
        let threads: Vec<_> = parts
            .map(|files| scope.spawn(|| break_each(&laptop.build(), files)))
            .collect();
        let results = threads.into_iter().map(|thread| thread.join().unwrap());
        results.flatten().collect()
    });
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Returns what went wrong.
fn break_each(tree: &Tree, files: &[(&str, String)]) -> Vec<String> {
    let mut problems = Vec::new();
    for (path, good) in files {
        let cases: [(&str, Option<Vec<u8>>); 9] = [
            ("missing", None),
            ("empty", Some(Vec::new())),
            ("half", Some(good.as_bytes()[..good.len() / 2].to_vec())),
            ("not UTF-8", Some(vec![0xff, 0x00, 0xfe, b'\n'])),
            ("words", Some(b"some words: here\n".to_vec())),
            ("zero", Some(numbers(good, "0"))),
            ("negative", Some(numbers(good, "-7"))),
            ("largest", Some(numbers(good, "18446744073709551615"))),
            ("NaN", Some(numbers(good, "NaN"))),
        ];
        for (name, content) in cases {
            let run = || {
                // Broken while it runs, still broken, and good again.
                let mut machine = Machine::new(tree);
                check(&machine.sample(tree).0);
                overwrite(tree, path, content.as_deref());
                check(&machine.sample(tree).0);
                check(&machine.sample(tree).0);
                // Broken from the start.
                let mut late = Machine::new(tree);
                check(&late.sample(tree).0);
                check(&late.sample(tree).0);
                overwrite(tree, path, Some(good.as_bytes()));
                check(&machine.sample(tree).0);
                check(&late.sample(tree).0);
            };
            if catch_unwind(AssertUnwindSafe(run)).is_err() {
                problems.push(format!("{path}: {name}"));
            }
            overwrite(tree, path, Some(good.as_bytes()));
        }
    }
    problems
}
