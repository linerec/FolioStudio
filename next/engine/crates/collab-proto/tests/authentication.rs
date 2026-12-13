use folio_collab_proto::{
    device::{DeviceKeys, DevicePin},
    handshake::{self, Authenticated, HostAuth, Invitation, ParticipantAuth},
    login::{Denied, InvitationLogins},
    session::MAX_PLAINTEXT,
    transport::MemoryTransport,
};
use std::{io, sync::Arc};

const INVITE: Invitation = Invitation {
    space: [1; 16],
    person: [2; 16],
};
const PW: &[u8] = b"correct passphrase";
fn device(x: u8) -> DeviceKeys {
    DeviceKeys::restore(&[x; 32], &[x + 1; 32]).unwrap()
}
async fn pair(
    host: DeviceKeys,
    peer: DeviceKeys,
    pin: Option<DevicePin>,
    gate: Arc<InvitationLogins>,
    mode: ParticipantAuth<'_>,
) -> (io::Result<Authenticated>, io::Result<Authenticated>) {
    let (mut a, mut b) = MemoryTransport::pair();
    let task = tokio::spawn(async move {
        let policy = pin
            .map(HostAuth::Pinned)
            .unwrap_or(HostAuth::Enroll(PW, &gate));
        handshake::host(&mut a, &host, INVITE, policy).await
    });
    let client = handshake::participant(&mut b, &peer, INVITE, mode).await;
    drop(b);
    (task.await.unwrap(), client)
}

#[test]
fn enrollment_reconnect_and_ordered_bounded_session() {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(async {
            let gate = Arc::new(InvitationLogins::default());
            let (h, p) = pair(
                device(1),
                device(3),
                None,
                gate.clone(),
                ParticipantAuth::Enroll(PW, Some(device(1).pin().fingerprint())),
            )
            .await;
            let mut h = h.unwrap();
            let mut p = p.unwrap();
            assert_eq!(h.peer, device(3).pin());
            assert_eq!(p.peer, device(1).pin());
            let old = p.session.seal(b"private message").unwrap();
            assert!(!old.windows(15).any(|w| w == b"private message"));
            assert_eq!(h.session.open(&old).unwrap(), b"private message");
            assert!(h.session.open(&old).is_err());
            let (h, p) = pair(
                device(1),
                device(3),
                Some(h.peer),
                gate,
                ParticipantAuth::Pinned(p.peer),
            )
            .await;
            let mut p = p.unwrap().session;
            let mut h = h.unwrap().session;
            assert!(h.open(&old).is_err());
            for n in [0, 1, 61440, 65536, MAX_PLAINTEXT] {
                let data = vec![0x61; n];
                let wire = p.seal(&data).unwrap();
                let mut corrupt = wire.clone();
                *corrupt.last_mut().unwrap() ^= 1;
                assert!(h.open(&corrupt).is_err());
                assert!(h.open(&wire[..wire.len() - 1]).is_err());
                assert_eq!(h.open(&wire).unwrap(), data);
            }
            assert!(h.seal(&vec![0; MAX_PLAINTEXT + 1]).is_err());
        });
}

#[test]
fn wrong_password_locks_one_person_and_pins_cannot_be_substituted() {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(async {
            let gate = Arc::new(InvitationLogins::default());
            for _ in 0..5 {
                let (h, p) = pair(
                    device(1),
                    device(3),
                    None,
                    gate.clone(),
                    ParticipantAuth::Enroll(b"incorrect password", None),
                )
                .await;
                assert!(h.is_err() && p.is_err());
            }
            assert!(matches!(gate.for_person(INVITE.space, INVITE.person).begin(),Err(Denied::Locked(d)) if d.as_secs() >= 899));
            let fresh = Arc::new(InvitationLogins::default());
            let (h, p) = pair(
                device(1),
                device(3),
                None,
                fresh.clone(),
                ParticipantAuth::Enroll(PW, Some(device(5).pin().fingerprint())),
            )
            .await;
            assert!(h.is_err() && p.is_err());
            for (host, peer) in [
                (device(1), device(5)),
                (device(5), device(3)),
                (device(1), DeviceKeys::restore(&[3; 32], &[7; 32]).unwrap()),
            ] {
                let (h, p) = pair(
                    host,
                    peer,
                    Some(device(3).pin()),
                    fresh.clone(),
                    ParticipantAuth::Pinned(device(1).pin()),
                )
                .await;
                assert!(h.is_err() && p.is_err());
            }
        });
    assert!(DeviceKeys::restore(&[], &[1; 32]).is_err());
    assert!(DevicePin::restore(&[0; 32], &device(1).pin().signing()).is_err());
    assert!(DevicePin::restore(&device(1).pin().exchange(), &[0; 32]).is_err());
}
