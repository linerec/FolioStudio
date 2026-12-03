//! Link facts in the package report, counted by collected file or by placement.

use super::{Facts, page_list};
use crate::{LINKS_DIR, LOW_PPI, LinkRow};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

struct FileReport {
    files: Vec<Value>,
    renamed: Vec<Value>,
    copied: usize,
}

fn file_report(f: &Facts<'_>, names: &HashMap<usize, String>) -> FileReport {
    let failed: HashSet<&str> = f.failures.iter().map(|failure| failure.dest.as_str()).collect();
    let mut file_pages = vec![Vec::new(); f.plan.links.len()];
    for row in &f.plan.link_rows {
        if let (Some(file), Some(page)) = (row.file, row.page) {
            file_pages[file].push(page);
        }
    }

    let mut files = Vec::with_capacity(f.plan.links.len());
    let mut renamed = Vec::new();
    let mut copied = 0;
    for (index, link) in f.plan.links.iter().enumerate() {
        let pages = page_list(&file_pages[index], names);
        let source = link.copy.source.display().to_string();
        let ok = f.copied_links.get(index).copied().unwrap_or(false) && !failed.contains(link.copy.dest.as_str());
        copied += usize::from(ok);
        if link.renamed {
            renamed.push(json!({
                "originalName": link.original_name, "packaged": link.copy.dest, "source": source, "pages": pages
            }));
        }
        files.push(json!({
            "path": link.copy.dest, "originalName": link.original_name, "renamed": link.renamed, "source": source,
            "sameAs": link.same_as.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(), "bytes": link.copy.bytes,
            "placements": link.owners.len(), "pages": pages, "copied": ok
        }));
    }
    FileReport { files, renamed, copied }
}

struct Placements<'a> {
    first: &'a LinkRow,
    pages: Vec<usize>,
    count: usize,
}

fn grouped_rows(rows: &[LinkRow], names: &HashMap<usize, String>, include: fn(&LinkRow) -> bool) -> Vec<Value> {
    let mut groups = BTreeMap::new();
    for row in rows.iter().filter(|r| include(r)) {
        let group =
            groups.entry((row.name.as_str(), row.recorded.as_str())).or_insert_with(|| Placements { first: row, pages: Vec::new(), count: 0 });
        group.count += 1;
        if let Some(page) = row.page {
            group.pages.push(page);
        }
    }

    // A stable sort keeps name and recorded path in order when the earliest pages tie.
    let mut ordered: Vec<_> = groups.into_values().collect();
    ordered.sort_by_cached_key(|group| group.pages.iter().copied().min().unwrap_or(usize::MAX));
    ordered
        .into_iter()
        .map(|group| {
            let row = group.first;
            json!({
                "name": row.name, "recorded": row.recorded, "pages": page_list(&group.pages, names),
                "packaged": row.packaged, "placements": group.count, "source": row.source.as_ref().map(|s| s.display().to_string()),
                "ppi": row.ppi.map(|ppi| (ppi * 10.0).round() / 10.0), "space": row.space,
                "candidates": row.candidates.iter().map(|c| c.display().to_string()).collect::<Vec<_>>(), "how": row.how
            })
        })
        .collect()
}

pub(super) fn json(f: &Facts<'_>, names: &HashMap<usize, String>) -> Value {
    let plan = f.plan;
    let files = file_report(f, names);
    let rows_with = |include: fn(&LinkRow) -> bool| grouped_rows(&plan.link_rows, names, include);
    let count = |status: &str| plan.link_rows.iter().filter(|r| r.status == status).count();
    json!({
        "summary": {
            "placed": plan.link_rows.len(), "files": plan.links.len(), "copied": files.copied,
            "found": count("found"), "modified": count("modified"), "missing": count("missing"),
            "ambiguous": count("ambiguous"), "embedded": count("embedded"), "renamed": files.renamed.len(),
            "sameContent": plan.links.iter().map(|l| l.same_as.len()).sum::<usize>(),
            "failed": f.failures.iter().filter(|failure| failure.dest.starts_with(LINKS_DIR)).count(),
            "bytes": plan.links.iter().map(|l| l.copy.bytes).sum::<u64>(), "collected": f.opts.links
        },
        "missing": rows_with(|r| r.status == "missing"),
        "ambiguous": rows_with(|r| r.status == "ambiguous"),
        "modified": rows_with(|r| r.status == "modified"),
        "embedded": rows_with(|r| r.status == "embedded"),
        "nameOnly": rows_with(|r| r.how == Some("name")),
        "lowResolution": rows_with(|r| r.ppi.is_some_and(|p| p < LOW_PPI)),
        "rgb": rows_with(|r| r.space.as_deref() == Some("Rgb")),
        "nfdNames": rows_with(|r| r.nfd_name),
        "renamed": files.renamed,
        "nested": plan.nested,
        "files": files.files,
        "placed": plan.link_rows,
        "searchFolders": f.inp.links.search.roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>(),
        "failed": f.failures,
    })
}
