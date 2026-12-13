use super::{field, missing};
use crate::model::{catalog::Catalog, space::Space};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Position {
    document: String,
    page: String,
    #[serde(default)]
    object: Option<String>,
    #[serde(default)]
    cursor: Option<u32>,
    #[serde(default)]
    drag: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    viewport: Option<[f64; 3]>,
}
struct Seen {
    actor: String,
    position: Position,
    time: Instant,
}
#[derive(Default)]
pub(super) struct Presence {
    signals: BTreeMap<String, Seen>,
    follows: BTreeMap<String, String>,
}
fn visible(space: &Space, who: &str, p: &Position) -> bool {
    who == space.host || space.visible(who, &p.document).contains(&p.page)
}
impl Presence {
    pub fn apply(
        &mut self,
        space: &Space,
        person: &str,
        device: &str,
        req: &Value,
        catalog: Option<&Catalog>,
    ) -> io::Result<Value> {
        let now = Instant::now();
        self.signals.retain(|d, s| {
            now.duration_since(s.time) < Duration::from_secs(15)
                && (s.actor == space.host
                    || space
                        .devices
                        .get(d)
                        .is_some_and(|v| v.allowed && v.person == s.actor))
        });
        self.follows
            .retain(|_, target| self.signals.contains_key(target));
        match field(req, "cmd")? {
            "collab.presence.update" => {
                if self
                    .signals
                    .get(device)
                    .is_some_and(|s| now.duration_since(s.time) < Duration::from_millis(100))
                {
                    return Ok(json!({"sent":false}));
                }
                let p: Position = serde_json::from_value(req["position"].clone())?;
                if p.page.len() > 255
                    || p.document.len() > 255
                    || !visible(space, person, &p)
                    || p.cursor.is_some() && p.object.is_none()
                    || p.drag.is_some() && p.object.is_none()
                    || p.viewport.is_some_and(|[x, y, scale]| {
                        !x.is_finite() || !y.is_finite() || !(0.03..=40.0).contains(&scale)
                    })
                {
                    return Err(missing());
                }
                if person == space.host
                    && !catalog
                        .is_some_and(|c| c.document == p.document && c.pages.contains(&p.page))
                {
                    return Err(missing());
                }
                if let Some(object) = &p.object {
                    let scoped = space.assignments.iter().any(|(k, a)| {
                        a.active()
                            && a.document == p.document
                            && space
                                .granted
                                .get(k)
                                .and_then(|g| g.get(object))
                                .is_some_and(|pages| pages.len() == 1 && pages.contains(&p.page))
                    });
                    let measured = catalog.is_some_and(|c| {
                        c.document == p.document
                            && c.objects
                                .get(object)
                                .is_some_and(|pages| pages.len() == 1 && pages.contains(&p.page))
                    });
                    if !scoped && !measured {
                        return Err(missing());
                    }
                }
                self.signals.insert(
                    device.into(),
                    Seen {
                        actor: person.into(),
                        position: p,
                        time: now,
                    },
                );
                Ok(json!({"sent":true}))
            }
            "collab.presence.follow" => {
                let target = field(req, "device")?;
                if target == device
                    || !self.signals.get(target).is_some_and(|s| {
                        visible(space, person, &s.position) && visible(space, &s.actor, &s.position)
                    })
                {
                    return Err(missing());
                }
                self.follows.insert(device.into(), target.into());
                Ok(json!({"device":target}))
            }
            "collab.presence.unfollow" => {
                self.follows.remove(device);
                Ok(json!({}))
            }
            "collab.presence.list" => {
                let seen:Vec<_>=self.signals.iter().filter(|(_,s)|visible(space,person,&s.position)&&visible(space,&s.actor,&s.position)).map(|(d,s)|
                    json!({"device":d,"person":s.actor,"position":s.position,"host":s.actor==space.host,
                        "own":d==device,"name":space.people.get(&s.actor).map(|p| &p.name),
                        "color":space.people.get(&s.actor).map(|p| &p.color),"following":self.follows.get(device)==Some(d)})).collect();
                Ok(json!({"positions":seen}))
            }
            _ => Err(missing()),
        }
    }
}
