//! Values for other programs. Command lines are never part of it, because they can contain
//! passwords.

mod json;
mod prometheus;

use std::collections::HashMap;
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};

use crate::collect::{self, Pace, Roots, Source, Update, Watched};
use crate::model::{Sample, Snapshot};

pub use json::json;
pub use prometheus::Exporter;

/// For slow sources, in addition to the interval.
const PATIENCE: Duration = Duration::from_secs(3);

/// Runs all collectors until every value is there. Rates need two samples.
pub fn measure(roots: &Roots, interval: Duration) -> Result<Snapshot> {
    let (sender, receiver) = sync_channel(64);
    let pace = Pace::new(interval);
    let _plugins = collect::start(roots, &pace, &Watched::default(), &sender, |update| update)?;
    drop(sender);
    let deadline = Instant::now() + interval + PATIENCE;
    let mut snapshot = Snapshot::default();
    let mut processes = None;
    let mut counts: HashMap<Source, u32> = HashMap::new();
    while !is_complete(&counts, &snapshot, roots.plugins.len()) {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok(update) = receiver.recv_timeout(left) else {
            break;
        };
        if let Some(source) = update.source() {
            let step = if matches!(update, Update::Failed(_)) {
                2
            } else {
                1
            };
            *counts.entry(source).or_default() += step;
        }
        match update {
            Update::Processes(list) => processes = Some(list),
            update => update.store(&mut snapshot),
        }
    }
    // Last, so that the GPU usage of the processes is known.
    if let Some(processes) = processes {
        snapshot.set_processes(processes);
    }
    ensure!(
        snapshot.cpu.get().is_some() || snapshot.memory.get().is_some(),
        "nothing could be measured, is /proc mounted?"
    );
    Ok(snapshot)
}

fn is_complete(counts: &HashMap<Source, u32>, snapshot: &Snapshot, plugins: usize) -> bool {
    let count = |source| counts.get(&source).copied().unwrap_or(0);
    // Without a graphics card, there is only one message.
    let has_gpu = snapshot.gpus.get().is_some();
    let answers = snapshot.plugins.iter();
    let answers = answers.filter(|plugin| !matches!(plugin.report, Sample::Pending));
    count(Source::System) >= 2
        && count(Source::Processes) >= 2
        && count(Source::Sensors) >= 1
        && count(Source::Filesystems) >= 1
        && count(Source::Gpus) >= if has_gpu { 2 } else { 1 }
        && answers.count() == plugins
}
