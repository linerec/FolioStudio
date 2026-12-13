//! One monitor per open space, stopped on close. Only successful observations
//! replace a family's last known address.
use super::{
    result::ResultData,
    system::{self, Network},
};
use serde::Serialize;
use std::{
    io,
    net::IpAddr,
    sync::mpsc::{self, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const RETEST: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_secs(15);
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddressChanged {
    pub previous: IpAddr,
    pub current: IpAddr,
}
#[derive(Default)]
struct Schedule {
    last: Option<(Instant, Network)>,
    observed: [Option<IpAddr>; 2],
}
impl Schedule {
    fn due(&mut self, now: Instant, network: &Network) -> bool {
        if self
            .last
            .as_ref()
            .is_some_and(|(t, n)| n == network && now.duration_since(*t) < RETEST)
        {
            return false;
        }
        self.last = Some((now, network.clone()));
        true
    }
    fn observe(&mut self, ip: IpAddr) -> Option<AddressChanged> {
        let old = self.observed[usize::from(ip.is_ipv6())].replace(ip)?;
        (old != ip).then_some(AddressChanged {
            previous: old,
            current: ip,
        })
    }
}
pub struct Monitor {
    stop: Option<Sender<()>>,
    worker: Option<JoinHandle<()>>,
}
impl Monitor {
    /// The engine supplies the space's current listener and publishes events to
    /// subscribers. The callback receives the exact snapshot that triggered it.
    pub fn start(
        mut retest: impl FnMut(&Network) -> io::Result<ResultData> + Send + 'static,
        mut changed: impl FnMut(AddressChanged) + Send + 'static,
    ) -> io::Result<Self> {
        let (stop, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("collab-network".into())
            .spawn(move || {
                let mut schedule = Schedule::default();
                loop {
                    if let Ok(network) = system::snapshot() {
                        if schedule.due(Instant::now(), &network) {
                            if let Ok(result) = retest(&network) {
                                for v6 in [false, true] {
                                    if let Some(event) = result
                                        .paths
                                        .iter()
                                        .filter_map(|p| p.observed)
                                        .chain(result.router_external)
                                        .find(|ip| ip.is_ipv6() == v6 && super::result::public(*ip))
                                        .and_then(|ip| schedule.observe(ip))
                                    {
                                        changed(event);
                                    }
                                }
                            }
                        }
                    }
                    if !matches!(rx.recv_timeout(POLL), Err(mpsc::RecvTimeoutError::Timeout)) {
                        break;
                    }
                }
            })?;
        Ok(Self {
            stop: Some(stop),
            worker: Some(worker),
        })
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(worker) = self.worker.take() {
            if worker.thread().id() != thread::current().id() {
                let _ = worker.join();
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn network_changes_interval_and_address_events() {
        let mut s = Schedule::default();
        let n = Network::default();
        let instant = Instant::now();
        assert!(s.due(instant, &n));
        assert!(!s.due(instant + RETEST - Duration::from_secs(1), &n));
        assert!(s.due(instant + RETEST, &n));
        let changed = Network {
            interface: Some("office".into()),
            ..n
        };
        assert!(s.due(instant + RETEST, &changed));
        let a = IpAddr::from([192, 0, 2, 1]);
        let b = IpAddr::from([192, 0, 2, 2]);
        assert!(s.observe(a).is_none());
        assert!(s.observe("2001:db8::10".parse().unwrap()).is_none());
        assert!(s.observe(a).is_none());
        assert_eq!(
            s.observe(b),
            Some(AddressChanged {
                previous: a,
                current: b
            })
        );
    }
}
