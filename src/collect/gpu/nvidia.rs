//! NVIDIA through NVML, which is loaded at runtime. Not tested on real hardware yet.

use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor, TemperatureThreshold};

use super::GpuBackend;
use crate::model::{Gpu, GpuSource, Temperature};

pub struct Nvidia {
    nvml: Nvml,
}

impl Nvidia {
    pub fn new() -> Option<Self> {
        match Nvml::init() {
            Ok(nvml) => Some(Self { nvml }),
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
