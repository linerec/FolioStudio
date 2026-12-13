use folio_edit::{
    Command, Editor, ExternalChange,
    object_index::{ObjectIndex, ObjectKind},
};
use folio_project::hash::sha256_bytes;
use std::{
    path::PathBuf,
    time::Instant,
};

#[test]
#[ignore = "requires the generated 67 MB magazine"]
fn large_sample() {
    let file = PathBuf::from(std::env::var_os("FOLIO_COLLAB_BENCHMARK").unwrap());
    let parts = folio_idml::read_editor_parts(&file).unwrap();
    let mut samples = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    let mut counts = (0, 0);
    for _ in 0..5 {
        let mut ed = Editor::new(parts.clone());
        let start = Instant::now();
        let mut index = ObjectIndex::new(&ed, sha256_bytes).unwrap();
        samples[0].push(start.elapsed());
        counts = (
            index.entries().count(),
            index
                .entries()
                .filter(|r| r.kind == ObjectKind::Story)
                .count(),
        );
        let item = index
            .entries()
            .find(|r| r.kind == ObjectKind::PageItem)
            .unwrap()
            .id
            .clone();
        let stories: Vec<_> = index
            .entries()
            .filter(|r| r.kind == ObjectKind::Story)
            .take(10)
            .map(|r| r.part.clone())
            .collect();
        assert_eq!(stories.len(), 10);
        let mut changes = Vec::new();
        for part in stories {
            let at = ed.part(&part).unwrap().find("</Content>").unwrap();
            let edit = ExternalChange::Text {
                part,
                at,
                removed: String::new(),
                inserted: "A".into(),
            };
            changes.push(edit);
        }
        let start = Instant::now();
        let outcome = ed.apply_external("remote", changes).unwrap();
        samples[1].push(start.elapsed());
        index.refresh(&ed, &outcome).unwrap();
        samples[3].push(start.elapsed());
        let out = ed
            .apply(
                "label",
                &[Command::SetLabel {
                    id: item,
                    key: "bench".into(),
                    value: "1".into(),
                }],
            )
            .unwrap();
        assert_eq!(out.parts.len(), 1);
        let start = Instant::now();
        index.refresh(&ed, &out).unwrap();
        samples[2].push(start.elapsed());
    }
    println!(
        "bytes={} units={} stories={}",
        file.metadata().unwrap().len(),
        counts.0,
        counts.1
    );
    for (name, runs) in ["index", "ten_external", "refresh_spread", "ten_with_index"]
        .iter()
        .zip(&mut samples)
    {
        runs.sort();
        println!(
            "{name} median={:?} min={:?} max={:?}",
            runs[2], runs[0], runs[4]
        );
    }
}
