//! Metrics for Prometheus over HTTP. The text is only made when somebody asks for it.

use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::app::group_totals;
use crate::model::{Sample, Snapshot};

/// For the whole request and for each write.
const TIMEOUT: Duration = Duration::from_secs(2);
const LONGEST_REQUEST: usize = 8192;

/// The newest values, shared with the thread that answers requests.
#[derive(Clone, Default)]
pub struct Exporter {
    snapshot: Arc<Mutex<Snapshot>>,
}

impl Exporter {
    /// Also returns the address in use, which matters for port 0.
    pub fn start(address: SocketAddr) -> Result<(Self, SocketAddr)> {
        let exporter = Self::default();
        let address = exporter.listen(address)?;
        Ok((exporter, address))
    }

    fn listen(&self, address: SocketAddr) -> Result<SocketAddr> {
        let listener = TcpListener::bind(address)
            .with_context(|| format!("cannot serve metrics on {address}"))?;
        let address = listener.local_addr()?;
        if !address.ip().is_loopback() {
            tracing::warn!(%address, "metrics can be read by other computers");
        }
        let snapshot = Arc::clone(&self.snapshot);
        thread::Builder::new()
            .name("prometheus".into())
            .spawn(move || serve(&listener, &snapshot, address.ip().is_loopback()))?;
        Ok(address)
    }

    /// Cheap, because the values themselves are shared.
    pub fn set(&self, snapshot: &Snapshot) {
        *self.snapshot.lock().unwrap_or_else(PoisonError::into_inner) = snapshot.clone();
    }
}

fn serve(listener: &TcpListener, snapshot: &Mutex<Snapshot>, only_local: bool) {
    for stream in listener.incoming() {
        let result = stream.and_then(|stream| answer(stream, snapshot, only_local));
        if let Err(error) = result {
            tracing::debug!(%error, "request for metrics failed");
            // Without free file descriptors, `accept` fails again at once.
            if !matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) {
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn answer(
    mut stream: TcpStream,
    snapshot: &Mutex<Snapshot>,
    only_local: bool,
) -> std::io::Result<()> {
    stream.set_write_timeout(Some(TIMEOUT))?;
    let request = read_request(&mut stream)?;
    let (status, body) = respond(&request, only_local, || {
        let snapshot = snapshot.lock().unwrap_or_else(PoisonError::into_inner);
        let snapshot = snapshot.clone();
        metrics(&snapshot, Instant::now())
    });
    let kind = "text/plain; version=0.0.4; charset=utf-8";
    let length = body.len();
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\n\
         Connection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes())?;
    if !request.starts_with("HEAD ") {
        stream.write_all(body.as_bytes())?;
    }
    stream.flush()
}

/// The head of a request. A slow client must not block the others for long.
fn read_request(stream: &mut TcpStream) -> std::io::Result<String> {
    let deadline = Instant::now() + TIMEOUT;
    let mut request = Vec::new();
    let mut buffer = [0; 1024];
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || request.len() > LONGEST_REQUEST {
            return Err(ErrorKind::TimedOut.into());
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut buffer)? {
            0 => return Err(ErrorKind::UnexpectedEof.into()),
            count => request.extend_from_slice(&buffer[..count]),
        }
    }
    Ok(String::from_utf8_lossy(&request).into_owned())
}

fn respond(
    request: &str,
    only_local: bool,
    metrics: impl FnOnce() -> String,
) -> (&'static str, String) {
    let mut lines = request.lines();
    let mut words = lines.next().unwrap_or_default().split(' ');
    let (method, path) = (words.next(), words.next().unwrap_or_default());
    let host = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("host"))
        .map(|(_, host)| host.trim());
    // A website can point its own name to 127.0.0.1 and let the browser read us.
    if only_local && !host.is_none_or(is_local_name) {
        return ("403 Forbidden", "unknown host name\n".into());
    }
    if !matches!(method, Some("GET" | "HEAD")) {
        return ("405 Method Not Allowed", "only GET\n".into());
    }
    match path.split('?').next() {
        Some("/metrics") => ("200 OK", metrics()),
        Some("/") => ("200 OK", "rattop, see /metrics\n".into()),
        _ => ("404 Not Found", "see /metrics\n".into()),
    }
}

fn is_local_name(host: &str) -> bool {
    let is_address = host.parse::<SocketAddr>().is_ok()
        || host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok();
    let name = host.split(':').next().unwrap_or_default();
    is_address || name.eq_ignore_ascii_case("localhost")
}

/// Collects the text format. Missing values are left out, never written as 0.
struct Writer {
    text: String,
}

impl Writer {
    /// All values of a metric have to follow each other below its description.
    fn family(&mut self, name: &str, kind: &str, help: &str, values: Vec<(String, Option<f64>)>) {
        let mut values = values
            .into_iter()
            .filter_map(|(labels, value)| Some((labels, value?)))
            .peekable();
        if values.peek().is_none() {
            return;
        }
        let _ = writeln!(self.text, "# HELP rattop_{name} {help}");
        let _ = writeln!(self.text, "# TYPE rattop_{name} {kind}");
        for (labels, value) in values {
            let _ = writeln!(self.text, "rattop_{name}{labels} {value}");
        }
    }

    fn gauge(&mut self, name: &str, help: &str, values: Vec<(String, Option<f64>)>) {
        self.family(name, "gauge", help, values);
    }

    fn single(&mut self, name: &str, help: &str, value: Option<f64>) {
        self.gauge(name, help, vec![(String::new(), value)]);
    }
}

fn labels(pairs: &[(&str, &str)]) -> String {
    let pairs: Vec<_> = pairs
        .iter()
        .map(|(name, value)| {
            let value = value
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', "\\n");
            format!("{name}=\"{value}\"")
        })
        .collect();
    format!("{{{}}}", pairs.join(","))
}

fn ratio(percent: f64) -> f64 {
    percent / 100.0
}

fn metrics(snapshot: &Snapshot, now: Instant) -> String {
    let mut out = Writer {
        text: String::new(),
    };
    let info = labels(&[("version", env!("CARGO_PKG_VERSION"))]);
    out.gauge("info", "Version of rattop.", vec![(info, Some(1.0))]);
    ages(&mut out, snapshot, now);
    system(&mut out, snapshot);
    devices(&mut out, snapshot);
    groups(&mut out, snapshot);
    out.text
}

/// Lets an alert find a collector that hangs.
fn ages(out: &mut Writer, snapshot: &Snapshot, now: Instant) {
    fn age<T>(sample: &Sample<T>, now: Instant) -> Option<f64> {
        Some(now.saturating_duration_since(sample.at()?).as_secs_f64())
    }
    let source = |name| labels(&[("source", name)]);
    let values = vec![
        (source("system"), age(&snapshot.cpu, now)),
        (source("processes"), age(&snapshot.processes, now)),
        (source("sensors"), age(&snapshot.sensors, now)),
        (source("gpus"), age(&snapshot.gpus, now)),
        (source("filesystems"), age(&snapshot.filesystems, now)),
    ];
    out.gauge("sample_age_seconds", "Age of the values.", values);
}

fn system(out: &mut Writer, snapshot: &Snapshot) {
    let cpu = snapshot.cpu.get();
    let usage = cpu.and_then(|cpu| cpu.usage).map(ratio);
    out.single(
        "cpu_usage_ratio",
        "Usage of all cores together, 0 to 1.",
        usage,
    );
    let shares = cpu.and_then(|cpu| cpu.shares);
    let mode = |name| labels(&[("mode", name)]);
    let modes = vec![
        (mode("user"), shares.map(|shares| ratio(shares.user))),
        (mode("system"), shares.map(|shares| ratio(shares.system))),
        (mode("iowait"), shares.map(|shares| ratio(shares.iowait))),
        (mode("steal"), shares.map(|shares| ratio(shares.steal))),
    ];
    out.gauge("cpu_mode_ratio", "Share of the CPU time per mode.", modes);
    let cores = cpu.map_or(&[][..], |cpu| &cpu.cores);
    let core = |id: usize| labels(&[("core", &id.to_string())]);
    let values = cores
        .iter()
        .map(|c| (core(c.id), c.usage.map(ratio)))
        .collect();
    out.gauge("cpu_core_usage_ratio", "Usage per logical core.", values);
    let hertz = cpu.and_then(|cpu| cpu.mhz).map(|mhz| f64::from(mhz) * 1e6);
    out.single("cpu_frequency_hertz", "Average clock of all cores.", hertz);
    let watts = cpu.and_then(|cpu| cpu.watts);
    out.single("cpu_power_watts", "Power of all CPU packages.", watts);
    let load = cpu.and_then(|cpu| cpu.load);
    let load = load.map(|[one, five, fifteen]| {
        let minutes = |name| labels(&[("minutes", name)]);
        vec![
            (minutes("1"), Some(short(one))),
            (minutes("5"), Some(short(five))),
            (minutes("15"), Some(short(fifteen))),
        ]
    });
    out.gauge("load_average", "Load average.", load.unwrap_or_default());
    let throttle = cpu.and_then(|cpu| cpu.throttle);
    let sensor = |name| labels(&[("sensor", name)]);
    let events = vec![
        (sensor("core"), throttle.map(|t| t.core as f64)),
        (sensor("package"), throttle.map(|t| t.package as f64)),
    ];
    let help = "Times the CPU was slowed down by heat since boot.";
    out.family("cpu_throttle_events_total", "counter", help, events);
    let package = snapshot.sensors.get().and_then(|sensors| sensors.package);
    let celsius = package.map(|package| package.celsius);
    out.single("cpu_temperature_celsius", "Hottest CPU package.", celsius);

    let memory = snapshot.memory.get();
    let bytes = |value: Option<u64>| value.map(|value| value as f64);
    let single = |f: fn(&crate::model::Memory) -> Option<u64>| bytes(memory.and_then(f));
    out.single(
        "memory_total_bytes",
        "Size of the memory.",
        single(|m| Some(m.total)),
    );
    let available = single(|m| m.available);
    out.single(
        "memory_available_bytes",
        "Memory for new programs.",
        available,
    );
    out.single(
        "swap_total_bytes",
        "Size of the swap.",
        single(|m| Some(m.swap_total)),
    );
    out.single(
        "swap_used_bytes",
        "Used swap.",
        single(|m| Some(m.swap_used())),
    );

    let pressure = snapshot.pressure.get();
    let mut values = Vec::new();
    for (resource, stall) in [
        ("cpu", pressure.map(|pressure| pressure.cpu)),
        ("memory", pressure.map(|pressure| pressure.memory)),
        ("io", pressure.map(|pressure| pressure.io)),
    ] {
        let label = |kind| labels(&[("resource", resource), ("kind", kind)]);
        values.push((label("some"), stall.and_then(|stall| stall.some).map(ratio)));
        values.push((label("full"), stall.and_then(|stall| stall.full).map(ratio)));
    }
    let help = "Share of the time that tasks had to wait.";
    out.gauge("pressure_stall_ratio", help, values);
    let count = snapshot.process_count.map(|count| count as f64);
    out.single("processes", "Number of processes.", count);
}

/// `f64::from` would turn 0.1 into 0.10000000149011612.
fn short(value: f32) -> f64 {
    (f64::from(value) * 100.0).round() / 100.0
}

fn devices(out: &mut Writer, snapshot: &Snapshot) {
    let disks = snapshot.disks.get().map_or(&[][..], Vec::as_slice);
    let mut rates = Vec::new();
    for disk in disks {
        let label = |way| labels(&[("disk", &disk.name), ("direction", way)]);
        rates.push((label("read"), disk.read));
        rates.push((label("write"), disk.write));
    }
    out.gauge("disk_bytes_per_second", "Disk traffic.", rates);
    let busy = disks
        .iter()
        .map(|disk| (labels(&[("disk", &disk.name)]), disk.busy.map(ratio)));
    out.gauge(
        "disk_busy_ratio",
        "Share of the time with requests in flight.",
        busy.collect(),
    );

    let filesystems = snapshot.filesystems.get().map_or(&[][..], Vec::as_slice);
    // A file system that hangs has only old values.
    let filesystems = || filesystems.iter().filter(|filesystem| !filesystem.stalled);
    let values = |f: fn(crate::model::Usage) -> u64| {
        let value = |fs: &crate::model::Filesystem| {
            let labels = labels(&[("mount", &fs.mount), ("disk", &fs.disk)]);
            (labels, fs.usage.map(|usage| f(usage) as f64))
        };
        filesystems().map(value).collect()
    };
    let help = "Size of the file system.";
    out.gauge("filesystem_size_bytes", help, values(|usage| usage.total));
    let help = "Space for normal users.";
    out.gauge(
        "filesystem_available_bytes",
        help,
        values(|usage| usage.available),
    );

    let mut rates = Vec::new();
    for interface in snapshot.network.get().map_or(&[][..], Vec::as_slice) {
        let label = |way| labels(&[("interface", &interface.name), ("direction", way)]);
        rates.push((label("receive"), interface.down));
        rates.push((label("transmit"), interface.up_rate));
    }
    out.gauge("network_bytes_per_second", "Network traffic.", rates);
    if let Some(tcp) = snapshot.tcp.get() {
        let help = "Share of the TCP segments of the last seconds that were sent again.";
        out.single(
            "tcp_retransmitted_ratio",
            help,
            tcp.retransmitted.map(ratio),
        );
        let value = tcp.connections.map(|count| count as f64);
        out.single("tcp_connections", "Established TCP connections.", value);
    }

    let gpus = snapshot.gpus.get().map_or(&[][..], Vec::as_slice);
    let numbered = || {
        gpus.iter().enumerate().map(|(index, gpu)| {
            let index = index.to_string();
            let source = gpu.source.label();
            let pairs = [("gpu", &*index), ("name", &*gpu.name), ("source", source)];
            (labels(&pairs), gpu)
        })
    };
    let usage = numbered().map(|(labels, gpu)| (labels, gpu.usage.map(ratio)));
    out.gauge(
        "gpu_usage_ratio",
        "Usage of the busiest engine.",
        usage.collect(),
    );
    let celsius = numbered().map(|(l, gpu)| (l, gpu.temperature.map(|value| value.celsius)));
    out.gauge("gpu_temperature_celsius", "Temperature.", celsius.collect());

    let battery = snapshot.battery.get().and_then(|battery| battery.percent);
    out.single(
        "battery_charge_ratio",
        "Charge of the battery.",
        battery.map(ratio),
    );
}

fn groups(out: &mut Writer, snapshot: &Snapshot) {
    let Some(processes) = snapshot.processes.get() else {
        return;
    };
    let groups = group_totals(processes);
    let values = |f: fn(&crate::app::GroupRow) -> Option<f64>| {
        let value = |row: &crate::app::GroupRow| {
            let pairs = [("kind", row.group.kind.label()), ("name", &*row.group.name)];
            (labels(&pairs), f(row))
        };
        groups.iter().map(value).collect::<Vec<_>>()
    };
    let help = "CPU usage per service, app or container, 1 is one core.";
    out.gauge("group_cpu_cores", help, values(|row| row.cpu.map(ratio)));
    let help = "Memory per group. Shared memory counts several times.";
    out.gauge(
        "group_memory_bytes",
        help,
        values(|row| Some(row.memory as f64)),
    );
    let help = "Disk traffic per group, as far as it can be read.";
    out.gauge("group_disk_bytes_per_second", help, values(|row| row.io));
    let help = "Number of processes per group.";
    out.gauge(
        "group_processes",
        help,
        values(|row| Some(row.count as f64)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_process;
    use crate::model::{Cpu, Filesystem, Usage};

    fn get(address: SocketAddr, request: &str) -> String {
        let mut stream = TcpStream::connect(address).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    fn snapshot() -> Snapshot {
        let mut process = test_process(7, 1, "web", 150.0);
        process.command = "web --password secret".into();
        let cpu = Cpu {
            usage: Some(25.0),
            load: Some([0.1, 0.2, 0.3]),
            ..Cpu::default()
        };
        let filesystem = Filesystem {
            disk: "sda".into(),
            mount: "/a \"b\"\\\n".into(),
            more_mounts: 0,
            usage: Some(Usage {
                total: 100,
                used: 60,
                available: 30,
            }),
            stalled: false,
        };
        let now = Instant::now();
        let mut snapshot = Snapshot {
            cpu: Sample::new(now, Some(cpu)),
            filesystems: Sample::new(now, Some(vec![filesystem])),
            ..Snapshot::default()
        };
        snapshot.set_processes(Sample::new(now, Some(vec![process])));
        snapshot
    }

    #[test]
    fn text_format() {
        let text = metrics(&snapshot(), Instant::now());
        for line in [
            "# TYPE rattop_cpu_usage_ratio gauge",
            "rattop_cpu_usage_ratio 0.25",
            "rattop_load_average{minutes=\"1\"} 0.1",
            "rattop_filesystem_size_bytes{mount=\"/a \\\"b\\\"\\\\\\n\",disk=\"sda\"} 100",
            "rattop_group_cpu_cores{kind=\"service\",name=\"web\"} 1.5",
        ] {
            assert!(text.lines().any(|found| found == line), "{line} in\n{text}");
        }
        assert!(!text.contains("secret"), "no command lines");
        assert!(!text.contains("memory_total"), "missing is not 0");
        assert!(!text.contains("NaN"));
    }

    #[test]
    fn requests_over_the_network() {
        let (exporter, address) = Exporter::start(([127, 0, 0, 1], 0).into()).unwrap();
        exporter.set(&snapshot());
        // Somebody who says nothing only delays the others.
        let silent = TcpStream::connect(address).unwrap();
        let answer = get(
            address,
            "GET /metrics HTTP/1.1\r\nHost: localhost:1\r\n\r\n",
        );
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(answer.contains("\nrattop_cpu_usage_ratio 0.25\n"));
        drop(silent);
        let answer = get(address, "GET /x HTTP/1.1\r\n\r\n");
        assert!(answer.starts_with("HTTP/1.1 404"));
        assert!(Exporter::start(address).is_err(), "the port is in use");
    }

    #[test]
    fn only_local_names_and_get() {
        let status = |request: &str, local| respond(request, local, String::new).0;
        let foreign = "GET /metrics HTTP/1.1\r\nHost: evil.example:9469\r\n\r\n";
        assert_eq!(status(foreign, true), "403 Forbidden");
        assert_eq!(status(foreign, false), "200 OK");
        for host in ["127.0.0.1:9469", "localhost", "[::1]:9469", "::1"] {
            let request = format!("GET /metrics HTTP/1.1\r\nhost: {host}\r\n\r\n");
            assert_eq!(status(&request, true), "200 OK", "{host}");
        }
        assert_eq!(
            status("POST /metrics HTTP/1.1\r\n\r\n", true),
            "405 Method Not Allowed"
        );
        assert_eq!(status("", true), "405 Method Not Allowed");
    }
}
