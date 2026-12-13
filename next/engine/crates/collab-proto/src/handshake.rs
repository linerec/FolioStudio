//! Mutual authentication on one ordered, message-oriented connection.
use crate::{
    device::{DeviceKeys, DevicePin, invalid, valid_exchange},
    login::InvitationLogins,
    session::Session,
    transport::Transport,
};
use snow::{Builder, HandshakeState};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::{io, time::Duration};

const LIMIT: Duration = Duration::from_secs(15);

/// Space and invited person, bound to both sides of the cryptographic transcript.
#[derive(Clone, Copy)]
pub struct Invitation {
    /// Space identifier from the invitation.
    pub space: [u8; 16],
    /// Invited participant's identifier.
    pub person: [u8; 16],
}

/// Pin to persist and connection-specific keys, released only after mutual confirmation.
pub struct Authenticated {
    /// Public keys verified on this connection.
    pub peer: DevicePin,
    /// Fresh, ordered encryption session.
    pub session: Session,
}

/// Participant authentication policy selected from local, trusted invitation state.
pub enum ParticipantAuth<'a> {
    /// Enroll this device using the password and optional expected host fingerprint.
    Enroll(&'a [u8], Option<[u8; 32]>),
    /// Reconnect to this previously authenticated host.
    Pinned(DevicePin),
}

/// Host policy selected for this participant by the host's device registry.
pub enum HostAuth<'a> {
    /// The password is selected for this known invitation. The host shares the
    /// attempt registry across connections and people.
    Enroll(&'a [u8], &'a InvitationLogins),
    /// Only this registered device may resume.
    Pinned(DevicePin),
}

impl Invitation {
    fn context(&self) -> Vec<u8> {
        [
            b"FolioStudio/handshake/v1\0".as_slice(),
            &self.space,
            &self.person,
        ]
        .concat()
    }
}

async fn message(t: &mut impl Transport, max: usize) -> io::Result<Vec<u8>> {
    let data = t.receive().await?.ok_or(io::ErrorKind::UnexpectedEof)?;
    if data.len() > max {
        return Err(invalid());
    }
    Ok(data)
}

async fn password_key(
    t: &mut impl Transport,
    context: &[u8],
    pw: &[u8],
    participant: bool,
) -> io::Result<[u8; 32]> {
    if pw.is_empty() || pw.len() > 1024 {
        return Err(invalid());
    }
    let a = Identity::new(&[context, b"/participant"].concat());
    let b = Identity::new(&[context, b"/host"].concat());
    let pw = Password::new(pw);
    let (exchange, out) = if participant {
        Spake2::<Ed25519Group>::start_a(&pw, &a, &b)
    } else {
        Spake2::<Ed25519Group>::start_b(&pw, &a, &b)
    };
    // The participant speaks first, including when the transport is a multiplexed relay route.
    let incoming = if participant {
        t.send(out).await?;
        message(t, 33).await?
    } else {
        let incoming = message(t, 33).await?;
        t.send(out).await?;
        incoming
    };
    exchange
        .finish(&incoming)
        .map_err(|_| invalid())?
        .try_into()
        .map_err(|_| invalid())
}

async fn noise_send(t: &mut impl Transport, state: &mut HandshakeState) -> io::Result<()> {
    let mut buf = vec![0; 256];
    let used = state.write_message(&[], &mut buf).map_err(|_| invalid())?;
    buf.truncate(used);
    t.send(buf).await
}

async fn noise_read(
    t: &mut impl Transport,
    state: &mut HandshakeState,
    ephemeral: bool,
) -> io::Result<()> {
    let buf = message(t, 256).await?;
    if ephemeral && !valid_exchange(buf.first_chunk().ok_or_else(invalid)?) {
        return Err(invalid());
    }
    state.read_message(&buf, &mut []).map_err(|_| invalid())?;
    Ok(())
}

fn proof(transcript: &[u8], participant: bool, signing: &[u8; 32]) -> Vec<u8> {
    [
        b"FolioStudio/device-proof/v1\0".as_slice(),
        &[participant as u8],
        transcript,
        signing,
    ]
    .concat()
}

async fn exchange(
    t: &mut impl Transport,
    local: &DeviceKeys,
    invite: Invitation,
    participant: bool,
    password: Option<&[u8]>,
    pinned: Option<DevicePin>,
    fingerprint: Option<[u8; 32]>,
) -> io::Result<Authenticated> {
    let context = invite.context();
    let psk = match password {
        Some(pw) => Some(password_key(t, &context, pw, participant).await?),
        None => None,
    };
    let pattern = if psk.is_some() {
        "Noise_XXpsk0_25519_ChaChaPoly_SHA256"
    } else {
        "Noise_IK_25519_ChaChaPoly_SHA256"
    };
    let mut builder = Builder::new(pattern.parse().map_err(|_| invalid())?)
        .prologue(&context)
        .map_err(|_| invalid())?
        .local_private_key(local.exchange.as_bytes())
        .map_err(|_| invalid())?;
    let remote = pinned.map(|pin| pin.exchange());
    if let Some(key) = &psk {
        builder = builder.psk(0, key).map_err(|_| invalid())?;
    } else if participant {
        builder = builder
            .remote_public_key(remote.as_ref().ok_or_else(invalid)?)
            .map_err(|_| invalid())?;
    }
    let mut state = if participant {
        builder.build_initiator()
    } else {
        builder.build_responder()
    }
    .map_err(|_| invalid())?;
    let mut step = 0;
    while !state.is_handshake_finished() {
        if state.is_my_turn() {
            noise_send(t, &mut state).await?;
        } else {
            noise_read(t, &mut state, step < 2).await?;
        }
        step += 1;
    }
    let remote_x: [u8; 32] = state
        .get_remote_static()
        .ok_or_else(invalid)?
        .try_into()
        .map_err(|_| invalid())?;
    if remote.is_some_and(|x| x != remote_x) || !valid_exchange(&remote_x) {
        return Err(invalid());
    }
    let transcript = state.get_handshake_hash().to_vec();
    let mut session = Session::new(
        state
            .into_stateless_transport_mode()
            .map_err(|_| invalid())?,
    );
    let signing = local.pin().signing();
    let signature = local.sign(&proof(&transcript, participant, &signing));
    let outgoing = session.seal(&[signing.as_slice(), &signature].concat())?;
    if !participant {
        t.send(outgoing.clone()).await?;
    }
    let incoming = session.open(&message(t, 160).await?)?;
    let (ed, sig) = incoming.split_at_checked(32).ok_or_else(invalid)?;
    let peer = DevicePin::restore(&remote_x, ed)?;
    peer.verify(&proof(&transcript, !participant, &peer.signing()), sig)?;
    if pinned.is_some_and(|pin| peer != pin)
        || fingerprint.is_some_and(|fp| fp != peer.fingerprint())
    {
        return Err(invalid());
    }
    if participant {
        t.send(outgoing).await?;
        if session.open(&message(t, 64).await?)? != b"confirmed" {
            return Err(invalid());
        }
    } else {
        t.send(session.seal(b"confirmed")?).await?;
    }
    Ok(Authenticated { peer, session })
}

/// Authenticates the host. Drop the transport on any error.
pub async fn participant(
    t: &mut impl Transport,
    local: &DeviceKeys,
    invite: Invitation,
    auth: ParticipantAuth<'_>,
) -> io::Result<Authenticated> {
    let (pw, pin, fp) = match auth {
        ParticipantAuth::Enroll(pw, fp) => (Some(pw), None, fp),
        ParticipantAuth::Pinned(pin) => (None, Some(pin), None),
    };
    tokio::time::timeout(LIMIT, exchange(t, local, invite, true, pw, pin, fp))
        .await
        .map_err(|_| io::ErrorKind::TimedOut)?
}

/// Authenticates the participant. Failed and abandoned enrollment attempts count against this invitation.
pub async fn host(
    t: &mut impl Transport,
    local: &DeviceKeys,
    invite: Invitation,
    auth: HostAuth<'_>,
) -> io::Result<Authenticated> {
    let (pw, pin, gate) = match auth {
        HostAuth::Enroll(pw, logins) => (
            Some(pw),
            None,
            Some(logins.for_person(invite.space, invite.person)),
        ),
        HostAuth::Pinned(pin) => (None, Some(pin), None),
    };
    let attempt = gate
        .as_ref()
        .map(|gate| gate.begin())
        .transpose()
        .map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))?;
    let verified = tokio::time::timeout(LIMIT, exchange(t, local, invite, false, pw, pin, None))
        .await
        .map_err(|_| io::ErrorKind::TimedOut)??;
    if let Some(attempt) = attempt {
        attempt.authenticated();
    }
    Ok(verified)
}
