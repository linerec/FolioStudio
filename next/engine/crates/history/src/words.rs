/// Offsets count whitespace-delimited words in the old and new story respectively.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct WordEdit {
    pub old_start: usize,
    pub new_start: usize,
    pub removed: Vec<String>,
    pub inserted: Vec<String>,
}

pub(crate) fn edits(before: &str, after: &str) -> Vec<WordEdit> {
    let a: Vec<_> = before.split_whitespace().collect();
    let b: Vec<_> = after.split_whitespace().collect();
    let mut changes = Vec::new();
    diff(&a, &b, 0, 0, &mut changes);
    changes
}
fn diff(mut a: &[&str], mut b: &[&str], mut i: usize, mut j: usize, out: &mut Vec<WordEdit>) {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    a = &a[prefix..];
    b = &b[prefix..];
    i += prefix;
    j += prefix;
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    a = &a[..a.len() - suffix];
    b = &b[..b.len() - suffix];
    if a.is_empty() && b.is_empty() {
        return;
    }
    if !a.is_empty() && !b.is_empty() && a.len().saturating_mul(b.len()) <= 250_000 {
        // Longest common subsequence for separated edits within a paragraph.
        let width = b.len() + 1;
        let mut lcs = vec![0u32; (a.len() + 1) * width];
        for x in (0..a.len()).rev() {
            for y in (0..b.len()).rev() {
                lcs[x * width + y] = if a[x] == b[y] {
                    1 + lcs[(x + 1) * width + y + 1]
                } else {
                    lcs[(x + 1) * width + y].max(lcs[x * width + y + 1])
                };
            }
        }
        let (mut x, mut y) = (0, 0);
        let (mut u, mut v) = (0, 0);
        while x < a.len() && y < b.len() {
            if a[x] == b[y] {
                push(&a[u..x], &b[v..y], i + u, j + v, out);
                x += 1;
                y += 1;
                u = x;
                v = y;
            } else if lcs[(x + 1) * width + y] >= lcs[x * width + y + 1] {
                x += 1;
            } else {
                y += 1;
            }
        }
        push(&a[u..], &b[v..], i + u, j + v, out);
    } else if !a.is_empty() && !b.is_empty() {
        large_diff(a, b, i, j, out);
    } else {
        push(a, b, i, j, out);
    }
}
fn push(a: &[&str], b: &[&str], i: usize, j: usize, out: &mut Vec<WordEdit>) {
    if !a.is_empty() || !b.is_empty() {
        out.push(WordEdit {
            old_start: i,
            new_start: j,
            removed: a.iter().map(|w| w.to_string()).collect(),
            inserted: b.iter().map(|w| w.to_string()).collect(),
        });
    }
}

fn large_diff(a: &[&str], b: &[&str], i: usize, j: usize, out: &mut Vec<WordEdit>) {
    // Anchor a large story near its middle without allocating a quadratic table.
    let mut positions = std::collections::HashMap::<&str, Vec<usize>>::new();
    for (y, word) in b.iter().enumerate() {
        positions.entry(word).or_default().push(y);
    }
    let mid = b.len() / 2;
    let anchor = a
        .iter()
        .enumerate()
        .filter_map(|(x, word)| {
            let found = positions.get(word)?;
            let p = found.partition_point(|y| *y < mid);
            let y = found[p.saturating_sub(1)..(p + 1).min(found.len())]
                .iter()
                .min_by_key(|y| y.abs_diff(mid))?;
            let distance = x.abs_diff(a.len() / 2).saturating_add(y.abs_diff(mid));
            Some((distance, x, *y))
        })
        .min();
    if let Some((distance, x, y)) = anchor
        && distance <= (a.len().saturating_add(b.len())) / 4
    {
        diff(&a[..x], &b[..y], i, j, out);
        diff(&a[x + 1..], &b[y + 1..], i + x + 1, j + y + 1, out);
    } else {
        // Matches concentrated near the edges still separate unchanged words.
        let (mut u, mut v) = (0, 0);
        for (x, word) in a.iter().enumerate() {
            if let Some(ys) = positions.get(word)
                && let Some(&y) = ys.get(ys.partition_point(|y| *y < v))
            {
                push(&a[u..x], &b[v..y], i + u, j + v, out);
                u = x + 1;
                v = y + 1;
            }
        }
        push(&a[u..], &b[v..], i + u, j + v, out);
    }
}
#[test]
fn separated_edits_in_a_long_story() {
    let old: Vec<_> = (0..2000).map(|i| format!("단어{i}")).collect();
    let mut new = old.clone();
    new[2] = "처음".into();
    new[1997] = "끝".into();
    let edits = edits(&old.join(" "), &new.join(" "));
    assert_eq!(
        edits
            .iter()
            .map(|e| (e.old_start, e.removed.len(), e.inserted.len()))
            .collect::<Vec<_>>(),
        [(2, 1, 1), (1997, 1, 1)]
    );
}
