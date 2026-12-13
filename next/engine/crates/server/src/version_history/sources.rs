//! Keep the asset bindings with the undo step that installed them.
use crate::edit::Graphics;
use folio_edit::Editor;
use folio_idml::ReaderData;
use folio_project::format::DocManifest;
use std::{collections::BTreeMap, sync::Arc};

pub(super) const MARKER: &str = "folio/internal/restore-source";

pub(crate) struct RestoreSource {
    pub(crate) manifest: DocManifest,
    pub(crate) lines: Option<Vec<u8>>,
    pub(crate) report: Option<Vec<u8>>,
    pub(super) data: ReaderData,
}

pub(super) fn prepare(
    f: &crate::project::FolioSession,
    store: &folio_history::Store,
    mut tree: folio_history::Tree,
    parts: &BTreeMap<String, Vec<u8>>,
    current: &crate::project::PreparedPackage,
    ids: Option<&super::selection::Ids>,
) -> std::io::Result<Option<RestoreSource>> {
    use folio_project::format;
    use std::{fs, io};
    let historical: DocManifest = serde_json::from_slice(
        parts
            .get(format::MANIFEST_PART)
            .ok_or_else(|| io::Error::other("문서 정보를 찾을 수 없습니다."))?,
    )?;
    if historical.id != current.manifest.id {
        return Err(io::Error::other("다른 문서의 버전입니다."));
    }
    let (mut manifest, lines, report) = if let Some(selected) = ids {
        let mut m = current.manifest.clone();
        let includes = |g: &format::GraphicRefs| {
            selected.contains(&g.self_id)
                || g.frame.as_ref().is_some_and(|id| selected.contains(id))
        };
        m.graphics.retain(|g| !includes(g));
        let mut needed = super::selection::Ids::new();
        for g in historical.graphics.iter().filter(|g| includes(g)) {
            needed.extend(
                [&g.link, &g.preview, &g.embedded]
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            m.graphics.push(g.clone());
        }
        for r in historical
            .references
            .iter()
            .filter(|r| needed.contains(&r.id))
        {
            if m.references.iter().any(|a| a.id == r.id && a != r)
                && m.graphics.iter().any(|g| {
                    !includes(g)
                        && [&g.link, &g.preview, &g.embedded]
                            .into_iter()
                            .flatten()
                            .any(|id| id == &r.id)
                })
            {
                return Err(io::Error::other(
                    "다른 개체와 공유한 자산이 변경되었습니다. 문서 전체를 복원해 주세요.",
                ));
            }
            m.references.retain(|a| a.id != r.id);
            m.references.push(r.clone());
        }
        tree.assets.retain(|_, h| {
            historical
                .references
                .iter()
                .any(|r| needed.contains(&r.id) && r.sha256.as_deref() == Some(h.as_str()))
        });
        (m, current.saved_lines.clone(), current.report.clone())
    } else {
        (
            historical,
            parts.get(format::SAVED_LINES_PART).cloned(),
            parts.get(format::REPORT_PART).cloned(),
        )
    };
    manifest.saved.clone_from(&current.manifest.saved);
    manifest.engine.clone_from(&current.manifest.engine);
    super::copy::restore_assets(f, store, &tree, &mut manifest)?;
    if manifest == current.manifest && lines == current.saved_lines && report == current.report {
        return Ok(None);
    }
    let parent = crate::recovery::user_dir()?.join("history-preview");
    fs::create_dir_all(&parent)?;
    let tmp = parent.join(format!("{}.folio", folio_project::util::uuid_v4()));
    let file = fs::File::create_new(&tmp)?;
    let reader = (|| {
        let entries = format::folio_entries(&manifest, lines.as_deref(), report.as_deref())
            .map_err(io::Error::other)?
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_vec()))
            .collect();
        format::write_version(file, &entries).map_err(io::Error::other)?;
        folio_project::open::resolve_interactive_from(&f.opened.file, &tmp)
            .map(|o| o.reader)
            .map_err(io::Error::other)
    })();
    fs::remove_file(tmp)?;
    Ok(Some(RestoreSource {
        manifest,
        lines,
        report,
        data: reader?,
    }))
}

#[derive(Default, Clone)]
pub(crate) struct SourceHistory {
    active: Option<String>,
    sources: BTreeMap<String, Arc<RestoreSource>>,
    original: Option<Arc<(ReaderData, Option<Graphics>)>>,
}

impl SourceHistory {
    pub(crate) fn active(&self) -> Option<Arc<RestoreSource>> {
        self.sources.get(self.active.as_ref()?).cloned()
    }

    pub(crate) fn insert(&mut self, editor: &Editor, source: RestoreSource) -> Result<(), String> {
        let id = editor.part(MARKER).ok_or("복원 자료를 찾을 수 없습니다.")?;
        self.sources.insert(id.to_owned(), Arc::new(source));
        Ok(())
    }

    pub(crate) fn switch(
        &mut self,
        editor: &Editor,
        data: &mut ReaderData,
        graphics: &mut Option<Graphics>,
    ) -> Result<bool, String> {
        let next = editor.part(MARKER);
        if next == self.active.as_deref() {
            return Ok(false);
        }
        if let Some(id) = next {
            let s = self
                .sources
                .get(id)
                .ok_or("복원 자료를 찾을 수 없습니다.")?;
            if self.active.is_none() {
                self.original = Some(Arc::new((data.clone(), graphics.clone())));
            }
            *data = s.data.clone();
            *graphics = Some(Graphics {
                base: s.manifest.graphics.clone(),
                references: s.manifest.references.clone(),
                synced: s.manifest.graphics.clone(),
                part_of: None,
                labels: Default::default(),
                placed_sources: Default::default(),
            });
        } else if let Some(base) = &self.original {
            (*data, *graphics) = base.as_ref().clone();
        }
        self.active = next.map(str::to_owned);
        Ok(true)
    }
}
