//! A listening socket and a router announcement are different kinds of evidence.
#[cfg(test)]
mod tests;
use super::{
    firewall::{Firewall, State},
    system,
};
use serde::{Deserialize, Serialize};
use std::{
    io,
    net::{IpAddr, Ipv4Addr},
    num::NonZeroU16,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    Internet,
    Office,
    Unavailable,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    PortInUse,
    ListenFailed,
    NoAddress,
    FirewallBlock,
    FirewallUnknown,
    CarrierNat,
    DoubleNat,
    RouterPort,
    Ipv6Unreachable,
    NoWitness,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum Remedy {
    ChoosePort,
    CheckInterface,
    AllowFirewall,
    ReviewBlockingRule,
    UseOfficialServer,
    TestFromOtherNetwork,
    CheckIpv6,
    ForwardTcp {
        gateway: Option<Ipv4Addr>,
        internal: IpAddr,
        internal_port: NonZeroU16,
        external_port: NonZeroU16,
    },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub reason: Reason,
    pub remedy: Remedy,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathResult {
    pub local: IpAddr,
    pub listening: bool,
    pub port_in_use: bool,
    pub observed: Option<IpAddr>,
    pub inbound: Option<bool>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultData {
    pub measured_at: u64,
    pub level: Level,
    pub port: NonZeroU16,
    pub external_port: NonZeroU16,
    pub firewall: Firewall,
    pub gateway: Option<Ipv4Addr>,
    pub router_external: Option<IpAddr>,
    pub protocols: Vec<String>,
    pub paths: Vec<PathResult>,
    pub findings: Vec<Finding>,
}
pub(crate) fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V6(v) => system::global_v6(v),
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !v.is_private()
                && !v.is_loopback()
                && !v.is_link_local()
                && !v.is_documentation()
                && a != 0
                && a < 224
                && !(a == 100 && (64..128).contains(&b))
                && !(a == 198 && (b == 18 || b == 19))
                && !(a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99)))
        }
    }
}
impl ResultData {
    pub(crate) fn classify(&mut self) {
        let mut findings = Vec::new();
        let mut add = |reason, remedy| {
            let f = Finding { reason, remedy };
            if !findings.contains(&f) {
                findings.push(f);
            }
        };
        let internet = self
            .paths
            .iter()
            .any(|p| p.listening && p.inbound == Some(true) && p.observed.is_some_and(public));
        let lan = self
            .paths
            .iter()
            .any(|p| p.listening && matches!(p.local,IpAddr::V4(v) if v.is_private()));
        self.level = if internet {
            Level::Internet
        } else if lan && matches!(self.firewall.state, State::Disabled | State::AllowRule) {
            Level::Office
        } else {
            Level::Unavailable
        };
        if self.paths.is_empty() {
            add(Reason::NoAddress, Remedy::CheckInterface);
        }
        for path in &self.paths {
            if !path.listening {
                if path.port_in_use {
                    add(Reason::PortInUse, Remedy::ChoosePort);
                } else {
                    add(Reason::ListenFailed, Remedy::CheckInterface);
                }
                continue;
            }
            if path.inbound == Some(true) {
                continue;
            }
            if path.inbound.is_none() {
                add(Reason::NoWitness, Remedy::TestFromOtherNetwork);
            }
            if path.local.is_ipv6() {
                if path.inbound == Some(false) {
                    add(Reason::Ipv6Unreachable, Remedy::CheckIpv6);
                }
                continue;
            }
            match self.router_external {
                Some(IpAddr::V4(v))
                    if v.octets()[0] == 100 && (64..128).contains(&v.octets()[1]) =>
                {
                    add(Reason::CarrierNat, Remedy::UseOfficialServer)
                }
                Some(IpAddr::V4(v))
                    if v.is_private() || path.observed.is_some_and(|ip| ip != IpAddr::V4(v)) =>
                {
                    add(Reason::DoubleNat, Remedy::UseOfficialServer)
                }
                _ if path.inbound == Some(false) => add(
                    Reason::RouterPort,
                    Remedy::ForwardTcp {
                        gateway: self.gateway,
                        internal: path.local,
                        internal_port: self.port,
                        external_port: self.external_port,
                    },
                ),
                _ => {}
            }
        }
        if !internet {
            match self.firewall.state {
                State::BlockRule => add(Reason::FirewallBlock, Remedy::ReviewBlockingRule),
                State::Unknown => add(Reason::FirewallUnknown, Remedy::TestFromOtherNetwork),
                State::Enabled => add(Reason::FirewallUnknown, Remedy::AllowFirewall),
                _ => {}
            }
        }
        self.findings = findings;
    }
    pub fn save(&self, user_settings: &Path) -> io::Result<()> {
        std::fs::create_dir_all(user_settings)?;
        folio_project::atomic::write_bytes(
            &user_settings.join("collab-network-test.json"),
            &serde_json::to_vec(self)?,
        )
    }
    pub fn load(user_settings: &Path) -> io::Result<Self> {
        Ok(serde_json::from_slice(&std::fs::read(
            user_settings.join("collab-network-test.json"),
        )?)?)
    }
}
pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
