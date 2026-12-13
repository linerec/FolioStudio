use std::collections::BTreeMap;
use std::path::Path;

/// The part without line breaks and indentation between its elements, as a program that does not write them makes it. Text (a blank
/// between a start tag and its own end tag) and CDATA stay.
#[allow(dead_code)]
pub(super) fn one_line(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    let mut opens = false;
    while let Some(lt) = rest.find('<') {
        let (gap, tag) = rest.split_at(lt);
        if !gap.trim().is_empty() || (opens && tag.starts_with("</")) {
            out.push_str(gap);
        }
        let end = if tag.starts_with("<![CDATA[") { tag.find("]]>").map(|p| p + 3) }
            else if tag.starts_with("<!--") { tag.find("-->").map(|p| p + 3) }
            else { tag.find('>').map(|p| p + 1) }.unwrap_or(tag.len());
        out.push_str(&tag[..end]);
        opens = !tag[..end].ends_with("/>") && !tag.starts_with("</") && !tag.starts_with("<?") && !tag.starts_with("<!");
        rest = &tag[end..];
    }
    out.push_str(rest);
    out
}

pub(super) fn read_zip(path: &Path) -> BTreeMap<String, String> {
    let f = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut z = zip::ZipArchive::new(f).unwrap();
    let mut out = BTreeMap::new();
    for i in 0..z.len() {
        let mut e = z.by_index(i).unwrap();
        if e.is_dir() {
            continue;
        }
        let mut s = String::new();
        std::io::Read::read_to_string(&mut e, &mut s).unwrap();
        out.insert(e.name().unwrap().into_owned(), s);
    }
    out
}
