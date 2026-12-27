use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use super::rate::Now;
use super::{Collector, Roots, Update, battery, list, read_number, read_text};
use crate::model::{CoreLocation, Fan, Sample, Sensors, Temperature};

/// hwmon drivers that measure the CPU.
const CPU_DRIVERS: [&str; 5] = [
    "coretemp",
    "k10temp",
    "zenpower",
    "cpu_thermal",
    "scpi_sensors",
];
const CPU_ZONES: [&str; 3] = ["x86_pkg_temp", "cpu-thermal", "cpu_thermal"];

pub struct SensorCollector {
    roots: Roots,
}

impl SensorCollector {
    pub fn new(roots: &Roots) -> Self {
        Self {
            roots: roots.clone(),
        }
    }

    fn sample(&self) -> Option<Sensors> {
        let hwmon = self.roots.sys.join("class/hwmon");
        let mut sensors = Sensors::default();
        for chip in list(&hwmon) {
            let path = hwmon.join(chip);
            let driver = read_text(path.join("name")).unwrap_or_default();
            read_fans(&path, &mut sensors);
            if CPU_DRIVERS.contains(&driver.as_str()) {
                read_chip(&path, &mut sensors);
            }
        }
        if sensors.package.is_none() {
            sensors.package = self.thermal_zone();
        }
        let found = sensors.package.is_some() || !sensors.cores.is_empty();
        (found || !sensors.fans.is_empty()).then_some(sensors)
    }

    fn thermal_zone(&self) -> Option<Temperature> {
        let base = self.roots.sys.join("class/thermal");
        list(&base).iter().find_map(|zone| {
            let path = base.join(zone);
            let kind = read_text(path.join("type"))?;
            CPU_ZONES.contains(&kind.as_str()).then_some(())?;
            Some(Temperature {
                celsius: celsius(&path.join("temp"))?,
                critical: None,
            })
        })
    }
}

impl Collector for SensorCollector {
    fn collect(&mut self, _now: Now) -> Option<Update> {
        let sensors = self.sample();
        let battery = battery::read(&self.roots);
        let at = Instant::now();
        Some(Update::Sensors {
            sensors: Sample::new(at, sensors),
            battery: Sample::new(at, battery),
        })
    }
}

fn read_fans(path: &Path, sensors: &mut Sensors) {
    for file in list(path) {
        let number = file
            .strip_prefix("fan")
            .and_then(|rest| rest.strip_suffix("_input"));
        let Some(number) = number else {
            continue;
        };
        // 65535 is what some firmware reports while the fan changes its speed.
        let rpm = read_number(path.join(&file)).filter(|rpm| *rpm < 65_535);
        if let Some(rpm) = rpm {
            let name = read_text(path.join(format!("fan{number}_label"))).unwrap_or_default();
            sensors.fans.push(Fan { name, rpm });
        }
    }
}

fn read_chip(path: &Path, sensors: &mut Sensors) {
    let mut package_id = 0;
    let mut cores = HashMap::new();
    let mut best: Option<(u8, Temperature)> = None;
    for file in list(path) {
        let Some(number) = file
            .strip_prefix("temp")
            .and_then(|rest| rest.strip_suffix("_input"))
        else {
            continue;
        };
        let part = |name: &str| path.join(format!("temp{number}_{name}"));
        let Some(value) = celsius(&part("input")) else {
            continue;
        };
        let temperature = Temperature {
            celsius: value,
            critical: limit(&part("crit")).or_else(|| limit(&part("max"))),
        };
        let label = read_text(part("label")).unwrap_or_default();
        if let Some(core) = label.strip_prefix("Core ").and_then(|id| id.parse().ok()) {
            cores.insert(core, temperature);
            continue;
        }
        // Tctl can contain an offset, so Tdie is better if both exist.
        let rank = match label.as_str() {
            "Tdie" => 3,
            "Tctl" => 2,
            label if label.starts_with("Package id") => {
                package_id = label
                    .rsplit(' ')
                    .next()
                    .and_then(|id| id.parse().ok())
                    .unwrap_or(0);
                3
            }
            _ => 1,
        };
        if best.is_none_or(|(old, _)| rank > old) {
            best = Some((rank, temperature));
        }
    }
    for (core, temperature) in cores {
        let location = CoreLocation {
            package: package_id,
            core,
        };
        sensors.cores.insert(location, temperature);
    }
    // With several packages, the hottest one counts.
    if let Some((_, new)) = best
        && sensors.package.is_none_or(|old| new.celsius > old.celsius)
    {
        sensors.package = Some(new);
    }
}

pub fn celsius(path: &Path) -> Option<f64> {
    let value = read_number::<i64>(path)? as f64 / 1000.0;
    (-50.0..=200.0).contains(&value).then_some(value)
}

/// Some drivers report 0 or a huge number if they do not know the limit.
fn limit(path: &Path) -> Option<f64> {
    celsius(path).filter(|value| (40.0..=150.0).contains(value))
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    #[test]
    fn intel_package_and_cores() {
        let tree = Tree::new();
        let chip = "sys/class/hwmon/hwmon3";
        for (file, value) in [
            ("name", "coretemp\n"),
            ("temp1_input", "54000\n"),
            ("temp1_label", "Package id 1\n"),
            ("temp1_crit", "100000\n"),
            ("temp2_input", "51000\n"),
            ("temp2_label", "Core 0\n"),
            ("temp2_crit", "0\n"),
            ("temp2_max", "90000\n"),
            ("temp3_input", "broken\n"),
        ] {
            tree.file(&format!("{chip}/{file}"), value);
        }
        tree.file("sys/class/hwmon/hwmon0/name", "nvme\n")
            .file("sys/class/hwmon/hwmon0/temp1_input", "99000\n");
        let sensors = SensorCollector::new(&tree.roots()).sample().unwrap();
        let package = Temperature {
            celsius: 54.0,
            critical: Some(100.0),
        };
        assert_eq!(sensors.package, Some(package));
        let core = sensors.cores[&CoreLocation {
            package: 1,
            core: 0,
        }];
        assert_eq!((core.celsius, core.critical), (51.0, Some(90.0)));
    }

    #[test]
    fn falls_back_to_a_thermal_zone() {
        let tree = Tree::new();
        tree.file("sys/class/thermal/thermal_zone0/type", "acpitz\n")
            .file("sys/class/thermal/thermal_zone0/temp", "20000\n")
            .file("sys/class/thermal/thermal_zone1/type", "x86_pkg_temp\n")
            .file("sys/class/thermal/thermal_zone1/temp", "47000\n");
        let sensors = SensorCollector::new(&tree.roots()).sample().unwrap();
        assert_eq!(sensors.package.unwrap().celsius, 47.0);
    }

    #[test]
    fn fans_without_nonsense() {
        let tree = Tree::new();
        let chip = "sys/class/hwmon/hwmon5";
        tree.file(&format!("{chip}/fan1_input"), "2900\n")
            .file(&format!("{chip}/fan2_input"), "65535\n")
            .file(&format!("{chip}/fan3_input"), "0\n")
            .file(&format!("{chip}/fan3_label"), "rear\n");
        let sensors = SensorCollector::new(&tree.roots()).sample().unwrap();
        let fans: Vec<_> = sensors.fans.iter().map(|f| (&*f.name, f.rpm)).collect();
        assert_eq!(fans, [("", 2900), ("rear", 0)]);
    }

    #[test]
    fn server_without_sensors() {
        assert_eq!(SensorCollector::new(&Tree::new().roots()).sample(), None);
    }
}
