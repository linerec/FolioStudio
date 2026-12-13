//! PDF에 표시할 문서 이름과 제목. OS와 무관하게 두 경로 구분자를 처리한다.

pub(crate) fn document_filename(name: &str) -> Option<&str> {
    name.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().filter(|name| !name.is_empty())
}

pub(crate) fn document_title(explicit: Option<&str>, document_name: &str) -> String {
    let value = explicit.unwrap_or(document_name);
    let bytes = value.as_bytes();
    let path = value.starts_with('/') || value.starts_with('\\') || value.starts_with("file:")
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':');
    let title = if explicit.is_none() || path {
        document_filename(value)
    } else { explicit.filter(|title| !title.is_empty()) };
    title.unwrap_or("Untitled").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_of_all_platforms_are_not_titles() {
        for path in [r"C:\Users\private\book.folio", "/Users/private/book.folio", "/home/private/book.folio",
                     r"\\server\share\book.folio", "file:///home/private/book.folio", "relative/book.folio"] {
            assert_eq!(document_title(None, path), "book.folio");
        }
        assert_eq!(document_title(Some(r"C:\private\chosen.pdf"), "fallback.folio"), "chosen.pdf");
        assert_eq!(document_title(Some("2026/10 특별호"), "fallback.folio"), "2026/10 특별호");
        assert_eq!(document_title(None, r"parent/sub\issue.folio/"), "issue.folio");
        assert_eq!(document_title(None, ""), "Untitled");
        assert_eq!(document_title(Some(""), "fallback.folio"), "Untitled");
        assert_eq!(document_title(None, "/"), "Untitled");
    }
}
