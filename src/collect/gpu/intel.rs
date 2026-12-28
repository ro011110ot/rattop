//! Intel. With `cap_perfmon`, the performance counters of `i915` show all engines.
//! Without it, only the processes of the current user can be added up through `fdinfo`.

use std::io;
use std::path::Path;
use std::sync::Arc;

use super::super::perf::{Counter, parse_cpus, parse_event};
use super::super::{Roots, list, read_number, read_text};
use super::clients::{Clients, busy_percent};
use super::{Card, GpuBackend};
use crate::model::{Engine, Gpu, GpuSource};

const HINT: &str = "all processes: sudo setcap cap_perfmon+ep <path to rattop>";

pub struct Intel {
    card: Card,
    pmu: Option<Pmu>,
    /// Also used with the PMU, which knows nothing about processes.
    clients: Clients,
}

impl Intel {
    pub fn new(roots: &Roots, card: Card) -> Self {
        let pmu = Pmu::open(&roots.sys, &card.address)
            .inspect_err(|error| tracing::info!(%error, "i915 PMU not available, using fdinfo"));
        Self {
            pmu: pmu.ok(),
            clients: Clients::new(&roots.proc, &card.address),
            card,
        }
    }
}

impl GpuBackend for Intel {
    fn sample(&mut self, seconds: Option<f64>) -> Vec<Gpu> {
        let work = self.clients.sample(seconds);
        let (source, engines, hint) = match &mut self.pmu {
            Some(pmu) => (GpuSource::Pmu, pmu.sample(seconds), None),
            None => (GpuSource::OwnProcesses, work.engines, Some(HINT)),
        };
        let clock = |file: &str| read_number(self.card.path.join(file));
        vec![Gpu {
            name: self.card.name.clone(),
            source,
            usage: engines
                .iter()
                .filter_map(|engine| engine.usage)
                .reduce(f64::max),
            engines,
            mhz: clock("gt_act_freq_mhz"),
            max_mhz: clock("gt_max_freq_mhz"),
            temperature: None,
            watts: None,
            memory: None,
            processes: work.processes,
            hint,
        }]
    }
}

struct Pmu {
    engines: Vec<PmuEngine>,
}

struct PmuEngine {
    name: Arc<str>,
    counter: Counter,
    last: Option<u64>,
}

impl Pmu {
    fn open(sys: &Path, address: &str) -> io::Result<Self> {
        let devices = sys.join("bus/event_source/devices");
        // The integrated GPU is `i915`, further cards carry their address.
        let card = devices.join(format!("i915_{}", address.replace(':', "_")));
        let base = if card.is_dir() {
            card
        } else {
            devices.join("i915")
        };
        let missing = || io::Error::from(io::ErrorKind::NotFound);
        let kind = read_number(base.join("type")).ok_or_else(missing)?;
        let cpu = read_text(base.join("cpumask"))
            .and_then(|mask| parse_cpus(&mask).first().copied())
            .unwrap_or(0);
        let mut engines = Vec::new();
        for event in list(base.join("events")) {
            let Some(engine) = event.strip_suffix("-busy") else {
                continue;
            };
            let config = read_text(base.join("events").join(&event))
                .and_then(|text| parse_event(&text))
                .ok_or_else(missing)?;
            engines.push(PmuEngine {
                name: engine_name(engine).into(),
                counter: Counter::open(kind, config, cpu)?,
                last: None,
            });
        }
        if engines.is_empty() {
            return Err(missing());
        }
        Ok(Self { engines })
    }

    fn sample(&mut self, seconds: Option<f64>) -> Vec<Engine> {
        let mut result = Vec::with_capacity(self.engines.len());
        for engine in &mut self.engines {
            let value = engine.counter.read();
            let last = std::mem::replace(&mut engine.last, value);
            result.push(Engine {
                name: Arc::clone(&engine.name),
                usage: last
                    .zip(value)
                    .zip(seconds)
                    .and_then(|((old, new), seconds)| busy_percent(old, new, seconds)),
            });
        }
        result
    }
}

fn engine_name(short: &str) -> String {
    let kind = short.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = &short[kind.len()..];
    let name = match kind {
        "rcs" => "render",
        "bcs" => "copy",
        "vcs" => "video",
        "vecs" => "enhance",
        "ccs" => "compute",
        other => other,
    };
    match number {
        "" | "0" => name.to_owned(),
        number => format!("{name} {number}"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::Tree;
    use super::*;

    const ADDRESS: &str = "0000:00:02.0";

    #[test]
    fn engine_names() {
        assert_eq!(engine_name("vcs1"), "video 1");
        assert_eq!(engine_name("vecs0"), "enhance");
    }

    #[test]
    fn missing_pmu_is_an_error() {
        assert!(Pmu::open(&Tree::new().roots().sys, ADDRESS).is_err());
    }
}
