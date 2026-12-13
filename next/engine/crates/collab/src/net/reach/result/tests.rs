use super::*;
use crate::net::reach::firewall::Backend;
fn sample() -> ResultData {
    let port = NonZeroU16::new(47100).unwrap();
    ResultData {
        measured_at: now(),
        level: Level::Unavailable,
        port,
        external_port: port,
        firewall: Firewall {
            backend: Backend::Windows,
            state: State::Enabled,
        },
        gateway: Some(Ipv4Addr::new(192, 168, 1, 1)),
        router_external: None,
        protocols: vec![],
        paths: vec![PathResult {
            local: [192, 168, 1, 2].into(),
            listening: true,
            port_in_use: false,
            observed: Some([11, 12, 13, 14].into()),
            inbound: None,
        }],
        findings: vec![],
    }
}
#[test]
fn grades_require_independent_inbound_proof() {
    let mut r = sample();
    r.classify();
    assert_eq!(r.level, Level::Unavailable);
    assert!(
        r.findings
            .iter()
            .any(|f| f.reason == Reason::FirewallUnknown)
    );
    r.firewall.state = State::AllowRule;
    r.classify();
    assert_eq!(r.level, Level::Office);
    assert!(r.findings.iter().any(|f| f.reason == Reason::NoWitness));
    for (wan, reason) in [
        ([100, 64, 1, 1], Reason::CarrierNat),
        ([192, 168, 1, 5], Reason::DoubleNat),
        ([11, 12, 13, 18], Reason::DoubleNat),
        ([11, 12, 13, 14], Reason::RouterPort),
    ] {
        r.router_external = Some(wan.into());
        r.paths[0].inbound = Some(false);
        r.classify();
        assert!(r.findings.iter().any(|f| f.reason == reason));
    }
    r.firewall.state = State::BlockRule;
    r.classify();
    assert_eq!(r.level, Level::Unavailable);
    r.paths[0].inbound = Some(true);
    r.classify();
    assert_eq!(r.level, Level::Internet);
    r.paths[0].observed = Some([127, 0, 0, 1].into());
    r.classify();
    assert_ne!(r.level, Level::Internet);
    r.paths[0].listening = false;
    r.paths[0].port_in_use = true;
    r.classify();
    assert!(r.findings.iter().any(|f| f.reason == Reason::PortInUse));
}
#[test]
fn ipv6_path_is_independent() {
    let mut r = sample();
    let ip = "2606:4700::7".parse().unwrap();
    r.paths.push(PathResult {
        local: ip,
        listening: true,
        port_in_use: false,
        observed: Some(ip),
        inbound: Some(false),
    });
    r.classify();
    assert!(
        r.findings
            .iter()
            .any(|f| f.reason == Reason::Ipv6Unreachable)
    );
    r.paths[1].inbound = Some(true);
    r.classify();
    assert_eq!(r.level, Level::Internet);
}
#[test]
fn settings_round_trip_in_machine_profile() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(4)
        .unwrap()
        .join("artifacts/collab-c5-20261023/userdata")
        .join(folio_project::util::uuid_v4());
    let mut r = sample();
    r.classify();
    r.save(&root).unwrap();
    r.paths[0].inbound = Some(true);
    r.classify();
    r.save(&root).unwrap();
    assert_eq!(ResultData::load(&root).unwrap().level, Level::Internet);
    std::fs::remove_file(root.join("collab-network-test.json")).unwrap();
    std::fs::remove_dir(root).unwrap();
}
