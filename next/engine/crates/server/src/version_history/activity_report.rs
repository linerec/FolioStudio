use super::copy;
use crate::Session;
use folio_history::{EventRecord, Payload, Store};
use folio_project::{
    RelPath,
    newdoc::{FontChoice, NewDocument},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::Path,
};

fn fields(record: &EventRecord) -> Vec<String> {
    let event = &record.event;
    let description = match &event.payload {
        Payload::Activity { description, .. } => description.clone(),
        _ => String::new(),
    };
    vec![
        folio_text::iso_from_unix(event.utc_seconds, 0),
        event.scope.clone(),
        event.author.clone(),
        event.device.clone(),
        description,
    ]
}

fn csv(rows: &[Vec<String>]) -> Vec<u8> {
    let mut out = String::from("\u{feff}");
    for row in rows {
        for (i, field) in row.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push('"');
            if field.trim_start().starts_with(['=', '+', '-', '@'])
                || field.starts_with(['\t', '\r', '\n'])
            {
                out.push('\'');
            }
            out.push_str(&field.replace('"', "\"\""));
            out.push('"');
        }
        out.push_str("\r\n");
    }
    out.into_bytes()
}

fn pdf(s: &Session, rows: &[Vec<String>]) -> io::Result<Vec<u8>> {
    let face = s
        .fonts
        .korean_fallback()
        .or_else(|| s.fonts.latin_fallback())
        .and_then(|id| s.fonts.face_info(id))
        .ok_or_else(|| io::Error::other("보고서에 사용할 글꼴을 찾을 수 없습니다."))?;
    let mut new = NewDocument::letter(FontChoice {
        family: face.family.clone(),
        style: face.style.clone(),
        postscript: face.postscript.clone(),
        font_type: if face.cff {
            "OpenTypeCFF"
        } else {
            "OpenTypeTT"
        }
        .into(),
    });
    new.name = "협업 활동 기록".into();
    new.facing = false;
    let mut lines = vec![new.name.clone()];
    for row in rows {
        for line in row.join("  ").lines() {
            let chars: Vec<_> = line.chars().collect();
            lines.extend(chars.chunks(38).map(|c| c.iter().collect::<String>()));
        }
    }
    new.pages = lines
        .len()
        .div_ceil(24)
        .try_into()
        .map_err(io::Error::other)?;
    let mut editor =
        folio_edit::Editor::new(new.parts().map_err(io::Error::other)?.into_iter().collect());
    let read = |editor: &folio_edit::Editor| {
        folio_idml::read_parts(
            editor.parts(),
            Path::new("activity.idml"),
            &Default::default(),
        )
        .map_err(io::Error::other)
    };
    let doc = read(&editor)?;
    for (page, lines) in doc
        .spreads
        .iter()
        .flat_map(|s| &s.pages)
        .zip(lines.chunks(24))
    {
        let frame = folio_edit::Command::CreateItem {
            page: page.id.clone(),
            kind: folio_edit::ItemKind::TextFrame,
            rect: [36., 36., 576., 756.],
            layer: None,
            sides: 6,
        };
        let outcome = editor
            .apply("", &[frame])
            .map_err(|e| io::Error::other(e.message))?;
        let story = outcome
            .recompose
            .first()
            .ok_or_else(|| io::Error::other("보고서 본문을 만들 수 없습니다."))?
            .clone();
        editor
            .apply(
                "",
                &[folio_edit::Command::InsertText {
                    story,
                    at: 0,
                    text: lines.join("\r"),
                }],
            )
            .map_err(|e| io::Error::other(e.message))?;
    }
    let doc = read(&editor)?;
    let layout = folio_text::layout_document(&doc, &s.fonts);
    if !layout.overset.is_empty() {
        return Err(io::Error::other(
            "보고서에 배치하지 못한 텍스트가 있습니다.",
        ));
    }
    let opts = folio_pdf::ExportOptions {
        output_profile: s.cmyk_profile.clone(),
        rgb_profile: s.rgb_profile.clone(),
        document_name: new.name,
        ..Default::default()
    };
    folio_pdf::export(&doc, &layout, &s.fonts, None, &opts)
        .map(|out| out.pdf)
        .map_err(io::Error::other)
}

pub(super) fn run(s: &Session, store: &Store, req: &Value) -> io::Result<Value> {
    let scopes = match req["space"].as_str() {
        Some(space) => BTreeSet::from([space.to_owned()]),
        None => store.activity_scopes()?,
    };
    let mut records = Vec::new();
    let mut missing = BTreeSet::new();
    for scope in scopes {
        let history = store.activity_history(&scope)?;
        records.extend(history.records);
        missing.extend(history.missing);
    }
    records.retain(|r| {
        req["author"].as_str().is_none_or(|a| a == r.event.author)
            && req["from"].as_i64().is_none_or(|t| r.event.utc_seconds >= t)
            && req["to"].as_i64().is_none_or(|t| r.event.utc_seconds <= t)
            && req["action"].as_str().is_none_or(|key| match &r.event.payload {
                Payload::Activity { action, .. } => serde_json::to_value(action).ok().as_ref().and_then(Value::as_str) == Some(key),
                _ => false,
            })
    });
    records.sort_by(|a, b| {
        (a.event.utc_seconds, &a.event.scope, a.event.sequence, &a.id).cmp(&(
            b.event.utc_seconds,
            &b.event.scope,
            b.event.sequence,
            &b.id,
        ))
    });
    if req["cmd"] == "history.activity" {
        return Ok(json!({"records":records,"missing":missing}));
    }
    let relative = RelPath::parse(req["path"].as_str().unwrap_or("")).map_err(io::Error::other)?;
    if relative.names().any(|n| n.starts_with('.')) {
        return Err(io::Error::other("프로젝트 내 보고서 경로를 입력해 주세요."));
    }
    let project = &s
        .folio
        .as_ref()
        .ok_or_else(|| io::Error::other("프로젝트를 열어 주세요."))?
        .opened
        .project
        .root;
    let path = folio_project::paths::checked_project_path(project, relative.as_str())
        .map_err(io::Error::other)?;
    let mut rows = vec![vec![
        "시각(UTC)".into(),
        "협업 공간".into(),
        "사용자".into(),
        "기기".into(),
        "활동 내용".into(),
    ]];
    rows.extend(records.iter().map(fields));
    rows.extend(missing.iter().map(|hash| {
        vec![
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            format!("기록 없음 ({})", hash.as_str()),
        ]
    }));
    let bytes = match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "csv" => csv(&rows),
        "pdf" => pdf(s, &rows)?,
        _ => return Err(io::Error::other("CSV 또는 PDF 파일 이름을 입력해 주세요.")),
    };
    copy::publish(&path, |f| f.write_all(&bytes))?;
    Ok(json!({"path":relative,"records":records.len(),"missing":missing.len()}))
}
