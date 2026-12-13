use super::super::mail_asset::Transfer;
use super::super::{
    connection::{self, Channel},
    host::{field, hex_bytes, missing, space_name},
};
use folio_collab_proto::{
    device::{DeviceKeys, DevicePin},
    handshake::{Invitation, ParticipantAuth},
    relay, tls,
    transport::Transport,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::SocketAddr,
    sync::Arc,
    time::Duration,
};

#[derive(Clone)]
pub struct RegionalRelays {
    pub endpoints: BTreeMap<String, String>,
    pub tls: Arc<rustls::ClientConfig>,
}
pub(super) struct Route {
    region: String,
    pub invite: Invitation,
    pub host: DevicePin,
    pub ticket: [u8; 32],
    addresses: Vec<SocketAddr>,
    relay: Option<RegionalRelays>,
}
pub(super) enum Link {
    Direct(Channel<tls::ClientSocket>),
    Relay(Channel<relay::Participant<tls::ClientSocket>>),
}
impl Route {
    pub fn parse(v: &Value, relay: Option<RegionalRelays>) -> io::Result<Self> {
        let space = hex_bytes(field(v, "spaceBytes")?)?;
        if space_name(&space) != field(v, "space")? {
            return Err(missing());
        }
        let host = DevicePin::restore(
            &hex_bytes::<32>(field(v, "hostExchange")?)?,
            &hex_bytes::<32>(field(v, "hostSigning")?)?,
        )?;
        if host.fingerprint() != hex_bytes(field(v, "hostFingerprint")?)? {
            return Err(missing());
        }
        let mut addresses = Vec::new();
        for key in ["office", "direct"] {
            if let Some(value) = v.get(key) {
                let addr: SocketAddr = serde_json::from_value(value.clone())?;
                if addr.port() == 0 || addr.ip().is_unspecified() {
                    return Err(missing());
                }
                if !addresses.contains(&addr) {
                    addresses.push(addr)
                }
            }
        }
        Ok(Self {
            invite: Invitation {
                person: hex_bytes(field(v, "person")?)?,
                space,
            },
            host,
            ticket: hex_bytes(field(v, "ticket")?)?,
            region: field(v, "region")?.to_owned(),
            addresses,
            relay,
        })
    }
    pub(super) async fn mailbox(&self) -> io::Result<relay::mail::Mailbox<tls::ClientSocket>> {
        let regional = self.relay.as_ref().ok_or_else(missing)?;
        let mut region = self.region.as_str();
        let mut visited = BTreeSet::new();
        while visited.insert(region.to_owned()) {
            let uri = regional.endpoints.get(region).ok_or_else(missing)?;
            let socket = tls::dial(uri, regional.tls.clone()).await?;
            match relay::mail::Mailbox::connect(
                socket,
                self.invite.space,
                self.invite.person,
                self.ticket,
            )
            .await
            {
                Ok(mail) => return Ok(mail),
                Err(e) => {
                    let Some(next) = e
                        .get_ref()
                        .and_then(|e| e.downcast_ref::<relay::MovedRegion>())
                    else {
                        return Err(e);
                    };
                    region = regional
                        .endpoints
                        .get_key_value(&next.0)
                        .ok_or_else(missing)?
                        .0;
                }
            }
        }
        Err(missing())
    }
    pub async fn expiry(&self, message: [u8; 16]) -> io::Result<i64> {
        use relay::mail::{OWNER_MAILBOX, Reply, Request};
        let mut mailbox = self.mailbox().await?;
        match mailbox.request(Request::Expiry { recipient: OWNER_MAILBOX, message }).await? {
            Reply::ExpiresAt(t) if t > 0 => Ok(t),
            _ => Err(missing()),
        }
    }
    pub async fn deposit(&self, entry: &super::outgoing::Entry,root:&std::path::Path,keys:&DeviceKeys) -> io::Result<()> {
        use relay::mail::{OWNER_MAILBOX, Reply, Request};
        use folio_collab_proto::envelope::Address;
        let asset = entry.asset()?;
        let size = match &asset {
            Some(transfer) => transfer.wire_size()?,
            None => entry.wire.as_ref().ok_or_else(missing)?.len() as u64,
        };
        let mut mailbox = self.mailbox().await?;
        let recipient = OWNER_MAILBOX;
        let message = entry.id;
        let Reply::Offset(mut offset) = mailbox
            .request(Request::Begin {
                recipient,
                message,
                size,
            })
            .await?
        else {
            return Err(missing());
        };
        if offset > size {
            return Err(missing());
        }
        let mut file = asset.as_ref().filter(|_|offset<size).map(|t|std::fs::File::open(t.path(root)?)).transpose()?;
        let address=Address{space:self.invite.space,sender:self.invite.person,recipient,message};
        while offset < size {
            let chunk=match (&asset,&mut file) {
                (Some(transfer),Some(file)) => transfer.seal_at(file,offset,&address,keys,&self.host)?,
                // A sealed document change can be slightly larger than one relay chunk; send it in pieces.
                _ => {
                    let wire = entry.wire.as_ref().ok_or_else(missing)?;
                    let end = (offset as usize).saturating_add(folio_collab_proto::frame::CHUNK_BYTES).min(wire.len());
                    wire.get(offset as usize..end).ok_or_else(missing)?.to_vec()
                }
            };
            let end=offset+chunk.len() as u64;
            let result = mailbox
                .request(Request::Append {
                    recipient,
                    message,
                    offset,
                    chunk,
                })
                .await?;
            if !matches!(result, Reply::Offset(n) if n == end) {
                return Err(missing());
            }
            offset=end;
        }
        Ok(())
    }
    pub async fn connect(&self, keys: &DeviceKeys, key: Option<&[u8; 32]>) -> io::Result<Link> {
        let auth = || match key {
            Some(k) => ParticipantAuth::Enroll(k, Some(self.host.fingerprint())),
            None => ParticipantAuth::Pinned(self.host),
        };
        for addr in &self.addresses {
            let uri = format!("wss://{addr}/collaboration");
            match tokio::time::timeout(
                Duration::from_secs(10),
                connection::direct(*addr, &uri, keys, self.invite, auth()),
            )
            .await
            {
                Ok(Ok(c)) => return Ok(Link::Direct(c)),
                Ok(Err(e)) if connection::removed(&e) => return Err(e),
                _ => (),
            }
        }
        if let Some(regional) = &self.relay {
            let mut region = self.region.clone();
            let mut visited = BTreeSet::new();
            while visited.insert(region.clone()) {
                let Some(uri) = regional.endpoints.get(&region) else {
                    break;
                };
                let socket = tls::dial(uri, regional.tls.clone()).await?;
                match connection::relayed(socket, self.ticket, keys, self.invite, auth()).await {
                    Ok(c) => return Ok(Link::Relay(c)),
                    Err(e) => match e
                        .get_ref()
                        .and_then(|e| e.downcast_ref::<relay::MovedRegion>())
                    {
                        Some(next) => region = next.0.clone(),
                        None => return Err(e),
                    },
                }
            }
        }
        Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "협업 공간에 연결할 수 없습니다.",
        ))
    }
}
async fn rpc<T: Transport>(c: &mut Channel<T>, req: &Value) -> io::Result<Value> {
    c.send(&serde_json::to_vec(req)?).await?;
    let data = c.receive().await?.ok_or(io::ErrorKind::UnexpectedEof)?;
    let v: Value = serde_json::from_slice(&data)?;
    if v["error"] == "hostChanged" {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "계속하려면 호스트 기기 변경을 확인하십시오."));
    }
    if v["ok"] != true {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "협업 요청이 거절되었습니다.",
        ));
    }
    Ok(v["result"].clone())
}
impl Link {
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Direct(_) => "direct",
            Self::Relay(_) => "relay",
        }
    }
    pub async fn download(
        &mut self,
        root: &std::path::Path,
        space: &str,
        person: &str,
        document: &str,
        repair: Option<&crate::store::blobs::Digest>,
        replacement: super::super::working_copy::Replacement<'_>,
        progress: impl Fn(u64, u64),
    ) -> io::Result<(std::path::PathBuf, bool)> {
        match self {
            Self::Direct(c) => {
                super::super::working_copy::receive(c, root, space, person, document, repair, replacement, progress).await
            }
            Self::Relay(c) => {
                super::super::working_copy::receive(c, root, space, person, document, repair, replacement, progress).await
            }
        }
    }
    pub async fn upload(&mut self, root: &std::path::Path, req: &Value) -> io::Result<Value> {
        let root_owned = root.to_owned();
        let req = req.clone();
        let transfer = tokio::task::spawn_blocking(move || Transfer::snapshot(&root_owned, &root_owned, &req)).await??;
        self.upload_snapshot(root, &transfer).await
    }
    pub async fn upload_snapshot(&mut self, root:&std::path::Path, transfer:&Transfer)->io::Result<Value>{
        let path = transfer.path(root)?;
        self.request(&transfer.request()).await?;
        tokio::time::timeout(Duration::from_secs(120), async {
            match self {
                Self::Direct(c) => super::super::assets::send_offer(c,&transfer.offer,&path).await,
                Self::Relay(c) => super::super::assets::send_offer(c,&transfer.offer,&path).await,
            }
        }).await??;
        Ok(transfer.receipt())
    }
    pub async fn request(&mut self, req: &Value) -> io::Result<Value> {
        tokio::time::timeout(Duration::from_secs(8), async {
            match self {
                Self::Direct(c) => rpc(c, req).await,
                Self::Relay(c) => rpc(c, req).await,
            }
        })
        .await?
    }
}
