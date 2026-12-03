//! Link collection details and the final list of packaged files.

use super::{file_size, number, pages_text, string};
use serde_json::Value;
use std::fmt::Write as _;

pub(super) fn write(out: &mut String, links: &Value) {
    let link_summary = &links["summary"];
    let _ = writeln!(
        out,
        "[링크] 배치 {}개 · 파일 {}개 복사 ({}) · 없음 {} · 후보 여러 개 {} · 수정됨 {} · 포함됨 {}",
        number(&link_summary["placed"]),
        number(&link_summary["copied"]),
        file_size(number(&link_summary["bytes"])),
        number(&link_summary["missing"]),
        number(&link_summary["ambiguous"]),
        number(&link_summary["modified"]),
        number(&link_summary["embedded"])
    );
    if link_summary["collected"] == false {
        let _ = writeln!(out, "링크 복사를 고르지 않아 Links 폴더를 만들지 않았습니다.");
    }
    let folders: Vec<&str> = links["searchFolders"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !folders.is_empty() {
        let _ = writeln!(out, "찾아본 검색 폴더: {}", folders.join(" ; "));
    }
    let list = |out: &mut String, key: &str, title: &str, detail: &dyn Fn(&Value) -> String| {
        let items = links[key].as_array().cloned().unwrap_or_default();
        if items.is_empty() {
            return;
        }
        let placed: u64 = items.iter().map(|x| number(&x["placements"])).sum();
        let extra = if placed as usize != items.len() {
            format!(" (배치 {placed}곳)")
        } else {
            String::new()
        };
        let _ = writeln!(out, "{title} {}개{extra}:", items.len());
        for x in &items {
            let _ = writeln!(out, "  {} — {}{}", string(&x["name"]), pages_text(&x["pages"], 12), detail(x));
        }
    };
    list(out, "missing", "없는 링크(패키지에 없음)", &|x| {
        format!(" — 기록된 경로: {}", string(&x["recorded"]))
    });
    list(
        out,
        "ambiguous",
        "같은 이름 파일이 여러 개라 고르지 않은 링크(패키지에 없음)",
        &|x| {
            let c: Vec<&str> = x["candidates"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            format!(" — 후보: {}", c.join(" ; "))
        },
    );
    let renamed = links["renamed"].as_array().cloned().unwrap_or_default();
    if !renamed.is_empty() {
        let _ = writeln!(
            out,
            "이름을 바꿔 넣은 링크 {}개(같은 이름의 다른 파일 — InDesign에서 다시 연결):",
            renamed.len()
        );
        for x in &renamed {
            let _ = writeln!(
                out,
                "  {} → {} — {} — 원본: {}",
                string(&x["originalName"]),
                string(&x["packaged"]),
                pages_text(&x["pages"], 12),
                string(&x["source"])
            );
        }
    }
    if number(&link_summary["sameContent"]) > 0 {
        let _ = writeln!(
            out,
            "같은 이름·같은 내용이라 하나만 넣은 파일: {}개 (Links 목록의 sameAs 참고)",
            number(&link_summary["sameContent"])
        );
    }
    list(
        out,
        "modified",
        "수정된 링크(기록과 크기·시간이 다름, 지금 파일을 넣음)",
        &|x| format!(" — {}", string(&x["packaged"])),
    );
    list(
        out,
        "nameOnly",
        "검색 폴더에서 이름만으로 찾은 링크(맞는 파일인지 확인)",
        &|x| format!(" — {}", string(&x["source"])),
    );
    list(
        out,
        "lowResolution",
        &format!("유효 해상도 {} ppi 미만 이미지", crate::LOW_PPI as u32),
        &|x| format!(" — {} ppi", x["ppi"].as_f64().map_or(0, |v| v.round() as i64)),
    );
    list(out, "rgb", "RGB 이미지(출력 때 CMYK로 바뀜)", &|_| String::new());
    list(
        out,
        "nfdNames",
        "이름이 맥 방식(NFD)으로 저장된 파일(Windows InDesign에서 이름으로 다시 찾지 못할 수 있음)",
        &|x| format!(" — {}", string(&x["packaged"])),
    );
    let nested: Vec<&str> = links["nested"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !nested.is_empty() {
        let _ = writeln!(
            out,
            "배치한 InDesign·Illustrator 파일 {}개 안의 링크는 모으지 않았습니다: {}",
            nested.len(),
            nested.join(", ")
        );
    }
    let failed = links["failed"].as_array().cloned().unwrap_or_default();
    if !failed.is_empty() {
        let _ = writeln!(out, "복사하지 못한 파일 {}개:", failed.len());
        for x in &failed {
            let _ = writeln!(out, "  {} — {} ({})", string(&x["dest"]), string(&x["error"]), string(&x["source"]));
        }
    }
    out.push('\n');
}

pub(super) fn write_files(out: &mut String, files: &Value) {
    let files_to_list = files.as_array().cloned().unwrap_or_default();
    if !files_to_list.is_empty() {
        let _ = writeln!(out, "[링크 파일 전체 목록]");
        for x in &files_to_list {
            let flag = if x["copied"] == false {
                " (복사 실패)"
            } else if x["renamed"] == true {
                " (이름 바꿈)"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "  {}{} — {} — {}",
                string(&x["path"]).trim_start_matches("Links/"),
                flag,
                pages_text(&x["pages"], 8),
                file_size(number(&x["bytes"]))
            );
        }
        out.push('\n');
    }
}
