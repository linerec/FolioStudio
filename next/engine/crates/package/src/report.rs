//! The package reports: `package-report.json` holds the facts; `Instructions.txt` is the
//! same facts written for a print-house operator (Korean, UTF-8 with BOM, CRLF), rendered
//! from the JSON so the two can never disagree.

use crate::{Failure, Inputs, Options, PdfOutcome, Plan, Timings, Written};
use folio_preflight::Severity;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

mod instructions;
mod links;
pub use instructions::{text, text_file_bytes};

const SEVERITY: [&str; 3] = ["error", "warning", "info"];

#[cfg(test)]
mod tests;

pub struct Facts<'a> {
    pub plan: &'a Plan,
    pub inp: &'a Inputs<'a>,
    pub opts: &'a Options,
    pub dest: &'a Path,
    pub written: &'a [Written],
    pub failures: &'a [Failure],
    pub copied_links: &'a [bool],
    pub copied_fonts: &'a [bool],
    pub pdf: Option<&'a Result<PdfOutcome, String>>,
    pub document_sha256: Option<&'a str>,
    pub created: crate::time::Stamp,
    pub timings: &'a Timings,
}

fn mm(pt: f64) -> f64 {
    (pt * 25.4 / 72.0 * 10.0).round() / 10.0
}

/// Page names of document page indexes, in page order, de-duplicated.
fn page_list(indexes: &[usize], names: &HashMap<usize, String>) -> Vec<String> {
    let mut v: Vec<usize> = indexes.to_vec();
    v.sort_unstable();
    v.dedup();
    v.iter().map(|i| names.get(i).cloned().unwrap_or_else(|| (i + 1).to_string())).collect()
}

pub fn json(f: &Facts) -> Value {
    let (plan, inp, doc) = (f.plan, f.inp, f.inp.doc);
    let names = crate::page_names(doc);

    // document
    let mut sizes: Vec<(f64, f64, Vec<usize>)> = Vec::new();
    let mut pages: Vec<(usize, f64, f64)> =
        doc.spreads.iter().flat_map(|s| s.pages.iter()).map(|p| (p.index, p.transform.apply_rect(&p.bounds))).map(|(i, r)| (i, r.width(), r.height())).collect();
    pages.sort_by_key(|p| p.0);
    for (i, w, h) in &pages {
        match sizes.iter_mut().find(|s| (s.0 - mm(*w)).abs() < 0.05 && (s.1 - mm(*h)).abs() < 0.05) {
            Some(s) => s.2.push(*i),
            None => sizes.push((mm(*w), mm(*h), vec![*i])),
        }
    }
    let b = doc.print.bleed;
    let sl = doc.print.slug;
    let profile = |p: &Option<crate::Profile>| {
        p.as_ref().map(|p| json!({"name": p.name, "status": p.status, "file": p.file.as_ref().map(|f| f.display().to_string())}))
    };
    let document = json!({
        "name": plan.document.dest,
        "source": plan.document.source.display().to_string(),
        "bytes": plan.document.bytes,
        "sha256": f.document_sha256,
        "pages": pages.len(),
        "pageSizes": sizes.iter().map(|(w, h, p)| json!({"widthMm": w, "heightMm": h, "count": p.len(), "pages": page_list(p, &names)})).collect::<Vec<_>>(),
        "facingPages": doc.print.facing_pages,
        "bleedMm": {"top": mm(b[0]), "bottom": mm(b[1]), "inside": mm(b[2]), "outside": mm(b[3])},
        "slugMm": {"top": mm(sl[0]), "bottom": mm(sl[1]), "inside": mm(sl[2]), "outside": mm(sl[3])},
        "profiles": {"cmyk": profile(&inp.profiles.cmyk), "rgb": profile(&inp.profiles.rgb),
                     "documentCmyk": doc.print.cmyk_profile, "documentRgb": doc.print.rgb_profile},
        "stories": doc.stories.len(),
        "oversetStories": inp.layout.overset.len(),
    });

    // inks
    let process: Vec<Value> = inp.inks.plates.iter().filter(|p| !p.spot).map(|p| json!({"name": p.name, "pages": p.pages.len()})).collect();
    let spots: Vec<Value> = inp
        .inks
        .plates
        .iter()
        .filter(|p| p.spot)
        .map(|p| json!({"name": p.name, "inkType": p.ink_type, "pages": page_list(&p.pages, &names), "aliases": p.aliases}))
        .collect();
    let manager: Vec<Value> = doc
        .print
        .inks
        .iter()
        .map(|i| json!({"name": i.name, "process": i.process, "convertToProcess": i.convert_to_process, "alias": i.alias, "print": i.print, "inkType": i.ink_type}))
        .collect();
    let inks = json!({"process": process, "spots": spots, "convertedToProcess": inp.inks.converted, "inkManager": manager, "overprintBlack": doc.print.overprint_black});

    // fonts
    let count = |s: &str| plan.font_rows.iter().filter(|r| r.status == s).count();
    let font_files: Vec<Value> = plan
        .fonts
        .iter()
        .zip(f.copied_fonts)
        .map(|(ff, &ok)| json!({"path": ff.copy.dest, "source": ff.copy.source.display().to_string(), "bytes": ff.copy.bytes, "faces": ff.faces, "origin": ff.origin, "copied": ok}))
        .collect();
    let fonts = json!({
        "summary": {"used": plan.font_rows.len(), "copied": count("copied"), "notCopied": count("notCopied"), "notSelected": count("notSelected"),
                    "missing": count("missing"), "substituted": count("substituted"), "files": plan.fonts.len(),
                    "cjkFontsCopied": f.opts.cjk_fonts},
        "rows": plan.font_rows,
        "files": font_files,
        "placedNotEmbedded": plan.placed_fonts,
    });

    let links = links::json(f, &names);

    // preflight
    let order: HashMap<&str, usize> = folio_preflight::rules::ALL.iter().enumerate().map(|(i, r)| (*r, i)).collect();
    let mut by_rule: BTreeMap<&str, [usize; 3]> = BTreeMap::new();
    for x in &inp.preflight.findings {
        let c = by_rule.entry(x.rule.as_str()).or_default();
        c[match x.severity {
            Severity::Error => 0,
            Severity::Warning => 1,
            Severity::Info => 2,
        }] += 1;
    }
    let mut rules: Vec<(&str, [usize; 3])> = by_rule.into_iter().collect();
    let worst = |c: &[usize; 3]| c.iter().position(|&n| n > 0).unwrap_or(2);
    rules.sort_by_key(|(r, c)| (worst(c), order.get(r).copied().unwrap_or(usize::MAX)));
    let s = &inp.preflight.summary;
    let preflight = json!({
        "errors": s.errors, "warnings": s.warnings, "infos": s.infos,
        "rules": rules.iter().map(|(r, c)| json!({"rule": r, "title": folio_preflight::rules::title(r).unwrap_or(r),
                                                    "severity": SEVERITY[worst(c)],
                                                    "errors": c[0], "warnings": c[1], "infos": c[2]})).collect::<Vec<_>>(),
        "pagesWithErrors": page_list(&s.pages_with_errors, &names),
        "limitations": inp.preflight.limitations,
    });

    let pdf = match f.pdf {
        Some(Ok(p)) => json!({"file": plan.pdf_name, "bytes": p.bytes, "pages": p.pages, "standard": p.standard, "preset": p.preset, "flatten": p.flatten, "outputIntent": p.output_intent,
                              "fontsEmbedded": p.fonts_embedded, "fontsSubstituted": p.fonts_substituted, "warnings": p.warnings, "ms": p.ms.round(),
                              "settings": f.opts.pdf_settings}),
        Some(Err(e)) => json!({"file": Value::Null, "error": e, "settings": f.opts.pdf_settings}),
        None => Value::Null,
    };

    let package_bytes: u64 = f.written.iter().map(|w| w.bytes).sum();
    // the two reports are in the folder too (their sizes are not known while writing them)
    let mut files: Vec<Value> = f.written.iter().map(|w| json!(w)).collect();
    for name in [crate::INSTRUCTIONS, crate::REPORT_JSON] {
        files.push(json!({"path": name, "bytes": Value::Null, "sha256": Value::Null}));
    }
    let ins = &f.opts.instructions;
    json!({
        "format": "folio-package-report",
        "version": 1,
        "created": f.created.iso,
        "createdText": f.created.text,
        "folio": {"app": f.opts.app_version, "engine": f.opts.engine_version},
        "instructions": {"contact": ins.contact, "company": ins.company, "phone": ins.phone, "email": ins.email, "notes": ins.notes},
        "options": {"links": f.opts.links, "fonts": f.opts.fonts, "pdf": f.opts.pdf, "cjkFonts": f.opts.cjk_fonts, "copy": f.opts.copy, "jobs": f.opts.jobs},
        "document": document,
        "inks": inks,
        "fonts": fonts,
        "links": links,
        "preflight": preflight,
        "pdf": pdf,
        "package": {"folder": f.dest.display().to_string(), "files": files, "fileCount": files.len(), "bytes": package_bytes,
                    "verify": match f.opts.copy {
                        crate::CopyMethod::Os => "size + unchanged source; SHA-256 of the document copy",
                        crate::CopyMethod::Stream => "size + unchanged source; SHA-256 of every copied file",
                    },
                    "reports": [crate::INSTRUCTIONS, crate::REPORT_JSON]},
        "timings": f.timings,
    })
}
