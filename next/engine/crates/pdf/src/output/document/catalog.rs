//! Reserves document references and writes the document metadata, layers, and catalog.

use super::{Refs, WriteInput};
use crate::output::color_spaces::write_icc_profile;
use crate::{ExportLayers, colors, meta, title};
use folio_model::Document;
use pdf_writer::{Name, Pdf, Ref, Str, TextStr};

pub(super) struct DocumentRefs {
    catalog: Ref,
    pub(super) pages: Ref,
    info: Ref,
    metadata: Ref,
    pub(super) profile: Ref,
    pub(super) layers: Vec<Ref>,
}

impl DocumentRefs {
    pub(super) fn reserve(refs: &mut Refs, layer_count: usize) -> Self {
        Self {
            catalog: refs.next(),
            pages: refs.next(),
            info: refs.next(),
            metadata: refs.next(),
            profile: refs.next(),
            layers: (0..layer_count).map(|_| refs.next()).collect(),
        }
    }

    pub(super) fn write(&self, pdf: &mut Pdf, input: &WriteInput<'_, '_>) -> &'static str {
        let identifier = meta::condition_identifier(&input.facts.description).unwrap_or("Custom");
        write_icc_profile(pdf, self.profile, input.profile, 4, input.level);
        let title = title::document_title(input.opts.title.as_deref(), &input.opts.document_name);
        let producer = format!("folio-pdf {}", env!("CARGO_PKG_VERSION"));
        let seed = match input.opts.release_time {
            Some(t) => colors::fnv(input.opts.document_id.as_deref().unwrap_or(&title).as_bytes()) ^ (t as u64).rotate_left(21),
            None => colors::fnv(title.as_bytes()) ^ (meta::now_secs() as u64).wrapping_mul(0x9E37_79B9) ^ (std::process::id() as u64) << 32,
        };
        let document_id = meta::uuid(seed);
        let instance_id = meta::uuid(seed.rotate_left(17) ^ 0xA5A5);
        let xmp = meta::xmp(&meta::XmpFields {
            title: &title,
            creator_tool: "Folio Studio",
            producer: &producer,
            date: input.date,
            document_id: &document_id,
            instance_id: &instance_id,
            pdfx_version: input.preset.info_version().0,
            pdfx_conformance: input.preset.info_version().1,
        });
        pdf.metadata(self.metadata, xmp.as_bytes());
        {
            let (y, mo, d, hh, mi, ss) = meta::civil(input.export_secs);
            let pdate = pdf_writer::Date::new(y as u16).month(mo as u8).day(d as u8).hour(hh as u8).minute(mi as u8).second(ss as u8).utc_offset_hour(0).utc_offset_minute(0);
            let mut info = pdf.document_info(self.info);
            info.title(TextStr(&title));
            info.creator(TextStr("Folio Studio"));
            info.producer(TextStr(&producer));
            info.creation_date(pdate);
            info.modified_date(pdate);
            info.trapped(pdf_writer::types::TrappingStatus::NotTrapped);
            let (version, conformance) = input.preset.info_version();
            if input.preset.is_pdfx() { info.pair(Name(b"GTS_PDFXVersion"), Str(version.as_bytes())); }
            if let Some(c) = conformance {
                info.pair(Name(b"GTS_PDFXConformance"), Str(c.as_bytes()));
            }
        }
        self.write_catalog(pdf, input, identifier);
        let id_a = meta::uuid(seed ^ 1).replace('-', "");
        let id_b = meta::uuid(seed ^ 2).replace('-', "");
        let hex = |s: &str| (0..s.len()).step_by(2).filter_map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect::<Vec<u8>>();
        pdf.set_file_id((hex(&id_a), hex(&id_b)));
        identifier
    }

    fn write_catalog(&self, pdf: &mut Pdf, input: &WriteInput<'_, '_>, identifier: &str) {
        // Acrobat layers: the groups, then the catalog's OCProperties (default configuration "Default": ON/OFF by Export Layers, the
        // Order a labelled list of the layers from the top one down with "Guides and Grids" last, no radio-button groups; no /AS)
        for (g, r) in input.ocgs.iter().zip(&self.layers) {
            let mut d = pdf.indirect(*r).dict();
            d.pair(Name(b"Type"), Name(b"OCG"));
            d.pair(Name(b"Name"), TextStr(g.name));
            d.insert(Name(b"Intent")).array().items([Name(b"View"), Name(b"Design")]);
            let mut usage = d.insert(Name(b"Usage")).dict();
            let mut creator = usage.insert(Name(b"CreatorInfo")).dict();
            creator.pair(Name(b"Creator"), TextStr("Folio Studio"));
            creator.pair(Name(b"Subtype"), Name(b"Artwork"));
        }
        let mut cat = pdf.catalog(self.catalog);
        cat.pages(self.pages);
        cat.metadata(self.metadata);
        if !input.ocgs.is_empty() {
            let mut oc = cat.insert(Name(b"OCProperties")).dict();
            oc.insert(Name(b"OCGs")).array().items(self.layers.iter().copied());
            let mut d = oc.insert(Name(b"D")).dict();
            d.pair(Name(b"Name"), TextStr("Default"));
            d.insert(Name(b"ON")).array().items(input.ocgs.iter().zip(&self.layers).filter(|(g, _)| g.on).map(|(_, r)| *r));
            d.insert(Name(b"OFF")).array().items(input.ocgs.iter().zip(&self.layers).filter(|(g, _)| !g.on).map(|(_, r)| *r));
            {
                let mut order = d.insert(Name(b"Order")).array();
                let mut list = order.push().array();
                // the label is the document's file name (InDesign: chapter1.indd)
                list.item(TextStr(title::document_filename(&input.opts.document_name).unwrap_or("Document")));
                list.items(self.layers.iter().skip(1).rev().copied());
                list.item(self.layers[0]);
            }
            d.insert(Name(b"RBGroups")).array();
        }
        if input.preset.is_pdfx() {
            let mut ois = cat.insert(Name(b"OutputIntents")).array();
            let mut oi = ois.push().dict();
            oi.pair(Name(b"Type"), Name(b"OutputIntent"));
            oi.pair(Name(b"S"), Name(b"GTS_PDFX"));
            oi.pair(Name(b"OutputConditionIdentifier"), TextStr(identifier));
            oi.pair(Name(b"OutputCondition"), TextStr(&input.facts.description));
            oi.pair(Name(b"Info"), TextStr(&input.facts.description));
            oi.pair(Name(b"RegistryName"), TextStr("http://www.color.org"));
            oi.pair(Name(b"DestOutputProfile"), self.profile);
        }
    }
}

/// An optional content group for a document layer or for guides and grids.
pub(crate) struct LayerGroup<'d> {
    name: &'d str,
    pub(crate) layer: Option<&'d str>,
    /// On in the default view (Export Layers).
    on: bool,
}

/// Number guides and grids first, then document layers from bottom to top.
pub(crate) fn layer_groups(doc: &Document, which: ExportLayers) -> Vec<LayerGroup<'_>> {
    let mut layers: Vec<&folio_model::Layer> = doc.layers.iter().collect();
    layers.sort_by_key(|l| l.order);
    let mut out = vec![LayerGroup { name: "Guides and Grids", layer: None, on: false }];
    out.extend(layers.into_iter().map(|l| LayerGroup { name: &l.name, layer: Some(&l.id), on: which.includes(l.visible, l.printable) }));
    out
}
