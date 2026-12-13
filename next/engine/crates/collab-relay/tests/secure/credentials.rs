use super::{PW, SPACE, Server, keys, runtime};
use folio_collab_proto::{
    device::DeviceKeys,
    handshake::{self, HostAuth, Invitation, ParticipantAuth},
    login::InvitationLogins,
    relay::{Host, Participant},
};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};

#[test]
fn repeated_attempts_and_impersonation_across_new_websockets() {
    let server = Server::start(2);
    runtime().block_on(async {
        let owner = Arc::new(keys());
        let device = Arc::new(keys());
        let impostor = Arc::new(keys());
        let ticket = [0x66; 32];
        let gate = InvitationLogins::default();
        let mut host = Host::connect(server.connect().await, SPACE, &owner)
            .await
            .unwrap();
        let invite = Invitation {
            space: SPACE,
            person: [8; 16],
        };
        let other = Invitation {
            space: SPACE,
            person: [9; 16],
        };
        for id in [invite.person, other.person] {
            host.ticket(id, Some(Sha256::digest(ticket).into()))
                .await
                .unwrap();
        }
        // Each attempt opens a fresh TLS + WebSocket connection with a valid relay ticket.
        let cases = [
            (
                &device,
                &owner,
                other,
                ParticipantAuth::Enroll(PW, Some(impostor.pin().fingerprint())),
                HostAuth::Enroll(PW, &gate),
                false,
            ),
            (
                &device,
                &impostor,
                other,
                ParticipantAuth::Pinned(owner.pin()),
                HostAuth::Pinned(device.pin()),
                false,
            ),
            (
                &impostor,
                &owner,
                other,
                ParticipantAuth::Pinned(owner.pin()),
                HostAuth::Pinned(device.pin()),
                false,
            ),
            (
                &device,
                &owner,
                other,
                ParticipantAuth::Pinned(owner.pin()),
                HostAuth::Pinned(device.pin()),
                true,
            ),
        ];
        for (local, remote, inv, client_policy, host_policy, success) in cases {
            assert_eq!(
                attempt(
                    &server,
                    &mut host,
                    ticket,
                    inv,
                    local,
                    remote,
                    client_policy,
                    host_policy
                )
                .await,
                success
            );
        }
        for _ in 0..5 {
            assert!(
                !attempt(
                    &server,
                    &mut host,
                    ticket,
                    invite,
                    &device,
                    &owner,
                    ParticipantAuth::Enroll(b"wrong", None),
                    HostAuth::Enroll(PW, &gate)
                )
                .await
            );
        }
        assert!(
            !attempt(
                &server,
                &mut host,
                ticket,
                invite,
                &device,
                &owner,
                ParticipantAuth::Enroll(PW, None),
                HostAuth::Enroll(PW, &gate)
            )
            .await
        );
        assert!(
            attempt(
                &server,
                &mut host,
                ticket,
                other,
                &device,
                &owner,
                ParticipantAuth::Enroll(PW, None),
                HostAuth::Enroll(PW, &gate)
            )
            .await
        );
    });
}

async fn attempt(
    server: &Server,
    host: &mut Host,
    ticket: [u8; 32],
    invite: Invitation,
    local: &Arc<DeviceKeys>,
    remote: &DeviceKeys,
    client: ParticipantAuth<'static>,
    policy: HostAuth<'_>,
) -> bool {
    let mut io = Participant::join(server.connect().await, SPACE, invite.person, ticket)
        .await
        .unwrap();
    let local = local.clone();
    let client = tokio::spawn(async move {
        handshake::participant(&mut io, &local, invite, client)
            .await
            .is_ok()
    });
    tokio::time::timeout(Duration::from_secs(8), async {
        let host_ok = {
            let mut route = host.accept().await.unwrap();
            assert_eq!(route.person, invite.person);
            handshake::host(&mut route, remote, invite, policy)
                .await
                .is_ok()
        };
        assert_eq!(host_ok, client.await.unwrap());
        host_ok
    })
    .await
    .unwrap()
}
