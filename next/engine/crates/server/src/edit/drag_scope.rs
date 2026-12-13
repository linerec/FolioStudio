use super::{EditState, Session, participant_access, refusal};
use folio_edit::{Command, commands::RegisteredCommand};
use folio_preflight::{ItemPages, PageUse};
use serde_json::{Value, json};

// Only contiguous pages in the object's grant form a single drag area. Each page brings its
// assigned pasteboard area (design 16-21): the page's band up to the pasteboard edges and the
// outer pasteboard beside an outer page. The host checks the same areas on receipt.
fn limits(s: &Session, view: &Value, doc: &str, ids: &[String]) -> Option<[f64; 4]> {
    if ids.is_empty() || !folio_collab::net::participant::access::writable(view, doc) {
        return None;
    }
    let placement = ItemPages::new(&s.doc, &s.layout);
    let pasteboard = &s.doc.pasteboard;
    let mut common = [f64::MIN, f64::MIN, f64::MAX, f64::MAX];
    for id in ids {
        let assignment = &view["assignments"][view["ownership"][doc][id].as_str()?];
        if assignment["permission"] != "Layout"
            || !matches!(
                assignment["phase"].as_str(),
                Some("Ready" | "Editing" | "Submitted")
            )
        {
            return None;
        }
        let pages = assignment["pages"].as_array()?;
        // The page the object is on, or the pages whose assigned areas hold it.
        let group = s.doc.spreads.iter().flat_map(|spread| &spread.items).find(|item| {
            item.id == *id && matches!(item.kind, folio_model::ItemKind::Group { .. })
        });
        let (home, bounds) = if let Some(item) = group {
            let g = folio_collab::model::catalog::group::placement(item, &s.doc, &placement)?;
            (g.areas.into_iter().collect(), g.bounds)
        } else {
            let home = match placement.document_page(id, PageUse::ParentPage) {
                Some(index) => vec![index],
                None => placement.area_pages(id, pasteboard)?,
            };
            (home, placement.spread_bounds(id)?)
        };
        let spread = s
            .doc
            .spreads
            .iter()
            .find(|s| s.pages.iter().any(|p| Some(&p.index) == home.first()))?;
        let assigned: Vec<_> = spread
            .pages
            .iter()
            .filter(|p| pages.iter().any(|v| v == &p.id))
            .collect();
        if home.iter().any(|i| !assigned.iter().any(|p| p.index == *i)) {
            return None;
        }
        let mut area = placement.assigned_area(*home.first()?, pasteboard)?;
        loop {
            let previous = area;
            for page in &assigned {
                let next = placement.assigned_area(page.index, pasteboard)?;
                if next.left <= area.right + 1e-6 && area.left <= next.right + 1e-6 {
                    area = area.union(&next);
                }
            }
            if previous == area {
                break;
            }
        }
        // A straddler can be pulled inward without increasing its overhang.
        common[0] = common[0].max((area.left - bounds.left).min(0.0));
        common[1] = common[1].max((area.top - bounds.top).min(0.0));
        common[2] = common[2].min((area.right - bounds.right).max(0.0));
        common[3] = common[3].min((area.bottom - bounds.bottom).max(0.0));
    }
    Some(common)
}

pub(crate) fn query(s: &Session, state: &EditState, req: &Value) -> Result<Value, String> {
    let ids: Vec<String> = serde_json::from_value(req["ids"].clone()).map_err(|e| e.to_string())?;
    let rights = participant_access(s, state)
        .map_err(|e| e["error"].as_str().unwrap_or_default().to_owned())?;
    Ok(match rights {
        Some((view, doc)) => json!({"limits":limits(s,&view,&doc,&ids).unwrap_or([0.0;4])}),
        None => json!({}),
    })
}

pub(super) fn prepare(
    s: &Session,
    view: &Value,
    doc: &str,
    commands: &mut [Command],
) -> Result<(), Value> {
    let denied = || {
        refusal(
            "assignmentBoundary",
            "할당된 페이지와 그 옆 대지 안에서만 개체를 이동할 수 있습니다.",
        )
    };
    let copies_only = commands
        .iter()
        .all(|cmd| matches!(cmd, Command::Duplicate { .. }));
    let batch = commands.len() > 1;
    for cmd in commands {
        let transforms: &[String] = match cmd {
            Command::Move { ids, .. } | Command::Rotate { ids, .. } | Command::ResizeMany { ids, .. }
            | Command::Registered(RegisteredCommand::ScaleAbout { ids, .. }
                | RegisteredCommand::ResizeByHandle { ids, .. } | RegisteredCommand::RotateByDrag { ids, .. }) => ids,
            Command::Resize { id, .. } | Command::Scale { id, .. } => std::slice::from_ref(id),
            _ => &[],
        };
        if transforms.iter().any(|id| s.doc.spreads.iter().flat_map(|spread| &spread.items)
            .any(|item| item.id == *id && matches!(item.kind, folio_model::ItemKind::Group { .. }))
            && limits(s, view, doc, std::slice::from_ref(id)).is_none()) {
            return Err(refusal("assignmentBoundary", "그룹을 변경하려면 그룹 안의 모든 개체가 같은 레이아웃 할당에 있어야 합니다."));
        }
        let (ids, by) = match cmd {
            Command::Move { ids, by } | Command::Duplicate { ids, by } => (ids, by),
            Command::MoveToSpread { .. } => return Err(denied()),
            _ => continue,
        };
        if batch && !copies_only {
            return Err(denied());
        }
        let [left, top, right, bottom] = limits(s, view, doc, ids).ok_or_else(denied)?;
        by[0] = by[0].clamp(left, right);
        by[1] = by[1].clamp(top, bottom);
    }
    Ok(())
}
