//! Desktop notifications through `notify-send`. A direct connection to D-Bus would need
//! several times as much code as the rest of the program.

use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread;

const PROGRAM: &str = "notify-send";

pub struct Notifier {
    sender: SyncSender<String>,
}

impl Notifier {
    /// `failed` gets a message if a notification could not be shown.
    pub fn start(failed: impl Fn(String) + Send + 'static) -> std::io::Result<Self> {
        Self::with_program(PROGRAM.into(), failed)
    }

    fn with_program(
        program: String,
        failed: impl Fn(String) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (sender, receiver) = sync_channel(8);
        thread::Builder::new()
            .name("notify".into())
            .spawn(move || work(&program, &receiver, failed))?;
        Ok(Self { sender })
    }

    /// Never waits. If the desktop hangs, notifications are lost.
    pub fn send(&self, text: String) {
        if self.sender.try_send(text).is_err() {
            tracing::warn!("a desktop notification was dropped");
        }
    }
}

fn work(program: &str, receiver: &Receiver<String>, failed: impl Fn(String)) {
    for text in receiver {
        let result = Command::new(program)
            .args(["--app-name=rattop", "--icon=utilities-system-monitor", "--"])
            .args(["rattop", &escape(&text)])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match result {
            Ok(status) if status.success() => {}
            Ok(status) => failed(format!("No desktop notification: {program}: {status}")),
            Err(error) => failed(format!("No desktop notification: {program}: {error}")),
        }
    }
}

/// Desktops read simple HTML in the text, and a mount point can contain anything.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use super::*;

    #[test]
    fn missing_program_is_reported() {
        let (sender, receiver) = channel();
        let failed = move |text| sender.send(text).unwrap();
        let notifier = Notifier::with_program("/nonexistent/x".into(), failed).unwrap();
        notifier.send("text".into());
        let text = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(text.contains("/nonexistent/x"), "{text}");
    }

    #[test]
    fn text_is_no_markup() {
        assert_eq!(escape("CPU >= 95% <b>&"), "CPU &gt;= 95% &lt;b&gt;&amp;");
    }
}
