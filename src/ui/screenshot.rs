//! Pictures for the README, with invented data. Nothing of a real computer is in them.
//! `docs/architecture.md` explains how to make them again.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

use super::{Areas, Symbols, View, draw};
use crate::app::{Action, App};
use crate::collect::{PluginCommand, Update};
use crate::config::Config;
use crate::model::*;
use crate::theme::{Depth, Gradients, Palette, Theme};

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;
/// Pixels per character.
const CELL: (f64, f64) = (9.0, 19.0);
const BACKGROUND: &str = "#14171f";
const TEXT: &str = "#d5dae4";

/// A smooth curve that looks like work, 0 to 1.
fn wave(second: u32, speed: f64, offset: f64) -> f64 {
    let time = f64::from(second) * speed + offset;
    let sum = time.sin() + (time * 2.3).sin() * 0.6 + (time * 5.1).sin() * 0.3;
    (sum / 1.9 + 1.0) / 2.0
}

/// Quiet at first, then somebody compiles something, twice.
fn load(second: u32) -> f64 {
    let busy = matches!(second, 215..=275 | 330..=372);
    let base = 9.0 + wave(second, 0.12, 0.0) * 22.0;
    if busy {
        74.0 + wave(second, 0.5, 1.0) * 22.0
    } else {
        base
    }
}

fn system(second: u32, now: Instant) -> Update {
    let load = load(second);
    let cores = (0..8).map(|id| Core {
        id,
        usage: Some((load * (0.65 + wave(second, 0.4, id as f64 * 2.1) * 0.7)).min(100.0)),
        mhz: Some(1100 + (load * 26.0) as u32 + 90 * id as u32),
        location: Some(CoreLocation {
            package: 0,
            core: id as u32,
        }),
    });
    let cpu = Cpu {
        name: Some("Example CPU 8-Core".into()),
        usage: Some(load),
        shares: Some(CpuShares {
            user: load * 0.8,
            system: load * 0.17,
            iowait: load * 0.03,
            steal: 0.0,
        }),
        cores: cores.collect(),
        mhz: Some(1100 + (load * 26.0) as u32),
        load: Some([2.84, 1.92, 1.37]),
        watts: Some(4.0 + load * 0.24),
        uptime: Some(400_000.0),
        throttle: None,
        governor: None,
    };
    let memory = Memory {
        total: 32 * GIB,
        available: Some(19 * GIB - (load * 40.0) as u64 * MIB),
        cached: Some(9 * GIB),
        swap_total: 8 * GIB,
        swap_free: 7 * GIB,
        zram: None,
        arc: None,
    };
    let disk = |name: &str, part: f64| Disk {
        name: name.into(),
        read: Some(part * 90e6),
        write: Some(part * 41e6),
        busy: Some(part * 100.0),
    };
    let interface = |name: &str, scale: f64| Interface {
        name: name.into(),
        physical: true,
        up: true,
        link_speed: Some(125e6),
        down: Some(wave(second, 0.21, scale) * 11e6 * scale),
        up_rate: Some(wave(second, 0.33, 2.0) * 2e6 * scale),
    };
    let stall = |some: f64| Stall {
        some: Some(some),
        full: Some(some * 0.4),
    };
    let pressure = Pressure {
        cpu: stall(load * 0.21),
        memory: stall(0.0),
        io: stall(load * 0.08),
    };
    Update::System {
        cpu: Sample::new(now, Some(cpu)),
        memory: Sample::new(now, Some(memory)),
        pressure: Sample::new(now, Some(pressure)),
        disks: Sample::new(
            now,
            Some(vec![disk("nvme0n1", load / 260.0), disk("sda", 0.02)]),
        ),
        network: Sample::new(now, Some(vec![interface("eth0", 1.0)])),
        tcp: Sample::new(
            now,
            Some(Tcp {
                retransmitted: Some(0.2),
                connections: Some(48),
            }),
        ),
    }
}

/// PID, parent, name, command, user, CPU, MiB and group.
type Entry = (
    i32,
    i32,
    &'static str,
    &'static str,
    &'static str,
    f64,
    u64,
    GroupKind,
    &'static str,
);

fn processes(second: u32) -> Vec<Process> {
    use GroupKind::{App, Docker, Kernel, Service, Session};
    let work = load(second) / 100.0;
    #[rustfmt::skip]
    let list: [Entry; 22] = [
        (1, 0, "systemd", "/usr/lib/systemd/systemd", "root", 0.0, 14, Service, "init"),
        (2, 0, "kthreadd", "", "root", 0.0, 0, Kernel, "kernel"),
        (612, 1, "NetworkManager", "/usr/bin/NetworkManager --no-daemon", "root", 0.1, 22, Service, "NetworkManager"),
        (704, 1, "sshd", "sshd: /usr/bin/sshd -D", "root", 0.0, 9, Service, "sshd"),
        (811, 1, "dockerd", "/usr/bin/dockerd -H fd://", "root", 1.2, 96, Service, "docker"),
        (1410, 811, "postgres", "postgres: writer process", "postgres", 6.8, 412, Docker, "shop-db"),
        (1411, 811, "postgres", "postgres: checkpointer", "postgres", 1.9, 188, Docker, "shop-db"),
        (1502, 811, "nginx", "nginx: worker process", "http", 2.4, 38, Docker, "shop-web"),
        (1503, 811, "nginx", "nginx: worker process", "http", 2.1, 37, Docker, "shop-web"),
        (1620, 811, "redis-server", "redis-server *:6379", "redis", 0.9, 24, Docker, "shop-cache"),
        (2204, 1, "plasmashell", "/usr/bin/plasmashell --no-respawn", "alice", 2.6, 488, App, "plasmashell"),
        (2260, 1, "kwin_wayland", "/usr/bin/kwin_wayland", "alice", 5.3, 301, App, "kwin"),
        (4101, 1, "firefox", "/usr/lib/firefox/firefox", "alice", 14.2, 1320, App, "firefox"),
        (4180, 4101, "Isolated Web Co", "/usr/lib/firefox/firefox -contentproc", "alice", 9.7, 744, App, "firefox"),
        (4233, 4101, "WebExtensions", "/usr/lib/firefox/firefox -contentproc", "alice", 1.1, 310, App, "firefox"),
        (5120, 1, "code", "/opt/code/code --unity-launch", "alice", 4.4, 690, App, "code"),
        (5188, 5120, "rust-analyzer", "rust-analyzer", "alice", 7.5, 1680, App, "code"),
        (6001, 1, "zsh", "-zsh", "alice", 0.0, 8, Session, "3"),
        (6120, 6001, "cargo", "cargo build --release", "alice", work * 12.0, 120, Session, "3"),
        (6131, 6120, "rustc", "rustc --crate-name ratatui --edition=2024", "alice", work * 260.0, 910, Session, "3"),
        (6132, 6120, "rustc", "rustc --crate-name rattop --edition=2024", "alice", work * 215.0, 860, Session, "3"),
        (6133, 6120, "rustc", "rustc --crate-name serde --edition=2021", "alice", work * 98.0, 402, Session, "3"),
    ];
    let is_compiler = |pid: i32| pid >= 6120;
    let list = list
        .into_iter()
        .filter(|entry| !is_compiler(entry.0) || work > 0.7);
    list.map(
        |(pid, parent, name, command, user, cpu, mib, kind, group)| Process {
            id: ProcessId { pid, start_time: 7 },
            parent,
            name: name.into(),
            command: command.into(),
            user: user.into(),
            group: Arc::new(Group {
                kind,
                name: group.into(),
            }),
            state: 'S',
            nice: 0,
            cpu: Some(cpu * (0.8 + wave(second, 0.3, f64::from(pid)) * 0.4)),
            cpu_time: if is_compiler(pid) {
                cpu * 0.12
            } else {
                cpu * 97.0
            },
            age: Some(cpu * 5000.0 + 60.0),
            memory: mib * MIB,
            io: Some(if cpu > 5.0 { cpu * 21_000.0 } else { 0.0 }),
            gpu: matches!(pid, 2260 | 4101).then_some(cpu),
        },
    )
    .collect()
}

fn plugins(second: u32, now: Instant) -> [Update; 2] {
    let plugin = |index, name: &str, title: &str, rows| {
        Update::Plugin(Plugin {
            index,
            name: name.into(),
            report: Sample::new(
                now,
                Some(PluginReport {
                    title: Some(title.into()),
                    rows,
                }),
            ),
            error: None,
            fresh: None,
        })
    };
    let row = |label: &str| PluginRow {
        label: label.into(),
        ..PluginRow::default()
    };
    let backup = vec![
        PluginRow {
            text: Some("2 h ago".into()),
            state: Some(PluginState::Ok),
            ..row("last run")
        },
        PluginRow {
            value: Some(Some(412.5)),
            unit: Some("GB".into()),
            percent: Some(82.5),
            ..row("space")
        },
    ];
    let latency = PluginRow {
        value: Some(Some(8.0 + (wave(second, 0.7, 0.0) * 90.0).round() / 10.0)),
        unit: Some("ms".into()),
        graph: true,
        ..row("example.org")
    };
    [
        plugin(0, "backup", "Backup", backup),
        plugin(1, "latency", "Latency", vec![latency]),
    ]
}

fn demo(start: Instant, seconds: u32) -> App {
    let plugin = PluginCommand {
        name: "backup".into(),
        command: vec!["/bin/true".into()],
        interval: None,
    };
    let mut config = Config::default();
    config.plugins = vec![plugin];
    let settings = config.settings.clone();
    let mut app = App::new("demo".into(), config, settings, vec!["default".into()]);
    let filesystem = |disk: &str, mount: &str, total: u64, used: u64| Filesystem {
        disk: disk.into(),
        mount: mount.into(),
        more_mounts: 0,
        usage: Some(Usage {
            total: total * GIB,
            used: used * GIB,
            available: (total - used) * GIB,
        }),
        stalled: false,
    };
    for second in 0..seconds {
        let now = start + Duration::from_secs(second.into());
        let warm = |offset: f64| Temperature {
            celsius: 41.0 + load(second) * 0.4 + offset,
            critical: Some(100.0),
        };
        let core = |core| CoreLocation { package: 0, core };
        app.apply(Update::Sensors {
            sensors: Sample::new(
                now,
                Some(Sensors {
                    package: Some(warm(1.0)),
                    cores: (0..8)
                        .map(|id| (core(id), warm(f64::from(id % 3))))
                        .collect(),
                    fans: Vec::new(),
                }),
            ),
            battery: Sample::Unavailable,
        });
        let usage = 12.0 + wave(second, 0.17, 1.0) * 45.0;
        let engine = |name: &str, usage| Engine {
            name: name.into(),
            usage: Some(usage),
        };
        app.apply(Update::Gpus(Sample::new(
            now,
            Some(vec![Gpu {
                name: "Example Graphics".into(),
                source: GpuSource::OwnProcesses,
                usage: Some(usage),
                engines: vec![engine("render", usage), engine("video", usage * 0.3)],
                mhz: Some(650),
                max_mhz: Some(1100),
                temperature: None,
                watts: None,
                memory: None,
                processes: Vec::new(),
                hint: None,
            }]),
        )));
        app.apply(Update::Filesystems(Sample::new(
            now,
            Some(vec![
                filesystem("nvme0n1", "/", 500, 291),
                filesystem("sda", "/data", 2000, 1540),
            ]),
        )));
        for update in plugins(second, now) {
            app.apply(update);
        }
        app.apply(Update::Processes(Sample::new(now, Some(processes(second)))));
        app.apply(system(second, now));
    }
    app
}

fn picture(app: &mut App, size: (u16, u16), now: Instant) -> String {
    let theme = Theme::new(
        Depth::TrueColor,
        &Palette::default(),
        Gradients::default(),
        true,
    );
    let mut terminal = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
    terminal
        .draw(|frame| {
            let areas = Areas::new(frame.area(), app);
            areas.limit(app);
            let view = View {
                app,
                theme: &theme,
                symbols: Symbols::Braille,
                now: app.stopped_at().unwrap_or(now),
                real_now: now,
            };
            draw(frame, &areas, &view);
        })
        .unwrap();
    svg(terminal.backend().buffer())
}

fn hex(color: Color, default: &str) -> String {
    match color {
        Color::Rgb(red, green, blue) => format!("#{red:02x}{green:02x}{blue:02x}"),
        _ => default.into(),
    }
}

/// Every character has its own place. Frames, meters and graphs are drawn as shapes, because
/// fonts leave gaps between them.
fn svg(buffer: &Buffer) -> String {
    const PAD: f64 = 14.0;
    let Rect { width, height, .. } = buffer.area;
    let (w, h) = CELL;
    let full = (
        f64::from(width) * w + 2.0 * PAD,
        f64::from(height) * h + 2.0 * PAD,
    );
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{0}\" height=\"{1}\" \
         font-family=\"JetBrains Mono\" font-size=\"15\">\n\
         <rect width=\"{0}\" height=\"{1}\" rx=\"10\" fill=\"{BACKGROUND}\"/>\n",
        full.0, full.1
    );
    for row in 0..height {
        for column in 0..width {
            let cell = &buffer[(column, row)];
            let place = (PAD + f64::from(column) * w, PAD + f64::from(row) * h);
            character(&mut out, cell, place);
        }
    }
    out.push_str("</svg>\n");
    out
}

fn character(out: &mut String, cell: &Cell, (x, y): (f64, f64)) {
    let (w, h) = CELL;
    let mut color = hex(cell.fg, TEXT);
    let mut back = hex(cell.bg, BACKGROUND);
    if cell.modifier.contains(Modifier::REVERSED) {
        std::mem::swap(&mut color, &mut back);
    }
    if back != BACKGROUND {
        writeln!(
            out,
            "<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"{back}\"/>"
        )
        .unwrap();
    }
    let symbol = cell.symbol();
    let (middle, center) = (x + w / 2.0, y + h / 2.0);
    let (right, bottom) = (x + w, y + h);
    let line = match symbol {
        "─" => format!("M{x} {center}H{right}"),
        "│" => format!("M{middle} {y}V{bottom}"),
        "╭" => format!("M{middle} {bottom}Q{middle} {center} {right} {center}"),
        "╮" => format!("M{x} {center}Q{middle} {center} {middle} {bottom}"),
        "╰" => format!("M{middle} {y}Q{middle} {center} {right} {center}"),
        "╯" => format!("M{x} {center}Q{middle} {center} {middle} {y}"),
        _ => String::new(),
    };
    if !line.is_empty() {
        writeln!(out, "<path d=\"{line}\" stroke=\"{color}\" fill=\"none\"/>").unwrap();
        return;
    }
    match symbol.chars().next() {
        None | Some(' ') => {}
        Some('■') => writeln!(
            out,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"8\" fill=\"{color}\"/>",
            x + 1.0,
            center - 4.0,
            w - 2.0
        )
        .unwrap(),
        Some(dots @ '\u{2800}'..='\u{28ff}') => {
            // Bit, column and row of each dot.
            let places = [
                (0, 0, 0),
                (1, 0, 1),
                (2, 0, 2),
                (6, 0, 3),
                (3, 1, 0),
                (4, 1, 1),
                (5, 1, 2),
                (7, 1, 3),
            ];
            for (bit, column, row) in places {
                if (dots as u32 - 0x2800) & (1 << bit) != 0 {
                    writeln!(
                        out,
                        "<circle cx=\"{}\" cy=\"{}\" r=\"1.6\" fill=\"{color}\"/>",
                        x + w * (0.25 + 0.5 * f64::from(column)),
                        y + h * (0.125 + 0.25 * f64::from(row)),
                    )
                    .unwrap();
                }
            }
        }
        Some(_) => {
            let text = symbol.replace('&', "&amp;").replace('<', "&lt;");
            let weight = if cell.modifier.contains(Modifier::BOLD) {
                " font-weight=\"bold\""
            } else {
                ""
            };
            writeln!(
                out,
                "<text x=\"{x}\" y=\"{}\" fill=\"{color}\"{weight}>{text}</text>",
                y + 14.5
            )
            .unwrap();
        }
    }
}

#[test]
#[ignore = "writes pictures into the directory in RATTOP_PICTURES"]
fn pictures() {
    let directory = std::path::PathBuf::from(std::env::var_os("RATTOP_PICTURES").unwrap());
    let start = Instant::now();
    let at = |second: u64| start + Duration::from_secs(second);
    let save = |name: &str, svg: String| std::fs::write(directory.join(name), svg).unwrap();

    // While the compiler runs.
    let mut app = demo(start, 366);
    save("main.svg", picture(&mut app, (140, 48), at(365)));

    // Later, back at the same moment.
    let mut app = demo(start, 400);
    app.update(Action::Rewind(-35), at(399));
    app.update(Action::ToggleGroups, at(399));
    save("rewind.svg", picture(&mut app, (140, 44), at(399)));
}
