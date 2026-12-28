//! The log goes to a file, because the terminal belongs to the interface.

use std::fs::{self, OpenOptions};
use std::sync::Mutex;

use anyhow::{Context, Result};
use tracing::level_filters::LevelFilter;

use crate::config::base_directory;

/// A larger file is started anew.
const MAX_SIZE: u64 = 1024 * 1024;

pub fn start(level: LevelFilter) -> Result<()> {
    if level == LevelFilter::OFF {
        return Ok(());
    }
    let state = base_directory("XDG_STATE_HOME", ".local/state").context("no home directory")?;
    let directory = state.join("rattop");
    fs::create_dir_all(&directory)
        .with_context(|| format!("cannot create {}", directory.display()))?;
    let path = directory.join("rattop.log");
    let large = fs::metadata(&path).is_ok_and(|file| file.len() > MAX_SIZE);
    let file = OpenOptions::new()
        .create(true)
        .append(!large)
        .write(true)
        .truncate(large)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_ansi(false)
        .with_writer(Mutex::new(file))
        .init();
    Ok(())
}
