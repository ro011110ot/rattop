//! Counters of the kernel's performance events. Both PMUs we use need `cap_perfmon`.

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::FromRawFd;

use perf_event_open_sys::bindings::{PERF_FLAG_FD_CLOEXEC, perf_event_attr};

#[derive(Debug)]
pub struct Counter(File);

impl Counter {
    /// Counts for the whole system on the given CPU.
    pub fn open(kind: u32, config: u64, cpu: i32) -> io::Result<Self> {
        let mut attributes = perf_event_attr {
            size: size_of::<perf_event_attr>() as u32,
            type_: kind,
            config,
            ..perf_event_attr::default()
        };
        // SAFETY: `attributes` is a valid, initialized struct with its real size, and it
        // lives until the call returns. The kernel does not keep the pointer.
        let fd = unsafe {
            perf_event_open_sys::perf_event_open(
                &mut attributes,
                -1,
                cpu,
                -1,
                PERF_FLAG_FD_CLOEXEC.into(),
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call succeeded, so `fd` is a new descriptor that nobody else owns.
        Ok(Self(unsafe { File::from_raw_fd(fd) }))
    }

    pub fn read(&mut self) -> Option<u64> {
        let mut bytes = [0; 8];
        self.0.read_exact(&mut bytes).ok()?;
        Some(u64::from_ne_bytes(bytes))
    }
}

/// The number in `config=0x10000` or `event=0x02`.
pub fn parse_event(text: &str) -> Option<u64> {
    let value = text
        .trim()
        .strip_prefix("config=")
        .or_else(|| text.trim().strip_prefix("event="))?;
    match value.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => value.parse().ok(),
    }
}

/// CPUs of a mask such as `0,8` or `0-1`.
pub fn parse_cpus(mask: &str) -> Vec<i32> {
    let mut cpus = Vec::new();
    for part in mask.trim().split(',') {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        if let (Ok(first), Ok(last)) = (first.parse::<i32>(), last.parse::<i32>()) {
            cpus.extend(first..=last.min(first.saturating_add(1024)));
        }
    }
    cpus
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_files() {
        assert_eq!(parse_event("config=0x100001\n"), Some(0x10_0001));
        assert_eq!(parse_event("event=0x02\n"), Some(2));
        assert_eq!(parse_event("umask=1"), None);
    }

    #[test]
    fn cpu_masks() {
        assert_eq!(parse_cpus("0\n"), [0]);
        assert_eq!(parse_cpus("0,8-9"), [0, 8, 9]);
        assert!(parse_cpus("").is_empty());
    }
}
