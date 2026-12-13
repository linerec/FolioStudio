//! A placed image can carry opaque IDML metadata from the host. Keep that metadata
//! byte-for-byte and accept edits only to existing, typed fitting values and to the
//! link of the placed graphic (a new picture version, 8.9).
use super::{
    permission::numbers,
    xml::{Assets, MAX_BYTES},
};
use folio_edit::xml::Index;

/// `folio:ref/r<hex>` naming a reference the host holds.
fn known_reference(value: &str, assets: &Assets) -> bool {
    value.strip_prefix("folio:ref/").is_some_and(|key| {
        key.strip_prefix('r')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_hexdigit()))
            && assets.contains_key(key)
    })
}

pub(super) fn fitted_base(base: &str, proposed: &str, id: &str, assets: &Assets) -> Option<Index> {
    if base.len().max(proposed.len()) > MAX_BYTES {
        return None;
    }
    let ix = Index::scan(base).ok()?;
    let root = ix.roots().next()?;
    if ix.roots().count() != 1
        || ix.attr(base, root, "Self") != Some(id)
        || !matches!(ix.local(base, root), "Rectangle" | "Polygon" | "Oval")
    {
        return None;
    }
    let graphic = |n: usize| {
        ix.nodes[n].parent == Some(root) && matches!(ix.local(base, n), "Image" | "PDF")
    };
    let mut offset = 0;
    let mut rest = proposed;
    let mut image = false;
    // Nodes are in document order, so the attribute values below are visited in byte order.
    for child in 0..ix.nodes.len() {
        let parent = ix.nodes[child].parent;
        let tag = ix.local(base, child);
        let link = tag == "Link" && parent.is_some_and(graphic);
        if parent != Some(root) && !link {
            continue;
        }
        image |= graphic(child);
        for attr in ix.attrs(base, child) {
            let key = &base[attr.name.0..attr.name.1];
            let count = match (tag, key) {
                ("Image" | "PDF", "ItemTransform") if !link => 6,
                ("Image" | "PDF", "EffectivePpi") if !link => 2,
                ("FrameFittingOption", "LeftCrop" | "TopCrop" | "RightCrop" | "BottomCrop") if !link => 1,
                ("FrameFittingOption", "FittingOnEmptyFrame") if !link => 0,
                ("Link", "LinkResourceURI") if link => usize::MAX,
                _ => continue,
            };
            let (start, end) = attr.value;
            rest = rest.strip_prefix(&base[offset..start])?;
            let quote = base.as_bytes()[start - 1] as char;
            let value = rest.get(..rest.find(quote)?)?;
            if value != &base[start..end] {
                let valid = if count == usize::MAX {
                    known_reference(value, assets)
                } else if count == 0 {
                    matches!(
                        value,
                        "None" | "Proportionally" | "FillProportionally" | "ContentToFrame"
                    )
                } else {
                    value.len() <= 256
                        && numbers(value, count)
                        && (key != "EffectivePpi"
                            || value
                                .split_ascii_whitespace()
                                .all(|n| n.parse::<f64>().is_ok_and(|n| n > 0.0)))
                };
                if !valid {
                    return None;
                }
            }
            rest = &rest[value.len()..];
            offset = end;
        }
    }
    (image && rest == &base[offset..]).then_some(ix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_image_fitting_may_differ_from_the_issued_frame() {
        let base = r#"<Rectangle Self="r" Name="Cover"><Image ItemTransform="1 0 0 1 0 0"><Properties/></Image><FrameFittingOption FittingOnEmptyFrame="None"/></Rectangle>"#;
        let fitted = base
            .replace("1 0 0 1 0 0", "2 0 0 2 8 4")
            .replace("None", "Proportionally");
        let assets = Assets::new();
        assert!(fitted_base(base, &fitted, "r", &assets).is_some());
        for other in [
            fitted.replace("Cover", "Other"),
            fitted.replace("Properties", "Profile"),
            fitted.replace("8 4", "8 NaN"),
        ] {
            assert!(fitted_base(base, &other, "r", &assets).is_none());
        }
    }

    #[test]
    fn only_the_link_of_the_placed_graphic_may_name_another_known_reference() {
        let base = r#"<Rectangle Self="r" Opaque="x"><Image ItemTransform="1 0 0 1 0 0" Space="$ID/x"><Link Self="l" LinkResourceURI="folio:ref/r1" Stamp="s"/></Image><Label Value="folio:ref/r1"/></Rectangle>"#;
        let assets = Assets::from([
            ("r1".into(), crate::store::blobs::Digest::of(b"old")),
            ("r10000000001".into(), crate::store::blobs::Digest::of(b"new")),
        ]);
        let relinked = base.replacen("folio:ref/r1\"", "folio:ref/r10000000001\"", 1);
        assert!(fitted_base(base, &relinked, "r", &assets).is_some());
        let refit = relinked.replace("1 0 0 1 0 0", "2 0 0 2 0 0");
        assert!(fitted_base(base, &refit, "r", &assets).is_some());
        for other in [
            base.replacen("folio:ref/r1\"", "folio:ref/r99\"", 1),
            base.replacen("folio:ref/r1\"", "file:///C:/x.png\"", 1),
            base.replace("Value=\"folio:ref/r1\"", "Value=\"folio:ref/r10000000001\""),
            relinked.replace("Stamp=\"s\"", "Stamp=\"t\""),
        ] {
            assert!(fitted_base(base, &other, "r", &assets).is_none(), "{other}");
        }
    }
}
