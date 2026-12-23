//! Abuse protection. Limits are per client, identical for everyone, and exist to
//! stop password guessing and floods, never to meter legitimate use.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bucket {
    /// Sign-in, registration and password recovery.
    Credentials,
    /// Requests that call a paid provider or run code.
    Expensive,
    General,
}

impl Bucket {
    /// Burst size, and tokens regained per second.
    const fn rate(self) -> (f64, f64) {
        match self {
            Self::Credentials => (10.0, 10.0 / 60.0),
            Self::Expensive => (60.0, 1.0),
            Self::General => (600.0, 20.0),
        }
    }
}

struct Level {
    tokens: f64,
    updated: Instant,
}

/// Token buckets held in memory. See `docs/deployment` for running several servers.
#[derive(Default)]
pub struct RateLimiter(Mutex<HashMap<(Bucket, String), Level>>);

const MAX_KEYS: usize = 50_000;

impl RateLimiter {
    /// Takes one token, or returns how many seconds to wait.
    pub fn check(&self, bucket: Bucket, key: &str) -> Result<(), u64> {
        self.check_at(bucket, key, Instant::now())
    }

    fn check_at(&self, bucket: Bucket, key: &str, now: Instant) -> Result<(), u64> {
        let (burst, per_second) = bucket.rate();
        let mut levels = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if levels.len() >= MAX_KEYS {
            // Buckets untouched for ten minutes are full again, so forgetting them changes nothing.
            levels.retain(|_, level| now.duration_since(level.updated) < Duration::from_secs(600));
        }
        let level = levels.entry((bucket, key.to_owned())).or_insert(Level { tokens: burst, updated: now });
        let regained = now.saturating_duration_since(level.updated).as_secs_f64() * per_second;
        level.tokens = (level.tokens + regained).min(burst);
        level.updated = now;
        if level.tokens >= 1.0 {
            level.tokens -= 1.0;
            Ok(())
        } else {
            Err(((1.0 - level.tokens) / per_second).ceil() as u64)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_bursts_and_recovers() {
        let limiter = RateLimiter::default();
        let start = Instant::now();
        for _ in 0..10 {
            assert_eq!(limiter.check_at(Bucket::Credentials, "a", start), Ok(()));
        }
        assert_eq!(limiter.check_at(Bucket::Credentials, "a", start), Err(6));
        assert_eq!(limiter.check_at(Bucket::Credentials, "b", start), Ok(()), "clients are independent");
        assert_eq!(limiter.check_at(Bucket::Credentials, "a", start + Duration::from_secs(6)), Ok(()));
    }
}
