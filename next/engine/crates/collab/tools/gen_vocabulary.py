"""Regenerate `src/model/vocabulary.tsv`: the IDML names Folio knows under Spread and Story.

The table is not written by hand. It is the elements (with their parents) and attributes
that occur in the object parts (top-level page items, stories) of a corpus Folio reads and
writes, kept only when the name also appears as a string literal in the engine's IDML
reading and writing code. The corpus: the oracle fixtures (InDesign-made IDML that Folio
reads), the samples in the repository and any extra package given on the command line (for
example a document made with Folio editor commands). The properties of paragraph and
character styles count as properties of paragraph and character ranges.

Excluded on purpose: what the working copy strips before it leaves the host (labels,
metadata packets, embedded contents, link metadata, XML structure stories, events) and the
`hint` attribute. Those never appear in a participant's base, so a participant cannot add them.

Usage: python -I gen_vocabulary.py [EXTRA.folio|EXTRA.idml ...]
"""
import re
import sys
import zipfile
import xml.etree.ElementTree as ET
from pathlib import Path

CRATE = Path(__file__).resolve().parents[1]
ENGINE = CRATE.parent
REPO = ENGINE.parents[2]
SOURCES = ["idml", "edit", "model", "project", "text", "render"]
STRIPPED = {"Label", "KeyValuePair", "MetadataPacketPreference", "Contents", "LinkMetadata", "XMLStory", "Events"}
ROOTS = {"Rectangle", "Oval", "Polygon", "GraphicLine", "TextFrame", "Group", "Button", "MultiStateObject",
         "FormField", "EPSText", "TextPath", "EndnoteTextFrame", "CheckBox", "ComboBox", "ListBox",
         "RadioButton", "TextBox", "SignatureField", "HtmlItem", "Movie", "Sound"}
NAME = re.compile(r"^[A-Za-z_][A-Za-z0-9_:]{0,63}$")


def literals():
    """Names the engine's IDML code spells: string literals ("Name"), and the element and
    attribute names inside the XML it writes from templates (<Name, Name=")."""
    found = set()
    for crate in SOURCES:
        for p in (ENGINE / crate / "src").rglob("*"):
            if p.suffix not in (".rs", ".xml"):
                continue
            text = p.read_text(encoding="utf-8", errors="ignore")
            found.update(re.findall(r'"([A-Za-z_][A-Za-z0-9_:]*)"', text))
            found.update(re.findall(r'<([A-Za-z_][A-Za-z0-9_:]*)', text))
            found.update(re.findall(r'([A-Za-z_][A-Za-z0-9_:]*)=\\?"', text))
    return found


def corpus(extra):
    files = sorted((REPO / "next/oracle/fixtures").glob("*.idml"))
    files += sorted((REPO / "samples").rglob("*.folio"))
    files += sorted((REPO / "artifacts/oss-readme-20261125/samples").rglob("*.folio"))
    files += [Path(p) for p in extra]
    return files


def local(tag):
    # ElementTree spells a namespaced name {uri}Name; IDML packaging roots are idPkg:Name.
    if tag.startswith("{http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging}"):
        return "idPkg:" + tag.split("}")[1]
    return tag.split("}")[-1]


def main():
    known = literals()
    parents, attrs = {}, set()

    def walk(e, parent):
        tag = local(e.tag)
        if tag in STRIPPED:
            return
        parents.setdefault(tag, set()).add(parent)
        for a in e.attrib:
            name = local(a)
            if name != "hint":
                attrs.add(name)
        for c in e:
            walk(c, tag)

    for path in corpus(sys.argv[1:]):
        with zipfile.ZipFile(path) as z:
            for n in z.namelist():
                if not n.endswith(".xml"):
                    continue
                if n.startswith("Spreads/"):
                    root = ET.fromstring(z.read(n))
                    for spread in root:
                        for item in spread:
                            if local(item.tag) in ROOTS:
                                walk(item, "-")
                elif n == "Resources/Styles.xml":
                    # A text style's properties are the direct formatting a range of text can
                    # carry (<Properties><TabList>…, <Leading type="unit">…).
                    for style in ET.fromstring(z.read(n)).iter():
                        kind = local(style.tag)
                        if kind in ("ParagraphStyle", "CharacterStyle"):
                            for props in style:
                                if local(props.tag) == "Properties":
                                    walk(props, kind + "Range")
                elif n.startswith("Stories/"):
                    root = ET.fromstring(z.read(n))
                    parents.setdefault("idPkg:Story", set()).add("-")
                    for story in root:
                        walk(story, "idPkg:Story")
    parents.setdefault("Story", set()).add("-")
    rows = []
    for tag in sorted(parents):
        if not NAME.match(tag) or (tag not in known and tag.split(":")[-1] not in known):
            continue
        ps = sorted(p for p in parents[tag] if p == "-" or p in parents)
        rows.append("%s\t%s" % (tag, " ".join(ps)))
    names = sorted(a for a in attrs if NAME.match(a) and (a in known or a.split(":")[-1] in known))
    out = CRATE / "src/model/vocabulary.tsv"
    with out.open("w", encoding="utf-8", newline="\n") as f:
        f.write("# Generated by tools/gen_vocabulary.py (collab-c16). Do not edit by hand.\n")
        f.write("# element<TAB>parents (- = the object itself: a page item or a story part)\n")
        for r in rows:
            f.write(r + "\n")
        f.write("@attributes\t" + " ".join(names) + "\n")
    print("elements", len(rows), "attributes", len(names))


if __name__ == "__main__":
    main()
