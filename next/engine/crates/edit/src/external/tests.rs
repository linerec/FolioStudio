use super::*;
const PART: &str = "Stories/Story_s.xml";

fn edit(ed: &mut Editor, i: usize, from: &str, to: &str, local: bool) {
    let prefix = format!("<c{i}>");
    let at = ed.part(PART).unwrap().find(&prefix).unwrap() + prefix.len();
    let change = ExternalChange::Text { part: PART.into(), at, removed: from.into(), inserted: to.into() };
    if local {
        let splice = Splice::from(change);
        ed.resplice(&splice);
        let step = Txn { stamp: ed.part_tick, label: i.to_string(), commands: vec![], splices: vec![splice],
                         recompose: vec![], previous_lines: None, text_before: Default::default(), text_after: Default::default() };
        ed.finish(&step);
        ed.undo.push(step);
        ed.redo.clear();
    } else {
        ed.apply_external("peer", vec![change]).unwrap();
    }
}

fn xml(cells: &[String]) -> String {
    cells.iter().enumerate().map(|(i,s)| format!("<c{i}>{s}</c{i}>")).collect()
}

#[test]
fn mixed_history_matches_independent_cell_model() {
    let mut seed = 0x516c6541u32;
    let mut draw = || { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed };
    for disjoint in [true, false] {
        let mut cells = vec!["가".to_owned(); 12];
        let mut peer_only = cells.clone();
        let mut editor = Editor::new(BTreeMap::from([(PART.into(), xml(&cells))]));
        let mut undo: Vec<(usize, String, String)> = vec![];
        let mut redo = undo.clone();
        for n in 0..1000 {
            let choice = draw() % 5;
            if choice < 2 {
                let (src, dst) = if choice == 0 { (&mut undo, &mut redo) } else { (&mut redo, &mut undo) };
                let did = if choice == 0 { editor.undo() } else { editor.redo() };
                assert_eq!(did.is_some(), !src.is_empty());
                if let Some(step) = src.pop() {
                    cells[step.0] = if choice == 0 { step.1.clone() } else { step.2.clone() };
                    dst.push(step);
                }
            } else {
                let local = choice > 2;
                let i = if disjoint { (draw() % 6) as usize + if local { 0 } else { 6 } } else { (draw() % 12) as usize };
                let new = format!("{n}{}", "나".repeat((draw() % 8) as usize));
                edit(&mut editor, i, &cells[i], &new, local);
                if local {
                    undo.push((i, cells[i].clone(), new.clone()));
                    redo.clear();
                } else {
                    for stack in [&mut undo, &mut redo] {
                        if let Some(pos) = stack.iter().rposition(|step| step.0 == i) { stack.drain(..=pos); }
                    }
                    peer_only[i] = new.clone();
                }
                cells[i] = new;
            }
            assert_eq!(editor.part(PART), Some(xml(&cells).as_str()));
            assert_eq!((editor.undo.len(), editor.redo.len()), (undo.len(), redo.len()));
        }
        if disjoint {
            while editor.undo().is_some() {}
            assert_eq!(editor.part(PART), Some(xml(&peer_only).as_str()));
        }
    }
}

#[test]
fn whole_part_barrier_and_failed_batch_are_atomic() {
    let mut ed = Editor::new(BTreeMap::from([(PART.into(), "<c0>한</c0>".into())]));
    edit(&mut ed, 0, "한", "글", true);
    let before = ed.part(PART).unwrap().to_owned();
    let point = ed.checkpoint();
    let remove = ExternalChange::Part { part: PART.into(), before: Some(before.clone()), after: None };
    let invalid = ExternalChange::Text { part: PART.into(), at: 5, removed: "".into(), inserted: "x".into() };
    for batch in [vec![invalid.clone()], vec![remove.clone(), invalid]] {
        assert!(ed.apply_external("", batch).is_err());
        assert_eq!(ed.part(PART), Some(before.as_str()));
        assert!(ed.steps_since(&point).is_ok());
    }
    let out = ed.apply_external("", vec![remove]).unwrap();
    assert_eq!(out.parts, [PART]);
    assert!(ed.steps_since(&point).is_err());
    assert_eq!(ed.history_boundary().undo, 1);
    assert!(ed.undo().is_none());
}
