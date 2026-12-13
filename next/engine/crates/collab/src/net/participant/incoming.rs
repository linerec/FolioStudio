//! Acknowledge offline host updates only after signature verification and a durable local save.
use super::{Notify, Route, missing, save_snapshot};
use crate::net::{host::space_name, working_copy};
use folio_collab_proto::{
    device::DeviceKeys,
    envelope::Address,
    frame::CHUNK_BYTES,
    relay::mail::{Mailbox, OWNER_MAILBOX, Reply, Request},
    tls::ClientSocket,
};
use serde_json::{Value, json};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::{sleep, timeout};

/// Compare a live reply with the last checkpoint known before making the request.
pub(super) fn check_head(seen: &Value, fresh: &Value) -> io::Result<()> {
    let current = fresh["revision"].as_u64().ok_or_else(missing)?;
    let previous = seen["revision"].as_u64().ok_or_else(missing)?;
    let branched = current == previous && seen["checkpoint"].is_string()
        && fresh["checkpoint"] != seen["checkpoint"];
    let refs_back = seen["historyHeads"].as_object().is_some_and(|heads| {
        heads.iter().any(|(doc, old)| {
            let new = &fresh["historyHeads"][doc];
            if new.is_null() {
                // A withdrawn assignment removes the document from this device's view.
                return fresh["assignments"].as_object().is_some_and(|rows| {
                    rows.values().any(|assignment| assignment["document"] == doc.as_str())
                });
            }
            new[0].as_u64() < old[0].as_u64() || new[0] == old[0] && new[1] != old[1]
        })
    });
    if refs_back || current < previous || branched || seen["closed"] == true && fresh["closed"] != true {
        return Err(super::super::rollback());
    }
    Ok(())
}

pub struct Cache {
    root: PathBuf,
    pub path: PathBuf,
    space: String,
    person: String,
    pub state: Arc<Mutex<Value>>,
    notify: Notify,
}
impl Cache {
    pub fn new(
        root: &Path,
        path: PathBuf,
        route: &Route,
        state: Arc<Mutex<Value>>,
        notify: Notify,
    ) -> Self {
        Self {
            root: root.into(),
            path,
            space: space_name(&route.invite.space),
            person: folio_project::util::hex(&route.invite.person),
            state,
            notify,
        }
    }
    pub fn merge(&self, mut next: Value, live: bool) -> io::Result<()> {
        let mut state = self.state.lock().map_err(|_| missing())?;
        if state["accessRemoved"] == true { return Ok(()); }
        if state["projectRestored"] == true { return Err(super::super::rollback()); }
        let rev = next["revision"].as_u64().ok_or_else(missing)?;
        let current = state["revision"].as_u64().unwrap_or(0);
        if rev < current
            || (!live && rev == current && state["closed"] != true)
            || (state["closed"] == true && next["closed"] != true)
        {
            return Ok(());
        }
        next["connected"] = json!(live && next["closed"] != true);
        if next["closed"] == true {
            working_copy::release_fonts(&self.root, &self.space, &self.person)?;
        }
        if !live && state["connected"] == true && next["closed"] != true {
            next["connected"] = json!(true);
            next["route"] = state["route"].clone();
            next["missingAssets"] = state["missingAssets"].clone();
            next["openDocuments"] = state["openDocuments"].clone();
            next["documentVersion"] = state["documentVersion"].clone();
            next["presence"] = state["presence"].clone();
        }
        super::access::retain(&state, &mut next)?;
        save_snapshot(&self.path, &next)?;
        let changed = *state != next;
        // 16-23: the host measured that a kept range overflows its assigned frames in the host
        // document. Same notice path as the 16-6 overflow warning.
        let mut overflows = Vec::new();
        if let Some(kept) = next["keptThreads"].as_object() {
            for (assignment, rows) in kept {
                for row in rows.as_array().into_iter().flatten() {
                    let lines = row["overflow"].as_u64().unwrap_or(0);
                    let before = state["keptThreads"][assignment].as_array().into_iter().flatten()
                        .find(|r| r["story"] == row["story"]).and_then(|r| r["overflow"].as_u64()).unwrap_or(0);
                    if lines > 0 && lines != before
                        && let Some(document) = next["assignments"][assignment]["document"].as_str()
                    {
                        overflows.push(json!({"event":"collab.layout.changed","document":document,"parent":false,
                            "overset":true,"keptOverflow":lines,"story":row["story"]}));
                    }
                }
            }
        }
        let chat = state["rooms"] != next["rooms"] || state["posts"] != next["posts"];
        let presence = state["presence"] != next["presence"];
        let mut alerts = Vec::new();
        if let Some(channels) = next["posts"].as_object() {
            for (room, history) in channels {
                let previous = state["posts"][room]["sequence"].as_u64().unwrap_or(0);
                if let Some(posts) = history["posts"].as_array() {
                    for post in posts {
                        let unread = post["unreadBy"].as_array().is_some_and(|members|
                            members.iter().any(|person| person.as_str() == Some(&self.person)));
                        if unread && post["seq"].as_u64().is_some_and(|seq| seq > previous) {
                            alerts.push(json!({"event":"collab.chat.notification","room":room,"post":post["seq"]}));
                        }
                    }
                }
            }
        }
        *state = next;
        drop(state);
        for alert in alerts.into_iter().chain(overflows) { (self.notify)(alert); }
        if chat {
            (self.notify)(json!({"event":"collab.chat.changed"}));
        }
        if presence {
            (self.notify)(json!({"event":"collab.presence.changed"}));
        }
        if changed {
            (self.notify)(json!({"event":"collab.status.changed"}));
        }
        Ok(())
    }
    pub fn remove_access(&self) -> io::Result<()> {
        let mut previous = self.state.lock().map_err(|_| missing())?;
        let next = super::access::removed(&previous)?;
        save_snapshot(&self.path, &next)?;
        *previous = next;
        drop(previous);
        (self.notify)(json!({"event":"collab.status.changed"}));
        working_copy::release_fonts(&self.root, &self.space, &self.person)
    }
    pub fn closed(&self) -> bool {
        self.state.lock().is_ok_and(|s| s["closed"] == true || s["accessRemoved"] == true)
    }
}

async fn receive(
    mail: &mut Mailbox<ClientSocket>,
    route: &Route,
    keys: &DeviceKeys,
    cache: &Cache,
    cursor: &mut i64,
) -> io::Result<bool> {
    let Reply::Entries(items) = mail.request(Request::Pending(*cursor)).await? else {
        return Err(missing());
    };
    if items.is_empty() {
        *cursor = 0;
        return Ok(false);
    }
    for item in items.into_iter().take(16) {
        *cursor = item.cursor;
        if item.sender != OWNER_MAILBOX || item.bytes <= 32 || item.bytes > CHUNK_BYTES as u64 {
            continue;
        }
        let Reply::Chunk(b) = mail
            .request(Request::Read {
                cursor: item.cursor,
                offset: 0,
            })
            .await?
        else {
            continue;
        };
        if b.len() as u64 != item.bytes || b[..32] != keys.pin().fingerprint() {
            continue;
        }
        let address = Address {
            space: route.invite.space,
            sender: OWNER_MAILBOX,
            recipient: route.invite.person,
            message: item.message,
        };
        let Ok(data) = address.open(keys, &route.host, &b[32..]) else {
            continue;
        };
        let v: Value = serde_json::from_slice(&data)?;
        cache.merge(v, false)?;
        if !matches!(
            mail.request(Request::Acknowledge(item.cursor)).await?,
            Reply::Acknowledged
        ) {
            return Err(missing());
        }
    }
    Ok(true)
}
pub async fn run(route: Arc<Route>, keys: Arc<DeviceKeys>, cache: Arc<Cache>) {
    let mut mail = None;
    let mut cursor = 0;
    let mut delay = 1;
    loop {
        let result = timeout(Duration::from_secs(8), async {
            if mail.is_none() {
                mail = Some(route.mailbox().await?);
            }
            receive(mail.as_mut().unwrap(), &route, &keys, &cache, &mut cursor).await
        })
        .await;
        match result {
            Ok(Ok(true)) => {
                delay = 1;
                continue;
            }
            Ok(Ok(false)) => {
                if cache.closed() {
                    return;
                }
                delay = 1;
            }
            _ => {
                mail = None;
                cursor = 0;
                delay = (2 * delay).min(60);
            }
        }
        sleep(Duration::from_secs(delay)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_authenticated_host_cannot_reuse_or_rewind_a_seen_revision() {
        let seen = json!({"revision":7,"checkpoint":"a"});
        assert!(check_head(&seen, &seen).is_ok());
        assert!(check_head(&seen, &json!({"revision":6,"checkpoint":"a"})).is_err());
        assert!(check_head(&seen, &json!({"revision":7,"checkpoint":"b"})).is_err());
        assert!(check_head(&seen, &json!({"revision":8,"checkpoint":"b"})).is_ok());
        assert!(check_head(&json!({"revision":7}), &seen).is_ok());
        let seen = json!({"revision":7,"historyHeads":{"June":[3,"a"]}});
        for head in [json!([2,"b"]), json!([3,"b"])] {
            assert!(check_head(&seen,&json!({"revision":8,"historyHeads":{"June":head}})).is_err());
        }
        assert!(check_head(&seen,&json!({"revision":8,"assignments":{"x":{"document":"June"}}})).is_err());
        assert!(check_head(&seen,&json!({"revision":8,"assignments":{}})).is_ok());
    }
}
