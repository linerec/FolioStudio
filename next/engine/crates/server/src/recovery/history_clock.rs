use std::time::{Duration, Instant};

/// The recovery worker samples both clocks. A continuous edit must eventually
/// checkpoint even if the idle deadline keeps moving.
pub(super) struct Clock {
    document: usize,
    revision: u64,
    first: Instant,
    last_edit: Instant,
    attempt: Option<Instant>,
    captured: Option<u64>,
}

impl Clock {
    pub(super) fn new(document: usize, revision: u64, now: Instant) -> Self {
        Self { document, revision, first: now, last_edit: now, attempt: None, captured: None }
    }

    pub(super) fn due(&mut self, document: usize, revision: u64, now: Instant) -> bool {
        if self.document != document {
            *self = Self::new(document, revision, now);
        } else if self.revision != revision {
            if self.captured == Some(self.revision) { self.first = now; }
            self.revision = revision;
            self.last_edit = now;
        }
        if self.captured == Some(revision)
            || self.attempt.is_some_and(|t| now.duration_since(t) < Duration::from_secs(60))
        {
            return false;
        }
        let due = now.duration_since(self.first) >= Duration::from_secs(600)
            || now.duration_since(self.last_edit) >= Duration::from_secs(120);
        if due { self.attempt = Some(now); }
        due
    }

    pub(super) fn captured(&mut self) { self.captured = Some(self.revision); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_continuous_edit_retry_and_switch() {
        let zero = Instant::now();
        let time = |s| zero + Duration::from_secs(s);
        let mut c = Clock::new(1, 0, zero);
        assert!(!c.due(1, 1, time(10)));
        assert!(!c.due(1, 1, time(129)));
        assert!(c.due(1, 1, time(130)));
        assert!(!c.due(1, 1, time(189)));
        assert!(c.due(1, 1, time(190)));
        c.captured();
        assert!(!c.due(1, 1, time(400)));
        for i in 0..10 { assert!(!c.due(1, 2+i, time(400+i*60))); }
        assert!(c.due(1, 12, time(1000)));
        assert!(!c.due(2, 12, time(1100)));
        assert!(c.due(2, 12, time(1220)));
    }
}
