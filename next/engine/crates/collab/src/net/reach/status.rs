//! Latency is measured by the client using three fresh connections.
use super::{catalog::Server, http::Client, invalid};
use serde::{Deserialize, Serialize};
use std::{io, time::Instant};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Online,
    Busy,
    Maintenance,
    Stopped,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub state: State,
    pub version: String,
    pub load_percent: u8,
    pub maintenance_at: Option<u64>,
    pub notice: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub status: Status,
    pub median_ms: u64,
}
pub fn measure(client: &Client, url: &str) -> io::Result<Sample> {
    let mut durations = [0u64; 3];
    let mut latest = None;
    for duration in &mut durations {
        let start = Instant::now();
        let wire = client.get(url)?;
        *duration = start.elapsed().as_millis() as u64;
        let status: Status = serde_json::from_slice(&wire)?;
        if status.load_percent > 100
            || status.version.is_empty()
            || status.version.len() > 80
            || status.notice.as_ref().is_some_and(|s| s.len() > 2048)
        {
            return Err(invalid());
        }
        latest = Some(status);
    }
    durations.sort_unstable();
    Ok(Sample {
        status: latest.ok_or_else(invalid)?,
        median_ms: durations[1],
    })
}
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "availability",
    content = "measurement",
    rename_all = "camelCase"
)]
pub enum Availability {
    Planned,
    NoResponse,
    Responded(Sample),
}
pub fn check(client: &Client, server: &Server) -> Availability {
    match &server.endpoint {
        None => Availability::Planned,
        Some(e) => measure(client, &e.status_url)
            .map(Availability::Responded)
            .unwrap_or(Availability::NoResponse),
    }
}
pub fn fastest_online<'a>(
    servers: impl IntoIterator<Item = (&'a str, &'a Availability)>,
) -> Option<&'a str> {
    servers
        .into_iter()
        .filter_map(|(id, a)| match a {
            Availability::Responded(s) if s.status.state == State::Online => {
                Some((s.median_ms, id))
            }
            _ => None,
        })
        .min()
        .map(|(_, id)| id)
}
