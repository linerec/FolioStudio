//! Authenticated channels use the same framing on a private listener and a relay route.
use folio_collab_proto::{
    device::{DeviceKeys, DevicePin},
    handshake::{self, Authenticated, HostAuth, Invitation, ParticipantAuth},
    login::InvitationLogins,
    relay, tls,
    transport::Transport,
    websocket::WebSocket,
};
use rustls::pki_types::PrivatePkcs8KeyDer;
use std::{io, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};

fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "협업 연결을 인증할 수 없습니다.",
    )
}
#[derive(Debug)]
pub(super) struct Removed;
impl std::fmt::Display for Removed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("참여 권한이 해제되었습니다.") }
}
impl std::error::Error for Removed {}
pub(super) fn removed(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|e| e.is::<Removed>())
}
pub enum Access {
    Removed(DevicePin),
    Enroll([u8; 32]),
    Resume(DevicePin),
}
pub struct Hint {
    pub person: [u8; 16],
    pub fingerprint: [u8; 32],
    pub resume: bool,
}
impl Hint {
    fn bytes(&self) -> [u8; 49] {
        let mut result = [0; 49];
        result[..16].copy_from_slice(&self.person);
        result[16..48].copy_from_slice(&self.fingerprint);
        result[48] = u8::from(self.resume);
        result
    }
    fn read(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() != 49 || bytes[48] > 1 {
            return Err(denied());
        }
        Ok(Self {
            person: bytes[..16].try_into().unwrap(),
            fingerprint: bytes[16..48].try_into().unwrap(),
            resume: bytes[48] != 0,
        })
    }
}
pub trait Admission: Send + Sync {
    fn lookup(&self, hint: &Hint) -> io::Result<Access>;
    /// Recheck revocation and commit both public keys before releasing a session.
    fn confirm(&self, hint: &Hint, peer: DevicePin, original: &Access) -> io::Result<()>;
}
pub struct Channel<T> {
    pub peer: DevicePin,
    socket: T,
    session: folio_collab_proto::session::Session,
}
impl<T: Transport> Channel<T> {
    fn new(socket: T, auth: Authenticated) -> Self {
        Self {
            socket,
            peer: auth.peer,
            session: auth.session,
        }
    }
    pub async fn send(&mut self, body: &[u8]) -> io::Result<()> {
        self.socket.send(self.session.seal(body)?).await
    }
    pub async fn receive(&mut self) -> io::Result<Option<Vec<u8>>> {
        self.socket
            .receive()
            .await?
            .map(|wire| self.session.open(&wire))
            .transpose()
    }
}
pub struct Host {
    pub keys: Arc<DeviceKeys>,
    pub space: [u8; 16],
    pub logins: InvitationLogins,
    pub admission: Arc<dyn Admission>,
}
impl Host {
    pub async fn authenticate<T: Transport>(
        &self,
        mut socket: T,
        relay_person: Option<[u8; 16]>,
    ) -> io::Result<([u8; 16], Channel<T>)> {
        let hint = Hint::read(
            &timeout(Duration::from_secs(10), socket.receive())
                .await??
                .ok_or_else(denied)?,
        )?;
        if relay_person.is_some_and(|p| p != hint.person) {
            return Err(denied());
        }
        let access = self.admission.lookup(&hint)?;
        let mode = match &access {
            Access::Enroll(key) if !hint.resume => HostAuth::Enroll(key, &self.logins),
            Access::Resume(pin) | Access::Removed(pin) if hint.resume => HostAuth::Pinned(*pin),
            _ => return Err(denied()),
        };
        let invite = Invitation {
            space: self.space,
            person: hint.person,
        };
        let auth = handshake::host(&mut socket, &self.keys, invite, mode).await?;
        if auth.peer.fingerprint() != hint.fingerprint {
            return Err(denied());
        }
        if matches!(access, Access::Removed(_)) {
            Channel::new(socket, auth).send(b"removed").await?;
            return Err(denied());
        }
        self.admission.confirm(&hint, auth.peer, &access)?;
        let mut channel = Channel::new(socket, auth);
        channel.send(b"ready").await?;
        Ok((hint.person, channel))
    }
    pub async fn register(
        &self,
        socket: impl Transport + Send + 'static,
        tickets: &[([u8; 16], [u8; 32])],
    ) -> io::Result<relay::Host> {
        let mut registered = relay::Host::connect(socket, self.space, &self.keys).await?;
        for (person, digest) in tickets {
            registered.ticket(*person, Some(*digest)).await?;
        }
        Ok(registered)
    }
}
pub struct PrivateListener {
    pub socket: TcpListener,
    acceptor: tls::TlsAcceptor,
}
impl PrivateListener {
    pub async fn bind(addr: SocketAddr, names: Vec<String>) -> io::Result<Self> {
        let cert = rcgen::generate_simple_self_signed(names).map_err(io::Error::other)?;
        let key = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
        let acceptor = tls::listener(vec![cert.cert.der().clone()], key.into())?;
        Ok(Self {
            socket: TcpListener::bind(addr).await?,
            acceptor,
        })
    }
    pub async fn accept(
        &self,
        stream: TcpStream,
        host: &Host,
    ) -> io::Result<([u8; 16], Channel<impl Transport + Send + 'static>)> {
        stream.set_nodelay(true)?;
        let tls = timeout(Duration::from_secs(10), self.acceptor.accept(stream)).await??;
        let socket = timeout(Duration::from_secs(10), WebSocket::accept(tls)).await??;
        host.authenticate(socket, None).await
    }
}
async fn ready<T: Transport>(mut channel: Channel<T>) -> io::Result<Channel<T>> {
    match timeout(Duration::from_secs(10), channel.receive()).await??.as_deref() {
        Some(b"ready") => Ok(channel),
        Some(b"removed") => Err(io::Error::new(io::ErrorKind::PermissionDenied, Removed)),
        _ => Err(denied()),
    }
}
fn hint(invite: Invitation, keys: &DeviceKeys, auth: &ParticipantAuth<'_>) -> Hint {
    Hint {
        person: invite.person,
        fingerprint: keys.pin().fingerprint(),
        resume: matches!(auth, ParticipantAuth::Pinned(_)),
    }
}
pub async fn direct(
    addr: SocketAddr,
    uri: &str,
    keys: &DeviceKeys,
    invite: Invitation,
    auth: ParticipantAuth<'_>,
) -> io::Result<Channel<tls::ClientSocket>> {
    let stream = timeout(Duration::from_secs(5), TcpStream::connect(addr)).await??;
    let hint = hint(invite, keys, &auth).bytes();
    let (socket, auth) =
        tls::connect_private_with_hint(stream, uri, keys, invite, auth, Some(hint)).await?;
    ready(Channel::new(socket, auth)).await
}
pub async fn relayed<T: Transport + Send>(
    socket: T,
    ticket: [u8; 32],
    keys: &DeviceKeys,
    invite: Invitation,
    auth: ParticipantAuth<'_>,
) -> io::Result<Channel<relay::Participant<T>>> {
    let mut socket = timeout(
        Duration::from_secs(15),
        relay::Participant::join(socket, invite.space, invite.person, ticket),
    )
    .await??;
    socket
        .send(hint(invite, keys, &auth).bytes().to_vec())
        .await?;
    let auth = handshake::participant(&mut socket, keys, invite, auth).await?;
    ready(Channel::new(socket, auth)).await
}

#[cfg(test)]
mod tests;
