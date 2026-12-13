use crate::model::space::Space;
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::{Duration, Instant}};

#[derive(Default)]
pub(super) struct Pending(BTreeMap<String, (u32, Instant)>);

impl Pending {
    pub fn report(&mut self, device: &str, count: u32) {
        self.0.insert(device.to_owned(), (count, Instant::now()));
    }

    pub fn summary(&self, space: &Space) -> Value {
        let mut totals: BTreeMap<_, (u64, usize)> =
            space.people.keys().map(|person| (person, (0, 0))).collect();
        for (id, device) in space.devices.iter().filter(|(_, d)| d.allowed) {
            if let Some((count, unknown)) = totals.get_mut(&device.person) {
                match self.0.get(id) {
                    Some((n, at)) if at.elapsed() <= Duration::from_secs(5) => *count += u64::from(*n),
                    _ => *unknown += 1,
                }
            }
        }
        Value::Object(totals.into_iter().map(|(id, (pending, unknown))|
            (id.clone(), json!({"pending":pending, "unknownDevices":unknown}))).collect())
    }
}
