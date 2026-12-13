mod common;

#[test]
fn old_ticket_finds_migration_after_restart_until_day_thirty() {
    let tmp = Temp::new();
    let space = [3; 16];
    let person = [4; 16];
    let ticket = [5; 32];
    {
        let mut r = Registry::open(&tmp.0).unwrap();
        let (challenge, key, sig) = signed(space, 1);
        let owner = r.attach(challenge, key, &sig, 99).unwrap();
        r.ticket(&owner, person, Some(Sha256::digest(ticket).into()), 99)
            .unwrap();
        assert!(r.move_region(&owner, "wss://elsewhere", 100).is_err());
        r.move_region(&owner, "kr-seoul", 100).unwrap();
        r.move_region(&owner, "kr-seoul", 150).unwrap();
    }
    let mut r = Registry::open(&tmp.0).unwrap();
    assert!(r.destination(space, person, &[0; 32], 200).is_err());
    assert_eq!(
        r.destination(space, person, &ticket, 100 + 30 * 86400 - 1)
            .unwrap()
            .as_deref(),
        Some("kr-seoul")
    );
    assert!(
        r.destination(space, person, &ticket, 100 + 30 * 86400)
            .unwrap()
            .is_none()
    );
}
use common::{Temp, signed};
use folio_collab_proto::registration::Challenge;
use folio_collab_relay::registry::{IDLE_SECONDS, Registry};
use sha2::{Digest, Sha256};

#[test]
fn signed_owner_pin_survives_restart_and_fresh_challenges_reject_replay() {
    let tmp = Temp::new();
    let mut registry = Registry::open(&tmp.0).unwrap();
    assert!(Registry::open(&tmp.0).is_err());
    let space = [19; 16];
    let (challenge, key, sig) = signed(space, 1);
    assert!(!Challenge::new(space).unwrap().verify(&key, &sig));
    assert!(!Challenge::new(space).unwrap().verify(&[0; 32], &[]));
    let owner = registry.attach(challenge, key, &sig, 100).unwrap();
    let (challenge, key, sig) = signed(space, 1);
    assert!(registry.attach(challenge, key, &sig, 101).is_err());
    drop(owner);
    drop(registry);
    let mut registry = Registry::open(&tmp.0).unwrap();
    let (challenge, key, sig) = signed(space, 2);
    assert!(registry.attach(challenge, key, &sig, 110).is_err());
    let (challenge, key, sig) = signed(space, 1);
    let owner = registry.attach(challenge, key, &sig, 110).unwrap();
    assert_eq!(registry.prune(110 + IDLE_SECONDS).unwrap(), 0);
    drop(owner);
    assert_eq!(registry.prune(110 + 2 * IDLE_SECONDS - 1).unwrap(), 0);
    assert_eq!(registry.prune(110 + 2 * IDLE_SECONDS).unwrap(), 1);
}

#[test]
fn reconnect_after_sixty_idle_days_cannot_revive_old_tickets() {
    let tmp = Temp::new();
    let mut reg = Registry::open(&tmp.0).unwrap();
    let space = [9; 16];
    let (c, k, s) = signed(space, 1);
    let owner = reg.attach(c, k, &s, 0).unwrap();
    reg.ticket(&owner, [2; 16], Some(Sha256::digest([3; 32]).into()), 10)
        .unwrap();
    drop(owner);
    let (c, k, s) = signed(space, 1);
    let _owner = reg.attach(c, k, &s, 10 + IDLE_SECONDS).unwrap();
    assert!(
        reg.authorize(space, [2; 16], &[3; 32], 10 + IDLE_SECONDS)
            .is_err()
    );
}

#[test]
fn three_peers_are_isolated_and_ticket_rotation_revokes_queued_frames() {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let tmp = Temp::new();
            let mut reg = Registry::open(&tmp.0).unwrap();
            let space = [9; 16];
            let (c, k, s) = signed(space, 2);
            let mut owner = reg.attach(c, k, &s, 1).unwrap();
            let mut peers = Vec::new();
            for n in 1..=3 {
                let ticket = [n; 32];
                let person = [n; 16];
                reg.ticket(&owner, person, Some(Sha256::digest(ticket).into()), 2)
                    .unwrap();
                assert!(reg.join(space, person, &[44; 32], 2).is_err());
                let peer = reg.join(space, person, &ticket, 2).unwrap();
                peer.send(vec![n]).unwrap();
                peers.push(peer);
            }
            for n in 1..=3 {
                let (person, route, bytes) = owner.receive().await.unwrap();
                assert_eq!(person, [n; 16]);
                assert_eq!(bytes, [n]);
                owner.send(route, vec![n + 1]).unwrap();
            }
            let new_ticket = [50; 32];
            reg.ticket(&owner, [1; 16], Some(Sha256::digest(new_ticket).into()), 3)
                .unwrap();
            assert!(peers[0].send(vec![1]).is_err());
            assert!(peers[0].receive().await.is_none());
            assert!(reg.authorize(space, [1; 16], &[1; 32], 3).is_err());
            assert!(reg.authorize(space, [2; 16], &new_ticket, 3).is_err());
            assert_eq!(peers[1].receive().await.unwrap(), [3]);
            assert_eq!(peers[2].receive().await.unwrap(), [4]);
            drop(owner);
            assert!(peers[2].receive().await.is_none());
            reg.authorize(space, [1; 16], &new_ticket, 4).unwrap();
            assert!(reg.join(space, [1; 16], &new_ticket, 4).is_err());
            assert!(
                reg.authorize(space, [1; 16], &new_ticket, 4 + IDLE_SECONDS)
                    .is_err()
            );
        });
}
