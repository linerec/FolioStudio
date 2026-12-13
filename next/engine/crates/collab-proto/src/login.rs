//! Password attempt accounting. The host retains one gate per invited person across connections.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Why the host must decline starting another password exchange.
#[derive(Debug, PartialEq, Eq)]
pub enum Denied {
    /// A password exchange is already pending for this invite.
    InProgress,
    /// The caller may retry after this duration.
    Locked(Duration),
}

#[derive(Default)]
struct State {
    active: bool,
    failures: u8,
    until: Option<Instant>,
}

/// Retain this value while the invitation is active. Apply a timeout to each handshake.
#[derive(Default)]
pub struct LoginGate(Mutex<State>);

/// Shared host state for known invitations. Keep it across transport reconnects.
#[derive(Default)]
pub struct InvitationLogins(Mutex<HashMap<([u8; 16], [u8; 16]), Arc<LoginGate>>>);

impl InvitationLogins {
    /// Returns the attempt counter for an invitation recognized by the host.
    pub fn for_person(&self, space: [u8; 16], person: [u8; 16]) -> Arc<LoginGate> {
        self.0
            .lock()
            .expect("invitations")
            .entry((space, person))
            .or_default()
            .clone()
    }

    /// Invitations with an active password lockout. Only the local host may inspect this list.
    pub fn locked_people(&self, space: [u8; 16]) -> Vec<[u8; 16]> {
        let now = Instant::now();
        self.0.lock().expect("invitations").iter()
            .filter_map(|((room, person), gate)| {
                (*room == space && gate.0.lock().expect("password gate").until.is_some_and(|end| end > now))
                    .then_some(*person)
            })
            .collect()
    }

    /// Releases the counter when the host permanently revokes the invitation.
    pub fn revoke(&self, space: [u8; 16], person: [u8; 16]) {
        self.0.lock().expect("invitations").remove(&(space, person));
    }
}

/// A failed, timed-out or abandoned exchange counts once. Only successful peer
/// authentication (including key confirmation) should call `authenticated`.
pub struct Attempt<'a>(Option<&'a LoginGate>);

impl LoginGate {
    /// Claims the next attempt unless an exchange is active or the invite is locked.
    pub fn begin(&self) -> Result<Attempt<'_>, Denied> {
        self.begin_at(Instant::now())
    }

    fn begin_at(&self, now: Instant) -> Result<Attempt<'_>, Denied> {
        let mut state = self.0.lock().expect("password gate");
        if let Some(left) = state.until.and_then(|end| end.checked_duration_since(now)) {
            if !left.is_zero() {
                return Err(Denied::Locked(left));
            }
        }
        if state.active {
            return Err(Denied::InProgress);
        }
        state.active = true;
        Ok(Attempt(Some(self)))
    }

    fn finish(&self, now: Instant, success: bool) {
        let mut state = self.0.lock().expect("password gate");
        state.active = false;
        if success {
            state.failures = 0;
            state.until = None;
        } else {
            state.failures = state.failures.saturating_add(1);
            if state.failures >= 5 {
                let minutes = (15u64 << (state.failures - 5).min(7)).min(24 * 60);
                state.until = Some(now + Duration::from_secs(60 * minutes));
            }
        }
    }
}

impl Attempt<'_> {
    /// Clears earlier failures after a verified handshake.
    pub fn authenticated(mut self) {
        if let Some(gate) = self.0.take() {
            gate.finish(Instant::now(), true);
        }
    }
}

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        if let Some(gate) = self.0.take() {
            gate.finish(Instant::now(), false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_notices_are_scoped_to_active_locks() {
        let registry = InvitationLogins::default();
        let space = [1; 16];
        let person = [2; 16];
        let gate = registry.for_person(space, person);
        for _ in 0..4 { gate.finish(Instant::now(), false); }
        assert!(registry.locked_people(space).is_empty());
        gate.finish(Instant::now(), false);
        assert_eq!(registry.locked_people(space), vec![person]);
        assert!(registry.locked_people([3; 16]).is_empty());
        registry.revoke(space, person);
        assert!(registry.locked_people(space).is_empty());
    }

    #[test]
    fn abandoned_exchanges_lock_only_this_invite_and_then_double() {
        let gate = LoginGate::default();
        let other = LoginGate::default();
        let now = Instant::now();
        for _ in 0..4 {
            let attempt = gate.begin_at(now).unwrap();
            assert!(matches!(gate.begin_at(now), Err(Denied::InProgress)));
            drop(attempt);
        }
        assert!(gate.begin_at(now).is_ok());
        let end = gate.0.lock().unwrap().until.unwrap();
        assert!(end >= now + Duration::from_secs(15 * 60));
        assert!(matches!(
            gate.begin_at(end - Duration::from_secs(1)),
            Err(Denied::Locked(_))
        ));
        other.begin_at(now).unwrap().authenticated();
        let next = gate.begin_at(end).unwrap();
        drop(next);
        let later = gate.0.lock().unwrap().until.unwrap();
        assert!(later >= now + Duration::from_secs(30 * 60));
        gate.begin_at(later).unwrap().authenticated();
        assert_eq!(gate.0.lock().unwrap().failures, 0);
    }
}
/// Derives the enrollment input shared by the two SPAKE2 endpoints. The
/// randomly assigned space and person identify this invitation's public salt.
/// This value is password-equivalent and belongs only in the OS key store.
pub fn enrollment_key(
    password: &[u8],
    space: &[u8; 16],
    person: &[u8; 16],
) -> std::io::Result<[u8; 32]> {
    if password.is_empty() || password.len() > 1024 {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let mut key = [0; 32];
    argon2::Argon2::default()
        .hash_password_into(password, &[*space, *person].concat(), &mut key)
        .map_err(|_| std::io::Error::other("협업 인증 정보를 준비할 수 없습니다."))?;
    Ok(key)
}
