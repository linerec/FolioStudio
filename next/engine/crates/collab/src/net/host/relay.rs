//! One registered owner connection per space, multiplexed across authenticated devices.
use super::{Host, Shared, hex_bytes, missing, serve};
use folio_collab_proto::{
    relay::{
        Host as Registered,
        mail::{Reply, Request},
    },
    tls,
};
use std::{
    collections::BTreeMap,
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    runtime::Handle,
    task::{JoinHandle, JoinSet},
    time::{Instant, sleep, timeout},
};

type Tickets = BTreeMap<String, Option<[u8; 32]>>;
type Endpoints = BTreeMap<String, String>;
pub(super) struct Worker {
    endpoints: Arc<Endpoints>,
    connected: Arc<AtomicBool>,
    published: Arc<AtomicU64>,
    task: JoinHandle<()>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.task.abort()
    }
}
impl Worker {
    pub fn published(&self) -> u64 {
        self.published.load(Ordering::Acquire)
    }
    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }
    pub fn supports(&self, region: &str) -> bool {
        self.endpoints.contains_key(region)
    }
    pub fn start(
        rt: &Handle,
        shared: Arc<Shared>,
        host: Arc<Host>,
        endpoints: Endpoints,
        tls: Arc<rustls::ClientConfig>,
    ) -> Self {
        let endpoints = Arc::new(endpoints);
        let connected = Arc::new(AtomicBool::new(false));
        let routes = endpoints.clone();
        let state = connected.clone();
        let published = Arc::new(AtomicU64::default());
        let progress = published.clone();
        let task = rt.spawn(async move {
            let mut delay = 1;
            loop {
                let region = match shared.storage() {
                    Ok(s) if !s.record.closed => s.record.region.clone(),
                    _ => break,
                };
                let Some(uri) = routes.get(&region) else {
                    break;
                };
                if let Ok(mut owner) = open(uri, &tls, &host, &shared).await {
                    state.store(true, Ordering::Release);
                    delay = 1;
                    let moved = pump(&mut owner, &host, &shared, &routes, &tls, &progress).await;
                    state.store(false, Ordering::Release);
                    if moved.is_ok() {
                        continue;
                    }
                }
                sleep(Duration::from_secs(delay)).await;
                delay = (2 * delay).min(60);
            }
        });
        Self {
            endpoints,
            connected,
            published,
            task,
        }
    }
}
async fn sync(owner: &mut Registered, known: &mut Tickets, desired: Tickets) -> io::Result<()> {
    for (person, digest) in &desired {
        if known.get(person) != Some(digest) {
            owner.ticket(hex_bytes(person)?, *digest).await?;
        }
    }
    *known = desired;
    Ok(())
}
async fn open(
    uri: &str,
    tls: &Arc<rustls::ClientConfig>,
    host: &Host,
    shared: &Shared,
) -> io::Result<Registered> {
    let socket = tls::dial(uri, tls.clone()).await?;
    let mut owner = host.register(socket, &[]).await?;
    let desired = {
        let mut store = shared.storage()?;
        if !store.record.relay_used && !store.record.closing {
            store.update(|r| {
                r.relay_used = true;
                Ok(())
            })?;
        }
        store.record.tickets.clone()
    };
    sync(&mut owner, &mut Tickets::default(), desired).await?;
    Ok(owner)
}
async fn pump(
    owner: &mut Registered,
    host: &Arc<Host>,
    shared: &Arc<Shared>,
    routes: &Endpoints,
    tls: &Arc<rustls::ClientConfig>,
    progress: &AtomicU64,
) -> io::Result<()> {
    let mut known = Tickets::default();
    let mut sessions = JoinSet::new();
    let mut next = Instant::now();
    let mut next_mail = Instant::now();
    let mut cursor = 0;
    let mut outgoing = super::delivery::Published::default();
    loop {
        while sessions.try_join_next().is_some() {}
        if Instant::now() >= next {
            next = Instant::now() + Duration::from_millis(250);
            let (tickets, dest) = {
                let s = shared.storage()?;
                s.usable()?;
                (s.record.tickets.clone(), s.record.migration.clone())
            };
            sync(owner, &mut known, tickets).await?;
            if Instant::now() >= next_mail {
                if dest.is_none() {
                    if let Ok(rev) = outgoing.push(owner, host, shared).await {
                        progress.store(rev, Ordering::Release);
                    }
                }
                if !shared.storage()?.record.closing {
                    super::mail::drain(owner, host, shared, &mut cursor).await?;
                }
                next_mail = Instant::now() + Duration::from_secs(1);
            }
            if let Some(dest) = dest {
                if let Reply::Entries(entries) = owner.mail(Request::Pending(0)).await? {
                    if entries.is_empty() {
                        let uri = routes.get(&dest).ok_or_else(missing)?;
                        let _registered = open(uri, tls, host, shared).await?;
                        owner.move_region(&dest).await?;
                        shared.storage()?.update(|r| {
                            if r.migration.as_ref() != Some(&dest) {
                                return Err(missing());
                            }
                            r.region = dest.clone();
                            r.migration = None;
                            let actor = r.state.space.host.clone();
                            r.log(&actor, "regionChanged", &dest);
                            Ok(())
                        })?;
                        return Ok(());
                    }
                }
            }
        }
        match timeout(
            next.saturating_duration_since(Instant::now()),
            owner.accept(),
        )
        .await
        {
            Err(_) => continue,
            Ok(None) => return Err(io::ErrorKind::NotConnected.into()),
            Ok(Some(route)) if sessions.len() < 32 => {
                let host = host.clone();
                let shared = shared.clone();
                sessions.spawn(async move {
                    let person = route.person;
                    if let Ok(Ok((person, channel))) = timeout(
                        Duration::from_secs(45),
                        host.authenticate(route, Some(person)),
                    )
                    .await
                    {
                        serve(person, channel, shared).await
                    }
                });
            }
            _ => (),
        }
    }
}
