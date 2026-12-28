//! The format of `--once --json`. The types are separate from the model, so that a change
//! inside of the program does not change the format by accident.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use serde::Serialize;

use crate::app::group_totals;
use crate::model::{BatteryState, Sample, Snapshot, Stall};

/// Grows when a field disappears or changes its meaning. New fields can come at any time.
const SCHEMA_VERSION: u32 = 1;

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u32,
    rattop_version: &'static str,
    host: &'a str,
    unix_time: u64,
    interval_seconds: f64,
    cpu: Option<Cpu<'a>>,
    memory: Option<Memory>,
    pressure: Option<Pressure>,
    disks: Option<Vec<Disk<'a>>>,
    filesystems: Option<Vec<Filesystem<'a>>>,
    network: Option<Vec<Interface<'a>>>,
    tcp: Option<Tcp>,
    fans: Option<Vec<Fan<'a>>>,
    battery: Option<Battery>,
    gpus: Option<Vec<Gpu<'a>>>,
    groups: Option<Vec<Group>>,
    processes: Option<Vec<Process<'a>>>,
    plugins: Vec<Plugin<'a>>,
}

#[derive(Serialize)]
struct Cpu<'a> {
    name: Option<&'a str>,
    usage_percent: Option<f64>,
    user_percent: Option<f64>,
    system_percent: Option<f64>,
    iowait_percent: Option<f64>,
    steal_percent: Option<f64>,
    mhz: Option<u32>,
    temperature_celsius: Option<f64>,
    watts: Option<f64>,
    load: Option<[f64; 3]>,
    uptime_seconds: Option<f64>,
    governor: Option<&'a str>,
    energy_preference: Option<&'a str>,
    core_throttle_events: Option<u64>,
    package_throttle_events: Option<u64>,
    cores: Vec<Core>,
}

#[derive(Serialize)]
struct Core {
    id: usize,
    usage_percent: Option<f64>,
    mhz: Option<u32>,
    temperature_celsius: Option<f64>,
}

#[derive(Serialize)]
struct Memory {
    total_bytes: u64,
    used_bytes: Option<u64>,
    available_bytes: Option<u64>,
    used_percent: Option<f64>,
    cached_bytes: Option<u64>,
    swap_total_bytes: u64,
    swap_used_bytes: u64,
    zram_original_bytes: Option<u64>,
    zram_stored_bytes: Option<u64>,
    zfs_cache_bytes: Option<u64>,
}

/// Share of the time that tasks had to wait.
#[derive(Serialize)]
struct Pressure {
    cpu: Waiting,
    memory: Waiting,
    io: Waiting,
}

#[derive(Serialize)]
struct Waiting {
    some_percent: Option<f64>,
    full_percent: Option<f64>,
}

#[derive(Serialize)]
struct Disk<'a> {
    name: &'a str,
    read_bytes_per_second: Option<f64>,
    write_bytes_per_second: Option<f64>,
    busy_percent: Option<f64>,
}

#[derive(Serialize)]
struct Filesystem<'a> {
    mount: &'a str,
    disk: &'a str,
    total_bytes: Option<u64>,
    used_bytes: Option<u64>,
    available_bytes: Option<u64>,
    used_percent: Option<f64>,
    /// It does not answer, and the values are old.
    stalled: bool,
}

#[derive(Serialize)]
struct Interface<'a> {
    name: &'a str,
    up: bool,
    physical: bool,
    receive_bytes_per_second: Option<f64>,
    transmit_bytes_per_second: Option<f64>,
    link_bytes_per_second: Option<f64>,
}

#[derive(Serialize)]
struct Tcp {
    /// Over the last seconds. `null` with little traffic.
    retransmitted_percent: Option<f64>,
    connections: Option<u64>,
}

#[derive(Serialize)]
struct Fan<'a> {
    name: &'a str,
    rpm: u32,
}

#[derive(Serialize)]
struct Battery {
    percent: Option<f64>,
    state: &'static str,
    watts: Option<f64>,
    remaining_seconds: Option<f64>,
}

#[derive(Serialize)]
struct Gpu<'a> {
    name: &'a str,
    /// Says whether all processes are included.
    source: &'static str,
    usage_percent: Option<f64>,
    engines: Vec<Engine<'a>>,
    mhz: Option<u32>,
    max_mhz: Option<u32>,
    temperature_celsius: Option<f64>,
    watts: Option<f64>,
    memory_used_bytes: Option<u64>,
    memory_total_bytes: Option<u64>,
}

#[derive(Serialize)]
struct Engine<'a> {
    name: &'a str,
    usage_percent: Option<f64>,
}

#[derive(Serialize)]
struct Group {
    kind: &'static str,
    name: String,
    processes: usize,
    /// 100 is one core.
    cpu_percent: Option<f64>,
    memory_bytes: u64,
    disk_bytes_per_second: Option<f64>,
    gpu_percent: Option<f64>,
}

#[derive(Serialize)]
struct Process<'a> {
    pid: i32,
    parent_pid: i32,
    name: &'a str,
    user: &'a str,
    group_kind: &'static str,
    group_name: &'a str,
    state: char,
    nice: i64,
    /// 100 is one core.
    cpu_percent: Option<f64>,
    cpu_seconds: f64,
    age_seconds: Option<f64>,
    memory_bytes: u64,
    disk_bytes_per_second: Option<f64>,
    gpu_percent: Option<f64>,
}

#[derive(Serialize)]
struct Plugin<'a> {
    name: &'a str,
    title: Option<&'a str>,
    error: Option<&'a str>,
    /// The same fields as in the output of the plugin.
    rows: Option<Vec<PluginRow<'a>>>,
}

#[derive(Serialize)]
struct PluginRow<'a> {
    label: &'a str,
    value: Option<f64>,
    unit: Option<&'a str>,
    text: Option<&'a str>,
    percent: Option<f64>,
    state: Option<&'static str>,
}

/// One line of JSON.
pub fn json(snapshot: &Snapshot, host: &str, interval: Duration) -> Result<String> {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    let processes = snapshot.processes.get();
    let sensors = snapshot.sensors.get();
    let report = Report {
        schema_version: SCHEMA_VERSION,
        rattop_version: env!("CARGO_PKG_VERSION"),
        host,
        unix_time: time.map_or(0, |time| time.as_secs()),
        interval_seconds: round(interval.as_secs_f64()),
        cpu: cpu(snapshot),
        memory: memory(snapshot),
        pressure: snapshot.pressure.get().map(|pressure| Pressure {
            cpu: waiting(pressure.cpu),
            memory: waiting(pressure.memory),
            io: waiting(pressure.io),
        }),
        disks: list(snapshot.disks.get(), |disk| Disk {
            name: &disk.name,
            read_bytes_per_second: disk.read.map(round),
            write_bytes_per_second: disk.write.map(round),
            busy_percent: disk.busy.map(round),
        }),
        filesystems: list(snapshot.filesystems.get(), |filesystem| Filesystem {
            mount: &filesystem.mount,
            disk: &filesystem.disk,
            total_bytes: filesystem.usage.map(|usage| usage.total),
            used_bytes: filesystem.usage.map(|usage| usage.used),
            available_bytes: filesystem.usage.map(|usage| usage.available),
            used_percent: filesystem.usage.and_then(|u| u.percent()).map(round),
            stalled: filesystem.stalled,
        }),
        network: list(snapshot.network.get(), |interface| Interface {
            name: &interface.name,
            up: interface.up,
            physical: interface.physical,
            receive_bytes_per_second: interface.down.map(round),
            transmit_bytes_per_second: interface.up_rate.map(round),
            link_bytes_per_second: interface.link_speed,
        }),
        tcp: snapshot.tcp.get().map(|tcp| Tcp {
            retransmitted_percent: tcp.retransmitted.map(round),
            connections: tcp.connections,
        }),
        fans: list(sensors.map(|sensors| &sensors.fans), |fan| Fan {
            name: &fan.name,
            rpm: fan.rpm,
        }),
        battery: snapshot.battery.get().map(|battery| Battery {
            percent: battery.percent.map(round),
            state: match battery.state {
                BatteryState::Discharging => "discharging",
                BatteryState::Charging => "charging",
                BatteryState::Idle => "idle",
            },
            watts: battery.watts.map(round),
            remaining_seconds: battery.seconds.map(round),
        }),
        gpus: list(snapshot.gpus.get(), |gpu| Gpu {
            name: &gpu.name,
            source: gpu.source.label(),
            usage_percent: gpu.usage.map(round),
            engines: gpu
                .engines
                .iter()
                .map(|engine| Engine {
                    name: &engine.name,
                    usage_percent: engine.usage.map(round),
                })
                .collect(),
            mhz: gpu.mhz,
            max_mhz: gpu.max_mhz,
            temperature_celsius: gpu.temperature.map(|value| round(value.celsius)),
            watts: gpu.watts.map(round),
            memory_used_bytes: gpu.memory.map(|(used, _)| used),
            memory_total_bytes: gpu.memory.map(|(_, total)| total),
        }),
        groups: processes.map(|processes| groups(processes)),
        processes: list(processes, |process| Process {
            pid: process.id.pid,
            parent_pid: process.parent,
            name: &process.name,
            user: &process.user,
            group_kind: process.group.kind.label(),
            group_name: &process.group.name,
            state: process.state,
            nice: process.nice,
            cpu_percent: process.cpu.map(round),
            cpu_seconds: round(process.cpu_time),
            age_seconds: process.age.map(round),
            memory_bytes: process.memory,
            disk_bytes_per_second: process.io.map(round),
            gpu_percent: process.gpu.map(round),
        }),
        plugins: snapshot.plugins.iter().map(plugin).collect(),
    };
    Ok(serde_json::to_string(&report)?)
}

fn list<'a, T, U>(values: Option<&'a Vec<T>>, convert: impl Fn(&'a T) -> U) -> Option<Vec<U>> {
    Some(values?.iter().map(convert).collect())
}

/// More digits would only pretend to be exact.
fn round(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn waiting(stall: Stall) -> Waiting {
    Waiting {
        some_percent: stall.some.map(round),
        full_percent: stall.full.map(round),
    }
}

fn cpu(snapshot: &Snapshot) -> Option<Cpu<'_>> {
    let cpu = snapshot.cpu.get()?;
    let sensors = snapshot.sensors.get();
    let package = sensors.and_then(|sensors| sensors.package);
    let cores = cpu.cores.iter().map(|core| {
        let sensor = core
            .location
            .and_then(|location| sensors?.cores.get(&location));
        Core {
            id: core.id,
            usage_percent: core.usage.map(round),
            mhz: core.mhz,
            temperature_celsius: sensor.map(|value| round(value.celsius)),
        }
    });
    Some(Cpu {
        name: cpu.name.as_deref(),
        usage_percent: cpu.usage.map(round),
        user_percent: cpu.shares.map(|shares| round(shares.user)),
        system_percent: cpu.shares.map(|shares| round(shares.system)),
        iowait_percent: cpu.shares.map(|shares| round(shares.iowait)),
        steal_percent: cpu.shares.map(|shares| round(shares.steal)),
        mhz: cpu.mhz,
        temperature_celsius: package.map(|value| round(value.celsius)),
        watts: cpu.watts.map(round),
        load: cpu.load.map(|load| load.map(|value| round(value.into()))),
        uptime_seconds: cpu.uptime,
        governor: cpu.governor.as_ref().map(|governor| &*governor.name),
        energy_preference: cpu
            .governor
            .as_ref()
            .and_then(|governor| governor.preference.as_deref()),
        core_throttle_events: cpu.throttle.map(|throttle| throttle.core),
        package_throttle_events: cpu.throttle.map(|throttle| throttle.package),
        cores: cores.collect(),
    })
}

fn memory(snapshot: &Snapshot) -> Option<Memory> {
    let memory = snapshot.memory.get()?;
    Some(Memory {
        total_bytes: memory.total,
        used_bytes: memory.used(),
        available_bytes: memory.available,
        used_percent: memory.used_percent().map(round),
        cached_bytes: memory.cached,
        swap_total_bytes: memory.swap_total,
        swap_used_bytes: memory.swap_used(),
        zram_original_bytes: memory.zram.map(|zram| zram.original),
        zram_stored_bytes: memory.zram.map(|zram| zram.stored),
        zfs_cache_bytes: memory.arc,
    })
}

fn plugin(plugin: &crate::model::Plugin) -> Plugin<'_> {
    let report = plugin.report.get();
    Plugin {
        name: &plugin.name,
        title: report.and_then(|report| report.title.as_deref()),
        error: match &plugin.report {
            Sample::Pending => Some("no answer in time"),
            _ => plugin.error.as_deref(),
        },
        rows: list(report.map(|report| &report.rows), |row| PluginRow {
            label: &row.label,
            value: row.value.flatten(),
            unit: row.unit.as_deref(),
            text: row.text.as_deref(),
            percent: row.percent,
            state: row.state.map(|state| state.label()),
        }),
    }
}

fn groups(processes: &[crate::model::Process]) -> Vec<Group> {
    let rows = group_totals(processes).into_iter();
    rows.map(|row| Group {
        kind: row.group.kind.label(),
        name: row.group.name.clone(),
        processes: row.count,
        cpu_percent: row.cpu.map(round),
        memory_bytes: row.memory,
        disk_bytes_per_second: row.io.map(round),
        gpu_percent: row.gpu.map(round),
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use serde_json::Value;

    use super::*;
    use crate::app::test_process;

    fn parse(snapshot: &Snapshot) -> Value {
        let text = json(snapshot, "host", Duration::from_secs(1)).unwrap();
        assert!(!text.contains('\n'));
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn missing_values_are_null() {
        let value = parse(&Snapshot::default());
        assert_eq!(value["schema_version"], 1);
        for key in ["cpu", "memory", "battery", "gpus", "processes", "groups"] {
            assert!(value.get(key).unwrap().is_null(), "{key}");
        }
    }

    #[test]
    fn command_lines_are_never_exported() {
        let mut process = test_process(7, 1, "web", 12.345);
        process.command = "web --password secret".into();
        let mut snapshot = Snapshot::default();
        snapshot.set_processes(Sample::new(Instant::now(), Some(vec![process])));
        let text = json(&snapshot, "host", Duration::from_secs(1)).unwrap();
        assert!(!text.contains("secret") && !text.contains("command"));
        let value = parse(&snapshot);
        let process = &value["processes"][0];
        assert_eq!(
            (&process["pid"], &process["name"]),
            (&7.into(), &"web".into())
        );
        assert_eq!(value["groups"][0]["processes"], 1);
        assert_eq!(process["gpu_percent"], Value::Null);
    }
}
