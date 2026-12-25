//! Bounded process-local token bucket limits.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use uuid::Uuid;

const MAX_BUCKETS: usize = 10_000;
const EVICT_AFTER: Duration = Duration::from_secs(60);

/// A key for one independently tracked rate limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BucketKey {
    /// Total requests received by one TLS connection.
    Connection(Uuid),
    /// Registration and login attempts from a peer IP.
    AuthenticationIp(IpAddr),
    /// Send requests for an authenticated account.
    Sender(Uuid),
}

#[derive(Debug, Clone, Copy)]
struct BucketSpec {
    capacity: f64,
    refill_per_second: f64,
}

impl BucketKey {
    fn spec(self) -> BucketSpec {
        match self {
            Self::Connection(_) => BucketSpec {
                capacity: 30.0,
                refill_per_second: 2.0,
            },
            Self::AuthenticationIp(_) => BucketSpec {
                capacity: 5.0,
                refill_per_second: 10.0 / 60.0,
            },
            Self::Sender(_) => BucketSpec {
                capacity: 10.0,
                refill_per_second: 0.5,
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: f64,
    updated_at: Instant,
    last_used: Instant,
}

impl Bucket {
    fn available(self, spec: BucketSpec, now: Instant) -> f64 {
        let elapsed = now.saturating_duration_since(self.updated_at).as_secs_f64();
        (self.tokens + elapsed * spec.refill_per_second).min(spec.capacity)
    }

    fn is_idle_and_full(self, spec: BucketSpec, now: Instant) -> bool {
        self.available(spec, now) >= spec.capacity
            && now.saturating_duration_since(self.last_used) >= EVICT_AFTER
    }
}

/// Rate limiter that checks and consumes all applicable buckets atomically.
#[derive(Debug, Default)]
pub struct RateLimiter {
    buckets: HashMap<BucketKey, Bucket>,
}

impl RateLimiter {
    /// Checks every key and consumes one token from each only if all have capacity.
    pub fn allow(&mut self, keys: &[BucketKey], now: Instant) -> bool {
        let unique_keys = keys.iter().copied().collect::<HashSet<_>>();
        if unique_keys.len() != keys.len() {
            return false;
        }

        let missing = keys
            .iter()
            .filter(|key| !self.buckets.contains_key(key))
            .count();
        let evictions_needed = self
            .buckets
            .len()
            .saturating_add(missing)
            .saturating_sub(MAX_BUCKETS);
        let evictions = self
            .buckets
            .iter()
            .filter(|(key, bucket)| {
                !unique_keys.contains(key) && bucket.is_idle_and_full(key.spec(), now)
            })
            .map(|(key, _)| *key)
            .take(evictions_needed)
            .collect::<Vec<_>>();
        if evictions.len() != evictions_needed {
            return false;
        }

        let projected = keys
            .iter()
            .map(|key| {
                let spec = key.spec();
                let available = self
                    .buckets
                    .get(key)
                    .map_or(spec.capacity, |bucket| bucket.available(spec, now));
                (key, spec, available)
            })
            .collect::<Vec<_>>();
        if projected.iter().any(|(_, _, available)| *available < 1.0) {
            return false;
        }

        for key in evictions {
            self.buckets.remove(&key);
        }
        for (key, _, available) in projected {
            self.buckets.insert(
                *key,
                Bucket {
                    tokens: available - 1.0,
                    updated_at: now,
                    last_used: now,
                },
            );
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};
    use std::time::{Duration, Instant};

    use uuid::Uuid;

    use super::{BucketKey, RateLimiter};

    #[test]
    fn combined_bucket_consumption_is_atomic() {
        let mut limiter = RateLimiter::default();
        let now = Instant::now();
        let connection = BucketKey::Connection(Uuid::new_v4());
        let ip = BucketKey::AuthenticationIp(IpAddr::V4(Ipv4Addr::LOCALHOST));

        for _ in 0..5 {
            assert!(limiter.allow(&[ip], now));
        }
        assert!(!limiter.allow(&[connection, ip], now));
        for _ in 0..30 {
            assert!(limiter.allow(&[connection], now));
        }
        assert!(!limiter.allow(&[connection], now));
    }

    #[test]
    fn tokens_refill_using_an_injected_monotonic_time() {
        let mut limiter = RateLimiter::default();
        let now = Instant::now();
        let user = BucketKey::Sender(Uuid::new_v4());
        for _ in 0..10 {
            assert!(limiter.allow(&[user], now));
        }
        assert!(!limiter.allow(&[user], now));
        assert!(limiter.allow(&[user], now + Duration::from_secs(2)));
    }

    #[test]
    fn bucket_table_evicts_only_idle_full_buckets_and_stays_bounded() {
        let now = Instant::now();
        let mut limiter = RateLimiter::default();
        for _ in 0..super::MAX_BUCKETS {
            let key = BucketKey::Connection(Uuid::new_v4());
            let spec = key.spec();
            limiter.buckets.insert(
                key,
                super::Bucket {
                    tokens: spec.capacity,
                    updated_at: now - Duration::from_secs(120),
                    last_used: now - Duration::from_secs(120),
                },
            );
        }
        let new_key = BucketKey::Connection(Uuid::new_v4());
        assert!(limiter.allow(&[new_key], now));
        assert_eq!(limiter.buckets.len(), super::MAX_BUCKETS);

        for bucket in limiter.buckets.values_mut() {
            bucket.last_used = now;
        }
        let blocked_key = BucketKey::Connection(Uuid::new_v4());
        assert!(!limiter.allow(&[blocked_key], now));
        assert_eq!(limiter.buckets.len(), super::MAX_BUCKETS);
    }
}
