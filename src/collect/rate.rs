//! The only place that turns counters into rates.

use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};

/// Two clocks read together. The boot clock also runs during suspend.
#[derive(Clone, Copy, Debug)]
pub struct Now {
    pub monotonic: Duration,
    pub boot: Duration,
}

impl Now {
    pub fn read() -> Self {
        Self {
            monotonic: read_clock(ClockId::Monotonic),
            boot: read_clock(ClockId::Boottime),
        }
    }
}

fn read_clock(id: ClockId) -> Duration {
    let time = clock_gettime(id);
    Duration::new(
        u64::try_from(time.tv_sec).unwrap_or(0),
        u32::try_from(time.tv_nsec).unwrap_or(0),
    )
}

/// Measures the time that really passed between two samples.
#[derive(Debug, Default)]
pub struct RateClock {
    last: Option<Now>,
}

impl RateClock {
    /// Seconds since the last call. `None` for the first sample and after a suspend, when
    /// the old counters are no useful base.
    pub fn tick(&mut self, now: Now) -> Option<f64> {
        let last = self.last.replace(now)?;
        let elapsed = now.monotonic.checked_sub(last.monotonic)?;
        let suspended = now.boot.saturating_sub(last.boot).saturating_sub(elapsed);
        if suspended > Duration::from_secs(1) || elapsed < Duration::from_millis(1) {
            return None;
        }
        Some(elapsed.as_secs_f64())
    }
}

/// Growth of a counter. A counter that went down was reset, so there is no valid value.
pub fn delta(previous: u64, current: u64) -> Option<u64> {
    current.checked_sub(previous)
}

/// Like [`delta`] for counters that wrap at 32 bits, such as the busy time of a disk.
pub fn delta_u32(previous: u64, current: u64) -> Option<u64> {
    const WRAP: u64 = 1 << 32;
    if current < previous && previous < WRAP && previous > WRAP / 4 * 3 {
        return Some(current + WRAP - previous);
    }
    delta(previous, current)
}

pub fn per_second(previous: Option<u64>, current: u64, seconds: Option<f64>) -> Option<f64> {
    Some(delta(previous?, current)? as f64 / seconds?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(monotonic: f64, boot: f64) -> Now {
        Now {
            monotonic: Duration::from_secs_f64(monotonic),
            boot: Duration::from_secs_f64(boot),
        }
    }

    #[test]
    fn uses_the_real_time_between_samples() {
        let mut clock = RateClock::default();
        assert_eq!(clock.tick(at(10.0, 10.0)), None);
        assert_eq!(clock.tick(at(12.5, 12.5)), Some(2.5));
        assert_eq!(per_second(Some(100), 600, Some(2.5)), Some(200.0));
    }

    #[test]
    fn suspend_starts_over() {
        let mut clock = RateClock::default();
        clock.tick(at(10.0, 10.0));
        assert_eq!(clock.tick(at(11.0, 3611.0)), None);
        assert_eq!(clock.tick(at(12.0, 3612.0)), Some(1.0));
    }

    #[test]
    fn reset_counter_has_no_rate() {
        assert_eq!(per_second(Some(600), 100, Some(1.0)), None);
        assert_eq!(per_second(None, 100, Some(1.0)), None);
    }

    #[test]
    fn busy_time_wraps_at_32_bits() {
        assert_eq!(delta_u32(u64::from(u32::MAX) - 9, 10), Some(20));
        assert_eq!(delta_u32(5000, 10), None, "a new device, not a wrap");
    }
}
