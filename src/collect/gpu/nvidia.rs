//! NVIDIA through NVML, which is loaded at runtime. Not tested on real hardware yet.

use std::collections::HashMap;
use std::path::PathBuf;

use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor, TemperatureThreshold};
use nvml_wrapper::{Device, Nvml};

use super::super::Roots;
use super::super::process::read_id;
use super::GpuBackend;
use crate::model::{Gpu, GpuSource, ProcessId, Temperature};

pub struct Nvidia {
    nvml: Nvml,
    proc: PathBuf,
}

impl Nvidia {
    /// Work of the last seconds as far as the driver remembers it.
    fn processes(&self, device: &Device) -> Vec<(ProcessId, f64)> {
        let samples = device.process_utilization_stats(None).unwrap_or_default();
        let mut newest: HashMap<u32, (u64, u32)> = HashMap::new();
        for sample in samples {
            let entry = newest.entry(sample.pid).or_default();
            if sample.timestamp >= entry.0 {
                *entry = (sample.timestamp, sample.sm_util);
            }
        }
        let known = |(pid, (_, usage)): (u32, (u64, u32))| {
            let id = read_id(&self.proc.join(pid.to_string()))?;
            Some((id, f64::from(usage)))
        };
        newest.into_iter().filter_map(known).collect()
    }

    pub fn new(roots: &Roots) -> Option<Self> {
        match Nvml::init() {
            Ok(nvml) => Some(Self {
                nvml,
                proc: roots.proc.clone(),
            }),
            Err(error) => {
                tracing::info!(%error, "NVML is not available");
                None
            }
        }
    }

    fn gpu(&self, index: u32) -> Option<Gpu> {
        let device = self.nvml.device_by_index(index).ok()?;
        let critical = device
            .temperature_threshold(TemperatureThreshold::Slowdown)
            .ok();
        let temperature = device.temperature(TemperatureSensor::Gpu).ok();
        let memory = device.memory_info().ok();
        Some(Gpu {
            name: device.name().unwrap_or_else(|_| "NVIDIA GPU".into()).into(),
            source: GpuSource::Nvml,
            usage: device.utilization_rates().ok().map(|u| f64::from(u.gpu)),
            engines: Vec::new(),
            mhz: device.clock_info(Clock::Graphics).ok(),
            max_mhz: device.max_clock_info(Clock::Graphics).ok(),
            temperature: temperature.map(|celsius| Temperature {
                celsius: f64::from(celsius),
                critical: critical.map(f64::from),
            }),
            watts: device.power_usage().ok().map(|mw| f64::from(mw) / 1000.0),
            memory: memory.map(|memory| (memory.used, memory.total)),
            processes: self.processes(&device),
            hint: None,
        })
    }
}

impl GpuBackend for Nvidia {
    fn sample(&mut self, _seconds: Option<f64>) -> Vec<Gpu> {
        let count = self.nvml.device_count().unwrap_or(0);
        (0..count).filter_map(|index| self.gpu(index)).collect()
    }
}
