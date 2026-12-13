//! Local read-only measurements used by the engine and the opt-in PC check.
use super::{
    gateway::{self, Gateway},
    system::Network,
};
use std::net::SocketAddr;

#[derive(Default)]
pub struct Routers {
    pub igd: Option<Gateway>,
    pub nat_pmp: Option<Gateway>,
    pub pcp: Option<Gateway>,
}
impl Routers {
    pub fn read(network: &Network) -> Self {
        let Some((local, gw)) = network.router_path() else {
            return Self::default();
        };
        let addr = SocketAddr::new(gw, 5351);
        Self {
            igd: gateway::igd::discover(local, gw).ok(),
            nat_pmp: gateway::discover_nat_pmp(local, addr).ok(),
            pcp: gateway::discover_pcp(local, addr).ok(),
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = &Gateway> {
        [&self.igd, &self.nat_pmp, &self.pcp].into_iter().flatten()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "explicit read-only local router and firewall measurement"]
    fn this_pc_read_only() {
        let n = super::super::system::snapshot().unwrap();
        let fw = super::super::firewall::inspect(47100.try_into().unwrap());
        let r = Routers::read(&n);
        println!(
            "privateV4={} globalV6={} defaultGateway={} routerSource={} firewall={:?}/{:?} igd={} natPmp={} pcp={} routerWanAddress={}",
            n.addresses
                .iter()
                .filter(|ip| matches!(ip, std::net::IpAddr::V4(v) if v.is_private()))
                .count(),
            n.addresses.iter().filter(|ip| ip.is_ipv6()).count(),
            n.gateway.is_some(),
            n.router_path().is_some(),
            fw.backend,
            fw.state,
            r.igd.is_some(),
            r.nat_pmp.is_some(),
            r.pcp.is_some(),
            r.iter().any(|g| g.external.is_some())
        );
    }
}
