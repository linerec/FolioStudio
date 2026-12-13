use super::*;

fn elements(text: &str, tag: &str) -> Result<Vec<String>, EditError> {
    let ix = scan(text)?;
    Ok((0..ix.nodes.len())
        .filter(|&i| ix.local(text, i) == tag)
        .map(|i| element(text, &ix, i))
        .collect())
}

// Replace one family in place, leaving unrelated and unknown elements intact.
fn replace_family(t: &mut String, tags: &[&str], replacement: &str) -> Result<(), EditError> {
    let ix = scan(t)?;
    let mut spans = Vec::new();
    for (i, n) in ix.nodes.iter().enumerate() {
        if tags.contains(&ix.local(t, i))
            && spans
                .last()
                .is_none_or(|r: &std::ops::Range<usize>| r.end <= n.start)
        {
            spans.push(n.start..n.end);
        }
    }
    if spans.is_empty() && replacement.is_empty() {
        return Ok(());
    }
    if spans.is_empty() && ix.nodes[0].empty {
        let root = &ix.nodes[0];
        let end = format!(">{replacement}</{}>", &t[root.name.clone()]);
        t.replace_range(root.open_end - 2..root.open_end, &end);
        return Ok(());
    }
    let at = spans.first().map_or(ix.nodes[0].close_start, |r| r.start);
    for r in spans.into_iter().rev() {
        t.replace_range(r, "");
    }
    t.insert_str(at, replacement);
    Ok(())
}

fn reset_refs(old: &[String], new: &[String], fallback: &str, refs: &mut BTreeMap<String, String>) {
    let retained: BTreeSet<_> = new.iter().map(|s| get(s, "Self")).collect();
    for s in old {
        let id = get(s, "Self");
        if !id.is_empty() && !retained.contains(&id) {
            refs.insert(id, fallback.into());
        }
    }
}

pub(super) fn apply(
    w: &mut Work<'_>,
    opt: &IssueOptions,
    defaults: &Parts,
    out: &mut IssueResult,
) -> Result<(), EditError> {
    let flags = &opt.include;
    let mut refs = BTreeMap::new();
    let styles = "Resources/Styles.xml";
    let mut t = w.text(styles)?.to_owned();
    for (key, kind, keep) in [
        ("paragraphStyles", "ParagraphStyle", flags.paragraph_styles),
        ("characterStyles", "CharacterStyle", flags.character_styles),
        ("objectStyles", "ObjectStyle", flags.object_styles),
        ("tableStyles", "TableStyle", flags.table_styles),
        ("cellStyles", "CellStyle", flags.cell_styles),
    ] {
        let old = elements(&t, kind)?;
        out.kept
            .insert(key.into(), if keep { old.len() } else { 0 });
        if !keep {
            let group = format!("Root{kind}Group");
            let new = elements(&defaults[styles], kind)?;
            reset_refs(
                &old,
                &new,
                &new.first()
                    .map(|s| get(s, "Self"))
                    .unwrap_or_else(|| "n".into()),
                &mut refs,
            );
            replace_family(
                &mut t,
                &[&group],
                &elements(&defaults[styles], &group)?.concat(),
            )?;
            out.cleared.insert(key.into(), old.len());
        }
    }
    rewrite(w, styles, t)?;
    let graphic = "Resources/Graphic.xml";
    let mut t = w.text(graphic)?.to_owned();
    let tags = [
        "Color",
        "Swatch",
        "Gradient",
        "Tint",
        "MixedInk",
        "MixedInkGroup",
        "ColorGroup",
    ];
    let mut total = 0;
    for tag in tags {
        let old = elements(&t, tag)?;
        total += old.len();
        if !flags.swatches {
            reset_refs(
                &old,
                &elements(&defaults[graphic], tag)?,
                "Swatch/None",
                &mut refs,
            );
        }
    }
    out.kept
        .insert("swatches".into(), if flags.swatches { total } else { 0 });
    if !flags.swatches {
        let fresh = &defaults[graphic];
        let ix = scan(fresh)?;
        let new = ix
            .children(0)
            .iter()
            .filter(|&&i| tags.contains(&ix.local(fresh, i)))
            .map(|&i| element(fresh, &ix, i))
            .collect::<String>();
        replace_family(&mut t, &tags, &new)?;
        rewrite(w, graphic, t)?;
        out.cleared.insert("swatches".into(), total);
    }
    let dm = "designmap.xml";
    let mut t = w.text(dm)?.to_owned();
    let layers = elements(&t, "Layer")?;
    out.kept
        .insert("layers".into(), if flags.layers { layers.len() } else { 0 });
    if !flags.layers {
        let mut layer = elements(&defaults[dm], "Layer")?.remove(0);
        if let Some(first) = layers.first() {
            set(&mut layer, "Self", &get(first, "Self"));
        }
        reset_refs(&layers, &[layer.clone()], &get(&layer, "Self"), &mut refs);
        replace_family(&mut t, &["Layer"], &layer)?;
        rewrite(w, dm, t.clone())?;
        out.cleared.insert("layers".into(), layers.len());
    }
    let variables = elements(&t, "TextVariable")?;
    out.kept.insert(
        "textVariables".into(),
        if flags.text_variables {
            variables.len()
        } else {
            0
        },
    );
    if !flags.text_variables {
        out.cleared.insert("textVariables".into(), variables.len());
    }
    let mut unused = opt.variables.clone();
    for var in variables {
        let id = get(&var, "Self");
        if !flags.text_variables {
            crate::ops::textvariables::delete(w, &id)?;
            continue;
        }
        let name = get(&var, "Name");
        if get(&var, "VariableType") == "CustomTextType"
            && let Some(value) = unused.remove(&name)
        {
            crate::ops::textvariables::edit(w, &id, None, &[("Contents".into(), value)].into())?;
        }
    }
    for name in unused.keys() {
        out.skipped
            .push(serde_json::json!({"name":name,"reason":"noRetainedCustomTextVariable"}));
    }
    if !refs.is_empty() {
        for part in w.parts_named("") {
            if !part.ends_with(".xml") {
                continue;
            }
            let t = w.text(&part)?;
            let ix = scan(t)?;
            let mut edits = Vec::new();
            for (i, n) in ix.nodes.iter().enumerate() {
                for attr in ix.attrs(t, i) {
                    let name = &t[attr.name.0..attr.name.1];
                    if matches!(name, "Self" | "Name" | "Contents" | "Value" | "Label") {
                        continue;
                    }
                    if let Some(v) = ix.value(t, i, name).and_then(|v| refs.get(&v)) {
                        edits.push((attr.value.0..attr.value.1, escape(v)));
                    }
                }
                if ix.attr(t, i, "type") == Some("object")
                    && let Some(v) = refs.get(&crate::xml::unescape(&t[n.open_end..n.close_start]))
                {
                    edits.push((n.open_end..n.close_start, escape(v)));
                }
            }
            if !edits.is_empty() {
                w.splice(&part, edits)?;
            }
        }
    }
    out.kept
        .insert("settings".into(), usize::from(flags.settings));
    if !flags.settings {
        out.cleared.insert("settings".into(), 1);
        let prefs = "Resources/Preferences.xml";
        let default = &defaults[prefs];
        let mut dp = elements(default, "DocumentPreference")?.remove(0);
        let width = get(&dp, "PageWidth")
            .parse()
            .map_err(|_| EditError::new("invalid", "default width"))?;
        let height = get(&dp, "PageHeight")
            .parse()
            .map_err(|_| EditError::new("invalid", "default height"))?;
        super::super::run(w, &Command::DocumentSetup { width, height })?;
        let mut b = Book::read(w)?;
        set(&mut dp, "PagesPerDocument", &b.order().len().to_string());
        replace_family(&mut b.prefs, &["DocumentPreference"], &dp)?;
        let margin = elements(default, "MarginPreference")?.remove(0);
        replace_family(&mut b.prefs, &["MarginPreference"], &margin)?;
        let pagepart = defaults
            .keys()
            .find(|s| s.starts_with("Spreads/"))
            .ok_or_else(|| EditError::new("invalid", "default page missing"))?;
        let margin = elements(&defaults[pagepart], "MarginPreference")?.remove(0);
        for spread in b.spreads.iter_mut().chain(&mut b.masters) {
            for p in &mut spread.pages {
                replace_family(&mut p.xml, &["MarginPreference"], &margin)?;
            }
        }
        for master in &b.masters {
            rewrite(w, &master.part, master.output()?)?;
        }
        b.shuffle_and_position(w)?;
        b.write(w)?;
    }
    Ok(())
}
