//! Bounded per-IP and per-space accounting. No raw IP, envelope or person name
//! is kept in the buckets or returned in the counters.
use crate::mailbox::Id;
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::net::IpAddr;
use std::time::{Duration, Instant};

struct Window {
    start: Instant,
    used: u64,
}

struct Buckets {
    by_key: HashMap<u64, Window>,
    interval: Duration,
    allowance: u64,
    sweep: Instant,
}

impl Buckets {
    fn new(interval: Duration, allowance: u64) -> Self {
        Self {
            by_key: HashMap::new(),
            interval,
            allowance,
            sweep: Instant::now(),
        }
    }

    fn charge(&mut self, key: u64, cost: u64, now: Instant) -> bool {
        // Sweeping must stay amortized even when fresh keys fill the table.
        if now.saturating_duration_since(self.sweep) >= self.interval {
            self.by_key
                .retain(|_, w| now.saturating_duration_since(w.start) < self.interval);
            self.sweep = now;
        }
        if cost > self.allowance || (self.by_key.len() >= 16_384 && !self.by_key.contains_key(&key))
        {
            return false;
        }
        let w = self.by_key.entry(key).or_insert(Window {
            start: now,
            used: 0,
        });
        if now.saturating_duration_since(w.start) >= self.interval {
            *w = Window {
                start: now,
                used: 0,
            };
        }
        if cost > self.allowance - w.used {
            return false;
        }
        w.used += cost;
        true
    }
}

/// Aggregate counts suitable for a private metrics endpoint.
#[derive(Default, Debug, Clone, Copy)]
pub struct Counts {
    pub accepted: u64,
    pub limited: u64,
}

/// Retain one instance for the relay, shared among workers. Charge the request
/// before starting a handshake, opening a reverse connection or forwarding bytes.
pub struct Admission {
    salt: RandomState,
    connections: Buckets,
    probes: Buckets,
    bytes: Buckets,
    counts: Counts,
}

impl Default for Admission {
    fn default() -> Self {
        Self {
            salt: RandomState::new(),
            connections: Buckets::new(Duration::from_secs(3600), 240),
            probes: Buckets::new(Duration::from_secs(60), 3),
            bytes: Buckets::new(Duration::from_secs(1), 64 * 1024 * 1024),
            counts: Counts::default(),
        }
    }
}

impl Admission {
    /// Sets a listener's hourly connection budget. The default is 240.
    pub fn with_connection_limit(limit: u16) -> Self {
        let mut gate = Self::default();
        gate.connections.allowance = limit.into();
        gate
    }

    /// True when the peer has another connection attempt available this hour.
    pub fn connection(&mut self, peer: IpAddr) -> bool {
        let key = self.salt.hash_one(peer.to_canonical());
        let ok = self.connections.charge(key, 1, Instant::now());
        self.record(ok)
    }

    pub(crate) fn probe(&mut self, peer: IpAddr) -> bool {
        let key = self.salt.hash_one(peer.to_canonical());
        let ok = self.probes.charge(key, 1, Instant::now());
        self.record(ok)
    }

    /// Charges payload bytes to an authenticated space.
    pub fn transfer(&mut self, space: Id, bytes: u64) -> bool {
        let ok = self
            .bytes
            .charge(self.salt.hash_one(space), bytes, Instant::now());
        self.record(ok)
    }

    /// Returns counts without any address, name or space label.
    pub fn counts(&self) -> Counts {
        self.counts
    }

    fn record(&mut self, ok: bool) -> bool {
        if ok {
            self.counts.accepted = self.counts.accepted.saturating_add(1);
        } else {
            self.counts.limited = self.counts.limited.saturating_add(1);
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budgets_are_independent_and_mapped_addresses_share_one() {
        let mut gate = Admission::default();
        let ip = IpAddr::from([127, 0, 0, 1]);
        for _ in 0..240 {
            assert!(gate.connection(ip));
        }
        assert!(!gate.connection("::ffff:127.0.0.1".parse().unwrap()));
        assert!(gate.connection(IpAddr::from([127, 0, 0, 2])));
        assert!(gate.transfer([2; 16], 64 * 1024 * 1024));
        assert!(!gate.transfer([2; 16], 1));
        assert!(gate.transfer([3; 16], 1));
        assert_eq!(gate.counts().limited, 2);
    }
    #[test]
    fn stale_keys_expire_without_renewal_by_refused_requests() {
        let mut table = Buckets::new(Duration::from_secs(60), 1);
        let now = Instant::now();
        assert!(table.charge(1, 1, now));
        assert!(!table.charge(1, 1, now + Duration::from_secs(59)));
        assert!(table.charge(2, 1, now + Duration::from_secs(60)));
        assert!(!table.by_key.contains_key(&1));
    }
}
