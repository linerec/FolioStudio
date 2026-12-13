use folio_model::{Note, Paragraph, Story, Table, TableCell, TextRun};

fn run(text: &str) -> TextRun {
    TextRun { text: text.into(), ..Default::default() }
}

fn paragraph(runs: Vec<TextRun>) -> Paragraph {
    Paragraph { runs, ..Default::default() }
}

fn note(text: &str) -> Option<Box<Note>> {
    Some(Box::new(Note { paragraphs: vec![paragraph(vec![run(text)])], ..Default::default() }))
}

fn nested_story() -> Story {
    let cell = |run| TableCell { paragraphs: vec![paragraph(vec![run])], ..Default::default() };
    let table = Table {
        cells: vec![cell(TextRun { note: note("inner note"), ..run("first cell") }), cell(run("second cell"))],
        ..Default::default()
    };
    let parent = TextRun { tables: vec![table], note: note("outer note"), ..run("parent") };
    Story {
        paragraphs: vec![paragraph(vec![parent, run("sibling")]), Paragraph::default(), paragraph(vec![run("next")])],
        ..Default::default()
    }
}

#[test]
fn nested_runs_keep_document_order() {
    let story = nested_story();
    let expected = ["parent", "first cell", "inner note", "second cell", "outer note", "sibling", "next"];
    let collected = story.all_runs();
    assert_eq!(collected.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), expected);

    let mut visited = Vec::new();
    story.for_each_run(&mut |r| visited.push(r));
    assert_eq!(visited, collected);

    let mut appended = vec![collected[6]];
    story.paragraphs[0].collect_runs(&mut appended);
    assert_eq!(appended[0].text, "next");
    assert_eq!(&appended[1..], &collected[..6]);
}

#[test]
fn search_visits_runs_in_order_until_the_first_match() {
    let story = nested_story();
    for (target, visited_count, found) in [
        ("parent", 1, true), ("inner note", 3, true), ("outer note", 5, true),
        ("next", 7, true), ("missing", 7, false),
    ] {
        let mut visits = 0;
        let matched = story.any_run(|run| {
            visits += 1;
            run.text == target
        });
        assert_eq!((visits, matched), (visited_count, found), "{target}");
    }
}
