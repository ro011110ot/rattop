//! AMD through the files of the `amdgpu` driver. Not tested on real hardware yet.

use std::path::PathBuf;

use super::super::sensors::celsius;
use super::super::{Roots, list, read_number};
use super::clients::Clients;
use super::{Card, GpuBackend};
use crate::model::{Gpu, GpuSource, Temperature};

pub struct Amd {
    card: Card,
    hwmon: Option<PathBuf>,
    clients: Clients,
}

impl Amd {
    pub fn new(roots: &Roots, card: Card) -> Self {
        let base = card.path.join("device/hwmon");
        let hwmon = list(&base).first().map(|name| base.join(name));
        let clients = Clients::new(&roots.proc, &card.address);
        Self {
            card,
            hwmon,
            clients,
        }
    }

    fn sensor(&self, file: &str) -> Option<u64> {
        read_number(self.hwmon.as_ref()?.join(file))
    }
}

impl GpuBackend for Amd {
    fn sample(&mut self, seconds: Option<f64>) -> Vec<Gpu> {
        let processes = self.clients.sample(seconds).processes;
        let device = self.card.path.join("device");
        let number = |file: &str| read_number::<u64>(device.join(file));
        let hwmon = self.hwmon.as_deref();
        let temperature = hwmon.and_then(|hwmon| {
            Some(Temperature {
                celsius: celsius(&hwmon.join("temp1_input"))?,
                critical: celsius(&hwmon.join("temp1_crit")).filter(|value| *value > 40.0),
            })
        });
        let microwatts = self
            .sensor("power1_average")
            .or_else(|| self.sensor("power1_input"));
        vec![Gpu {
            name: self.card.name.clone(),
            source: GpuSource::Sysfs,
            usage: number("gpu_busy_percent").map(|value| value.min(100) as f64),
            engines: Vec::new(),
            mhz: self
                .sensor("freq1_input")
                .and_then(|hertz| u32::try_from(hertz / 1_000_000).ok()),
            max_mhz: None,
            temperature,
            watts: microwatts.map(|value| value as f64 / 1e6),
            memory: number("mem_info_vram_used").zip(number("mem_info_vram_total")),
            processes,
            hint: None,
        }]
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::Tree;
    use super::*;

    #[test]
    fn missing_values_stay_missing() {
        let tree = Tree::new();
        let device = "sys/class/drm/card0/device";
        tree.file(&format!("{device}/gpu_busy_percent"), "37\n")
            .file(&format!("{device}/hwmon/hwmon4/temp1_input"), "61000\n")
            .file(
                &format!("{device}/hwmon/hwmon4/freq1_input"),
                "1500000000\n",
            );
        let card = Card {
            path: tree.roots().sys.join("class/drm/card0"),
            address: String::new(),
            name: "AMD test".into(),
        };
        let gpu = Amd::new(&tree.roots(), card).sample(None).remove(0);
        assert_eq!((gpu.usage, gpu.mhz), (Some(37.0), Some(1500)));
        assert_eq!(gpu.temperature.unwrap().celsius, 61.0);
        assert_eq!((gpu.watts, gpu.memory), (None, None));
    }
}
