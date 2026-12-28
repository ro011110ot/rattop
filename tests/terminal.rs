//! Runs the real program in a pseudo-terminal and checks that it cleans up.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{LocalModes, Winsize, tcgetattr, tcsetwinsize};

const ENTER: &str = "\u{1b}[?1049h";
const LEAVE: &str = "\u{1b}[?1049l";
const SHOW_CURSOR: &str = "\u{1b}[?25h";

static SESSIONS: AtomicU32 = AtomicU32::new(0);

struct Session {
    /// Directory for config and state, so that those of the user are not touched.
    home: PathBuf,
    child: Child,
    controller: File,
    terminal: File,
    output: Receiver<Vec<u8>>,
    text: String,
}

impl Session {
    fn start(size: (u16, u16)) -> Self {
        Self::with_config(size, "")
    }

    fn with_config(size: (u16, u16), config: &str) -> Self {
        let controller = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&controller).unwrap();
        unlockpt(&controller).unwrap();
        let path = ptsname(&controller, Vec::new()).unwrap();
        let path = path.to_str().unwrap();
        let terminal = File::options().read(true).write(true).open(path).unwrap();
        let size = Winsize {
            ws_col: size.0,
            ws_row: size.1,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        tcsetwinsize(&terminal, size).unwrap();
        let end = || Stdio::from(OwnedFd::from(terminal.try_clone().unwrap()));
        let number = SESSIONS.fetch_add(1, Ordering::Relaxed);
        let name = format!("rattop-e2e-{}-{number}", std::process::id());
        let home = std::env::temp_dir().join(name);
        std::fs::create_dir_all(home.join("rattop")).unwrap();
        if !config.is_empty() {
            std::fs::write(home.join("rattop/config.toml"), config).unwrap();
        }
        let child = Command::new(env!("CARGO_BIN_EXE_rattop"))
            .args(["--interval", "0.2", "--log-level", "off"])
            .env("TERM", "xterm-256color")
            .env("XDG_CONFIG_HOME", &home)
            .env("XDG_STATE_HOME", &home)
            .env_remove("NO_COLOR")
            .stdin(end())
            .stdout(end())
            .stderr(end())
            .spawn()
            .unwrap();
        let controller = File::from(controller);
        let mut reader = controller.try_clone().unwrap();
        let (sender, output) = channel();
        thread::spawn(move || {
            let mut buffer = [0; 65536];
            while let Ok(count) = reader.read(&mut buffer) {
                if sender.send(buffer[..count].to_vec()).is_err() {
                    return;
                }
            }
        });
        Self {
            home,
            child,
            controller,
            terminal,
            output,
            text: String::new(),
        }
    }

    fn wait_for(&mut self, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !self.text.contains(text) {
            let left = deadline.saturating_duration_since(Instant::now());
            let bytes = self.output.recv_timeout(left);
            let bytes = bytes.unwrap_or_else(|_| panic!("no {text:?} in the output"));
            self.text.push_str(&String::from_utf8_lossy(&bytes));
        }
    }

    fn is_raw(&self) -> bool {
        let modes = tcgetattr(&self.terminal).unwrap().local_modes;
        !modes.contains(LocalModes::ICANON | LocalModes::ECHO)
    }

    fn running(size: (u16, u16)) -> Self {
        let mut session = Self::start(size);
        session.wait_for(ENTER);
        session.wait_for("procs");
        assert!(session.is_raw());
        session
    }

    fn assert_clean_end(mut self, code: i32) {
        self.wait_for(LEAVE);
        let end = self.text.rfind(LEAVE).unwrap();
        self.text.drain(..end);
        self.wait_for(SHOW_CURSOR);
        assert_eq!(self.child.wait().unwrap().code(), Some(code));
        assert!(!self.is_raw(), "raw mode is still on");
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

#[test]
fn q_ends_the_program() {
    let mut session = Session::running((80, 24));
    session.controller.write_all(b"q").unwrap();
    session.assert_clean_end(0);
}

#[test]
fn signals_restore_the_terminal() {
    for (signal, code) in [(Signal::TERM, 143), (Signal::HUP, 129), (Signal::INT, 130)] {
        let session = Session::running((120, 40));
        let pid = Pid::from_child(&session.child);
        kill_process(pid, signal).unwrap();
        session.assert_clean_end(code);
    }
}

#[test]
fn options_are_saved() {
    let mut session = Session::running((80, 24));
    session.controller.write_all(b"o").unwrap();
    session.wait_for("OPTIONS");
    // The ninth option is the sort column.
    session.controller.write_all(b"jjjjjjjjls").unwrap();
    session.wait_for("Saved in");
    let config = std::fs::read_to_string(session.home.join("rattop/config.toml")).unwrap();
    assert!(config.contains("\nsort = \"memory\"\n"), "{config}");
    assert!(config.starts_with("# rattop configuration"));
    session.controller.write_all(b"\x03").unwrap();
    session.assert_clean_end(0);
}

/// Whatever ends rattop, its plugins do not stay behind.
#[test]
fn plugins_end_with_the_program() {
    for signal in [Signal::TERM, Signal::KILL] {
        // `exec` and a number that nobody else uses, to find the process again.
        let mark = format!("{}.{}", 86_400 + std::process::id(), signal.as_raw());
        let config = format!(
            r#"
[[plugins]]
name = "test"
command = [
    "/bin/sh",
    "-c",
    "echo '{{\"version\": 1, \"title\": \"MY PANEL\", \"rows\": []}}'; exec sleep {mark}"
]
"#
        );
        let mut session = Session::with_config((120, 50), &config);
        session.wait_for("MY PANEL");
        wait_until("not started", || is_running(&mark));
        kill_process(Pid::from_child(&session.child), signal).unwrap();
        if signal == Signal::TERM {
            session.assert_clean_end(143);
        } else {
            session.child.wait().unwrap();
        }
        wait_until("left behind", || !is_running(&mark));
    }
}

fn wait_until(what: &str, check: impl Fn() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn is_running(argument: &str) -> bool {
    let command = format!("sleep\0{argument}\0");
    std::fs::read_dir("/proc").unwrap().flatten().any(|entry| {
        std::fs::read(entry.path().join("cmdline")).is_ok_and(|line| line == command.as_bytes())
    })
}

#[test]
fn default_config_is_printed() {
    let output = Command::new(env!("CARGO_BIN_EXE_rattop"))
        .arg("--default-config")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("interval = 1.0"));
}

#[test]
fn tiny_terminal() {
    let mut session = Session::start((12, 4));
    session.wait_for("rattop");
    session.controller.write_all(b"?q\x03").unwrap();
    session.assert_clean_end(0);
}

#[test]
fn wrong_arguments_leave_the_terminal_alone() {
    let output = Command::new(env!("CARGO_BIN_EXE_rattop"))
        .args(["--config", "/nonexistent.toml"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("/nonexistent.toml"));
}

#[test]
fn once_prints_json() {
    let output = Command::new(env!("CARGO_BIN_EXE_rattop"))
        .args([
            "--once",
            "--json",
            "--interval",
            "0.2",
            "--log-level",
            "off",
        ])
        .env("XDG_CONFIG_HOME", "/nonexistent")
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["schema_version"], 1);
    assert!(value["cpu"]["usage_percent"].is_number(), "two samples");
    let own = i64::from(std::process::id());
    let processes = value["processes"].as_array().unwrap();
    assert!(processes.iter().any(|process| process["pid"] == own));
    assert!(
        processes
            .iter()
            .all(|process| process.get("command").is_none())
    );
}

#[test]
fn serve_ends_with_a_signal() {
    let name = format!("rattop-serve-{}.toml", std::process::id());
    let config = std::env::temp_dir().join(name);
    // Port 0 is any free one.
    std::fs::write(&config, "[prometheus]\naddress = \"127.0.0.1:0\"\n").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_rattop"))
        .args(["--serve", "--log-level", "off", "--config"])
        .arg(&config)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut start = [0; 7];
    let output = child.stdout.as_mut().unwrap();
    output.read_exact(&mut start).unwrap();
    std::fs::remove_file(config).unwrap();
    kill_process(Pid::from_child(&child), Signal::TERM).unwrap();
    assert_eq!(&start, b"Metrics");
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

/// These run in scripts and packages, often into a pipe that ends early.
#[test]
fn completions_and_manual_page() {
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_rattop"))
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    for shell in ["bash", "zsh", "fish"] {
        assert!(run(&["--completions", shell]).contains("default-config"));
    }
    assert!(run(&["--man"]).starts_with(".ie"));
}
