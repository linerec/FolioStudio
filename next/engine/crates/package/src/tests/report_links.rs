use super::*;
use serde_json::json;

fn place_on(f: &mut Fixture, owner: &str, page: usize, ppi: f64) {
    let frame = format!("frame-{owner}");
    f.locations.insert(frame.clone(), folio_preflight::Location { page, bounds: [0.0; 4] });
    f.preflight.images.insert(owner.into(), folio_preflight::ImageFact { frame, page: Some(page), ppi: [ppi; 2] });
}

#[test]
fn renamed_file_reports_every_placement_even_when_the_copy_fails() {
    let mut f = fixture("link-report-files");
    f.doc.spreads[0].pages[0].name = "iv".into();
    let source = f.base.join("b").join("photo.jpg");
    let same = f.base.join("c").join("PHOTO.jpg");
    f.links.links.push(entry("repeat", "file:/Volumes/x/b/photo.jpg", found(&source), false));
    place_on(&mut f, "g2", 1, 300.0);
    place_on(&mut f, "g3", 0, 300.0);
    place_on(&mut f, "repeat", 0, 300.0);

    let inp = f.inputs();
    let options = opts();
    let plan = plan(&inp, &options, true).unwrap();
    std::fs::remove_file(&source).unwrap();
    let dest = f.out.join("pkg");
    let out = run(&plan, &inp, &options, &dest, None, &quiet, &AtomicBool::new(false)).unwrap();
    let links = &out.report["links"];
    let path = "Links/photo (2).jpg";
    assert_eq!(links["files"][1], json!({
        "path": path, "originalName": "photo.jpg", "renamed": true, "source": source,
        "sameAs": [same], "bytes": 5000, "placements": 3, "pages": ["iv", "2"], "copied": false
    }));
    assert_eq!(links["renamed"], json!([{
        "originalName": "photo.jpg", "packaged": path, "source": source, "pages": ["iv", "2"]
    }]));
    assert_eq!(links["failed"][0]["dest"], path);
    assert_eq!(links["summary"], json!({
        "placed": 9, "files": 3, "copied": 2, "found": 6, "modified": 0, "missing": 1,
        "ambiguous": 1, "embedded": 1, "renamed": 1, "sameContent": 1, "failed": 1,
        "bytes": 10013, "collected": true
    }));
}

#[test]
fn grouped_rows_follow_page_then_name_and_recorded_path() {
    let mut f = fixture("link-report-groups");
    f.links.links.clear();
    for (owner, recorded, page, ppi) in [
        ("no-page", "a.tif", None, 0.0),
        ("later", "b.tif", Some(1), 180.0),
        ("other", "other/twin.tif", Some(0), 150.0),
        ("early-z", "z.tif", Some(0), 300.0),
        ("first", "art/twin.tif", Some(1), 120.16),
        ("second", "art/twin.tif", Some(0), 300.0),
        ("third", "art/twin.tif", Some(0), 300.0),
        ("unplaced", "art/twin.tif", None, 0.0),
    ] {
        let candidates = vec![PathBuf::from(owner), PathBuf::from("alternate")];
        f.links.links.push(entry(owner, &format!("file:/{recorded}"), Some(LinkStatus::Ambiguous(candidates)), false));
        if let Some(page) = page {
            place_on(&mut f, owner, page, ppi);
        }
    }
    let inp = f.inputs();
    let options = opts();
    let plan = plan(&inp, &options, true).unwrap();
    let out = run(&plan, &inp, &options, &f.out.join("pkg"), None, &quiet, &AtomicBool::new(false)).unwrap();
    let groups = out.report["links"]["ambiguous"].as_array().unwrap();
    let paths: Vec<_> = groups.iter().map(|row| row["recorded"].as_str().unwrap()).collect();
    assert_eq!(paths, ["file:/art/twin.tif", "file:/other/twin.tif", "file:/z.tif", "file:/b.tif", "file:/a.tif"]);
    assert_eq!(groups[0], json!({
        "name": "twin.tif", "recorded": "file:/art/twin.tif", "pages": ["1", "2"], "packaged": null,
        "placements": 4, "source": null, "ppi": 120.2, "space": null, "candidates": ["first", "alternate"], "how": null
    }));
    assert_eq!(groups.last().unwrap()["pages"], json!([]));
    let low_resolution = out.report["links"]["lowResolution"].as_array().unwrap();
    let twin = low_resolution.iter().find(|row| row["recorded"] == "file:/art/twin.tif").unwrap();
    assert_eq!(twin["placements"], 1);
    assert_eq!(twin["pages"], json!(["2"]));
}
