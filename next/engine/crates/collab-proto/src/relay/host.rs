//! Demultiplex one owner WebSocket into independent end-to-end transports.
use super::{Packet, register};
use crate::{device::DeviceKeys, frame::MAX_FRAME, transport::Transport};
use std::{
    collections::HashMap,
    future::{Future, poll_fn},
    io,
    pin::pin,
    sync::Arc,
    task::Poll,
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};

type Id = [u8; 16];
type Body = (Vec<u8>, OwnedSemaphorePermit);
type Ack = oneshot::Sender<()>;
enum Command {
    Move(String, Ack),
    Ticket(Id, Option<[u8; 32]>, Ack),
    Send(u64, Body, Ack),
    Close(u64),
    Mail(super::mail::Request, oneshot::Sender<super::mail::Reply>),
}
fn closed() -> io::Error {
    io::ErrorKind::BrokenPipe.into()
}

/// One participant's ordered stream on a shared owner connection.
pub struct Route {
    /// Identity assigned by the relay after verifying the ticket.
    pub person: Id,
    number: u64,
    commands: mpsc::UnboundedSender<Command>,
    receiver: mpsc::Receiver<Body>,
    budget: Arc<Semaphore>,
}
impl Transport for Route {
    async fn send(&mut self, b: Vec<u8>) -> io::Result<()> {
        if b.is_empty() || b.len() > MAX_FRAME {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let permit = self
            .budget
            .clone()
            .acquire_many_owned(b.len() as u32)
            .await
            .map_err(|_| closed())?;
        let (tx, rx) = oneshot::channel();
        self.commands
            .send(Command::Send(self.number, (b, permit), tx))
            .map_err(|_| closed())?;
        rx.await.map_err(|_| closed())
    }
    async fn receive(&mut self) -> io::Result<Option<Vec<u8>>> {
        Ok(self.receiver.recv().await.map(|(b, _)| b))
    }
}
impl Drop for Route {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close(self.number));
    }
}
/// Owns one registered relay connection and accepts participant routes.
pub struct Host {
    commands: mpsc::UnboundedSender<Command>,
    incoming: mpsc::Receiver<Route>,
    worker: JoinHandle<()>,
}
impl Drop for Host {
    fn drop(&mut self) {
        self.worker.abort();
    }
}
impl Host {
    /// Confirms the relay challenge before accepting any participant.
    pub async fn connect(
        mut io: impl Transport + Send + 'static,
        space: Id,
        keys: &DeviceKeys,
    ) -> io::Result<Self> {
        timeout(Duration::from_secs(15), register(&mut io, space, keys)).await??;
        let (commands, rx) = mpsc::unbounded_channel();
        let (arrivals, incoming) = mpsc::channel(32);
        let mux = Mux {
            routes: HashMap::new(),
            commands: commands.clone(),
            arrivals,
            migration: None,
            pending: None,
            mail: None,
            incoming_budget: Arc::new(Semaphore::new(16 << 20)),
            outgoing_budget: Arc::new(Semaphore::new(16 << 20)),
        };
        let worker = tokio::spawn(async move {
            let _ = mux.run(io, rx).await;
        });
        Ok(Self {
            commands,
            incoming,
            worker,
        })
    }
    /// Wait until the old relay has persisted the destination.
    pub async fn move_region(&mut self, region: &str) -> io::Result<()> {
        if !super::valid_region(region) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let (tx, rx) = oneshot::channel();
        self.commands
            .send(Command::Move(region.into(), tx))
            .map_err(|_| closed())?;
        timeout(Duration::from_secs(15), rx)
            .await?
            .map_err(|_| closed())
    }
    /// Waits until the relay commits the digest or revocation.
    pub async fn ticket(&mut self, id: Id, digest: Option<[u8; 32]>) -> io::Result<()> {
        let (tx, rx) = oneshot::channel();
        self.commands
            .send(Command::Ticket(id, digest, tx))
            .map_err(|_| closed())?;
        timeout(Duration::from_secs(15), rx)
            .await?
            .map_err(|_| closed())
    }
    /// Uses the registered host connection to operate its own mailbox.
    pub async fn mail(&mut self, request: super::mail::Request) -> io::Result<super::mail::Reply> {
        let (tx, rx) = oneshot::channel();
        self.commands
            .send(Command::Mail(request, tx))
            .map_err(|_| closed())?;
        timeout(Duration::from_secs(15), rx)
            .await?
            .map_err(|_| closed())
    }
    /// Accepts a route when its first handshake message arrives.
    pub async fn accept(&mut self) -> Option<Route> {
        self.incoming.recv().await
    }
}

struct Mux {
    // None marks a route closing; in-flight messages must never reopen it.
    routes: HashMap<u64, Option<(Id, mpsc::Sender<Body>)>>,
    commands: mpsc::UnboundedSender<Command>,
    arrivals: mpsc::Sender<Route>,
    migration: Option<Ack>,
    pending: Option<(Id, Ack)>,
    mail: Option<oneshot::Sender<super::mail::Reply>>,
    incoming_budget: Arc<Semaphore>,
    outgoing_budget: Arc<Semaphore>,
}
impl Mux {
    fn incoming(&mut self, id: Id, r: u64, b: Vec<u8>) -> io::Result<Option<Packet>> {
        if !self.routes.contains_key(&r) {
            if self.routes.len() >= 512 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let (tx, receiver) = mpsc::channel(4);
            let route = Route {
                person: id,
                number: r,
                commands: self.commands.clone(),
                receiver,
                budget: self.outgoing_budget.clone(),
            };
            if self.arrivals.try_send(route).is_err() {
                self.routes.insert(r, None);
                return Ok(Some(Packet::Close(r)));
            }
            self.routes.insert(r, Some((id, tx)));
        }
        let entry = self.routes.get_mut(&r).unwrap();
        if let Some((known, tx)) = entry {
            if *known != id {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let queued = self
                .incoming_budget
                .clone()
                .try_acquire_many_owned(b.len() as u32)
                .ok()
                .is_some_and(|p| tx.try_send((b, p)).is_ok());
            if !queued {
                *entry = None;
                return Ok(Some(Packet::Close(r)));
            }
        }
        Ok(None)
    }
    async fn run(
        mut self,
        mut io: impl Transport,
        mut commands: mpsc::UnboundedReceiver<Command>,
    ) -> io::Result<()> {
        enum Event {
            Cmd(Command),
            Wire(Packet),
        }
        let mut local_first = true;
        loop {
            let event = {
                let mut incoming = pin!(Packet::receive(&mut io));
                poll_fn(|cx| {
                    if local_first {
                        if let Poll::Ready(cmd) = commands.poll_recv(cx) {
                            return Poll::Ready(cmd.map(Event::Cmd).ok_or_else(closed));
                        }
                    }
                    if let Poll::Ready(packet) = incoming.as_mut().poll(cx) {
                        return Poll::Ready(packet.map(Event::Wire));
                    }
                    if !local_first {
                        if let Poll::Ready(cmd) = commands.poll_recv(cx) {
                            return Poll::Ready(cmd.map(Event::Cmd).ok_or_else(closed));
                        }
                    }
                    Poll::Pending
                })
                .await?
            };
            local_first = matches!(event, Event::Wire(_));
            let mut sent = None;
            let packet = match event {
                Event::Cmd(Command::Move(region, ack)) => {
                    if self.migration.replace(ack).is_some() {
                        return Err(closed());
                    }
                    Some(Packet::MoveRegion(region))
                }
                Event::Wire(Packet::MoveSaved) => {
                    let _ = self.migration.take().ok_or_else(closed)?.send(());
                    None
                }
                Event::Cmd(Command::Mail(request, reply)) => {
                    if self.mail.replace(reply).is_some() {
                        return Err(closed());
                    }
                    Some(Packet::Mail(request))
                }
                Event::Wire(Packet::MailResult(reply)) => {
                    let _ = self.mail.take().ok_or_else(closed)?.send(reply);
                    None
                }
                Event::Cmd(Command::Ticket(id, digest, ack)) => {
                    if self.pending.replace((id, ack)).is_some() {
                        return Err(closed());
                    }
                    Some(Packet::Ticket(id, digest))
                }
                Event::Cmd(Command::Send(r, (b, _permit), ack))
                    if matches!(self.routes.get(&r), Some(Some(_))) =>
                {
                    sent = Some(ack);
                    Some(Packet::Outgoing(r, b))
                }
                Event::Cmd(Command::Close(r)) => self
                    .routes
                    .get_mut(&r)
                    .and_then(Option::take)
                    .map(|_| Packet::Close(r)),
                Event::Cmd(Command::Send(..)) => None,
                Event::Wire(Packet::Incoming(id, r, b)) => self.incoming(id, r, b)?,
                Event::Wire(Packet::TicketSaved(id)) => {
                    let (expected, ack) = self.pending.take().ok_or_else(closed)?;
                    if id != expected {
                        return Err(closed());
                    }
                    let _ = ack.send(());
                    None
                }
                Event::Wire(Packet::Unavailable(r)) => {
                    self.routes.remove(&r);
                    None
                }
                Event::Wire(_) => return Err(io::ErrorKind::InvalidData.into()),
            };
            if let Some(p) = packet {
                timeout(Duration::from_secs(15), p.send(&mut io)).await??;
            }
            if let Some(ack) = sent {
                let _ = ack.send(());
            }
        }
    }
}
