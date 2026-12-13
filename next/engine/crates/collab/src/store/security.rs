use super::state::{Activity, HostState};
use crate::model::receive::{Reason, Receipt};
use std::collections::BTreeSet;

const WINDOW_SECONDS: u64 = 600;
const REJECT_LIMIT: usize = 3;
const REJECTED: &str = "outOfScopeOrInvalid";
pub(crate) const DISCONNECTED: &str = "unsafeChangesDisconnected";

impl HostState {
    pub(super) fn record_invalid_change(
        &mut self,
        now: u64,
        device: &str,
        request: &str,
        receipt: &Receipt,
    ) -> bool {
        if !matches!(
            receipt,
            Receipt::Rejected(Reason::Ownership | Reason::Permission | Reason::Xml(_))
        ) {
            return false;
        }
        self.activity.push(Activity {
            time: now,
            actor: device.into(),
            event: REJECTED.into(),
            target: request.into(),
        });
        let recent = self
            .activity
            .iter()
            .rev()
            .take_while(|row| row.time >= now.saturating_sub(WINDOW_SECONDS))
            .filter(|row| row.actor == device && row.event == REJECTED)
            .take(REJECT_LIMIT)
            .count();
        if recent == REJECT_LIMIT
            && let Some(peer) = self.space.devices.get_mut(device).filter(|d| d.allowed)
        {
            peer.allowed = false;
            self.activity.push(Activity {
                time: now,
                actor: self.space.host.clone(),
                event: DISCONNECTED.into(),
                target: device.into(),
            });
        }
        true
    }

    pub(crate) fn blocked_devices(&self) -> BTreeSet<&str> {
        if self.space.devices.values().all(|d| d.allowed) {
            return BTreeSet::new();
        }
        self.activity
            .iter()
            .filter(|row| {
                row.event == DISCONNECTED
                    && self
                        .space
                        .devices
                        .get(&row.target)
                        .is_some_and(|d| !d.allowed)
            })
            .map(|row| row.target.as_str())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_recent_distinct_security_receipts_disable_the_originating_device() {
        let mut state = HostState::default();
        state
            .space
            .people
            .insert("person".into(), Default::default());
        for id in ["one", "two"] {
            state
                .space
                .register_device(id, "person", id.into(), String::new(), 0, true)
                .unwrap();
        }
        let denied = Receipt::Rejected(Reason::Permission);
        state.record_invalid_change(1, "one", "old", &denied);
        state.record_invalid_change(700, "one", "first", &denied);
        state.record_invalid_change(701, "two", "other", &denied);
        assert!(!state.record_invalid_change(
            702,
            "one",
            "stale",
            &Receipt::Rejected(Reason::UnknownBase)
        ));
        state.record_invalid_change(703, "one", "second", &denied);
        assert!(state.space.devices["one"].allowed);
        state.record_invalid_change(704, "one", "third", &denied);
        assert!(!state.space.devices["one"].allowed && state.space.devices["two"].allowed);
        assert_eq!(state.blocked_devices(), BTreeSet::from(["one"]));
    }
}
