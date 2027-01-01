//! Embedded `LiberationSerif` `TrueType` metrics, glyph subsetting, and PDF `Type0` /
//! `CIDFontType2` + `ToUnicode` `CMap` builder for crisp selectable Cyrillic/Latin vector stamps.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::LazyLock;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use subsetter::{GlyphRemapper, subset};
use ttf_parser::{Face, GlyphId};

use super::zlib_compress;
use crate::pdf_edit::PdfEditError;

const LIBERATION_SERIF_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/LiberationSerif-Regular.ttf");
const LIBERATION_SERIF_BOLD: &[u8] = include_bytes!("../../assets/fonts/LiberationSerif-Bold.ttf");

static REGULAR_FACE: LazyLock<Option<Face<'static>>> =
    LazyLock::new(|| Face::parse(LIBERATION_SERIF_REGULAR, 0).ok());
static BOLD_FACE: LazyLock<Option<Face<'static>>> =
    LazyLock::new(|| Face::parse(LIBERATION_SERIF_BOLD, 0).ok());

fn face_char_width(face: &Face<'_>, ch: char, font_size: f32) -> f32 {
    let upem = f32::from(face.units_per_em().max(1));
    let gid = face.glyph_index(ch).unwrap_or(GlyphId(0));
    let advance = face.glyph_hor_advance(gid).unwrap_or(500);
    f32::from(advance) * font_size / upem
}

#[must_use]
pub fn measure_stamp_char_width(ch: char, font_size: f32, bold: bool) -> f32 {
    let face = if bold {
        BOLD_FACE.as_ref()
    } else {
        REGULAR_FACE.as_ref()
    };
    face.map_or(font_size * 0.5, |parsed| {
        face_char_width(parsed, ch, font_size)
    })
}

#[must_use]
pub fn measure_stamp_text_width(text: &str, font_size: f32, bold: bool) -> f32 {
    let face = if bold {
        BOLD_FACE.as_ref()
    } else {
        REGULAR_FACE.as_ref()
    };
    face.map_or_else(
        || (text.chars().count() as f32) * font_size * 0.5,
        |parsed| {
            text.chars()
                .map(|ch| face_char_width(parsed, ch, font_size))
                .sum()
        },
    )
}

fn subset_tag(font_name: &str, subset_ttf: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in font_name.as_bytes().iter().chain(subset_ttf) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let mut tag = String::with_capacity(6);
    let mut rem = hash;
    for _ in 0..6 {
        tag.push(char::from(b'A' + (rem % 26) as u8));
        rem /= 26;
    }
    tag
}

pub(super) struct SubsetFontCollector<'a> {
    font_data: &'a [u8],
    face: Face<'a>,
    postscript_name: &'static str,
    stem_v: i64,
    remapper: GlyphRemapper,
    new_to_old: Vec<u16>,
    new_to_char: BTreeMap<u16, char>,
    used_any: bool,
}

impl<'a> SubsetFontCollector<'a> {
    pub(super) fn regular() -> Result<Self, PdfEditError> {
        Self::new(LIBERATION_SERIF_REGULAR, "LiberationSerif-Regular", 80)
    }

    pub(super) fn bold() -> Result<Self, PdfEditError> {
        Self::new(LIBERATION_SERIF_BOLD, "LiberationSerif-Bold", 120)
    }

    fn new(
        font_data: &'a [u8],
        postscript_name: &'static str,
        stem_v: i64,
    ) -> Result<Self, PdfEditError> {
        let face = Face::parse(font_data, 0)
            .map_err(|err| PdfEditError::InvalidDocument(format!("embedded font parse: {err}")))?;
        Ok(Self {
            font_data,
            face,
            postscript_name,
            stem_v,
            remapper: GlyphRemapper::new(),
            new_to_old: vec![0],
            new_to_char: BTreeMap::new(),
            used_any: false,
        })
    }

    pub(super) fn char_width(&self, ch: char, font_size: f32) -> f32 {
        face_char_width(&self.face, ch, font_size)
    }

    pub(super) fn measure_text(&self, text: &str, font_size: f32) -> f32 {
        text.chars().map(|ch| self.char_width(ch, font_size)).sum()
    }

    pub(super) fn encode_hex(&mut self, text: &str) -> String {
        let mut hex = String::with_capacity(text.len() * 4);
        for ch in text.chars() {
            let old_gid = self.face.glyph_index(ch).map_or(0, |id| id.0);
            let new_gid = self.remapper.remap(old_gid);
            let slot = usize::from(new_gid);
            if slot >= self.new_to_old.len() {
                self.new_to_old.resize(slot + 1, 0);
            }
            self.new_to_old[slot] = old_gid;
            self.new_to_char.entry(new_gid).or_insert(ch);
            self.used_any = true;
            let _ = write!(hex, "{new_gid:04X}");
        }
        hex
    }

    fn scale_unit(&self, raw: i16) -> i64 {
        let upem = f32::from(self.face.units_per_em().max(1));
        (f32::from(raw) * 1000.0 / upem).round() as i64
    }

    fn build_to_unicode_cmap(&self) -> Vec<u8> {
        let mut cmap = String::from(
            "/CIDInit /ProcSet findresource begin\n\
             12 dict begin\n\
             begincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /Adobe-Identity-UCS def\n\
             /CMapType 2 def\n\
             1 begincodespacerange\n\
             <0000> <FFFF>\n\
             endcodespacerange\n",
        );
        let pairs: Vec<(u16, char)> = self.new_to_char.iter().map(|(&g, &c)| (g, c)).collect();
        for chunk in pairs.chunks(100) {
            let _ = writeln!(cmap, "{} beginbfchar", chunk.len());
            for &(gid, ch) in chunk {
                let mut utf16 = [0u16; 2];
                let encoded = ch.encode_utf16(&mut utf16);
                let _ = write!(cmap, "<{gid:04X}> <");
                for unit in encoded {
                    let _ = write!(cmap, "{unit:04X}");
                }
                cmap.push_str(">\n");
            }
            cmap.push_str("endbfchar\n");
        }
        cmap.push_str(
            "endcmap\n\
             CMapName currentdict /CMap defineresource pop\n\
             end\n\
             end\n",
        );
        cmap.into_bytes()
    }

    pub(super) fn embed(self, doc: &mut Document) -> Result<Option<ObjectId>, PdfEditError> {
        if !self.used_any {
            return Ok(None);
        }
        let subset_ttf = subset(self.font_data, 0, &self.remapper).map_err(|err| {
            PdfEditError::InvalidDocument(format!("TrueType font subset failed: {err:?}"))
        })?;
        let tag = subset_tag(self.postscript_name, &subset_ttf);
        let subset_name = format!("{tag}+{}", self.postscript_name);
        let compressed_ttf = zlib_compress(&subset_ttf)?;
        let mut font_file_dict = Dictionary::new();
        font_file_dict.set("Length1", Object::Integer(subset_ttf.len() as i64));
        font_file_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        let font_file_id =
            doc.add_object(Object::Stream(Stream::new(font_file_dict, compressed_ttf)));

        let bbox = self.face.global_bounding_box();
        let ascent = self.scale_unit(self.face.ascender());
        let descent = self.scale_unit(self.face.descender());
        let cap_height = self
            .face
            .capital_height()
            .map_or(ascent, |val| self.scale_unit(val));
        let mut descriptor = Dictionary::new();
        descriptor.set("Type", Object::Name(b"FontDescriptor".to_vec()));
        descriptor.set("FontName", Object::Name(subset_name.as_bytes().to_vec()));
        descriptor.set("Flags", Object::Integer(32));
        descriptor.set(
            "FontBBox",
            Object::Array(vec![
                Object::Integer(self.scale_unit(bbox.x_min)),
                Object::Integer(self.scale_unit(bbox.y_min)),
                Object::Integer(self.scale_unit(bbox.x_max)),
                Object::Integer(self.scale_unit(bbox.y_max)),
            ]),
        );
        descriptor.set("ItalicAngle", Object::Integer(0));
        descriptor.set("Ascent", Object::Integer(ascent));
        descriptor.set("Descent", Object::Integer(descent));
        descriptor.set("CapHeight", Object::Integer(cap_height));
        descriptor.set("StemV", Object::Integer(self.stem_v));
        descriptor.set("FontFile2", Object::Reference(font_file_id));
        let descriptor_id = doc.add_object(Object::Dictionary(descriptor));

        let upem = f32::from(self.face.units_per_em().max(1));
        let widths: Vec<Object> = self
            .new_to_old
            .iter()
            .map(|&old_gid| {
                let adv = self.face.glyph_hor_advance(GlyphId(old_gid)).unwrap_or(500);
                Object::Integer((f32::from(adv) * 1000.0 / upem).round() as i64)
            })
            .collect();

        let mut cid_sys = Dictionary::new();
        cid_sys.set(
            "Registry",
            Object::String(b"Adobe".to_vec(), StringFormat::Literal),
        );
        cid_sys.set(
            "Ordering",
            Object::String(b"Identity".to_vec(), StringFormat::Literal),
        );
        cid_sys.set("Supplement", Object::Integer(0));

        let mut cid_font = Dictionary::new();
        cid_font.set("Type", Object::Name(b"Font".to_vec()));
        cid_font.set("Subtype", Object::Name(b"CIDFontType2".to_vec()));
        cid_font.set("BaseFont", Object::Name(subset_name.as_bytes().to_vec()));
        cid_font.set("CIDSystemInfo", Object::Dictionary(cid_sys));
        cid_font.set("FontDescriptor", Object::Reference(descriptor_id));
        cid_font.set("DW", Object::Integer(500));
        cid_font.set(
            "W",
            Object::Array(vec![Object::Integer(0), Object::Array(widths)]),
        );
        cid_font.set("CIDToGIDMap", Object::Name(b"Identity".to_vec()));
        let cid_font_id = doc.add_object(Object::Dictionary(cid_font));

        let cmap_zlib = zlib_compress(&self.build_to_unicode_cmap())?;
        let mut cmap_dict = Dictionary::new();
        cmap_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        let to_unicode_id = doc.add_object(Object::Stream(Stream::new(cmap_dict, cmap_zlib)));

        let mut type0 = Dictionary::new();
        type0.set("Type", Object::Name(b"Font".to_vec()));
        type0.set("Subtype", Object::Name(b"Type0".to_vec()));
        type0.set("BaseFont", Object::Name(subset_name.as_bytes().to_vec()));
        type0.set("Encoding", Object::Name(b"Identity-H".to_vec()));
        type0.set(
            "DescendantFonts",
            Object::Array(vec![Object::Reference(cid_font_id)]),
        );
        type0.set("ToUnicode", Object::Reference(to_unicode_id));
        Ok(Some(doc.add_object(Object::Dictionary(type0))))
    }
}
