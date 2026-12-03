//! Render the print-house copy of the package report from its JSON facts.

use serde_json::Value;
use std::fmt::Write as _;

mod document;
mod fonts;
mod links;
mod pdf;

pub fn text(report: &Value) -> String {
    let mut out = String::new();
    write_header(&mut out, report);
    write_instructions(&mut out, &report["instructions"]);
    write_alerts(&mut out, report);
    document::write(&mut out, &report["document"]);
    document::write_inks(&mut out, &report["inks"]);
    fonts::write(&mut out, &report["fonts"]);
    links::write(&mut out, &report["links"]);
    write_preflight(&mut out, &report["preflight"]);
    pdf::write(&mut out, &report["pdf"]);
    write_contents(&mut out, &report["package"]);
    links::write_files(&mut out, &report["links"]["files"]);
    let _ = writeln!(out, "이 보고서와 같은 내용이 package-report.json에 있습니다(기계용).");
    out
}

fn write_header(out: &mut String, r: &Value) {
    let _ = writeln!(out, "Folio Studio 패키지 보고서");
    let _ = writeln!(out, "==========================");
    let _ = writeln!(out, "문서: {}", string(&r["document"]["name"]));
    let _ = writeln!(out, "만든 때: {}", string(&r["createdText"]));
    let _ = writeln!(
        out,
        "만든 프로그램: Folio Studio {} (엔진 {})",
        string(&r["folio"]["app"]),
        string(&r["folio"]["engine"])
    );
    out.push('\n');
}

fn write_instructions(out: &mut String, instructions: &Value) {
    let _ = writeln!(out, "[인쇄 지시 사항]");
    for (k, label) in [("contact", "담당자"), ("company", "회사"), ("phone", "전화"), ("email", "전자우편")] {
        let _ = writeln!(
            out,
            "{label}: {}",
            if string(&instructions[k]).is_empty() { "-" } else { string(&instructions[k]) }
        );
    }
    if string(&instructions["notes"]).trim().is_empty() {
        let _ = writeln!(out, "메모: -");
    } else {
        let _ = writeln!(out, "메모:");
        for l in string(&instructions["notes"]).lines() {
            let _ = writeln!(out, "  {l}");
        }
    }
    out.push('\n');
}

fn write_alerts(out: &mut String, r: &Value) {
    let links = &r["links"];
    let link_summary = &links["summary"];
    let font_summary = &r["fonts"]["summary"];
    let preflight = &r["preflight"];
    let pdf = &r["pdf"];
    let _ = writeln!(out, "[먼저 확인할 것]");
    let mut alerts = Vec::new();
    if number(&link_summary["missing"]) + number(&link_summary["ambiguous"]) > 0 {
        let files = |k: &str| links[k].as_array().map_or(0, Vec::len);
        alerts.push(format!(
            "없는 링크 파일 {}개(배치 {}곳){} — 패키지에 들어 있지 않습니다. 원본 파일을 따로 받아야 합니다(아래 [링크]).",
            files("missing"),
            number(&link_summary["missing"]),
            if number(&link_summary["ambiguous"]) > 0 {
                format!(
                    ", 후보가 여러 개라 고르지 않은 링크 파일 {}개(배치 {}곳)",
                    files("ambiguous"),
                    number(&link_summary["ambiguous"])
                )
            } else {
                String::new()
            }
        ));
    }
    if number(&link_summary["failed"]) > 0 {
        alerts.push(format!("복사하지 못한 링크 {}개 (원본을 읽을 수 없음).", number(&link_summary["failed"])));
    }
    if number(&link_summary["renamed"]) > 0 {
        alerts.push(format!(
            "이름이 겹쳐 이름을 바꿔 넣은 링크 {}개 — InDesign에서 해당 링크를 Links 폴더의 새 이름 파일로 다시 연결하세요.",
            number(&link_summary["renamed"])
        ));
    }
    if number(&link_summary["modified"]) > 0 {
        alerts.push(format!(
            "수정된 링크 {}곳 — 문서에 기록된 뒤 파일이 바뀌었습니다. 패키지에는 지금 파일이 들어 있습니다.",
            number(&link_summary["modified"])
        ));
    }
    if number(&font_summary["missing"]) + number(&font_summary["substituted"]) > 0 {
        alerts.push(format!(
            "없는 글꼴 {}개, 다른 굵기로 대체된 글꼴 {}개 — 인쇄소에 해당 글꼴이 있어야 합니다.",
            number(&font_summary["missing"]),
            number(&font_summary["substituted"])
        ));
    }
    if number(&font_summary["notCopied"]) > 0 {
        alerts.push(format!(
            "사용권 때문에 복사하지 않은 글꼴 {}개 — 인쇄소에서 활성화·설치해야 합니다(아래 [글꼴]).",
            number(&font_summary["notCopied"])
        ));
    }
    if number(&preflight["errors"]) > 0 {
        alerts.push(format!("사전 검사 오류 {}개 (아래 [사전 검사]).", number(&preflight["errors"])));
    }
    if pdf.get("error").is_some() {
        alerts.push(format!("PDF를 만들지 못했습니다: {}", string(&pdf["error"])));
    }
    if alerts.is_empty() {
        let _ = writeln!(out, "- 없음: 링크와 글꼴이 모두 들어 있고 사전 검사 오류가 없습니다.");
    }
    for a in alerts {
        let _ = writeln!(out, "- {a}");
    }
    out.push('\n');
}

fn write_preflight(out: &mut String, preflight: &Value) {
    let _ = writeln!(
        out,
        "[사전 검사] 오류 {} · 경고 {} · 정보 {}",
        number(&preflight["errors"]),
        number(&preflight["warnings"]),
        number(&preflight["infos"])
    );
    for x in preflight["rules"].as_array().into_iter().flatten() {
        let sev = match string(&x["severity"]) {
            "error" => "오류",
            "warning" => "경고",
            _ => "정보",
        };
        let total = number(&x["errors"]) + number(&x["warnings"]) + number(&x["infos"]);
        let _ = writeln!(out, "  {sev}  {} ({}) {}개", string(&x["title"]), string(&x["rule"]), total);
    }
    let err_pages = &preflight["pagesWithErrors"];
    if err_pages.as_array().is_some_and(|a| !a.is_empty()) {
        let _ = writeln!(out, "오류가 있는 쪽: {}", pages_text(err_pages, 30));
    }
    out.push('\n');
}

fn write_contents(out: &mut String, package: &Value) {
    let _ = writeln!(
        out,
        "[패키지 내용] 파일 {}개, {}",
        number(&package["fileCount"]),
        file_size(number(&package["bytes"]))
    );
    let _ = writeln!(
        out,
        "확인: 복사한 파일마다 크기를 원본과 비교하고, 복사하는 동안 원본이 바뀌지 않았는지 확인함{}",
        if string(&package["verify"]).contains("every") {
            " · 모든 파일 SHA-256은 package-report.json"
        } else {
            " · 문서 SHA-256은 위 [문서]"
        }
    );
    let files = package["files"].as_array().cloned().unwrap_or_default();
    let in_dir = |d: &str| files.iter().filter(|f| string(&f["path"]).starts_with(&format!("{d}/"))).collect::<Vec<_>>();
    for f in files.iter().filter(|f| !string(&f["path"]).contains('/')) {
        let _ = writeln!(out, "  {} ({})", string(&f["path"]), file_size(number(&f["bytes"])));
    }
    for d in [crate::LINKS_DIR, crate::FONTS_DIR] {
        let list = in_dir(d);
        if !list.is_empty() {
            let _ = writeln!(
                out,
                "  {d}\\ — 파일 {}개, {}",
                list.len(),
                file_size(list.iter().map(|f| number(&f["bytes"])).sum())
            );
        }
    }
    out.push('\n');
}

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn number(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

fn file_size(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.2} GB", bytes as f64 / (1u64 << 30) as f64)
    } else if bytes >= 1 << 20 {
        format!("{:.1} MB", bytes as f64 / (1u64 << 20) as f64)
    } else {
        format!("{:.0} KB", (bytes as f64 / 1024.0).ceil())
    }
}

/// "3, 5, 12쪽" (at most `max` names, then "외 n쪽"); "쪽 밖(대지·마스터)" when empty.
fn pages_text(v: &Value, max: usize) -> String {
    let list: Vec<&str> = v.as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if list.is_empty() {
        return "쪽 밖(대지·마스터)".into();
    }
    let shown = list.iter().take(max).copied().collect::<Vec<_>>().join(", ");
    if list.len() > max {
        format!("{shown}쪽 외 {}쪽", list.len() - max)
    } else {
        format!("{shown}쪽")
    }
}

/// UTF-8 with a byte order mark and CRLF line ends: Notepad and TextEdit both read it.
pub fn text_file_bytes(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 64);
    out.extend_from_slice(b"\xEF\xBB\xBF");
    for line in text.split('\n') {
        out.extend_from_slice(line.trim_end_matches('\r').as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    // `split` yields one empty piece after the final newline
    if text.ends_with('\n') {
        out.truncate(out.len() - 2);
    }
    out
}
