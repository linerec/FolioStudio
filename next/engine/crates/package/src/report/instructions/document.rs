//! Document dimensions, profiles and inks in the print-house report.

use super::{file_size, number, pages_text, string};
use serde_json::Value;
use std::fmt::Write as _;

pub(super) fn write(out: &mut String, doc: &Value) {
    let _ = writeln!(out, "[문서]");
    let _ = writeln!(
        out,
        "파일: {} ({} 바이트, {})",
        string(&doc["name"]),
        grouped(number(&doc["bytes"])),
        file_size(number(&doc["bytes"]))
    );
    if let Some(h) = doc["sha256"].as_str() {
        let _ = writeln!(out, "SHA-256: {h}");
    }
    let _ = writeln!(out, "원래 위치: {}", string(&doc["source"]));
    let _ = writeln!(
        out,
        "쪽: {}쪽{}",
        number(&doc["pages"]),
        if doc["facingPages"] == true { " (펼침면)" } else { "" }
    );
    for sz in doc["pageSizes"].as_array().into_iter().flatten() {
        let list = sz["pages"].as_array().map(|a| a.len()).unwrap_or(0);
        let range = sz["pages"].as_array().map(|a| {
            let first = a.first().and_then(Value::as_str).unwrap_or("");
            let last = a.last().and_then(Value::as_str).unwrap_or("");
            if list > 1 { format!("{first}–{last}쪽") } else { format!("{first}쪽") }
        });
        let f = |v: &Value| v.as_f64().unwrap_or(0.0);
        let _ = writeln!(
            out,
            "크기: {} × {} mm — {}쪽 ({})",
            f(&sz["widthMm"]),
            f(&sz["heightMm"]),
            number(&sz["count"]),
            range.unwrap_or_default()
        );
    }
    let _ = writeln!(out, "도련: {}", mm_text(&doc["bleedMm"]));
    let _ = writeln!(out, "슬러그: {}", mm_text(&doc["slugMm"]));
    let _ = writeln!(
        out,
        "CMYK 프로파일: {}",
        profile_text(&doc["profiles"]["cmyk"], &doc["profiles"]["documentCmyk"])
    );
    let _ = writeln!(out, "RGB 프로파일: {}", profile_text(&doc["profiles"]["rgb"], &doc["profiles"]["documentRgb"]));
    let _ = writeln!(out, "넘친 기사: {}개", number(&doc["oversetStories"]));
    out.push('\n');
}

pub(super) fn write_inks(out: &mut String, inks: &Value) {
    let _ = writeln!(out, "[잉크·별색]");
    let process: Vec<&str> = inks["process"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| number(&p["pages"]) > 0)
        .filter_map(|p| p["name"].as_str())
        .collect();
    let _ = writeln!(
        out,
        "원색 판: {}",
        if process.is_empty() {
            "쓰이지 않음".to_string()
        } else {
            process.join(", ")
        }
    );
    let spots = inks["spots"].as_array().cloned().unwrap_or_default();
    if spots.is_empty() {
        let _ = writeln!(out, "별색 판: 없음");
    } else {
        let _ = writeln!(out, "별색 판 {}개:", spots.len());
        for sp in &spots {
            let used = sp["pages"].as_array().is_some_and(|a| !a.is_empty());
            let alias = sp["aliases"]
                .as_array()
                .filter(|a| !a.is_empty())
                .map(|a| format!(" · 별칭으로 이 판에: {}", a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "  {} — {}{}",
                string(&sp["name"]),
                if used { pages_text(&sp["pages"], 20) } else { "쓰이지 않음".into() },
                alias
            );
        }
    }
    let conv: Vec<&str> = inks["convertedToProcess"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !conv.is_empty() {
        let _ = writeln!(out, "원색으로 바뀌는 별색(잉크 관리자): {}", conv.join(", "));
    }
    let _ = writeln!(out, "[검정] 100% 오버프린트: {}", if inks["overprintBlack"] == true { "켬" } else { "끔" });
    out.push('\n');
}

fn grouped(v: u64) -> String {
    let d = v.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn mm_text(v: &Value) -> String {
    let f = |k: &str| v[k].as_f64().unwrap_or(0.0);
    let all = [f("top"), f("bottom"), f("inside"), f("outside")];
    if all.iter().all(|x| *x == 0.0) {
        return "없음".into();
    }
    if all.iter().all(|x| *x == all[0]) {
        return format!("{} mm (네 방향)", all[0]);
    }
    format!("위 {} · 아래 {} · 안쪽 {} · 바깥쪽 {} mm", all[0], all[1], all[2], all[3])
}

fn profile_text(v: &Value, fallback: &Value) -> String {
    if v.is_null() {
        return match fallback.as_str() {
            Some(name) => format!("{name} (상태 모름)"),
            None => "문서에 없음".into(),
        };
    }
    let name = v["name"].as_str().or(fallback.as_str()).unwrap_or("이름 없음");
    let state = match string(&v["status"]) {
        "used" => "이 컴퓨터에 있음".to_string(),
        "display" => "화면 색 공간과 같아 그대로 씀".to_string(),
        "missing" => "이 컴퓨터에 없음".to_string(),
        "notNamed" => "문서에 이름 없음".to_string(),
        other => other.to_string(),
    };
    format!("{name} ({state})")
}
