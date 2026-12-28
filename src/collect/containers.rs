//! Names of Docker and Podman containers, asked from their daemons. Only if the user wants
//! it: who can use these sockets can do almost anything on the computer.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use super::process::clean;

/// How often the daemons are asked.
const INTERVAL: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(2);
/// A container needs a few kilobytes.
const MAX_ANSWER: u64 = 8 * 1024 * 1024;
/// The only request that is ever sent. It reads the list of running containers. With
/// HTTP/1.0 the answer comes in one piece, and its end is the end of the connection.
const REQUEST: &[u8] = b"GET /containers/json HTTP/1.0\r\n\r\n";
/// Length of the IDs in our group names.
const SHORT_ID: usize = 12;

/// Short ID and name.
type List = HashMap<String, String>;

/// The newest names. Without sockets it stays empty.
#[derive(Default)]
pub struct Names(Arc<Mutex<Arc<List>>>);

impl Names {
    /// Asks in a thread of its own, because a daemon can hang.
    pub fn start(sockets: &[PathBuf]) -> Self {
        let names = Self::default();
        if sockets.is_empty() {
            return names;
        }
        let target = Arc::downgrade(&names.0);
        let sockets = sockets.to_vec();
        let thread = thread::Builder::new().name("containers".into());
        if let Err(error) = thread.spawn(move || watch(&sockets, &target)) {
            tracing::warn!(%error, "no container names");
        }
        names
    }

    #[cfg(test)]
    pub fn fixed(list: List) -> Self {
        Self(Arc::new(Mutex::new(Arc::new(list))))
    }

    pub fn get(&self) -> Arc<List> {
        Arc::clone(&self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The usual places, for the system and for the user.
pub fn default_sockets(runtime: Option<&Path>) -> Vec<PathBuf> {
    let mut sockets = vec!["/run/docker.sock".into(), "/run/podman/podman.sock".into()];
    if let Some(runtime) = runtime {
        sockets.push(runtime.join("docker.sock"));
        sockets.push(runtime.join("podman/podman.sock"));
    }
    sockets
}

/// Ends when nobody needs the names any more.
fn watch(sockets: &[PathBuf], target: &Weak<Mutex<Arc<List>>>) {
    // While a daemon does not answer, its containers keep their names.
    let mut lists = vec![List::new(); sockets.len()];
    let mut reported = false;
    loop {
        let mut problems = Vec::new();
        for (socket, list) in sockets.iter().zip(&mut lists) {
            match ask(socket) {
                Ok(new) => *list = new,
                Err(error) => problems.push(format!("{}: {error:#}", socket.display())),
            }
        }
        // Hardly anybody has all of them, so one that works is enough.
        let failed = problems.len() == sockets.len();
        if failed && !reported {
            tracing::warn!("no container names: {}", problems.join("; "));
        }
        reported = failed;
        let Some(target) = target.upgrade() else {
            return;
        };
        let all: List = lists
            .iter()
            .flatten()
            .map(|(id, name)| (id.clone(), name.clone()))
            .collect();
        let mut current = target.lock().unwrap_or_else(PoisonError::into_inner);
        // The same `Arc` means that nothing has changed.
        if **current != all {
            *current = Arc::new(all);
        }
        drop(current);
        drop(target);
        thread::sleep(INTERVAL);
    }
}

fn ask(socket: &Path) -> Result<List> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.write_all(REQUEST)?;
    let mut answer = Vec::new();
    stream.take(MAX_ANSWER).read_to_end(&mut answer)?;
    parse(&answer)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Container {
    id: String,
    names: Option<Vec<String>>,
}

fn parse(answer: &[u8]) -> Result<List> {
    let end = answer.windows(4).position(|part| part == b"\r\n\r\n");
    let (head, body) = answer.split_at(end.context("no HTTP answer")?);
    let status = String::from_utf8_lossy(head.split(|byte| *byte == b'\r').next().unwrap_or(head));
    ensure!(
        status.split(' ').nth(1) == Some("200"),
        "{}",
        clean(&status)
    );
    let containers: Vec<Container> = serde_json::from_slice(&body[4..])?;
    let named = |container: Container| {
        let id = container.id.get(..SHORT_ID)?.to_owned();
        let names = container.names?;
        let names = names.iter().map(|name| name.trim_start_matches('/'));
        // Old links to other containers appear as `other/name`.
        let name = clean(names.min_by_key(|name| name.contains('/'))?);
        (!name.is_empty()).then_some((id, name))
    };
    Ok(containers.into_iter().filter_map(named).collect())
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;
    use std::time::Instant;

    use super::super::testing::Tree;
    use super::*;

    const ID: &str = "0123456789abcdef";

    fn answer(body: &str) -> Vec<u8> {
        format!("HTTP/1.0 200 OK\r\nServer: x\r\n\r\n{body}").into_bytes()
    }

    #[test]
    fn names_from_the_answer() {
        let body = format!(
            r#"[{{"Id":"{ID}","Names":["/web/db","/db\u001b"],"Labels":{{}}}},
                {{"Id":"short","Names":["/a"]}},
                {{"Id":"ba9876543210ffff","Names":null}}]"#
        );
        let names = parse(&answer(&body)).unwrap();
        assert_eq!(names, List::from([("0123456789ab".into(), "db".into())]));
        assert!(parse(&answer("[]")).unwrap().is_empty());
    }

    #[test]
    fn bad_answers() {
        for text in ["", "HTTP/1.0 200 OK\r\n", "HTTP/1.0 200 OK\r\n\r\n[{"] {
            assert!(parse(text.as_bytes()).is_err(), "{text:?}");
        }
        let error = parse(b"HTTP/1.0 403 Forbidden\r\n\r\n[]").unwrap_err();
        assert!(error.to_string().contains("403"));
    }

    #[test]
    fn asks_a_daemon_and_survives_missing_ones() {
        let tree = Tree::new();
        let socket = tree.roots().proc.join("docker.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let daemon = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = vec![0; REQUEST.len()];
            stream.read_exact(&mut request).unwrap();
            let body = format!(r#"[{{"Id":"{ID}","Names":["/web"]}}]"#);
            stream.write_all(&answer(&body)).unwrap();
            request
        });
        let names = Names::start(&["/nonexistent/docker.sock".into(), socket]);
        let start = Instant::now();
        while names.get().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(names.get().get("0123456789ab").unwrap(), "web");
        assert_eq!(daemon.join().unwrap(), REQUEST);
    }

    #[test]
    fn off_without_sockets() {
        let names = Names::start(&[]);
        assert!(names.get().is_empty());
        assert_eq!(Arc::weak_count(&names.0), 0, "no thread");
    }
}
