//! A due date prompts the host once. Only an explicit host action can lock an assignment.
use super::{Shared, now};
use crate::model::space::Phase;
use serde_json::json;
use std::{io, sync::Arc, time::Duration};
use tokio::{runtime::Handle, task::JoinHandle};

fn overdue(shared: &Shared) -> io::Result<Vec<(String, u64)>> {
    let mut store = shared.storage()?;
    store.usable()?;
    if store.record.closing {
        return Ok(Vec::new());
    }
    let time = now();
    let due: Vec<_> = store
        .record
        .state
        .space
        .assignments
        .iter()
        .filter_map(|(id, assignment)| {
            let deadline = assignment.deadline?;
            (deadline <= time
                && matches!(assignment.phase, Phase::Ready | Phase::Editing)
                && store.record.deadlines.get(id) != Some(&deadline))
            .then(|| (id.clone(), deadline))
        })
        .collect();
    if !due.is_empty() {
        store.update(|r| {
            let host = r.state.space.host.clone();
            for (id, deadline) in &due {
                r.deadlines.insert(id.clone(), *deadline);
                r.log(&host, "assignmentOverdue", id);
            }
            Ok(())
        })?;
    }
    Ok(due)
}

pub(super) fn spawn(
    rt: &Handle,
    shared: Arc<Shared>,
    notify: super::super::participant::Notify,
) -> JoinHandle<()> {
    rt.spawn(async move {
        let mut checked = None::<std::time::Instant>;
        loop {
            if checked.is_none_or(|t| t.elapsed() >= Duration::from_secs(3600)) {
                let active = shared.clone();
                let _ = tokio::task::spawn_blocking(move || super::cleanup::active(&active)).await;
                checked = Some(std::time::Instant::now());
            }
            let state=shared.clone();
            if let Ok(Ok(due))=tokio::task::spawn_blocking(move || overdue(&state)).await {
                for (assignment,deadline) in due {
                    notify(json!({"event":"collab.assignment.overdue","assignment":assignment,"deadline":deadline}));
                }
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    })
}
