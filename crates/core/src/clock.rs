use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Source of time, injectable so idle-stop and stuck-session rules can be tested
/// without waiting (see [`crate::testing::FakeClock`]).
pub trait Clock: Send + Sync {
    fn now(&self) -> Instant;

    /// Wall-clock time in Unix seconds, for comparing with harness reset times.
    fn unix_now(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64)
    }
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}
