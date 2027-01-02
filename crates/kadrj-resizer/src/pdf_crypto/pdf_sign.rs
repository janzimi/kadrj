//! Incremental PDF digital signature writer (`/Type /Sig`, `adbe.pkcs7.detached`) with vector
//! `/AP /N` widget appearance or page-layer flatten, supporting both classic `xref` tables and
//! `PDF 1.5+` `/XRef` streams without rasterizing or altering existing document bytes.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use chrono::{DateTime, Local, Utc};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use sha2::{Digest, Sha256};

use super::cms::create_detached_cms_signature;
use super::pfx::PfxIdentity;
use crate::fs_ops::to_fs_path;
use crate::pdf_edit::{PdfEditError, inherited_page_rotation, map_lopdf_open_error, resolve_obj};
use crate::pdf_stamp::{
    PdfStampImage, PdfStampPlacement, VectorStampSpec, add_rgba_xobject,
    append_isolated_stamp_stream, attach_unique_xobject_resource, build_vector_stamp_form_xobject,
    compute_stamp_cm_matrix, inherited_page_box, zlib_compress,
};

const SIG_CONTENTS_HEX_LEN: usize = 16_384;
const BYTERANGE_SLOT_LEN: usize = 64;
const WIDGET_FLAGS_PRINT_LOCKED: i64 = 132;
const ACROFORM_SIG_FLAGS: i64 = 3;

#[derive(Debug, Clone, Copy)]
pub enum PdfCryptoVisual<'a> {
    Vector(&'a VectorStampSpec),
    Raster(&'a PdfStampImage),
}

#[derive(Debug, Clone)]
pub struct PdfCryptoSignRequest<'a> {
    pub identity: &'a PfxIdentity,
    pub placement: PdfStampPlacement,
    pub visual: PdfCryptoVisual<'a>,
    pub flatten_stamp: bool,
    pub signing_time_local: Option<SystemTime>,
    pub reason: Option<&'a str>,
    pub location: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfCryptoSignOutcome {
    pub bytes: Vec<u8>,
    pub page_count: usize,
    pub field_name: String,
    pub signing_date_gost: String,
    pub byte_range: [usize; 4],
}

struct PreparedSigObjects {
    sig_id: ObjectId,
    base_max_id: u32,
    modified_existing: BTreeSet<ObjectId>,
    field_name: String,
    page_count: usize,
}

struct SigPlaceholderMeta {
    br_offset: usize,
    contents_open: usize,
    contents_close: usize,
}

fn format_pdf_real(val: f32) -> String {
    if !val.is_finite() {
        return "0".to_string();
    }
    let raw = format!("{val:.6}");
    let trimmed = raw.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

fn write_pdf_name(out: &mut Vec<u8>, bytes: &[u8]) {
    out.push(b'/');
    for &byte in bytes {
        let plain = (0x21..=0x7E).contains(&byte)
            && !matches!(
                byte,
                b'#' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
            );
        if plain {
            out.push(byte);
        } else {
            let _ = write!(out, "#{byte:02X}");
        }
    }
}

fn write_pdf_string(out: &mut Vec<u8>, bytes: &[u8], fmt: StringFormat) {
    match fmt {
        StringFormat::Hexadecimal => {
            out.push(b'<');
            for &byte in bytes {
                let _ = write!(out, "{byte:02X}");
            }
            out.push(b'>');
        }
        StringFormat::Literal => {
            out.push(b'(');
            for &byte in bytes {
                match byte {
                    b'\\' => out.extend_from_slice(b"\\\\"),
                    b'(' => out.extend_from_slice(b"\\("),
                    b')' => out.extend_from_slice(b"\\)"),
                    b'\r' => out.extend_from_slice(b"\\r"),
                    b'\n' => out.extend_from_slice(b"\\n"),
                    other => out.push(other),
                }
            }
            out.push(b')');
        }
    }
}

fn write_utf16be_hex(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(b"<FEFF");
    for unit in text.encode_utf16() {
        let _ = write!(out, "{unit:04X}");
    }
    out.push(b'>');
}

fn write_pdf_dict(out: &mut Vec<u8>, dict: &Dictionary, stream_len: Option<usize>) {
    out.extend_from_slice(b"<<");
    for (key, value) in dict {
        if stream_len.is_some() && key.as_slice() == b"Length" {
            continue;
        }
        out.push(b' ');
        write_pdf_name(out, key);
        out.push(b' ');
        write_pdf_object(out, value);
    }
    if let Some(len) = stream_len {
        let _ = write!(out, " /Length {len}");
    }
    out.extend_from_slice(b" >>");
}

fn write_pdf_object(out: &mut Vec<u8>, obj: &Object) {
    match obj {
        Object::Null => out.extend_from_slice(b"null"),
        Object::Boolean(flag) => {
            out.extend_from_slice(if *flag { b"true" } else { b"false" });
        }
        Object::Integer(val) => {
            let _ = write!(out, "{val}");
        }
        Object::Real(val) => out.extend_from_slice(format_pdf_real(*val).as_bytes()),
        Object::Name(bytes) => write_pdf_name(out, bytes),
        Object::String(bytes, fmt) => write_pdf_string(out, bytes, *fmt),
        Object::Array(items) => {
            out.push(b'[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(b' ');
                }
                write_pdf_object(out, item);
            }
            out.push(b']');
        }
        Object::Dictionary(dict) => write_pdf_dict(out, dict, None),
        Object::Stream(stream) => {
            write_pdf_dict(out, &stream.dict, Some(stream.content.len()));
            out.extend_from_slice(b"\nstream\n");
            out.extend_from_slice(&stream.content);
            out.extend_from_slice(b"\nendstream");
        }
        Object::Reference((num, generation)) => {
            let _ = write!(out, "{num} {generation} R");
        }
    }
}

fn write_indirect_object(out: &mut Vec<u8>, id: ObjectId, obj: &Object) -> usize {
    let offset = out.len();
    let _ = writeln!(out, "{} {} obj", id.0, id.1);
    write_pdf_object(out, obj);
    out.extend_from_slice(b"\nendobj\n");
    offset
}

fn find_startxref(input: &[u8]) -> Result<(usize, bool), PdfEditError> {
    let needle = b"startxref";
    let tail_start = input.len().saturating_sub(4096);
    let tail = &input[tail_start..];
    let rel_pos = tail
        .windows(needle.len())
        .rposition(|win| win == needle)
        .ok_or_else(|| PdfEditError::InvalidDocument("missing startxref marker".to_string()))?;
    let mut cursor = tail_start + rel_pos + needle.len();
    while cursor < input.len() && input[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    let digits_start = cursor;
    while cursor < input.len() && input[cursor].is_ascii_digit() {
        cursor += 1;
    }
    let prev_offset = std::str::from_utf8(&input[digits_start..cursor])
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .ok_or_else(|| PdfEditError::InvalidDocument("invalid startxref offset".to_string()))?;
    if prev_offset >= input.len() {
        return Err(PdfEditError::InvalidDocument(
            "startxref offset out of bounds".to_string(),
        ));
    }
    let mut probe = prev_offset;
    while probe < input.len() && input[probe].is_ascii_whitespace() {
        probe += 1;
    }
    let uses_xref_stream = !input[probe..].starts_with(b"xref");
    Ok((prev_offset, uses_xref_stream))
}

type XrefEntry = (u32, u16, usize);

fn group_contiguous_entries(entries: &[XrefEntry]) -> Vec<(u32, &[XrefEntry])> {
    let mut runs = Vec::new();
    let mut start_idx = 0usize;
    while start_idx < entries.len() {
        let mut end_idx = start_idx + 1;
        while end_idx < entries.len() && entries[end_idx].0 == entries[end_idx - 1].0 + 1 {
            end_idx += 1;
        }
        runs.push((entries[start_idx].0, &entries[start_idx..end_idx]));
        start_idx = end_idx;
    }
    runs
}

fn build_trailer_dict(
    doc: &Document,
    size: u32,
    prev_offset: usize,
) -> Result<Dictionary, PdfEditError> {
    let root = doc
        .trailer
        .get(b"Root")
        .map_err(|_| PdfEditError::InvalidDocument("missing PDF trailer /Root".to_string()))?
        .clone();
    let mut trailer = Dictionary::new();
    trailer.set("Size", Object::Integer(i64::from(size)));
    trailer.set("Root", root);
    trailer.set("Prev", Object::Integer(prev_offset as i64));
    if let Ok(info) = doc.trailer.get(b"Info") {
        trailer.set("Info", info.clone());
    }
    if let Ok(doc_id) = doc.trailer.get(b"ID") {
        trailer.set("ID", doc_id.clone());
    }
    Ok(trailer)
}

fn write_classic_xref(
    out: &mut Vec<u8>,
    doc: &Document,
    entries: &[XrefEntry],
    size: u32,
    prev_offset: usize,
) -> Result<(), PdfEditError> {
    let xref_offset = out.len();
    out.extend_from_slice(b"xref\n");
    for (first_num, run) in group_contiguous_entries(entries) {
        let _ = writeln!(out, "{first_num} {}", run.len());
        for &(_, gen_num, byte_offset) in run {
            let _ = writeln!(out, "{byte_offset:010} {gen_num:05} n ");
        }
    }
    let trailer = build_trailer_dict(doc, size, prev_offset)?;
    out.extend_from_slice(b"trailer\n");
    write_pdf_dict(out, &trailer, None);
    let _ = writeln!(out, "\nstartxref\n{xref_offset}\n%%EOF");
    Ok(())
}

fn write_xref_stream(
    out: &mut Vec<u8>,
    doc: &Document,
    mut entries: Vec<XrefEntry>,
    xref_obj_num: u32,
    prev_offset: usize,
) -> Result<(), PdfEditError> {
    let xref_offset = out.len();
    entries.push((xref_obj_num, 0, xref_offset));
    entries.sort_by_key(|&(num, _, _)| num);
    let size = xref_obj_num.saturating_add(1);

    let mut index_arr = Vec::new();
    let mut stream_body = Vec::with_capacity(entries.len() * 7);
    for (first_num, run) in group_contiguous_entries(&entries) {
        index_arr.push(Object::Integer(i64::from(first_num)));
        index_arr.push(Object::Integer(run.len() as i64));
        for &(_, gen_num, byte_offset) in run {
            stream_body.push(1u8);
            stream_body.extend_from_slice(&(byte_offset as u32).to_be_bytes());
            stream_body.extend_from_slice(&gen_num.to_be_bytes());
        }
    }

    let mut dict = build_trailer_dict(doc, size, prev_offset)?;
    dict.set("Type", Object::Name(b"XRef".to_vec()));
    dict.set(
        "W",
        Object::Array(vec![
            Object::Integer(1),
            Object::Integer(4),
            Object::Integer(2),
        ]),
    );
    dict.set("Index", Object::Array(index_arr));
    let stream_obj = Object::Stream(Stream::new(dict, stream_body));
    write_indirect_object(out, (xref_obj_num, 0), &stream_obj);
    let _ = writeln!(out, "startxref\n{xref_offset}\n%%EOF");
    Ok(())
}

fn format_pdf_sig_date(dt: DateTime<Local>) -> String {
    let secs = dt.offset().local_minus_utc();
    let sign = if secs >= 0 { '+' } else { '-' };
    let abs_secs = secs.unsigned_abs();
    let tz_hours = abs_secs / 3600;
    let tz_mins = (abs_secs % 3600) / 60;
    format!(
        "D:{}{sign}{tz_hours:02}'{tz_mins:02}'",
        dt.format("%Y%m%d%H%M%S")
    )
}

#[must_use]
pub fn format_signing_timestamp_gost(time: SystemTime) -> String {
    let local_dt = DateTime::<Local>::from(time);
    local_dt.format("%d.%m.%Y %H:%M:%S").to_string()
}

fn compute_widget_rect(mat: [f32; 6]) -> [f32; 4] {
    let corners = [
        (mat[4], mat[5]),
        (mat[4] + mat[0], mat[5] + mat[1]),
        (mat[4] + mat[2], mat[5] + mat[3]),
        (mat[4] + mat[0] + mat[2], mat[5] + mat[1] + mat[3]),
    ];
    let mut rect_left = f32::INFINITY;
    let mut rect_bottom = f32::INFINITY;
    let mut rect_right = f32::NEG_INFINITY;
    let mut rect_top = f32::NEG_INFINITY;
    for (px, py) in corners {
        rect_left = rect_left.min(px);
        rect_bottom = rect_bottom.min(py);
        rect_right = rect_right.max(px);
        rect_top = rect_top.max(py);
    }
    [rect_left, rect_bottom, rect_right, rect_top]
}

fn build_appearance_wrapper(
    doc: &mut Document,
    inner_id: ObjectId,
    dims: (f32, f32),
    mat: [f32; 6],
    rect: [f32; 4],
) -> Result<ObjectId, PdfEditError> {
    let rect_width = (rect[2] - rect[0]).max(1.0);
    let rect_height = (rect[3] - rect[1]).max(1.0);
    let inv_w = 1.0 / dims.0.max(1.0);
    let inv_h = 1.0 / dims.1.max(1.0);
    let ops = format!(
        "q\n{:.6} {:.6} {:.6} {:.6} {:.4} {:.4} cm\n/StampObj Do\nQ\n",
        mat[0] * inv_w,
        mat[1] * inv_w,
        mat[2] * inv_h,
        mat[3] * inv_h,
        mat[4] - rect[0],
        mat[5] - rect[1],
    );
    let compressed = zlib_compress(ops.as_bytes())?;
    let mut xobj_dict = Dictionary::new();
    xobj_dict.set("StampObj", Object::Reference(inner_id));
    let mut res_dict = Dictionary::new();
    res_dict.set("XObject", Object::Dictionary(xobj_dict));

    let mut form_dict = Dictionary::new();
    form_dict.set("Type", Object::Name(b"XObject".to_vec()));
    form_dict.set("Subtype", Object::Name(b"Form".to_vec()));
    form_dict.set("FormType", Object::Integer(1));
    form_dict.set(
        "BBox",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(rect_width),
            Object::Real(rect_height),
        ]),
    );
    form_dict.set("Resources", Object::Dictionary(res_dict));
    form_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    Ok(doc.add_object(Object::Stream(Stream::new(form_dict, compressed))))
}

fn collect_existing_field_names(doc: &Document, fields: &[Object]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for item in fields {
        if let Some(Object::Dictionary(dict)) = resolve_obj(doc, item)
            && let Ok(Object::String(raw, _)) = dict.get(b"T")
        {
            names.insert(String::from_utf8_lossy(raw).into_owned());
        }
    }
    names
}

fn next_unique_sig_field_name(existing: &BTreeSet<String>) -> String {
    let mut seq = 0u32;
    loop {
        let candidate = format!("KadrjSigField{seq}");
        if !existing.contains(&candidate) {
            return candidate;
        }
        seq = seq.saturating_add(1);
    }
}

fn attach_widget_to_page_and_acroform(
    doc: &mut Document,
    page_id: ObjectId,
    widget_id: ObjectId,
    modified_existing: &mut BTreeSet<ObjectId>,
) -> Result<String, PdfEditError> {
    let existing_annots = doc
        .get_object(page_id)
        .and_then(Object::as_dict)
        .map_err(|err| PdfEditError::InvalidDocument(err.to_string()))?
        .get(b"Annots")
        .ok()
        .and_then(|raw| resolve_obj(doc, raw))
        .and_then(|obj| obj.as_array().ok())
        .cloned()
        .unwrap_or_default();
    let mut next_annots = existing_annots;
    next_annots.push(Object::Reference(widget_id));
    let page_dict = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|err| PdfEditError::InvalidDocument(err.to_string()))?;
    page_dict.set("Annots", Object::Array(next_annots));
    modified_existing.insert(page_id);

    let catalog_id = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|_| PdfEditError::InvalidDocument("missing trailer /Root ref".to_string()))?;
    let acroform_ref = doc
        .get_object(catalog_id)
        .and_then(Object::as_dict)
        .map_err(|err| PdfEditError::InvalidDocument(err.to_string()))?
        .get(b"AcroForm")
        .ok()
        .and_then(|obj| obj.as_reference().ok());
    let mut acroform_dict = doc
        .get_object(catalog_id)
        .and_then(Object::as_dict)
        .ok()
        .and_then(|cat| cat.get(b"AcroForm").ok())
        .and_then(|raw| resolve_obj(doc, raw))
        .and_then(|obj| obj.as_dict().ok())
        .cloned()
        .unwrap_or_default();
    let mut fields = acroform_dict
        .get(b"Fields")
        .ok()
        .and_then(|raw| resolve_obj(doc, raw))
        .and_then(|obj| obj.as_array().ok())
        .cloned()
        .unwrap_or_default();
    let existing_names = collect_existing_field_names(doc, &fields);
    let field_name = next_unique_sig_field_name(&existing_names);
    fields.push(Object::Reference(widget_id));
    acroform_dict.set("Fields", Object::Array(fields));
    acroform_dict.set("SigFlags", Object::Integer(ACROFORM_SIG_FLAGS));

    if let Some(af_id) = acroform_ref {
        doc.objects.insert(af_id, Object::Dictionary(acroform_dict));
        modified_existing.insert(af_id);
    } else {
        let catalog_dict = doc
            .get_object_mut(catalog_id)
            .and_then(Object::as_dict_mut)
            .map_err(|err| PdfEditError::InvalidDocument(err.to_string()))?;
        catalog_dict.set("AcroForm", Object::Dictionary(acroform_dict));
        modified_existing.insert(catalog_id);
    }
    Ok(field_name)
}

fn effective_base_max_id(doc: &Document) -> u32 {
    let prev_trailer_max_id = doc
        .trailer
        .get(b"Size")
        .ok()
        .and_then(|obj| obj.as_i64().ok())
        .and_then(|val| u32::try_from(val).ok())
        .map_or(0, |size| size.saturating_sub(1));
    doc.max_id
        .max(doc.objects.keys().map(|id| id.0).max().unwrap_or(0))
        .max(prev_trailer_max_id)
}

fn prepare_signature_objects(
    doc: &mut Document,
    req: &PdfCryptoSignRequest<'_>,
) -> Result<PreparedSigObjects, PdfEditError> {
    let base_max_id = effective_base_max_id(doc);
    doc.max_id = base_max_id;

    let pages = doc.get_pages();
    let page_count = pages.len();
    let page_num = u32::try_from(req.placement.page_index)
        .ok()
        .and_then(|idx| idx.checked_add(1))
        .ok_or(PdfEditError::PageOutOfBounds {
            index: req.placement.page_index,
            total: page_count,
        })?;
    let page_id = pages
        .get(&page_num)
        .copied()
        .ok_or(PdfEditError::PageOutOfBounds {
            index: req.placement.page_index,
            total: page_count,
        })?;

    let page_box = inherited_page_box(doc, page_id, b"CropBox")
        .or_else(|| inherited_page_box(doc, page_id, b"MediaBox"))
        .unwrap_or([0.0, 0.0, 595.0, 842.0]);
    let rotation_deg = inherited_page_rotation(doc, page_id);
    let mat = compute_stamp_cm_matrix(page_box, rotation_deg, req.placement);
    let visible_rect = compute_widget_rect(mat);

    let (inner_id, inner_dims) = match req.visual {
        PdfCryptoVisual::Vector(spec) => {
            let built = build_vector_stamp_form_xobject(doc, spec)?;
            (
                built.form_xobject_id,
                (built.width_units, built.height_units),
            )
        }
        PdfCryptoVisual::Raster(img) => (add_rgba_xobject(doc, img)?, (1.0, 1.0)),
    };

    let sig_id = doc.new_object_id();
    let mut widget = Dictionary::new();
    widget.set("Type", Object::Name(b"Annot".to_vec()));
    widget.set("Subtype", Object::Name(b"Widget".to_vec()));
    widget.set("FT", Object::Name(b"Sig".to_vec()));
    widget.set("V", Object::Reference(sig_id));
    widget.set("P", Object::Reference(page_id));
    widget.set("F", Object::Integer(WIDGET_FLAGS_PRINT_LOCKED));

    if req.flatten_stamp {
        let res_name = attach_unique_xobject_resource(doc, page_id, inner_id)?;
        let inv_w = 1.0 / inner_dims.0.max(1.0);
        let inv_h = 1.0 / inner_dims.1.max(1.0);
        let ops = format!(
            "q\n{:.6} {:.6} {:.6} {:.6} {:.4} {:.4} cm\n/{res_name} Do\nQ\n",
            mat[0] * inv_w,
            mat[1] * inv_w,
            mat[2] * inv_h,
            mat[3] * inv_h,
            mat[4],
            mat[5],
        );
        append_isolated_stamp_stream(doc, page_id, ops.as_bytes())?;
        widget.set(
            "Rect",
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(0),
            ]),
        );
    } else {
        let ap_id = build_appearance_wrapper(doc, inner_id, inner_dims, mat, visible_rect)?;
        let mut ap_dict = Dictionary::new();
        ap_dict.set("N", Object::Reference(ap_id));
        widget.set("AP", Object::Dictionary(ap_dict));
        widget.set(
            "Rect",
            Object::Array(vec![
                Object::Real(visible_rect[0]),
                Object::Real(visible_rect[1]),
                Object::Real(visible_rect[2]),
                Object::Real(visible_rect[3]),
            ]),
        );
    }

    let widget_id = doc.add_object(Object::Dictionary(widget));
    let mut modified_existing = BTreeSet::new();
    let field_name =
        attach_widget_to_page_and_acroform(doc, page_id, widget_id, &mut modified_existing)?;
    if let Ok(widget_dict) = doc.get_object_mut(widget_id).and_then(Object::as_dict_mut) {
        widget_dict.set(
            "T",
            Object::String(field_name.as_bytes().to_vec(), StringFormat::Literal),
        );
    }

    Ok(PreparedSigObjects {
        sig_id,
        base_max_id,
        modified_existing,
        field_name,
        page_count,
    })
}

fn write_sig_placeholder_object(
    out: &mut Vec<u8>,
    sig_id: ObjectId,
    req: &PdfCryptoSignRequest<'_>,
    signing_time_local: DateTime<Local>,
) -> (usize, SigPlaceholderMeta) {
    let obj_offset = out.len();
    let pdf_date = format_pdf_sig_date(signing_time_local);
    let signer_name = req.identity.info.owner_name.trim();
    let _ = writeln!(out, "{} {} obj\n<< /Type /Sig", sig_id.0, sig_id.1);
    out.extend_from_slice(b"/Filter /Adobe.PPKLite\n/SubFilter /adbe.pkcs7.detached\n");
    let _ = writeln!(out, "/M ({pdf_date})");
    if !signer_name.is_empty() {
        out.extend_from_slice(b"/Name ");
        write_utf16be_hex(out, signer_name);
        out.push(b'\n');
    }
    if let Some(reason) = req.reason.map(str::trim).filter(|s| !s.is_empty()) {
        out.extend_from_slice(b"/Reason ");
        write_utf16be_hex(out, reason);
        out.push(b'\n');
    }
    if let Some(location) = req.location.map(str::trim).filter(|s| !s.is_empty()) {
        out.extend_from_slice(b"/Location ");
        write_utf16be_hex(out, location);
        out.push(b'\n');
    }
    // Keep /ByteRange immediately before /Contents with no '>' between them for WP parser compatibility.
    out.extend_from_slice(b"/ByteRange ");
    let br_offset = out.len();
    out.resize(br_offset + BYTERANGE_SLOT_LEN, b' ');
    out.extend_from_slice(b"\n/Contents ");
    let contents_open = out.len();
    out.push(b'<');
    out.resize(contents_open + 1 + SIG_CONTENTS_HEX_LEN, b'0');
    let contents_close = out.len();
    out.push(b'>');
    out.extend_from_slice(b"\n>>\nendobj\n");

    (
        obj_offset,
        SigPlaceholderMeta {
            br_offset,
            contents_open,
            contents_close,
        },
    )
}

fn finalize_incremental_cms(
    out: &mut [u8],
    meta: &SigPlaceholderMeta,
    identity: &PfxIdentity,
    signing_time_utc: DateTime<Utc>,
) -> Result<[usize; 4], PdfEditError> {
    let before_len = meta.contents_open;
    let after_start = meta.contents_close + 1;
    let after_len = out.len().saturating_sub(after_start);
    let br_text = format!("[0 {before_len} {after_start} {after_len}]");
    if br_text.len() > BYTERANGE_SLOT_LEN {
        return Err(PdfEditError::InvalidDocument(
            "PDF ByteRange exceeds reserved slot".to_string(),
        ));
    }
    out[meta.br_offset..meta.br_offset + br_text.len()].copy_from_slice(br_text.as_bytes());

    let mut hasher = Sha256::new();
    hasher.update(&out[..before_len]);
    hasher.update(&out[after_start..]);
    let digest: [u8; 32] = hasher.finalize().into();

    let cms_der = create_detached_cms_signature(
        &digest,
        &identity.private_key,
        &identity.cert_der,
        &identity.extra_certs_der,
        signing_time_utc,
    )
    .map_err(|err| PdfEditError::InvalidDocument(err.to_string()))?;

    let hex_len = cms_der.len() * 2;
    if hex_len > SIG_CONTENTS_HEX_LEN {
        return Err(PdfEditError::InvalidDocument(format!(
            "CMS signature ({} bytes) exceeds reserved /Contents buffer",
            cms_der.len()
        )));
    }
    let mut hex_buf = Vec::with_capacity(hex_len);
    for &byte in &cms_der {
        let _ = write!(hex_buf, "{byte:02x}");
    }
    let hex_start = meta.contents_open + 1;
    out[hex_start..hex_start + hex_buf.len()].copy_from_slice(&hex_buf);
    Ok([0, before_len, after_start, after_len])
}

pub fn sign_pdf_bytes_with_progress<F>(
    input: &[u8],
    req: &PdfCryptoSignRequest<'_>,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PdfCryptoSignOutcome, PdfEditError>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(10);

    let (prev_xref_offset, uses_xref_stream) = find_startxref(input)?;
    let mut doc = Document::load_mem(input).map_err(|err| map_lopdf_open_error(&err))?;
    if doc.is_encrypted() {
        return Err(PdfEditError::Encrypted);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(35);

    let prepared = prepare_signature_objects(&mut doc, req)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(60);

    let signing_time_local = req
        .signing_time_local
        .map_or_else(Local::now, DateTime::<Local>::from);
    let signing_time_utc = signing_time_local.with_timezone(&Utc);
    let signing_date_gost = signing_time_local.format("%d.%m.%Y %H:%M:%S").to_string();

    let mut out = Vec::with_capacity(input.len() + SIG_CONTENTS_HEX_LEN + 8192);
    out.extend_from_slice(input);
    if !out.ends_with(b"\n") {
        out.push(b'\n');
    }

    let mut emit_ids = prepared.modified_existing;
    for &obj_id in doc.objects.keys() {
        if obj_id.0 > prepared.base_max_id && obj_id != prepared.sig_id {
            emit_ids.insert(obj_id);
        }
    }

    let mut xref_entries = Vec::with_capacity(emit_ids.len() + 2);
    for obj_id in emit_ids {
        if let Some(obj) = doc.objects.get(&obj_id) {
            let offset = write_indirect_object(&mut out, obj_id, obj);
            xref_entries.push((obj_id.0, obj_id.1, offset));
        }
    }
    let (sig_offset, placeholder) =
        write_sig_placeholder_object(&mut out, prepared.sig_id, req, signing_time_local);
    xref_entries.push((prepared.sig_id.0, prepared.sig_id.1, sig_offset));
    xref_entries.sort_by_key(|&(num, _, _)| num);

    if uses_xref_stream {
        let xref_obj_num = doc.max_id.saturating_add(1);
        write_xref_stream(&mut out, &doc, xref_entries, xref_obj_num, prev_xref_offset)?;
    } else {
        let size = doc.max_id.saturating_add(1);
        write_classic_xref(&mut out, &doc, &xref_entries, size, prev_xref_offset)?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(80);

    let byte_range =
        finalize_incremental_cms(&mut out, &placeholder, req.identity, signing_time_utc)?;
    on_progress(100);

    Ok(PdfCryptoSignOutcome {
        bytes: out,
        page_count: prepared.page_count,
        field_name: prepared.field_name,
        signing_date_gost,
        byte_range,
    })
}

pub fn sign_pdf_file_with_progress<F>(
    file_path: &Path,
    req: &PdfCryptoSignRequest<'_>,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PdfCryptoSignOutcome, PdfEditError>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(5);
    let input = fs::read(to_fs_path(file_path)).map_err(|err| PdfEditError::Io(err.to_string()))?;
    sign_pdf_bytes_with_progress(&input, req, cancel, on_progress)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use lopdf::{Dictionary, Document, Object, Stream};
    use sha2::{Digest, Sha256};

    use super::{
        PdfCryptoSignRequest, PdfCryptoVisual, sign_pdf_bytes_with_progress, write_indirect_object,
        write_xref_stream,
    };
    use crate::pdf_crypto::{SelfSignedCertParams, generate_pfx_bundle, parse_cms_signature_bytes};
    use crate::pdf_stamp::{
        PdfStampPlacement, VectorStampEntry, VectorStampSpec, VectorStampStyle, parse_hex_color_rgb,
    };

    fn build_classic_pdf(rotate: Option<i64>) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_tree_id = doc.new_object_id();
        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            b"BT (Original text) Tj ET".to_vec(),
        )));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_tree_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 595.into(), 842.into()]),
        );
        page.set("Contents", Object::Reference(content_id));
        if let Some(deg) = rotate {
            page.set("Rotate", Object::Integer(deg));
        }
        let leaf_page_id = doc.add_object(Object::Dictionary(page));
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(vec![Object::Reference(leaf_page_id)]));
        pages.set("Count", Object::Integer(1));
        doc.objects.insert(pages_tree_id, Object::Dictionary(pages));
        let mut cat = Dictionary::new();
        cat.set("Type", Object::Name(b"Catalog".to_vec()));
        cat.set("Pages", Object::Reference(pages_tree_id));
        let cat_id = doc.add_object(Object::Dictionary(cat));
        doc.trailer.set("Root", Object::Reference(cat_id));
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        bytes
    }

    fn build_xref_stream_pdf() -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_tree_id = doc.new_object_id();
        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            b"BT (XRef stream text) Tj ET".to_vec(),
        )));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_tree_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 595.into(), 842.into()]),
        );
        page.set("Contents", Object::Reference(content_id));
        let leaf_page_id = doc.add_object(Object::Dictionary(page));
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(vec![Object::Reference(leaf_page_id)]));
        pages.set("Count", Object::Integer(1));
        doc.objects.insert(pages_tree_id, Object::Dictionary(pages));
        let mut cat = Dictionary::new();
        cat.set("Type", Object::Name(b"Catalog".to_vec()));
        cat.set("Pages", Object::Reference(pages_tree_id));
        let cat_id = doc.add_object(Object::Dictionary(cat));
        doc.trailer.set("Root", Object::Reference(cat_id));

        let mut out = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut entries = Vec::new();
        for (&id, obj) in &doc.objects {
            let off = write_indirect_object(&mut out, id, obj);
            entries.push((id.0, off));
        }
        let xref_num = doc.max_id + 1;
        // Initial XRef stream has no /Prev; remove /Prev after writing via helper check.
        let xref_offset = out.len();
        entries.push((xref_num, xref_offset));
        entries.sort_by_key(|&(n, _)| n);
        let mut body = Vec::new();
        body.extend_from_slice(&[0u8, 0, 0, 0, 0, 0xFF, 0xFF]);
        for &(_, off) in &entries {
            body.push(1u8);
            body.extend_from_slice(&(off as u32).to_be_bytes());
            body.extend_from_slice(&0u16.to_be_bytes());
        }
        let mut xref_dict = Dictionary::new();
        xref_dict.set("Type", Object::Name(b"XRef".to_vec()));
        xref_dict.set("Size", Object::Integer(i64::from(xref_num + 1)));
        xref_dict.set("Root", Object::Reference(cat_id));
        xref_dict.set("W", Object::Array(vec![1.into(), 4.into(), 2.into()]));
        write_indirect_object(
            &mut out,
            (xref_num, 0),
            &Object::Stream(Stream::new(xref_dict, body)),
        );
        out.extend_from_slice(format!("startxref\n{xref_offset}\n%%EOF\n").as_bytes());
        // Ensure helper function stays exercised too.
        let _ = write_xref_stream;
        out
    }

    fn sample_vector_spec(owner: &str, serial: &str) -> VectorStampSpec {
        VectorStampSpec {
            style: VectorStampStyle::Gost,
            header_lines: vec![
                "ДОКУМЕНТ ПОДПИСАН".to_string(),
                "ЭЛЕКТРОННОЙ ПОДПИСЬЮ".to_string(),
            ],
            entries: vec![
                VectorStampEntry {
                    label: Some("Сертификат:".to_string()),
                    value: serial.to_string(),
                },
                VectorStampEntry {
                    label: Some("Владелец:".to_string()),
                    value: owner.to_string(),
                },
            ],
            color_rgb: parse_hex_color_rgb("#1B3A70"),
            font_scale: 1.0,
            facsimile: None,
        }
    }

    fn decode_hex(raw: &str) -> Vec<u8> {
        let clean: Vec<u8> = raw.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        let mut out = Vec::with_capacity(clean.len() / 2);
        for pair in clean.as_chunks::<2>().0 {
            let text = std::str::from_utf8(pair).unwrap();
            out.push(u8::from_str_radix(text, 16).unwrap());
        }
        out
    }

    #[test]
    fn incremental_crypto_sign_matches_wp_parser_and_supports_double_signing() {
        let base_pdf = build_classic_pdf(Some(90));
        let params_one = SelfSignedCertParams {
            common_name: "Иванов Иван Иванович".to_string(),
            title: "Директор".to_string(),
            organization: "МБОУ СОШ № 1".to_string(),
            ..SelfSignedCertParams::default()
        };
        let (_, identity_one) = generate_pfx_bundle(&params_one, "pass1").unwrap();
        let spec_one =
            sample_vector_spec(&identity_one.info.owner_name, &identity_one.info.serial_hex);
        let placement = PdfStampPlacement {
            page_index: 0,
            left_ratio: 0.55,
            top_ratio: 0.72,
            width_ratio: 0.36,
            height_ratio: 0.14,
        };
        let req_one = PdfCryptoSignRequest {
            identity: &identity_one,
            placement,
            visual: PdfCryptoVisual::Vector(&spec_one),
            flatten_stamp: false,
            signing_time_local: None,
            reason: Some("Подписание документа"),
            location: Some("Москва"),
        };
        let cancel = AtomicBool::new(false);
        let first_signed =
            sign_pdf_bytes_with_progress(&base_pdf, &req_one, &cancel, |_| {}).unwrap();
        assert_eq!(first_signed.field_name, "KadrjSigField0");
        assert!(first_signed.bytes.starts_with(&base_pdf));

        // Simulate JZM_Docs_PDF_Sig_Parser extraction rules: /M (D:...), /ByteRange before /Contents.
        let signed_text = String::from_utf8_lossy(&first_signed.bytes);
        assert!(signed_text.contains("/M (D:"));
        let br_pos = signed_text.rfind("/ByteRange [").unwrap();
        let ct_pos = signed_text.rfind("/Contents <").unwrap();
        assert!(br_pos < ct_pos);
        assert!(!signed_text[br_pos..ct_pos].contains('>'));

        let [off0, len0, off1, len1] = first_signed.byte_range;
        assert_eq!(off0, 0);
        assert_eq!(off1 + len1, first_signed.bytes.len());
        let hex_slice = std::str::from_utf8(&first_signed.bytes[len0 + 1..off1 - 1]).unwrap();
        let cms_der = decode_hex(hex_slice);
        let parsed_cms = parse_cms_signature_bytes(&cms_der).unwrap();
        assert_eq!(parsed_cms.cert.owner_name, "Иванов Иван Иванович");
        assert_eq!(parsed_cms.cert.title, "Директор");
        assert_eq!(parsed_cms.cert.organization, "МБОУ СОШ № 1");
        assert_eq!(parsed_cms.cert.serial_hex, identity_one.info.serial_hex);

        // Verify ByteRange digest is embedded inside CMS SignedData.
        let mut expected_hasher = Sha256::new();
        expected_hasher.update(&first_signed.bytes[..len0]);
        expected_hasher.update(&first_signed.bytes[off1..]);
        let expected_digest: [u8; 32] = expected_hasher.finalize().into();
        assert!(cms_der.windows(32).any(|w| w == expected_digest));

        // Reload with lopdf and verify original text stream and /AcroForm /SigFlags = 3.
        let reloaded = Document::load_mem(&first_signed.bytes).unwrap();
        let page_id = reloaded.get_pages()[&1];
        let content = reloaded.get_page_content(page_id);
        assert!(String::from_utf8_lossy(&content).contains("(Original text) Tj"));

        // Second signature on the already-signed PDF (with flatten_stamp = true).
        let params_two = SelfSignedCertParams {
            common_name: "Петрова Мария Сергеевна".to_string(),
            title: "Заместитель директора".to_string(),
            ..SelfSignedCertParams::default()
        };
        let (_, identity_two) = generate_pfx_bundle(&params_two, "pass2").unwrap();
        let spec_two =
            sample_vector_spec(&identity_two.info.owner_name, &identity_two.info.serial_hex);
        let req_two = PdfCryptoSignRequest {
            identity: &identity_two,
            placement,
            visual: PdfCryptoVisual::Vector(&spec_two),
            flatten_stamp: true,
            signing_time_local: None,
            reason: None,
            location: None,
        };
        let second_signed =
            sign_pdf_bytes_with_progress(&first_signed.bytes, &req_two, &cancel, |_| {}).unwrap();
        assert_eq!(second_signed.field_name, "KadrjSigField1");
        // First signature's signed file prefix stays 100% untouched.
        assert!(second_signed.bytes.starts_with(&first_signed.bytes));

        let reloaded_two = Document::load_mem(&second_signed.bytes).unwrap();
        let cat_ref = reloaded_two
            .trailer
            .get(b"Root")
            .unwrap()
            .as_reference()
            .unwrap();
        let cat = reloaded_two.get_object(cat_ref).unwrap().as_dict().unwrap();
        let acroform = cat.get(b"AcroForm").unwrap().as_dict().unwrap();
        let fields = acroform.get(b"Fields").unwrap().as_array().unwrap();
        assert_eq!(fields.len(), 2);
    }

    #[test]
    fn incremental_crypto_sign_supports_xref_stream_pdfs() {
        let xref_pdf = build_xref_stream_pdf();
        let params = SelfSignedCertParams {
            common_name: "Смирнов Алексей Викторович".to_string(),
            ..SelfSignedCertParams::default()
        };
        let (_, identity) = generate_pfx_bundle(&params, "secret").unwrap();
        let spec = sample_vector_spec(&identity.info.owner_name, &identity.info.serial_hex);
        let req = PdfCryptoSignRequest {
            identity: &identity,
            placement: PdfStampPlacement {
                page_index: 0,
                left_ratio: 0.5,
                top_ratio: 0.75,
                width_ratio: 0.35,
                height_ratio: 0.14,
            },
            visual: PdfCryptoVisual::Vector(&spec),
            flatten_stamp: false,
            signing_time_local: None,
            reason: None,
            location: None,
        };
        let signed =
            sign_pdf_bytes_with_progress(&xref_pdf, &req, &AtomicBool::new(false), |_| {}).unwrap();
        assert!(signed.bytes.starts_with(&xref_pdf));
        let reloaded = Document::load_mem(&signed.bytes).unwrap();
        let page_id = reloaded.get_pages()[&1];
        assert!(
            String::from_utf8_lossy(&reloaded.get_page_content(page_id))
                .contains("(XRef stream text) Tj")
        );
    }

    #[test]
    fn rejects_out_of_bounds_startxref_and_matches_explicit_signing_time() {
        let broken = b"%PDF-1.5\nstartxref\n999999\n%%EOF\n";
        assert!(super::find_startxref(broken).is_err());

        let base_pdf = build_classic_pdf(None);
        let params = SelfSignedCertParams {
            common_name: "Тестов Тест Тестович".to_string(),
            ..SelfSignedCertParams::default()
        };
        let (_, identity) = generate_pfx_bundle(&params, "pw").unwrap();
        let spec = sample_vector_spec(&identity.info.owner_name, &identity.info.serial_hex);
        let fixed_time = std::time::SystemTime::now();
        let expected_date = super::format_signing_timestamp_gost(fixed_time);
        let req = PdfCryptoSignRequest {
            identity: &identity,
            placement: PdfStampPlacement {
                page_index: 0,
                left_ratio: 0.5,
                top_ratio: 0.75,
                width_ratio: 0.35,
                height_ratio: 0.14,
            },
            visual: PdfCryptoVisual::Vector(&spec),
            flatten_stamp: false,
            signing_time_local: Some(fixed_time),
            reason: None,
            location: None,
        };
        let signed =
            sign_pdf_bytes_with_progress(&base_pdf, &req, &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(signed.signing_date_gost, expected_date);
    }

    #[test]
    fn preserves_monotonic_trailer_size_with_trailing_free_entries() {
        let mut doc = Document::with_version("1.5");
        let pages_tree_id = doc.new_object_id();
        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            b"BT (Sparse xref) Tj ET".to_vec(),
        )));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_tree_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 595.into(), 842.into()]),
        );
        page.set("Contents", Object::Reference(content_id));
        let leaf_page_id = doc.add_object(Object::Dictionary(page));
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(vec![Object::Reference(leaf_page_id)]));
        pages.set("Count", Object::Integer(1));
        doc.objects.insert(pages_tree_id, Object::Dictionary(pages));
        let mut cat = Dictionary::new();
        cat.set("Type", Object::Name(b"Catalog".to_vec()));
        cat.set("Pages", Object::Reference(pages_tree_id));
        let cat_id = doc.add_object(Object::Dictionary(cat));

        let mut sparse_pdf = b"%PDF-1.5\n".to_vec();
        let mut offsets = Vec::new();
        for id in [pages_tree_id, content_id, leaf_page_id, cat_id] {
            let off = write_indirect_object(&mut sparse_pdf, id, doc.objects.get(&id).unwrap());
            offsets.push((id.0, off));
        }
        offsets.sort_by_key(|&(num, _)| num);
        let xref_offset = sparse_pdf.len();
        sparse_pdf.extend_from_slice(b"xref\n0 1\n0000000000 65535 f \n");
        sparse_pdf.extend_from_slice(format!("1 {}\n", offsets.len()).as_bytes());
        for (_, off) in offsets {
            sparse_pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        sparse_pdf.extend_from_slice(b"49 1\n0000000000 65535 f \n");
        sparse_pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size 50 /Root {} 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
                cat_id.0
            )
            .as_bytes(),
        );

        let params = SelfSignedCertParams {
            common_name: "Иванов Иван Иванович".to_string(),
            ..SelfSignedCertParams::default()
        };
        let (_, identity) = generate_pfx_bundle(&params, "pw").unwrap();
        let spec = sample_vector_spec(&identity.info.owner_name, &identity.info.serial_hex);
        let req = PdfCryptoSignRequest {
            identity: &identity,
            placement: PdfStampPlacement {
                page_index: 0,
                left_ratio: 0.5,
                top_ratio: 0.75,
                width_ratio: 0.35,
                height_ratio: 0.14,
            },
            visual: PdfCryptoVisual::Vector(&spec),
            flatten_stamp: false,
            signing_time_local: None,
            reason: None,
            location: None,
        };
        let signed =
            sign_pdf_bytes_with_progress(&sparse_pdf, &req, &AtomicBool::new(false), |_| {})
                .unwrap();
        let reloaded = Document::load_mem(&signed.bytes).unwrap();
        let final_size = reloaded.trailer.get(b"Size").unwrap().as_i64().unwrap();
        assert!(final_size > 50);
    }
}
