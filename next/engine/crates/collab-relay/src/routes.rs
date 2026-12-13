//! Opaque, bounded routes between a signed-in owner and ticket holders.
use crate::mailbox::Id;
use folio_collab_proto::frame::MAX_FRAME;
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};

pub(crate) type Routes = Weak<Mutex<Live>>;
struct Queued {
    bytes: Vec<u8>,
    _permit: OwnedSemaphorePermit,
}
type Packet = (u64, Queued);
pub(crate) struct Live {
    next: u64,
    closed: mpsc::UnboundedSender<u64>,
    pending_closes: usize,
    upstream: mpsc::Sender<Packet>,
    peers: HashMap<u64, (Id, mpsc::Sender<Queued>)>,
    budget: Arc<Semaphore>,
}

impl Live {
    fn queue(&self, bytes: Vec<u8>) -> io::Result<Queued> {
        let bytes = bytes.into_boxed_slice().into_vec();
        let permit = self
            .budget
            .clone()
            .try_acquire_many_owned(bytes.len() as u32)
            .map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))?;
        Ok(Queued {
            bytes,
            _permit: permit,
        })
    }
    fn close(&mut self, route: u64) {
        if self.peers.remove(&route).is_some() && self.closed.send(route).is_ok() {
            self.pending_closes += 1;
        }
    }
    pub(crate) fn disconnect(&mut self) {
        self.peers.clear();
    }
}

/// One authenticated owner connection. Dropping it closes all its participant routes.
pub struct Owner {
    pub(crate) space: Id,
    live: Arc<Mutex<Live>>,
    incoming: mpsc::Receiver<Packet>,
    closed: mpsc::UnboundedReceiver<u64>,
}

/// Events delivered to the authenticated owner.
pub enum OwnerEvent {
    /// A ticket holder's message.
    Data(Id, u64, Vec<u8>),
    /// A dropped or revoked route.
    Closed(u64),
}

/// One authorized connection, with a relay-assigned route number unique to this owner session.
pub struct Peer {
    route: u64,
    live: Routes,
    incoming: mpsc::Receiver<Queued>,
}

fn unavailable() -> io::Error {
    io::Error::other("route unavailable")
}
fn send<T>(queue: &mpsc::Sender<T>, value: T) -> io::Result<()> {
    queue.try_send(value).map_err(|e| match e {
        mpsc::error::TrySendError::Full(_) => io::ErrorKind::WouldBlock.into(),
        mpsc::error::TrySendError::Closed(_) => unavailable(),
    })
}
fn validate(bytes: &[u8]) -> io::Result<()> {
    if bytes.is_empty() || bytes.len() > MAX_FRAME {
        Err(io::ErrorKind::InvalidInput.into())
    } else {
        Ok(())
    }
}

async fn reserve<T>(
    queue: mpsc::Sender<T>,
    budget: Arc<Semaphore>,
    bytes: Vec<u8>,
) -> io::Result<(mpsc::OwnedPermit<T>, Queued)> {
    validate(&bytes)?;
    let permit = budget
        .acquire_many_owned(bytes.len() as u32)
        .await
        .map_err(|_| unavailable())?;
    let slot = queue.reserve_owned().await.map_err(|_| unavailable())?;
    Ok((
        slot,
        Queued {
            bytes,
            _permit: permit,
        },
    ))
}

impl Owner {
    pub fn space(&self) -> Id {
        self.space
    }

    /// Waits for queue capacity, rechecking membership after a possible revocation.
    pub async fn send_wait(&self, route: u64, bytes: Vec<u8>) -> io::Result<()> {
        let (queue, budget) = {
            let live = self.live.lock().expect("relay routes");
            (
                live.peers.get(&route).ok_or_else(unavailable)?.1.clone(),
                live.budget.clone(),
            )
        };
        let (slot, item) = reserve(queue, budget, bytes).await?;
        let live = self.live.lock().expect("relay routes");
        if !live.peers.contains_key(&route) {
            return Err(unavailable());
        }
        slot.send(item);
        Ok(())
    }

    pub(crate) fn open(space: Id) -> Self {
        let (upstream, incoming) = mpsc::channel(8);
        let (closed_tx, closed) = mpsc::unbounded_channel();
        let live = Arc::new(Mutex::new(Live {
            closed: closed_tx,
            pending_closes: 0,
            next: 0,
            upstream,
            peers: HashMap::new(),
            budget: Arc::new(Semaphore::new(16 * 1024 * 1024)),
        }));
        Self {
            space,
            closed,
            live,
            incoming,
        }
    }
    pub(crate) fn routes(&self) -> Routes {
        Arc::downgrade(&self.live)
    }
    pub(crate) fn revoke(&self, person: Id) {
        let mut live = self.live.lock().expect("relay routes");
        let removed: Vec<_> = live
            .peers
            .iter()
            .filter_map(|(r, (id, _))| (*id == person).then_some(*r))
            .collect();
        for route in removed {
            live.close(route)
        }
    }
    /// Receives the trusted participant ID, route number, and opaque bytes.
    pub async fn receive(&mut self) -> Option<(Id, u64, Vec<u8>)> {
        while let Some(event) = self.next_event().await {
            if let OwnerEvent::Data(id, r, b) = event {
                return Some((id, r, b));
            }
        }
        None
    }
    /// Closes exactly one participant connection.
    pub fn close(&self, route: u64) {
        self.live.lock().expect("relay routes").close(route);
    }
    /// Receives a data message or notification that a participant disconnected.
    pub async fn next_event(&mut self) -> Option<OwnerEvent> {
        use std::{future::poll_fn, task::Poll};
        poll_fn(|cx| {
            if let Poll::Ready(Some(r)) = self.closed.poll_recv(cx) {
                self.live.lock().expect("relay routes").pending_closes -= 1;
                return Poll::Ready(Some(OwnerEvent::Closed(r)));
            }
            loop {
                match self.incoming.poll_recv(cx) {
                    Poll::Ready(Some((route, b))) => {
                        if let Some((id, _)) =
                            self.live.lock().expect("relay routes").peers.get(&route)
                        {
                            return Poll::Ready(Some(OwnerEvent::Data(*id, route, b.bytes)));
                        }
                    }
                    Poll::Ready(None) => return Poll::Ready(None),
                    Poll::Pending => return Poll::Pending,
                }
            }
        })
        .await
    }
    /// Sends a frame to exactly one live participant route.
    pub fn send(&self, route: u64, bytes: Vec<u8>) -> io::Result<()> {
        validate(&bytes)?;
        let live = self.live.lock().expect("relay routes");
        send(
            &live.peers.get(&route).ok_or_else(unavailable)?.1,
            live.queue(bytes)?,
        )
    }
}
impl Peer {
    /// Waits for owner queue capacity. Revoked routes cannot enqueue new data.
    pub async fn send_wait(&self, bytes: Vec<u8>) -> io::Result<()> {
        let (queue, budget) = {
            let active = self.live.upgrade().ok_or_else(unavailable)?;
            let live = active.lock().expect("relay routes");
            if !live.peers.contains_key(&self.route) {
                return Err(unavailable());
            }
            (live.upstream.clone(), live.budget.clone())
        };
        let (slot, item) = reserve(queue, budget, bytes).await?;
        let active = self.live.upgrade().ok_or_else(unavailable)?;
        let live = active.lock().expect("relay routes");
        if !live.peers.contains_key(&self.route) {
            return Err(unavailable());
        }
        slot.send((self.route, item));
        Ok(())
    }

    pub(crate) fn open(routes: &Routes, person: Id) -> io::Result<Self> {
        let active = routes.upgrade().ok_or_else(unavailable)?;
        let mut live = active.lock().expect("relay routes");
        if live.peers.len() + live.pending_closes >= 512 {
            return Err(unavailable());
        }
        let route = live.next.checked_add(1).ok_or_else(unavailable)?;
        live.next = route;
        let (tx, incoming) = mpsc::channel(2);
        live.peers.insert(route, (person, tx));
        Ok(Self {
            route,
            live: routes.clone(),
            incoming,
        })
    }
    /// Sends a frame toward the active owner, with backpressure on a full queue.
    pub fn send(&self, bytes: Vec<u8>) -> io::Result<()> {
        validate(&bytes)?;
        let active = self.live.upgrade().ok_or_else(unavailable)?;
        let live = active.lock().expect("relay routes");
        if !live.peers.contains_key(&self.route) {
            return Err(unavailable());
        }
        send(&live.upstream, (self.route, live.queue(bytes)?))
    }
    /// Receives an owner frame. Revoked and disconnected routes discard queued data.
    pub async fn receive(&mut self) -> Option<Vec<u8>> {
        let bytes = self.incoming.recv().await?;
        let active = self.live.upgrade()?;
        let live = active.lock().expect("relay routes");
        live.peers.contains_key(&self.route).then_some(bytes.bytes)
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        if let Some(active) = self.live.upgrade() {
            active.lock().expect("relay routes").close(self.route);
        }
    }
}
