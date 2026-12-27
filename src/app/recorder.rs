//! The last minutes of the whole system, for rewinding. Only in memory.

use std::cmp::Ordering;
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::model::{Alarm, Process, Sample, Snapshot};

const STEP: Duration = Duration::from_secs(1);
/// Samples arrive a little early or late.
const TOLERANCE: Duration = Duration::from_millis(100);
/// Processes kept for each of CPU, memory, disk and GPU.
const TOP: usize = 20;

#[derive(Debug)]
pub struct Recorder {
    /// Oldest first.
    entries: VecDeque<Entry>,
    span: Duration,
    /// When the next entry is wanted.
    due: Option<Instant>,
}

#[derive(Debug)]
struct Entry {
    at: Instant,
    snapshot: Snapshot,
}

impl Recorder {
    pub fn new(span: Duration) -> Self {
        Self {
            entries: VecDeque::new(),
            span,
            due: None,
        }
    }

    pub fn span(&self) -> Duration {
        self.span
    }

    /// Keeps at most one entry per second, however short the interval is.
    pub fn record(&mut self, snapshot: &Snapshot) {
        let Some(at) = snapshot.cpu.at() else {
            return;
        };
        let due = self.due.unwrap_or(at);
        if at + TOLERANCE < due {
            return;
        }
        // The fixed grid keeps the average at one per second.
        let next = due + STEP;
        self.due = Some(if next < at { at + STEP } else { next });
        let processes = match &snapshot.processes {
            Sample::Ready { at, data } => Sample::Ready {
                at: *at,
                data: Arc::new(shorten(data)),
            },
            other => other.clone(),
        };
        self.entries.push_back(Entry {
            at,
            snapshot: Snapshot {
                processes,
                ..snapshot.clone()
            },
        });
        while self
            .entries
            .front()
            .is_some_and(|old| old.at + self.span < at)
        {
            self.entries.pop_front();
        }
    }

    pub fn oldest(&self) -> Option<Instant> {
        Some(self.entries.front()?.at)
    }

    pub fn newest(&self) -> Option<Instant> {
        Some(self.entries.back()?.at)
    }

    pub fn get(&self, at: Instant) -> Option<&Snapshot> {
        let index = self.entries.binary_search_by_key(&at, |entry| entry.at);
        Some(&self.entries.get(index.ok()?)?.snapshot)
    }

    /// Everything up to a moment, newest first.
    pub fn until(&self, at: Instant) -> impl Iterator<Item = &Snapshot> {
        let count = self.entries.partition_point(|entry| entry.at <= at);
        self.entries
            .range(..count)
            .rev()
            .map(|entry| &entry.snapshot)
    }

    /// Time of the entry that is `seconds` away from `from`, but at least one entry.
    /// `None` if that is beyond the newest one.
    pub fn step(&self, from: Instant, seconds: i64) -> Option<Instant> {
        let distance = Duration::from_secs(seconds.unsigned_abs());
        let newest = self.newest()?;
        // The live view shows the same as the newest entry.
        let from = from.min(newest);
        let now = self.nearest(from)?;
        let index = if seconds < 0 {
            let target = from.checked_sub(distance);
            let found = target.and_then(|target| self.nearest(target)).unwrap_or(0);
            found.min(now.saturating_sub(1))
        } else {
            let target = from + distance;
            if target > newest + TOLERANCE {
                return None;
            }
            self.nearest(target)?.max(now + 1)
        };
        Some(self.entries.get(index)?.at)
    }

    fn nearest(&self, at: Instant) -> Option<usize> {
        let after = self.entries.partition_point(|entry| entry.at < at);
        let distance = |index: usize| {
            let entry = self.entries.get(index)?.at;
            Some((entry.max(at) - entry.min(at), index))
        };
        let before = after.checked_sub(1).and_then(distance);
        let nearest = [before, distance(after)].into_iter().flatten().min();
        nearest.map(|(_, index)| index)
    }

    /// The highest CPU usage in each of `count` equal parts of the span, oldest first.
    /// `None` where nothing was recorded.
    pub fn cpu_peaks(&self, count: usize) -> Vec<Option<f64>> {
        let mut peaks = vec![None; count];
        for entry in &self.entries {
            let usage = entry.snapshot.cpu.get().and_then(|cpu| cpu.usage);
            if let (Some(usage), Some(index)) = (usage, self.part(entry.at, count)) {
                let peak = peaks[index].get_or_insert(usage);
                *peak = peak.max(usage);
            }
        }
        peaks
    }

    /// In which of `count` equal parts of the span an alarm began.
    pub fn alarm_starts(&self, count: usize) -> Vec<bool> {
        let mut starts = vec![false; count];
        let mut before: &[Alarm] = &[];
        for entry in &self.entries {
            let alarms = &entry.snapshot.alarms;
            let is_new = |alarm: &Alarm| !before.iter().any(|old| old.is_same(alarm));
            if alarms.iter().any(is_new)
                && let Some(index) = self.part(entry.at, count)
            {
                starts[index] = true;
            }
            before = alarms;
        }
        starts
    }

    /// In which of `count` equal parts of the span a moment lies.
    pub fn part(&self, at: Instant, count: usize) -> Option<usize> {
        let age = self.newest()?.saturating_duration_since(at);
        let share = 1.0 - age.as_secs_f64() / self.span.as_secs_f64();
        let last = count.checked_sub(1)?;
        Some(((share.max(0.0) * count as f64) as usize).min(last))
    }
}

/// The complete list would need too much memory. All processes that matter for any of the
/// four resources stay.
fn shorten(processes: &[Process]) -> Vec<Process> {
    type Order = fn(&Process, &Process) -> Ordering;
    fn compare(a: Option<f64>, b: Option<f64>) -> Ordering {
        a.unwrap_or(0.0).total_cmp(&b.unwrap_or(0.0))
    }
    let orders: [Order; 4] = [
        |a, b| compare(b.cpu, a.cpu),
        |a, b| b.memory.cmp(&a.memory),
        |a, b| compare(b.io, a.io),
        |a, b| compare(b.gpu, a.gpu),
    ];
    // Many processes doing nothing are no top 20.
    let counts: [fn(&Process) -> bool; 4] = [
        |_| true,
        |_| true,
        |process| process.io.is_some_and(|io| io > 0.0),
        |process| process.gpu.is_some_and(|gpu| gpu > 0.0),
    ];
    let mut kept = HashSet::new();
    let mut indices: Vec<usize> = (0..processes.len()).collect();
    for (order, counts) in orders.into_iter().zip(counts) {
        let order = |&a: &usize, &b: &usize| order(&processes[a], &processes[b]);
        if indices.len() > TOP {
            indices.select_nth_unstable_by(TOP - 1, order);
        }
        let top = indices.iter().take(TOP);
        kept.extend(top.filter(|&&index| counts(&processes[index])));
    }
    let mut kept: Vec<usize> = kept.into_iter().collect();
    kept.sort_unstable();
    kept.into_iter()
        .map(|index| processes[index].clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::processes::tests::process;
    use super::*;
    use crate::model::Cpu;

    const MS: Duration = Duration::from_millis(1);

    fn snapshot(at: Instant, usage: f64) -> Snapshot {
        let cpu = Cpu {
            usage: Some(usage),
            ..Cpu::default()
        };
        Snapshot {
            cpu: Sample::new(at, Some(cpu)),
            ..Snapshot::default()
        }
    }

    fn filled(count: u32, interval: Duration) -> (Recorder, Instant) {
        let start = Instant::now();
        let mut recorder = Recorder::new(Duration::from_secs(600));
        for index in 0..count {
            recorder.record(&snapshot(start + interval * index, f64::from(index)));
        }
        (recorder, start)
    }

    #[test]
    fn one_entry_per_second_at_any_interval() {
        // The first second counts at both ends.
        assert_eq!(filled(1000, MS * 100).0.entries.len(), 101);
        // A little early every time.
        assert_eq!(filled(100, MS * 999).0.entries.len(), 100);
        assert_eq!(filled(10, MS * 5000).0.entries.len(), 10);
        let after = filled(100, MS * 700).0.entries.len();
        assert!((68..=71).contains(&after), "{after} in 70 seconds");
    }

    #[test]
    fn old_entries_are_dropped() {
        let (recorder, start) = filled(1000, MS * 1000);
        assert_eq!(recorder.entries.len(), 601);
        assert_eq!(recorder.oldest(), Some(start + Duration::from_secs(399)));
    }

    #[test]
    fn steps() {
        let (recorder, start) = filled(100, MS * 1001);
        let at = |index: u32| start + MS * 1001 * index;
        let live = at(99) + MS * 500;
        assert_eq!(recorder.step(live, -1), Some(at(98)));
        assert_eq!(recorder.step(at(50), -1), Some(at(49)));
        assert_eq!(recorder.step(at(50), 1), Some(at(51)));
        assert_eq!(recorder.step(at(50), -10), Some(at(40)));
        assert_eq!(
            recorder.step(at(50), -60),
            Some(at(0)),
            "stops at the oldest"
        );
        assert_eq!(recorder.step(at(50), 60), None, "beyond the newest");
        assert_eq!(recorder.step(at(0), -1), Some(at(0)));
        assert_eq!(Recorder::new(STEP).step(live, -1), None);
    }

    #[test]
    fn a_step_always_moves() {
        let (recorder, start) = filled(10, MS * 5000);
        let at = |index: u32| start + MS * 5000 * index;
        assert_eq!(recorder.step(at(5), -1), Some(at(4)));
        assert_eq!(recorder.step(at(5), 1), Some(at(6)));
    }

    #[test]
    fn history_ends_at_the_chosen_moment() {
        let (recorder, start) = filled(10, MS * 1000);
        let usage = |snapshot: &Snapshot| snapshot.cpu.get().unwrap().usage.unwrap();
        let at = start + MS * 3000;
        assert_eq!(recorder.get(at).map(usage), Some(3.0));
        let past: Vec<_> = recorder.until(at).map(usage).collect();
        assert_eq!(past, [3.0, 2.0, 1.0, 0.0]);
    }

    #[test]
    fn peaks_survive_the_scaling() {
        let start = Instant::now();
        let mut recorder = Recorder::new(Duration::from_secs(100));
        for second in 0..50 {
            let usage = if second == 20 { 99.0 } else { 5.0 };
            recorder.record(&snapshot(start + STEP * second, usage));
        }
        let peaks = recorder.cpu_peaks(10);
        assert_eq!(peaks[..5], [None; 5]);
        assert_eq!(peaks.iter().filter(|peak| **peak == Some(99.0)).count(), 1);
        assert_eq!(recorder.part(start + STEP * 49, 10), Some(9));
        assert_eq!(recorder.part(start, 0), None);
    }

    #[test]
    fn top_processes_of_every_resource() {
        let mut list: Vec<_> = (0..200)
            .map(|pid| process(pid, 0, "x", f64::from(pid)))
            .collect();
        for process in &mut list {
            process.memory = 200 - process.id.pid as u64;
        }
        list[100].io = Some(5.0);
        list[90].gpu = Some(5.0);
        let short = shorten(&list);
        let has = |pid| short.iter().any(|process| process.id.pid == pid);
        assert!(has(199) && has(180), "cpu");
        assert!(has(0) && has(19), "memory");
        assert!(has(100) && has(90), "disk and GPU");
        assert!(short.len() <= 4 * TOP);
        assert_eq!(shorten(&list[..5]).len(), 5);
    }
}
