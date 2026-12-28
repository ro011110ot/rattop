use std::fs;
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};

use super::super::testing::Tree;
use super::*;

const PATIENCE: Duration = Duration::from_secs(20);

fn shell(script: &str, interval: Option<u64>) -> PluginCommand {
    PluginCommand {
        name: "test".into(),
        command: ["/bin/sh", "-c", script].map(String::from).into(),
        interval: interval.map(Duration::from_secs),
    }
}

/// The first message is always the empty panel.
fn run(command: PluginCommand) -> (Plugins, Receiver<Plugin>) {
    let (sender, receiver) = channel();
    let plugins = start(&[command], move |plugin| sender.send(plugin).is_ok()).unwrap();
    let first = receiver.recv_timeout(PATIENCE).unwrap();
    assert!(matches!(first.report, Sample::Pending));
    (plugins, receiver)
}

fn next_error(receiver: &Receiver<Plugin>) -> String {
    let plugin = receiver.recv_timeout(PATIENCE).unwrap();
    assert!(plugin.report.get().is_none());
    plugin.error.unwrap().to_string()
}

fn next_value(receiver: &Receiver<Plugin>) -> f64 {
    let plugin = receiver.recv_timeout(PATIENCE).unwrap();
    let report = plugin.report.get();
    let report = report.unwrap_or_else(|| panic!("{:?}", plugin.error));
    report.rows[0].value.flatten().unwrap()
}

fn exists(pid: &str) -> bool {
    // A zombie has no command line. Somebody else has to reap it.
    fs::read(Path::new("/proc").join(pid).join("cmdline")).is_ok_and(|line| !line.is_empty())
}

fn wait_until(what: &str, check: impl Fn() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < PATIENCE, "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_script_runs_again_and_again() {
    let tree = Tree::new();
    let file = tree.roots().etc.join("count");
    let script = format!(
        "echo x >> {0}; echo \"{{\\\"version\\\": 1, \\\"rows\\\": [{{\\\"label\\\": \\\"a\\\", \
         \\\"value\\\": $(wc -l < {0})}}]}}\"",
        file.display()
    );
    let (_plugins, receiver) = run(shell(&script, Some(1)));
    assert_eq!(next_value(&receiver), 1.0);
    assert_eq!(next_value(&receiver), 2.0);
}

#[test]
fn a_program_that_keeps_running() {
    let script = r#"for i in 1 2; do
        echo '{"version": 1, "rows": [{"label": "a", "value": '$i'}]}'; sleep 0.3
    done; echo broken; sleep 0.3; echo oops >&2; exit 3"#;
    let (_plugins, receiver) = run(shell(script, None));
    assert_eq!(next_value(&receiver), 1.0);
    assert_eq!(next_value(&receiver), 2.0);
    assert!(next_error(&receiver).contains("invalid output"));
    let error = next_error(&receiver);
    assert!(
        error.starts_with("has ended, exit status: 3: oops"),
        "{error}"
    );
}

/// The example in the repository, with a systemd that has two broken services.
#[test]
fn example_with_failed_services() {
    let tree = Tree::new();
    tree.file(
        "bin/systemctl",
        "#!/bin/sh\n[ \"$1\" = --user ] || exit 7\nprintf '%s\\n' \
         'a@\"b\\x2dc.service loaded failed failed Text' 'web.service loaded failed failed Web'\n",
    );
    let program = tree.roots().etc.with_file_name("bin");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins/failed-units.sh");
    let command = |argument: &str| {
        let run = format!(
            "chmod +x {0}/systemctl; PATH={0}:$PATH exec {1} {argument}",
            program.display(),
            script.display()
        );
        shell(&run, Some(60))
    };
    let (_plugins, receiver) = run(command("--user"));
    let plugin = receiver.recv_timeout(PATIENCE).unwrap();
    let report = plugin.report.get().unwrap();
    let labels: Vec<_> = report.rows.iter().map(|row| &*row.label).collect();
    assert_eq!(labels, ["a@\"b\\x2dc.service", "web.service"]);
    let (_plugins, receiver) = run(command(""));
    assert!(next_error(&receiver).contains("exit status: 1"));
}

#[test]
fn errors_reach_the_panel() {
    let cases = [
        (
            "echo 'no\u{1b}[31m nas' >&2; exit 4",
            "exit status: 4: no [31m nas",
        ),
        ("exit 0", "no output"),
        ("echo hello", "invalid output"),
        ("head -c 100000 /dev/zero", "more than 64 KiB"),
        ("yes", "more than 64 KiB"),
        ("kill -9 $$", "signal: 9"),
    ];
    for (script, part) in cases {
        let (_plugins, receiver) = run(shell(script, Some(60)));
        let error = next_error(&receiver);
        assert!(error.contains(part), "{script}: {error}");
    }
    let missing = PluginCommand {
        command: vec!["/nonexistent/x".into()],
        ..shell("", Some(60))
    };
    let (_plugins, receiver) = run(missing);
    assert!(next_error(&receiver).contains("cannot start: No such file"));
}

/// A program that ignores the polite signal, with one in the background.
const STUBBORN: &str = "trap '' TERM; sleep 1000 & echo $! >&2; echo $$ >&2; wait; wait";

fn pids(program: &mut Program) -> Vec<String> {
    let count = |errors: &[u8]| errors.iter().filter(|byte| **byte == b'\n').count();
    while count(&program.errors) < 2 {
        assert!(matches!(program.step(None).unwrap(), Step::Printed));
    }
    let text = String::from_utf8(program.errors.clone()).unwrap();
    text.lines().map(str::to_owned).collect()
}

#[test]
fn nothing_is_left_after_a_timeout() {
    let children = Children::default();
    let mut program = children.start(&shell(STUBBORN, None).command).unwrap();
    let pids = pids(&mut program);
    // While a program is being started, it has no command line for a moment.
    wait_until("not started", || pids.iter().all(|pid| exists(pid)));
    let step = program.step(Some(Instant::now())).unwrap();
    assert!(matches!(step, Step::TimedOut));
    drop(program);
    wait_until("still running", || !pids.iter().any(|pid| exists(pid)));
}

#[test]
fn a_program_in_the_background_ends_with_the_script() {
    let children = Children::default();
    let script = "sleep 1000 & echo $! >&2; echo $$ >&2";
    let mut program = children.start(&shell(script, None).command).unwrap();
    let pids = pids(&mut program);
    let start = Instant::now();
    // The pipe is still open in the other one, but nobody waits for it.
    assert!(matches!(program.step(None).unwrap(), Step::Ended(_)));
    assert!(start.elapsed() < Duration::from_secs(10));
    wait_until("still running", || !exists(&pids[0]));
}

#[test]
fn everything_ends_with_rattop() {
    let children = Children::default();
    let mut program = children.start(&shell(STUBBORN, None).command).unwrap();
    let pids = pids(&mut program);
    let start = Instant::now();
    children.stop();
    assert!(start.elapsed() < Duration::from_secs(5));
    wait_until("still running", || !pids.iter().any(|pid| exists(pid)));
    assert!(children.start(&shell("", None).command).is_err(), "closed");
}

#[test]
fn it_has_no_terminal() {
    let children = Children::default();
    let script = "exec 2>/dev/null; if true </dev/tty; then echo bad; else echo good; fi";
    let mut program = children.start(&shell(script, None).command).unwrap();
    while !matches!(program.step(None).unwrap(), Step::Ended(_)) {}
    assert_eq!(program.output, b"good\n");
}

#[test]
fn only_the_newest_line_counts() {
    let mut output = b"one\ntwo\n\nthr".to_vec();
    assert_eq!(newest_line(&mut output).as_deref(), Some(&b"two"[..]));
    assert_eq!(output, b"thr");
    assert_eq!(newest_line(&mut output), None);
    output = b"\n\n".to_vec();
    assert_eq!(newest_line(&mut output), None);
    assert!(output.is_empty());
}

#[test]
fn the_log_does_not_repeat_itself() {
    let mut log = Log::default();
    for _ in 0..3 {
        log.next_run();
        log.take("x", &mut b"same\nhal".to_vec(), false);
    }
    assert_eq!((log.written, log.last.as_deref()), (1, Some("same")));
    log.next_run();
    log.take("x", &mut "line\n".repeat(50).into_bytes(), true);
    assert_eq!(log.written, 1 + LINES_PER_RUN);
}
