//! Small fake `/proc`, `/sys` and `/etc` trees for tests.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::Roots;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// Deleted when dropped.
pub struct Tree {
    root: PathBuf,
}

impl Tree {
    pub fn new() -> Self {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("rstop-test-{}-{number}", std::process::id());
        let root = std::env::temp_dir().join(name);
        for part in ["proc", "sys", "etc"] {
            fs::create_dir_all(root.join(part)).unwrap();
        }
        Self { root }
    }

    pub fn file(&self, path: &str, content: &str) -> &Self {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
        self
    }

    /// `/proc/<pid>/stat` of a process with parent 1.
    pub fn stat(&self, pid: i32, name: &str, ticks: u64, start: u64) -> &Self {
        let stat = format!(
            "{pid} ({name}) S 1 1 1 0 -1 0 0 0 0 0 {ticks} 0 0 0 20 -5 3 0 {start} 1000 7 \
             18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n"
        );
        self.file(&format!("proc/{pid}/stat"), &stat)
    }

    /// `target` is relative to the root of the tree.
    pub fn link(&self, path: &str, target: &str) -> &Self {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(self.root.join(target), path).unwrap();
        self
    }

    pub fn remove(&self, path: &str) -> &Self {
        let path = self.root.join(path);
        if path.is_dir() {
            fs::remove_dir_all(path).unwrap();
        } else {
            fs::remove_file(path).unwrap();
        }
        self
    }

    pub fn roots(&self) -> Roots {
        Roots {
            proc: self.root.join("proc"),
            sys: self.root.join("sys"),
            etc: self.root.join("etc"),
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
