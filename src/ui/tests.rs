use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;

use super::*;
use crate::app::{Action, Panel, SortKey};
use crate::collect::{Source, Update};
use crate::config::Config;
use crate::model::*;
use crate::theme::{Depth, Gradients};

const GIB: u64 = 1 << 30;

fn cpu(step: usize) -> Cpu {
    let wave = [12.0, 30.0, 55.0, 80.0, 95.0, 60.0, 25.0][step % 7];
    let core = |id: usize| Core {
        id,
        usage: Some((wave + id as f64 * 7.0) % 100.0),
        mhz: Some(800 + 500 * id as u32),
        location: Some(CoreLocation {
            package: 0,
            core: id as u32 / 2,
        }),
    };
    Cpu {
        name: Some("Test CPU 9000".into()),
        usage: Some(wave),
        shares: Some(CpuShares {
            user: 21.0,
            system: 8.0,
            iowait: 2.0,
            steal: 0.0,
        }),
        cores: (0..4).map(core).collect(),
        mhz: Some(2400),
        load: Some([0.82, 0.64, 0.51]),
    }
}

fn system(step: usize, now: Instant) -> Update {
    let memory = Memory {
        total: 32 * GIB,
        available: Some(20 * GIB),
        cached: Some(9 * GIB),
        swap_total: 8 * GIB,
        swap_free: 7 * GIB,
        zram: Some(Zram {
            original: GIB,
            stored: GIB / 4,
        }),
        arc: None,
    };
    let disk = |name: &str, busy| Disk {
        name: name.into(),
        read: Some(2_100_000.0),
        write: Some(8_400_000.0),
        busy: Some(busy),
    };
    let interface = |name: &str, up, link_speed| Interface {
        name: name.into(),
        physical: true,
        up,
        link_speed,
        down: Some(100_000.0 * (step % 9) as f64),
        up_rate: Some(8_000.0 * (step % 5) as f64),
    };
    let network = vec![
        interface("eth0", true, Some(125_000_000.0)),
        interface("wlan0", true, None),
        interface("docker0", false, None),
    ];
    Update::System {
        cpu: Sample::new(now, Some(cpu(step))),
        memory: Sample::new(now, Some(memory)),
        disks: Sample::new(now, Some(vec![disk("nvme0n1", 4.0), disk("sda", 97.0)])),
        network: Sample::new(now, Some(network)),
    }
}

fn filesystems() -> Vec<Filesystem> {
    let filesystem = |disk: &str, mount: &str, used: u64, more_mounts| Filesystem {
        disk: disk.into(),
        mount: mount.into(),
        more_mounts,
        usage: Some(Usage {
            total: 500 * GIB,
            used: used * GIB,
            available: (500 - used) * GIB,
        }),
        stalled: false,
    };
    let dead = Filesystem {
        usage: None,
        stalled: true,
        ..filesystem("network", "/mnt/nas", 0, 0)
    };
    vec![
        filesystem("nvme0n1", "/", 305, 5),
        filesystem("nvme0n1", "/boot", 110, 0),
        filesystem("sda", "/data", 480, 0),
        dead,
    ]
}

fn processes() -> Vec<Process> {
    let list = [
        (1, 0, "systemd", "/sbin/init", "root", 0.1, 14),
        (
            612,
            1,
            "NetworkManager",
            "/usr/bin/NetworkManager --no-daemon",
            "root",
            0.0,
            22,
        ),
        (
            4101,
            1,
            "firefox",
            "/usr/lib/firefox/firefox",
            "alice",
            82.4,
            6812,
        ),
        (
            4180,
            4101,
            "Isolated Web Content",
            "/usr/lib/firefox/firefox -contentproc",
            "alice",
            31.0,
            900,
        ),
        (
            9120,
            1,
            "日本語プロセス名前長い",
            "wide --name",
            "alice",
            5.8,
            644,
        ),
        (2, 0, "kthreadd", "", "root", 0.0, 0),
    ];
    let process =
        |(pid, parent, name, command, user, cpu, mib): (i32, i32, &str, &str, &str, f64, u64)| {
            Process {
                id: ProcessId { pid, start_time: 7 },
                parent,
                name: name.into(),
                command: command.into(),
                user: user.into(),
                state: 'S',
                nice: 0,
                cpu: Some(cpu),
                cpu_time: cpu * 97.0,
                memory: mib << 20,
            }
        };
    list.into_iter().map(process).collect()
}

fn gpu() -> Gpu {
    let engine = |name: &str, usage| Engine {
        name: name.into(),
        usage: Some(usage),
    };
    Gpu {
        name: "Intel HD Graphics 620".into(),
        source: GpuSource::OwnProcesses,
        usage: Some(43.0),
        engines: vec![
            engine("copy", 0.0),
            engine("render", 43.0),
            engine("video", 12.0),
        ],
        mhz: Some(600),
        max_mhz: Some(1100),
        temperature: None,
        watts: None,
        memory: None,
        hint: Some("all processes: sudo setcap"),
    }
}

fn app(now: Instant) -> App {
    let mut app = App::new("testhost".into(), Duration::from_secs(1), Config::default());
    let warm = |celsius| Temperature {
        celsius,
        critical: Some(100.0),
    };
    let core = |core| CoreLocation { package: 0, core };
    let sensors = Sensors {
        package: Some(warm(54.0)),
        cores: [(core(0), warm(51.0)), (core(1), warm(53.0))].into(),
    };
    app.apply(Update::Sensors(Sample::new(now, Some(sensors))));
    app.apply(Update::Gpus(Sample::new(now, Some(vec![gpu()]))));
    app.apply(Update::Filesystems(Sample::new(now, Some(filesystems()))));
    for step in 0..60 {
        app.apply(system(step, now));
    }
    app.apply(Update::Processes(Sample::new(now, Some(processes()))));
    app
}

fn render(
    app: &mut App,
    width: u16,
    height: u16,
    depth: Depth,
    now: Instant,
) -> Terminal<TestBackend> {
    let theme = Theme::new(depth, Gradients::default());
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| {
            let areas = Areas::new(frame.area(), app);
            app.processes
                .set_height(usize::from(areas.process_rows().height));
            let view = View {
                app,
                theme: &theme,
                symbols: Symbols::Braille,
                now,
            };
            draw(frame, &areas, &view);
        })
        .unwrap();
    terminal
}

fn text(app: &mut App, width: u16, height: u16, now: Instant) -> String {
    render(app, width, height, Depth::TrueColor, now)
        .backend()
        .to_string()
}

#[test]
fn compact() {
    let now = Instant::now();
    insta::assert_snapshot!(text(&mut app(now), 80, 24, now));
}

#[test]
fn normal() {
    let now = Instant::now();
    insta::assert_snapshot!(text(&mut app(now), 120, 40, now));
}

#[test]
fn wide() {
    let now = Instant::now();
    insta::assert_snapshot!(text(&mut app(now), 400, 60, now));
}

#[test]
fn tree_and_filter() {
    let now = Instant::now();
    let mut app = app(now);
    app.update(Action::ToggleTree, now);
    app.update(Action::EditFilter, now);
    for c in "web".chars() {
        app.update(Action::Type(c), now);
    }
    insta::assert_snapshot!(text(&mut app, 80, 24, now));
}

#[test]
fn question_shows_name_and_pid() {
    let now = Instant::now();
    let mut app = app(now);
    for action in [Action::Move(1), Action::ChooseSignal, Action::Accept] {
        app.update(action, now);
    }
    let screen = text(&mut app, 80, 24, now);
    for part in ["SIGTERM", "PID 4101", "firefox", "[n] No"] {
        assert!(screen.contains(part), "{part} is missing in\n{screen}");
    }
}

/// A server without sensors, GPU, disks and with a collector that has crashed.
#[test]
fn missing_sources_disappear() {
    let now = Instant::now();
    let mut app = app(now);
    app.apply(Update::Sensors(Sample::Unavailable));
    app.apply(Update::Gpus(Sample::Unavailable));
    let screen = text(&mut app, 120, 40, now);
    assert!(!screen.contains("GPU") && !screen.contains("°C"));
    assert!(screen.contains("NET"));
    app.apply(Update::Failed(Source::System));
    let screen = text(&mut app, 120, 40, now);
    assert!(!screen.contains("MEM ─") && !screen.contains("NET"));
    assert!(screen.contains("firefox"));
}

#[test]
fn old_values_are_marked() {
    let now = Instant::now();
    let mut app = app(now);
    let later = now + Duration::from_secs(42);
    assert!(text(&mut app, 120, 40, later).contains("42 s old"));
    assert!(!text(&mut app, 120, 40, now).contains("s old"));
}

#[test]
fn values_are_colored_by_load() {
    let now = Instant::now();
    let mut app = app(now);
    let terminal = render(&mut app, 120, 40, Depth::TrueColor, now);
    let buffer = terminal.backend().buffer();
    let color_of = |text: &str| {
        let cell = |x: u16, y: u16| buffer[(x, y)].symbol().to_owned();
        let area = buffer.area;
        let found = (0..area.height).find_map(|y| {
            let line: Vec<String> = (0..area.width).map(|x| cell(x, y)).collect();
            let x = (0..line.len()).find(|&x| line[x..].concat().starts_with(text))?;
            Some(buffer[(x as u16, y)].fg)
        });
        found.unwrap()
    };
    assert_eq!(
        color_of("97%"),
        Color::Rgb(0xe6, 0x3c, 0x3c),
        "busy disk is red"
    );
    assert_eq!(
        color_of("   0%"),
        Color::Rgb(0x4e, 0xc2, 0x4e),
        "idle engine is green"
    );
}

#[test]
fn without_color_there_is_none() {
    let now = Instant::now();
    let terminal = render(&mut app(now), 120, 40, Depth::None, now);
    let buffer = terminal.backend().buffer();
    let plain = |cell: &ratatui::buffer::Cell| cell.fg == Color::Reset && cell.bg == Color::Reset;
    assert!(buffer.content().iter().all(plain));
}

#[test]
fn no_size_leads_to_a_panic() {
    let now = Instant::now();
    let mut full = app(now);
    let mut empty = App::new(String::new(), Duration::from_secs(1), Config::default());
    let heights = [1, 2, 3, 5, 8, 9, 10, 13, 14, 16, 20, 24, 31, 32, 45];
    let widths = [
        1, 2, 5, 20, 39, 40, 59, 60, 61, 80, 109, 110, 150, 239, 240, 400,
    ];
    for width in widths {
        for height in heights {
            for app in [&mut full, &mut empty] {
                render(app, width, height, Depth::Ansi16, now);
                app.update(Action::Help, now);
                render(app, width, height, Depth::Ansi256, now);
                app.update(Action::Cancel, now);
            }
        }
    }
}

#[test]
fn many_cores_leave_a_note() {
    let now = Instant::now();
    let mut app = app(now);
    let mut cpu = cpu(1);
    let core = cpu.cores[0];
    cpu.cores = (0..256).map(|id| Core { id, ..core }).collect();
    app.snapshot.cpu = Sample::new(now, Some(cpu));
    assert!(text(&mut app, 80, 24, now).contains("+227"));
    render(&mut app, 400, 60, Depth::None, now);
}

#[test]
fn clicks_find_rows_and_columns() {
    let now = Instant::now();
    let mut app = app(now);
    let screen = text(&mut app, 120, 40, now);
    let areas = Areas::new(Rect::new(0, 0, 120, 40), &app);
    let find = |text: &str| {
        let lines = screen.lines().enumerate();
        // The first character of each line is a quotation mark.
        let mut hits = lines.filter_map(|(y, line)| {
            let byte = line.rfind(text)?;
            Some((line[..byte].chars().count() as u16 - 1, y as u16))
        });
        hits.next().unwrap()
    };
    let (x, y) = find("CPU% ");
    assert_eq!(areas.hit(x, y), Some(Hit::Column(SortKey::Cpu)));
    let (x, y) = find("4180");
    assert_eq!(areas.hit(x, y), Some(Hit::Row(1)));
    let (x, y) = find("DISK");
    assert_eq!(areas.hit(x, y), Some(Hit::Panel(Panel::Disks)));
    assert_eq!(areas.hit(500, 500), None);
}
