//! Decides when a value has been too high for too long, and when that is over.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::model::{Alarm, AlarmMetric, BatteryState, Snapshot};

/// A value has to be back to normal for this long before the alarm ends.
const CALM: Duration = Duration::from_secs(5);
/// After a longer break without samples, nobody knows what happened in between.
const GAP: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rule {
    pub metric: AlarmMetric,
    pub limit: f64,
    /// The alarm ends only beyond this value, so that it does not flicker at the limit.
    pub clear: f64,
    /// How long the limit has to be exceeded.
    pub time: Duration,
}

impl Rule {
    pub fn new(metric: AlarmMetric, limit: f64, seconds: u64) -> Self {
        Self {
            metric,
            limit,
            clear: Self::default_clear(metric, limit),
            time: Duration::from_secs(seconds),
        }
    }

    pub fn default_clear(metric: AlarmMetric, limit: f64) -> f64 {
        if metric.counts_down() {
            limit + 5.0
        } else {
            limit - (limit / 2.0).min(5.0)
        }
    }

    pub fn defaults() -> Vec<Self> {
        vec![
            Self::new(AlarmMetric::Cpu, 95.0, 60),
            Self::new(AlarmMetric::Memory, 95.0, 30),
            Self::new(AlarmMetric::Temperature, 95.0, 10),
            Self::new(AlarmMetric::DiskSpace, 95.0, 10),
            Self::new(AlarmMetric::PressureMemory, 20.0, 10),
            Self::new(AlarmMetric::Battery, 10.0, 10),
        ]
    }

    fn is_exceeded(&self, value: f64) -> bool {
        if self.metric.counts_down() {
            value <= self.limit
        } else {
            value >= self.limit
        }
    }

    fn is_normal(&self, value: f64) -> bool {
        if self.metric.counts_down() {
            value > self.clear
        } else {
            value < self.clear
        }
    }
}

/// The start or the end of an alarm.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub text: String,
    pub started: bool,
}

#[derive(Debug)]
pub struct Alarms {
    rules: Vec<Rule>,
    states: Vec<State>,
    last: Option<Instant>,
}

/// Exists only while a limit is exceeded or an alarm is on.
#[derive(Debug)]
struct State {
    rule: usize,
    alarm: Alarm,
    active: bool,
    calm_since: Option<Instant>,
}

impl Alarms {
    pub fn new(rules: Vec<Rule>) -> Self {
        Self {
            rules,
            states: Vec::new(),
            last: None,
        }
    }

    pub fn active(&self) -> Vec<Alarm> {
        let active = self.states.iter().filter(|state| state.active);
        active.map(|state| state.alarm.clone()).collect()
    }

    pub fn update(&mut self, snapshot: &Snapshot, at: Instant) -> Vec<Notice> {
        let gap = self.last.replace(at);
        if gap.is_some_and(|last| at.saturating_duration_since(last) > GAP) {
            self.states.retain(|state| state.active);
        }
        let mut notices = Vec::new();
        for (index, rule) in self.rules.iter().enumerate() {
            let values = values(rule.metric, snapshot);
            for (name, value) in &values {
                let known = |state: &State| state.rule == index && state.alarm.name() == *name;
                if rule.is_exceeded(*value) && !self.states.iter().any(known) {
                    self.states.push(State {
                        rule: index,
                        alarm: Alarm {
                            metric: rule.metric,
                            name: name.map(Arc::from),
                            value: *value,
                            since: at,
                        },
                        active: false,
                        calm_since: None,
                    });
                }
            }
            self.states.retain_mut(|state| {
                if state.rule != index {
                    return true;
                }
                let mut found = values.iter();
                let value = found.find(|(name, _)| *name == state.alarm.name());
                let value = value.map(|(_, value)| *value);
                state.keep(rule, value, at, &mut notices)
            });
        }
        notices
    }
}

impl State {
    fn keep(
        &mut self,
        rule: &Rule,
        value: Option<f64>,
        at: Instant,
        notices: &mut Vec<Notice>,
    ) -> bool {
        let passed = |since: Instant| at.saturating_duration_since(since);
        if let Some(value) = value {
            self.alarm.value = value;
        }
        if !self.active {
            if !value.is_some_and(|value| rule.is_exceeded(value)) {
                return false;
            }
            if passed(self.alarm.since) >= rule.time {
                self.active = true;
                let seconds = rule.time.as_secs();
                let sign = if rule.metric.counts_down() {
                    "<="
                } else {
                    ">="
                };
                notices.push(Notice {
                    text: format!(
                        "Alarm: {} ({sign} {}{} for {seconds} s)",
                        self.alarm.text(),
                        rule.limit,
                        rule.metric.unit(),
                    ),
                    started: true,
                });
            }
            return true;
        }
        // A value that has disappeared, such as an unplugged disk, ends the alarm too.
        if value.is_some_and(|value| !rule.is_normal(value)) {
            self.calm_since = None;
            return true;
        }
        if passed(*self.calm_since.get_or_insert(at)) < CALM {
            return true;
        }
        notices.push(Notice {
            text: format!("Alarm is over: {}", self.alarm.text()),
            started: false,
        });
        false
    }
}

/// All current values of a metric, with a name if there can be several.
fn values(metric: AlarmMetric, snapshot: &Snapshot) -> Vec<(Option<&str>, f64)> {
    let single = |value: Option<f64>| value.map(|value| (None, value)).into_iter().collect();
    let pressure = snapshot.pressure.get();
    match metric {
        AlarmMetric::Cpu => single(snapshot.cpu.get().and_then(|cpu| cpu.usage)),
        AlarmMetric::Memory => single(snapshot.memory.get().and_then(|m| m.used_percent())),
        AlarmMetric::Swap => single(snapshot.memory.get().and_then(|m| m.swap_percent())),
        AlarmMetric::Temperature => {
            let package = snapshot.sensors.get().and_then(|sensors| sensors.package);
            single(package.map(|package| package.celsius))
        }
        AlarmMetric::PressureCpu => single(pressure.and_then(|p| p.cpu.some)),
        AlarmMetric::PressureMemory => single(pressure.and_then(|p| p.memory.some)),
        AlarmMetric::PressureIo => single(pressure.and_then(|p| p.io.some)),
        AlarmMetric::Battery => {
            let battery = snapshot.battery.get();
            let battery = battery.filter(|b| b.state == BatteryState::Discharging);
            single(battery.and_then(|battery| battery.percent))
        }
        AlarmMetric::Gpu => {
            let gpus = snapshot.gpus.get().map_or(&[][..], Vec::as_slice);
            let values = gpus
                .iter()
                .filter_map(|gpu| Some((Some(&*gpu.name), gpu.usage?)));
            values.collect()
        }
        AlarmMetric::DiskSpace => {
            let filesystems = snapshot.filesystems.get().map_or(&[][..], Vec::as_slice);
            let percent = |fs: &crate::model::Filesystem| fs.usage?.percent();
            let values = filesystems
                .iter()
                .filter_map(|fs| Some((Some(&*fs.mount), percent(fs)?)));
            values.collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Battery, Cpu, Filesystem, Sample, Usage};

    fn snapshot(usage: Option<f64>) -> Snapshot {
        let cpu = Cpu {
            usage,
            ..Cpu::default()
        };
        Snapshot {
            cpu: Sample::new(Instant::now(), Some(cpu)),
            ..Snapshot::default()
        }
    }

    /// Applies one value per second and returns when something started or ended.
    fn run(alarms: &mut Alarms, start: Instant, values: &[Option<f64>]) -> Vec<(usize, bool)> {
        let mut events = Vec::new();
        for (second, value) in values.iter().enumerate() {
            let at = start + Duration::from_secs(second as u64);
            for notice in alarms.update(&snapshot(*value), at) {
                events.push((second, notice.started));
            }
        }
        events
    }

    fn cpu_rule(seconds: u64) -> Alarms {
        Alarms::new(vec![Rule::new(AlarmMetric::Cpu, 90.0, seconds)])
    }

    #[test]
    fn short_peaks_are_no_alarm() {
        let mut values = vec![Some(100.0); 5];
        values.push(Some(50.0));
        values.extend([Some(100.0); 5]);
        assert_eq!(run(&mut cpu_rule(5), Instant::now(), &values), []);
    }

    #[test]
    fn hysteresis_prevents_flicker() {
        let mut values = vec![Some(95.0); 11];
        // Just below the limit, but not below 85.
        values.extend([86.0, 91.0, 86.0, 89.0].map(Some).repeat(10));
        let calm = values.len();
        values.extend([Some(50.0); 3]);
        // A short dip is not the end either.
        values.push(Some(99.0));
        values.extend([Some(50.0); 10]);
        let events = run(&mut cpu_rule(10), Instant::now(), &values);
        assert_eq!(events, [(10, true), (calm + 4 + 5, false)]);
    }

    #[test]
    fn missing_values_are_no_alarm_and_end_one() {
        assert_eq!(run(&mut cpu_rule(2), Instant::now(), &[None; 10]), []);
        let values = [vec![Some(99.0); 4], vec![None; 7]].concat();
        let events = run(&mut cpu_rule(2), Instant::now(), &values);
        assert_eq!(events, [(2, true), (9, false)]);
    }

    #[test]
    fn a_break_without_samples_does_not_count() {
        let mut alarms = cpu_rule(60);
        let start = Instant::now();
        assert!(alarms.update(&snapshot(Some(99.0)), start).is_empty());
        let later = start + Duration::from_secs(3600);
        assert!(alarms.update(&snapshot(Some(99.0)), later).is_empty());
    }

    #[test]
    fn every_file_system_has_its_own_alarm() {
        let filesystem = |mount: &str, used| Filesystem {
            disk: "sda".into(),
            mount: mount.into(),
            more_mounts: 0,
            usage: Some(Usage {
                total: 100,
                used,
                available: 100 - used,
            }),
            stalled: false,
        };
        let list = vec![
            filesystem("/", 97),
            filesystem("/a", 50),
            filesystem("/b", 99),
        ];
        let snapshot = Snapshot {
            filesystems: Sample::new(Instant::now(), Some(list)),
            ..Snapshot::default()
        };
        let mut alarms = Alarms::new(vec![Rule::new(AlarmMetric::DiskSpace, 95.0, 0)]);
        assert_eq!(alarms.update(&snapshot, Instant::now()).len(), 2);
        let texts: Vec<_> = alarms.active().iter().map(Alarm::text).collect();
        assert_eq!(texts, ["disk / 97%", "disk /b 99%"]);
    }

    #[test]
    fn battery_counts_down_and_only_while_discharging() {
        let snapshot = |percent, state| Snapshot {
            battery: Sample::new(
                Instant::now(),
                Some(Battery {
                    percent: Some(percent),
                    state,
                    watts: None,
                    seconds: None,
                }),
            ),
            ..Snapshot::default()
        };
        let mut alarms = Alarms::new(vec![Rule::new(AlarmMetric::Battery, 10.0, 0)]);
        let start = Instant::now();
        let mut at = |second, percent, state| {
            let at = start + Duration::from_secs(second);
            alarms.update(&snapshot(percent, state), at).len()
        };
        assert_eq!(at(0, 50.0, BatteryState::Discharging), 0);
        assert_eq!(at(1, 9.0, BatteryState::Charging), 0);
        assert_eq!(at(2, 9.0, BatteryState::Discharging), 1);
        assert_eq!(at(3, 9.0, BatteryState::Charging), 0);
        assert_eq!(at(8, 9.0, BatteryState::Charging), 1, "the charger ends it");
    }
}
