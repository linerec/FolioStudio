//! Font collection, substitution and embedding details.

use super::{number, string};
use serde_json::Value;
use std::fmt::Write as _;

pub(super) fn write(out: &mut String, fonts: &Value) {
    let font_summary = &fonts["summary"];
    let _ = writeln!(
        out,
        "[글꼴] 쓰인 글꼴 {}개 — 복사 {} · 복사하지 않음 {} · 없음 {} · 대체됨 {}{}",
        number(&font_summary["used"]),
        number(&font_summary["copied"]),
        number(&font_summary["notCopied"]),
        number(&font_summary["missing"]),
        number(&font_summary["substituted"]),
        if number(&font_summary["notSelected"]) > 0 {
            format!(" · 고르지 않아 넣지 않음 {}", number(&font_summary["notSelected"]))
        } else {
            String::new()
        }
    );
    let rows = fonts["rows"].as_array().cloned().unwrap_or_default();
    let section = |out: &mut String, title: &str, status: &str, detail: &dyn Fn(&Value) -> String| {
        let list: Vec<&Value> = rows.iter().filter(|x| x["status"] == status).collect();
        if list.is_empty() {
            return;
        }
        let _ = writeln!(out, "{title} {}개:", list.len());
        for x in list {
            let _ = writeln!(out, "  {} {} — {}", string(&x["family"]), string(&x["style"]), detail(x));
        }
    };
    section(out, "복사한 글꼴(Document fonts 폴더)", "copied", &|x| {
        string(&x["file"]).trim_start_matches("Document fonts/").to_string()
    });
    section(out, "복사하지 않은 글꼴", "notCopied", &|x| {
        format!("{} [{}]", string(&x["reason"]), string(&x["file"]))
    });
    section(
        out,
        "없는 글꼴(이 컴퓨터에 없음 — Folio는 대체 글꼴로 그림)",
        "missing",
        &|x| format!("대체: {}", string(&x["substitute"])),
    );
    section(
        out,
        "대체된 글꼴(같은 글꼴의 다른 굵기·스타일로 그림)",
        "substituted",
        &|x| format!("대체: {}", string(&x["substitute"])),
    );
    section(out, "넣지 않은 글꼴(글꼴 복사를 고르지 않음)", "notSelected", &|x| {
        string(&x["file"]).to_string()
    });
    let placed = fonts["placedNotEmbedded"].as_array().cloned().unwrap_or_default();
    if !placed.is_empty() {
        let _ = writeln!(
            out,
            "배치한 PDF·EPS 안에 포함되지 않은 글꼴 {}개 (복사하지 않음 — 그 파일을 만든 쪽에서 글꼴을 포함해야 함):",
            placed.len()
        );
        for p in &placed {
            let _ = writeln!(out, "  {} ({}) — {}", string(&p["font"]), string(&p["kind"]), string(&p["link"]));
        }
    }
    out.push('\n');
}
