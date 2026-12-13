//! PDF export results and warnings recorded in the package.

use super::{file_size, number, string};
use serde_json::Value;
use std::fmt::Write as _;

pub(super) fn write(out: &mut String, pdf: &Value) {
    let _ = writeln!(out, "[PDF]");
    if pdf.is_null() {
        let _ = writeln!(out, "넣지 않음");
    } else if let Some(e) = pdf["error"].as_str() {
        let _ = writeln!(out, "만들지 못함: {e}");
    } else {
        let _ = writeln!(
            out,
            "{} — {} ({}쪽, {})",
            string(&pdf["file"]),
            string(&pdf["standard"]),
            number(&pdf["pages"]),
            file_size(number(&pdf["bytes"]))
        );
        if !string(&pdf["preset"]).is_empty() {
            let _ = writeln!(out, "프리셋: {} (InDesign 기본 프리셋과 같은 설정)", string(&pdf["preset"]));
        }
        let flatten = &pdf["flatten"];
        if flatten.is_object() {
            let _ = writeln!(
                out,
                "투명도 병합: {}쪽 (선화·텍스트 {} ppi, 그라디언트·효과 {} ppi, 나머지는 벡터 그대로)",
                number(&flatten["pages"]),
                flatten["line_art_ppi"].as_f64().unwrap_or(0.0).round(),
                flatten["smooth_ppi"].as_f64().unwrap_or(0.0).round()
            );
            if flatten["preview_graphics"].as_u64().unwrap_or(0) > 0 {
                let _ = writeln!(
                    out,
                    "  주의: 투명도가 있는 배치 PDF {}개를 저해상도 미리보기로 합침",
                    number(&flatten["preview_graphics"])
                );
            }
        }
        let _ = writeln!(out, "출력 의도: {}", string(&pdf["outputIntent"]));
        let _ = writeln!(out, "포함한 글꼴: {}개", number(&pdf["fontsEmbedded"]));
        let subs: Vec<&str> = pdf["fontsSubstituted"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !subs.is_empty() {
            let _ = writeln!(out, "대체 글꼴로 넣은 글꼴: {}", subs.join(", "));
        }
        let settings = &pdf["settings"];
        if let Some(ms) = pdf["ms"].as_f64() {
            let _ = writeln!(out, "시간: {:.1}초", ms / 1000.0);
        }
        if settings.is_object() {
            let m = &settings["marks"];
            let marks: Vec<&str> = [
                ("crop", "재단선"),
                ("bleed", "도련 표시"),
                ("registration", "맞춰찍기 표시"),
                ("pageInfo", "페이지 정보"),
            ]
            .iter()
            .filter(|(k, _)| m[*k] == true)
            .map(|(_, t)| *t)
            .collect();
            let _ = writeln!(
                out,
                "설정: 도련 {} · 펼침면 {} · 표시 {}",
                if settings["bleed"] == true { "사용" } else { "안 씀" },
                if settings["spreads"] == true { "예" } else { "아니요" },
                if marks.is_empty() { "없음".to_string() } else { marks.join(", ") }
            );
        }
        let warnings = pdf["warnings"].as_array().cloned().unwrap_or_default();
        // what reading the document could not model is for Folio's makers, not the operator
        let (reading, printing): (Vec<&Value>, Vec<&Value>) = warnings.iter().partition(|w| w["kind"] == "document");
        for w in &printing {
            let _ = writeln!(out, "  경고: {}", string(&w["message"]));
        }
        if !reading.is_empty() {
            let _ = writeln!(out, "  (문서 읽기 참고 {}개는 package-report.json의 pdf.warnings에 있음)", reading.len());
        }
    }
    out.push('\n');
}
