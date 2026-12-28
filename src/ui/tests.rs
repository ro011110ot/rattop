use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;

use super::*;
use crate::app::{Action, Effect, SortKey};
use crate::collect::{PluginCommand, Source, Update};
use crate::config::Config;
use crate::model::*;
use crate::theme::{Depth, Gradients, Palette};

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
        watts: Some(6.4),
        uptime: Some(400_000.0),
        throttle: Some(Throttle {
            core: 12,
            package: 20,
        }),
        governor: Some(Governor {
            name: "powersave".into(),
            preference: Some("balance_performance".into()),
        }),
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
        pressure: Sample::new(
            now,
            Some(Pressure {
                cpu: Stall {
                    some: Some(18.0),
                    full: Some(0.0),
                },
                memory: Stall {
                    some: Some(0.0),
                    full: Some(0.0),
                },
                io: Stall {
                    some: Some(62.0),
                    full: Some(41.0),
                },
            }),
        ),
        disks: Sample::new(now, Some(vec![disk("nvme0n1", 4.0), disk("sda", 97.0)])),
        network: Sample::new(now, Some(network)),
        tcp: Sample::new(
            now,
            Some(Tcp {
                retransmitted: Some(1.3),
                connections: Some(42),
            }),
        ),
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
                group: std::sync::Arc::new(match (pid, user) {
                    (2, _) => group(GroupKind::Kernel, "kernel"),
                    (_, "alice") => group(GroupKind::App, "firefox"),
                    _ => group(GroupKind::Service, name),
                }),
                state: 'S',
                nice: 0,
                cpu: Some(cpu),
                cpu_time: cpu * 97.0,
                age: Some(cpu * 5000.0),
                memory: mib << 20,
                io: (user == "alice").then_some(cpu * 40_000.0),
                gpu: None,
            }
        };
    list.into_iter().map(process).collect()
}

fn group(kind: GroupKind, name: &str) -> Group {
    Group {
        kind,
        name: name.into(),
    }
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
        processes: vec![
            (
                ProcessId {
                    pid: 4180,
                    start_time: 7,
                },
                43.0,
            ),
            // Has ended, and its PID belongs to somebody else now.
            (
                ProcessId {
                    pid: 1,
                    start_time: 3,
                },
                9.0,
            ),
        ],
        hint: Some("all processes: sudo setcap"),
    }
}

fn new_app(host: &str) -> App {
    new_app_with(host, Config::default())
}

fn new_app_with(host: &str, config: Config) -> App {
    let settings = config.settings.clone();
    App::new(host.into(), config, settings, vec!["default".into()])
}

fn app(now: Instant) -> App {
    filled(new_app("testhost"), now)
}

fn filled(mut app: App, now: Instant) -> App {
    let warm = |celsius| Temperature {
        celsius,
        critical: Some(100.0),
    };
    let core = |core| CoreLocation { package: 0, core };
    let sensors = Sensors {
        package: Some(warm(54.0)),
        cores: [(core(0), warm(51.0)), (core(1), warm(53.0))].into(),
        fans: vec![Fan {
            name: String::new(),
            rpm: 2900,
        }],
    };
    let battery = Battery {
        percent: Some(87.0),
        state: BatteryState::Discharging,
        watts: Some(12.3),
        seconds: Some(7800.0),
    };
    app.apply(Update::Sensors {
        sensors: Sample::new(now, Some(sensors)),
        battery: Sample::new(now, Some(battery)),
    });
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
    let theme = Theme::new(depth, &Palette::default(), Gradients::default(), true);
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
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
    terminal
}

fn text(app: &mut App, width: u16, height: u16, now: Instant) -> String {
    render(app, width, height, Depth::TrueColor, now)
        .backend()
        .to_string()
}

#[test]
fn gpu_usage_reaches_the_right_process() {
    let now = Instant::now();
    let app = app(now);
    let used = app.snapshot.processes.get().unwrap().iter();
    let used: Vec<_> = used.filter_map(|p| Some((p.id.pid, p.gpu?))).collect();
    assert_eq!(used, [(4180, 43.0)]);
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
fn groups() {
    let now = Instant::now();
    let mut app = app(now);
    for action in [Action::ToggleGroups, Action::Move(1), Action::Expand] {
        app.update(action, now);
    }
    insta::assert_snapshot!(text(&mut app, 150, 40, now));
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

fn open_details(app: &mut App, now: Instant) {
    app.update(Action::Move(1), now);
    app.update(Action::Details, now);
    let id = app.watched().unwrap();
    app.apply(Update::Details(Box::new(ProcessDetails {
        id,
        command: format!(
            "/usr/lib/firefox/firefox {}",
            "--long-option=value ".repeat(60)
        ),
        threads: Some(88),
        swap: Some(0),
        proportional: Some(5 * GIB),
        read_rate: Some(2_100_000.0),
        write_rate: None,
        read_total: Some(3 * GIB),
        written_total: Some(GIB),
        files: Some(312),
        executable: Some("/usr/lib/firefox/firefox".into()),
        cgroup: Some("/user.slice/app-firefox.scope".into()),
    })));
}

#[test]
fn details() {
    let now = Instant::now();
    let mut app = app(now);
    open_details(&mut app, now);
    insta::assert_snapshot!(text(&mut app, 120, 40, now));
}

#[test]
fn details_scroll_to_the_end_and_back() {
    let now = Instant::now();
    let mut app = app(now);
    open_details(&mut app, now);
    let first = text(&mut app, 80, 24, now);
    app.update(Action::Page(99), now);
    let end = text(&mut app, 80, 24, now);
    assert_ne!(first, end);
    // One step back is visible at once, because the offset stops at the end.
    app.update(Action::Move(-1), now);
    assert_ne!(text(&mut app, 80, 24, now), end);
}

#[test]
fn end_of_the_followed_process_is_always_visible() {
    let now = Instant::now();
    let mut app = app(now);
    app.update(Action::Move(1), now);
    app.update(Action::Follow, now);
    app.update(Action::EditFilter, now);
    for c in "a filter that is long".chars() {
        app.update(Action::Type(c), now);
    }
    app.update(Action::Accept, now);
    app.apply(Update::Processes(Sample::new(now, Some(Vec::new()))));
    let mut rest = processes();
    rest.retain(|process| process.id.pid != 4101);
    app.apply(Update::Processes(Sample::new(now, Some(rest))));
    assert!(text(&mut app, 80, 24, now).contains("firefox (PID 4101) has ended"));
}

#[test]
fn options() {
    let now = Instant::now();
    let mut app = app(now);
    for action in [Action::Options, Action::Change(1), Action::Move(1)] {
        app.update(action, now);
    }
    insta::assert_snapshot!(text(&mut app, 80, 24, now));
}

#[test]
fn system_preset_without_processes() {
    let now = Instant::now();
    let mut app = app(now);
    app.update(Action::Preset(-1), now);
    insta::assert_snapshot!(text(&mut app, 120, 40, now));
    assert!(!text(&mut app, 400, 60, now).contains("PROCESSES"));
}

#[test]
fn pause_is_visible_and_nothing_gets_old() {
    let now = Instant::now();
    let mut app = app(now);
    app.update(Action::Pause, now);
    let later = app.stopped_at().unwrap();
    let screen = text(&mut app, 80, 24, later);
    assert!(screen.contains("PAUSED") && !screen.contains("s old"));
}

/// 60 seconds, one sample each, seen 12 seconds before the end.
fn rewound(now: Instant) -> App {
    let mut app = app(now);
    for step in 0..60 {
        let now = now + Duration::from_secs(1) * step as u32;
        app.apply(Update::Gpus(Sample::new(now, Some(vec![gpu()]))));
        app.apply(Update::Processes(Sample::new(now, Some(processes()))));
        app.apply(system(step, now));
    }
    for seconds in [-10, -1, -1] {
        app.update(Action::Rewind(seconds), now + Duration::from_secs(59));
    }
    app
}

#[test]
fn rewind() {
    let start = Instant::now();
    let mut app = rewound(start);
    let now = start + Duration::from_secs(60);
    let screen = text(&mut app, 120, 40, now);
    assert!(screen.contains("NOT LIVE, 0:13 ago") && screen.contains("only top 6 of 6"));
    insta::assert_snapshot!(screen);
    for (width, height) in [(1, 1), (5, 3), (12, 4), (40, 10), (80, 24), (400, 60)] {
        render(&mut app, width, height, Depth::None, now);
    }
}

/// Every combination of panels in every layout.
#[test]
fn hidden_panels_leave_no_hole_and_no_panic() {
    let now = Instant::now();
    for hidden in 0..127_usize {
        let mut app = with_plugins(now);
        for (bit, panel) in Panel::ALL.into_iter().enumerate() {
            if hidden & (1 << bit) != 0 {
                app.update(Action::TogglePanel(panel), now);
            }
        }
        for (width, height) in [(1, 1), (30, 8), (50, 20), (80, 24), (120, 40), (300, 50)] {
            let areas = Areas::new(Rect::new(0, 0, width, height), &app);
            let panels = [
                areas.cpu,
                areas.memory,
                areas.disks,
                areas.network,
                areas.gpu,
            ];
            let used: u32 = panels.iter().flatten().map(|area| area.area()).sum();
            let body = u32::from(width) * u32::from(height.saturating_sub(2));
            let used = used
                + areas
                    .plugins
                    .iter()
                    .map(|(_, area)| area.area())
                    .sum::<u32>();
            let text = format!("hidden {hidden:07b} at {width}x{height}");
            assert_eq!(used + areas.processes.area(), body, "{text}");
            render(&mut app, width, height, Depth::TrueColor, now);
        }
    }
}

/// A server without sensors, GPU, disks and with a collector that has crashed.
#[test]
fn missing_sources_disappear() {
    let now = Instant::now();
    let mut app = app(now);
    app.apply(Update::Sensors {
        sensors: Sample::Unavailable,
        battery: Sample::Unavailable,
    });
    app.apply(Update::Gpus(Sample::Unavailable));
    let screen = text(&mut app, 120, 40, now);
    assert!(!screen.contains("GPU") && !screen.contains("°C") && !screen.contains("bat "));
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
fn header_keeps_its_colors() {
    let now = Instant::now();
    let mut app = app(now);
    app.update(Action::Pause, now);
    let terminal = render(&mut app, 120, 40, Depth::TrueColor, now);
    let theme = Theme::new(
        Depth::TrueColor,
        &Palette::default(),
        Gradients::default(),
        true,
    );
    let buffer = terminal.backend().buffer();
    let color = |symbol: &str| {
        let mut cells = (0..120).map(|x| &buffer[(x, 0)]);
        Some(cells.find(|cell| cell.symbol() == symbol).unwrap().fg)
    };
    assert_eq!(color("r"), theme.key.fg, "rattop");
    assert_eq!(color("P"), theme.warning.fg, "PAUSED");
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
    let mut full = with_plugins(now);
    let mut empty = new_app("");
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
                app.update(Action::Options, now);
                render(app, width, height, Depth::Ansi256, now);
                app.update(Action::Cancel, now);
                app.update(Action::Move(1), now);
                app.update(Action::Details, now);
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

#[test]
fn alarms() {
    let start = Instant::now();
    let mut app = app(start);
    for step in 0..30 {
        let at = start + Duration::from_secs(1) * step as u32;
        app.apply(system(step, at));
    }
    let now = start + Duration::from_secs(29);
    let screen = text(&mut app, 120, 40, now);
    let header = screen.lines().next().unwrap();
    assert!(header.contains("ALARM disk /data 96%"), "{header}");
    assert!(screen.contains("Alarm: disk /data 96% (>= 95% for 10 s)"));
    assert!(
        screen
            .lines()
            .any(|line| line.contains("DISK") && line.contains("ALARM"))
    );
    assert!(text(&mut app, 40, 10, now).contains("ALARMS: 1"));

    // On the timeline, the mark is at the beginning.
    app.update(Action::Rewind(-1), now);
    let screen = text(&mut app, 120, 40, now);
    let timeline = screen
        .lines()
        .find(|line| line.contains("-10 min"))
        .unwrap();
    assert_eq!(timeline.matches('!').count(), 1, "{timeline}");
}

#[test]
fn priority_dialog_and_question() {
    let now = Instant::now();
    let mut app = app(now);
    app.update(Action::Move(1), now);
    let Some(Effect::ReadPriority(target)) = app.update(Action::Priority, now) else {
        panic!("nothing to read");
    };
    let priority = Priority {
        nice: 0,
        io: Some(IoPriority::BestEffort(4)),
    };
    app.show_priority(target, priority);
    app.update(Action::Change(1), now);
    let screen = text(&mut app, 80, 24, now);
    assert!(screen.contains("PRIORITY OF firefox (PID 4101)"));
    assert!(screen.contains("< 1             >") && screen.contains("< best effort 4 >"));
    app.update(Action::Accept, now);
    let screen = text(&mut app, 80, 24, now);
    assert!(screen.contains("PID 4101?") && screen.contains("nice 0 -> 1"));
    assert!(!screen.contains("disk best"), "only what changes");
    render(&mut app, 3, 3, Depth::None, now);
}

#[test]
fn throttling_shows_for_a_minute() {
    let start = Instant::now();
    let mut app = app(start);
    let mut at = |second: u64, package| {
        let now = start + Duration::from_secs(second);
        let mut update = system(0, now);
        if let Update::System { cpu, .. } = &mut update {
            let mut hot = cpu.get().unwrap().clone();
            hot.throttle = Some(Throttle { core: 12, package });
            *cpu = Sample::new(now, Some(hot));
        }
        app.apply(update);
        text(&mut app, 120, 40, now)
    };
    assert!(!at(1, 20).contains("THROTTLED"));
    assert!(at(2, 23).contains("THROTTLED 3x/min"));
    assert!(at(50, 23).contains("THROTTLED 3x/min"));
    assert!(!at(90, 23).contains("THROTTLED"));
}

fn plugin(index: usize, name: &str, rows: Vec<PluginRow>, now: Instant) -> Update {
    let report = PluginReport { title: None, rows };
    Update::Plugin(Plugin {
        index,
        name: name.into(),
        report: Sample::new(now, Some(report)),
        error: None,
        fresh: Some(Duration::from_secs(120)),
    })
}

fn failed_plugin(index: usize, error: &str) -> Update {
    Update::Plugin(Plugin {
        index,
        name: "broken".into(),
        report: Sample::Unavailable,
        error: Some(error.into()),
        fresh: None,
    })
}

/// Three plugins: a table, a graph and one that does not work.
fn with_plugins(now: Instant) -> App {
    let mut config = Config::default();
    config.plugins = vec![PluginCommand {
        name: "backup".into(),
        command: vec!["/bin/true".into()],
        interval: None,
    }];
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
            state: Some(PluginState::Warn),
            ..row("space")
        },
        PluginRow {
            value: Some(Some(7.0)),
            unit: Some("GB".into()),
            percent: Some(7.0),
            ..row("日本語")
        },
        PluginRow {
            value: Some(None),
            ..row("nas")
        },
    ];
    let mut app = filled(new_app_with("testhost", config), now);
    app.apply(plugin(0, "backup", backup, now));
    for step in 0..60_u32 {
        let latency = PluginRow {
            value: Some((step % 9 != 0).then(|| f64::from(step % 7) * 3.5)),
            unit: Some("ms".into()),
            graph: true,
            ..row("latency")
        };
        app.apply(plugin(1, "ping", vec![latency], now));
        app.apply(system(step as usize, now));
    }
    app.apply(failed_plugin(2, "exit status: 1: cannot reach the server"));
    app
}

#[test]
fn plugins() {
    let now = Instant::now();
    let mut app = with_plugins(now);
    insta::assert_snapshot!(text(&mut app, 120, 50, now));
    insta::assert_snapshot!(text(&mut app, 80, 24, now));
    app.update(Action::Preset(-1), now);
    insta::assert_snapshot!(text(&mut app, 120, 50, now));
    app.update(Action::TogglePanel(Panel::Plugins), now);
    let screen = text(&mut app, 120, 50, now);
    assert!(!screen.contains("backup") && !screen.contains("ping"));
}

#[test]
fn plugins_get_old_and_do_not_fit() {
    let now = Instant::now();
    let mut app = with_plugins(now);
    let later = now + Duration::from_secs(130);
    let screen = text(&mut app, 120, 50, later);
    let backup = screen.lines().find(|line| line.contains(" backup "));
    assert!(backup.unwrap().contains("130 s old"));
    let rows = (0..50).map(|number| PluginRow {
        label: number.to_string(),
        state: Some(PluginState::Bad),
        ..PluginRow::default()
    });
    app.apply(plugin(0, "backup", rows.collect(), now));
    assert!(text(&mut app, 300, 50, now).contains(" rows ╮"));
}

#[test]
fn without_plugins_key_7_only_explains() {
    let now = Instant::now();
    let mut app = app(now);
    app.update(Action::TogglePanel(Panel::Plugins), now);
    assert!(text(&mut app, 120, 40, now).contains("There are no plugins"));
    for panel in [1, 2, 3, 4, 5, 0].map(|index| Panel::ALL[index]) {
        app.update(Action::TogglePanel(panel), now);
    }
    assert!(app.shows(Panel::Cpu), "the last one stays");
}
