//! The interval of the collectors, which can change while they wait.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Pace(Arc<(Mutex<Duration>, Condvar)>);

impl Pace {
    pub fn new(interval: Duration) -> Self {
        Self(Arc::new((Mutex::new(interval), Condvar::new())))
    }

    pub fn interval(&self) -> Duration {
        *self.lock()
    }

    pub fn set(&self, interval: Duration) {
        *self.lock() = interval;
        self.0.1.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, Duration> {
        // A `Duration` cannot be left half-written.
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sleeps until `limit(interval)` has passed since `last`.
    pub fn wait(&self, last: Instant, limit: fn(Duration) -> Duration) {
        let mut interval = self.lock();
        loop {
            let left = (last + limit(*interval)).saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            let result = self.0.1.wait_timeout(interval, left);
            interval = result.unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn shorter_interval_wakes_a_waiting_thread() {
        let pace = Pace::new(Duration::from_secs(60));
        let other = pace.clone();
        let start = Instant::now();
        let waiting = thread::spawn(move || other.wait(start, |interval| interval));
        pace.set(Duration::from_millis(10));
        waiting.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(30));
    }
}
