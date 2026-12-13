//! Prepare linked text before a chat message is sent. Offsets use textarea UTF-16 units.
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub struct Draft {
    text: String,
    start: usize,
    end: usize,
    names: Vec<String>,
}

#[derive(Serialize)]
pub struct LinkedText {
    text: String,
    anchors: Vec<(usize, usize, String)>,
    caret: usize,
}

impl Draft {
    pub fn insert(self) -> Result<LinkedText, &'static str> {
        let units: Vec<_> = self.text.encode_utf16().collect();
        if self.start > self.end || self.end > units.len() || self.names.is_empty() || self.names.len() > 16 {
            return Err("invalidReferenceSelection");
        }
        let decode = |slice: &[u16]| String::from_utf16(slice).map_err(|_| "invalidReferenceSelection");
        let mut text = decode(&units[..self.start])?;
        let selected = decode(&units[self.start..self.end])?;
        let suffix = decode(&units[self.end..])?;
        let mut caret = self.start;
        let mut anchors = Vec::new();
        for (i, name) in self.names.into_iter().enumerate() {
            let word = if i == 0 && !selected.is_empty() { &selected } else { &name };
            if word.is_empty() { return Err("emptyReferenceName"); }
            if i > 0 { text.push(' '); caret += 1; }
            let start = caret;
            text.push_str(word);
            caret += word.encode_utf16().count();
            anchors.push((start, caret, word.clone()));
        }
        text.push_str(&suffix);
        if text.len() > 32768 { return Err("messageTooLong"); }
        Ok(LinkedText { text, anchors, caret })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_selection_and_surrogate_pairs() {
        let make = |start, end| Draft { text: "😀ab!".into(), start, end, names: vec!["쪽".into(), "B".into()] }.insert();
        let caret = make(2, 2).unwrap();
        assert_eq!(caret.text, "😀쪽 Bab!");
        assert_eq!(caret.anchors, vec![(2,3,"쪽".into()), (4,5,"B".into())]);
        let selection = make(2, 4).unwrap();
        assert_eq!(selection.text, "😀ab B!");
        assert_eq!(selection.caret, 6);
        assert!(make(1, 1).is_err());
    }
}
