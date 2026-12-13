use super::{dispatch, document_fields};
use crate::{FontStore, Fonts, Profiles, Session};
use serde_json::json;
use std::sync::Arc;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../oracle/fixtures/basic.idml"
);

fn open_document(editable: bool) -> (Session, Arc<Profiles>) {
    let profiles = Arc::new(Profiles {
        startup: Default::default(),
        index: Arc::new(folio_color::ProfileIndex::default()).into(),
    });
    let fonts = Fonts {
        startup: Default::default(),
        spare: Some(FontStore::empty()).into(),
    };
    let session = crate::load_session(FIXTURE, editable, &fonts, &profiles, &|_, _| {}).unwrap();
    (session, profiles)
}

#[test]
fn editable_document_fields_and_caption_queries_agree() {
    let (session, profiles) = open_document(true);
    let query = |request| dispatch(&request, Some(&session), &profiles).unwrap();

    let styles = json!([{"id": "ParagraphStyle/$ID/NormalParagraphStyle"}, {"id": "unused"}]);
    let mut info = json!({"paragraphStyles": styles});
    document_fields(&session, &mut info);
    assert_eq!(info["paragraphStyles"][0]["used"], true);
    assert_eq!(info["paragraphStyles"][1]["used"], false);
    assert!(info["captionSetup"].is_object());
    assert_eq!(
        query(json!({"cmd": "captionSetup"})),
        json!({"ok": true, "setup": info["captionSetup"]})
    );
    assert_eq!(
        query(json!({"cmd": "captionRange"})),
        json!({"ok": false, "error": "story required"})
    );
    assert_eq!(
        query(json!({"cmd": "captionRange", "story": "u118", "start": 0, "end": 0})),
        json!({"ok": true, "live": false})
    );
}

#[test]
fn read_only_document_exposes_model_fields_and_conditions() {
    let (session, profiles) = open_document(false);
    let styles = json!([{"id": "unused"}]);
    let mut readonly = json!({"paragraphStyles": styles});
    document_fields(&session, &mut readonly);
    assert_eq!(
        readonly,
        json!({
            "paragraphStyles": styles, "strokeStyles": session.doc.stroke_styles,
            "preflightProfiles": session.doc.preflight_profiles, "preflightSettings": session.doc.preflight_settings,
            "mixedInkGroups": session.doc.print.mixed_ink_groups, "tocStyles": session.doc.toc_styles,
            "hyperlinks": session.doc.hyperlinks, "tocStories": session.doc.toc_stories,
        })
    );
    assert_eq!(
        dispatch(&json!({"cmd": "conditions"}), Some(&session), &profiles).unwrap(),
        json!({
            "ok": true, "conditions": session.doc.conditions, "indicators": "SHOW_INDICATORS",
            "colors": &folio_model::UI_COLORS[..], "sets": [], "activeSet": "n", "usage": {},
        })
    );
}

#[test]
fn document_access_errors_preserve_query_validation_order() {
    let (session, profiles) = open_document(false);
    let query =
        |request, session: Option<&Session>| dispatch(&request, session, &profiles).unwrap();
    let error = |text: &str| json!({"ok": false, "error": text});
    assert_eq!(
        query(json!({"cmd": "conditions"}), None),
        error("no document open")
    );
    for access in [None, Some(&session)] {
        for cmd in [
            "convertToProfilePlan",
            "captionSetup",
            "numberingLists",
            "captionRange",
            "crossReferenceTargets",
            "textPathItems",
            "anchoredObject",
            "anchoredDefaults",
            "textPathOptions",
            "opticalMargin",
            "layoutAdjustSettings",
        ] {
            assert_eq!(
                query(json!({"cmd": cmd}), access),
                error("no document open"),
                "{cmd}"
            );
        }
        assert_eq!(
            query(json!({"cmd": "swatchUsage"}), access),
            error("no document open for editing")
        );
        assert_eq!(
            query(json!({"cmd": "stylesFile"}), access),
            error("파일 경로가 없습니다")
        );
        assert_eq!(
            query(json!({"cmd": "stylesFile", "path": FIXTURE}), access),
            error("no document open for editing")
        );
    }
}

#[test]
fn registered_query_recovers_a_poisoned_read_lock() {
    let (session, profiles) = open_document(true);
    let edit = session.edit.as_ref().unwrap().clone();
    let worker = std::thread::spawn(move || {
        let _guard = edit.lock().unwrap();
        panic!("interrupted edit");
    });
    assert!(worker.join().is_err());
    assert_eq!(dispatch(&json!({"cmd": "captionSetup"}), Some(&session), &profiles).unwrap()["ok"], true);
}

#[test]
fn interrupted_edit_restores_the_document_and_accepts_the_next_edit() {
    let (session, profiles) = open_document(true);
    let shared = session.edit.as_ref().unwrap();
    let caption = json!({"op":"setCaptionSetup", "props":{"position":"above","offset":5}});
    let query = || dispatch(&json!({"cmd":"captionSetup"}), Some(&session), &profiles).unwrap();
    let before = query();
    {
        let mut state = crate::edit::lock_for_change(shared).unwrap();
        let parts = state.editor.parts().clone();
        let version = state.editor.version();
        let command = serde_json::from_value(caption.clone()).unwrap();
        let mut changed = false;
        let error = crate::edit::protect_edit(&mut state, |state| {
            state.editor.apply("caption", &[command]).unwrap();
            changed = state.editor.parts() != &parts;
            panic!("interrupted after changing the document");
        }).unwrap_err();
        assert!(changed);
        assert_eq!(error["code"], "editPanicked");
        assert_eq!(state.editor.version(), version);
        assert_eq!(state.editor.parts(), &parts);
        assert!(state.editor.undo().is_none());
    }
    assert_eq!(query(), before);
    let req = json!({"cmd":"edit","commands":[caption]});
    let (next, reply) = crate::edit::run(&req, &session).unwrap();
    assert_eq!(reply["ok"], true);
    assert_ne!(dispatch(&json!({"cmd":"captionSetup"}), next.as_ref(), &profiles).unwrap(), before);
}
