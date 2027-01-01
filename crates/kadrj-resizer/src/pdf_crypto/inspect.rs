//! Embedded `PDF` digital signature inspection (`/FT /Sig`, `/Type /Sig`), widget coordinate
//! projection, and `CMS`/`RSA` (`SHA-256`/`SHA-384`/`SHA-512`) integrity verification.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use chrono::{DateTime, Local};
use lopdf::{Dictionary, Document, Object, ObjectId};
use rsa::PublicKey;
use rsa::pkcs8::DecodePublicKey;
use sha2::{Digest, Sha256, Sha384, Sha512};

use super::asn1::{
    BerElement, TAG_OCTET_STRING, TAG_OID, TAG_SEQUENCE, TAG_SET, collect_octet_bytes, decode_oid,
    der_tlv, parse_asn1_time, read_ber, read_children,
};
use super::x509::{CertInfo, parse_x509_cert_info};
use crate::fs_ops::to_fs_path;
use crate::pdf_edit::{PdfEditError, inherited_page_rotation, map_lopdf_open_error, resolve_obj};
use crate::pdf_stamp::inherited_page_box;

const OID_SIGNED_DATA_STR: &str = "1.2.840.113549.1.7.2";
const OID_MESSAGE_DIGEST_STR: &str = "1.2.840.113549.1.9.4";
const OID_SIGNING_TIME_STR: &str = "1.2.840.113549.1.9.5";
const OID_TSP_TOKEN_STR: &str = "1.2.840.113549.1.9.16.2.14";

const OID_SHA256_STR: &str = "2.16.840.1.101.3.4.2.1";
const OID_SHA384_STR: &str = "2.16.840.1.101.3.4.2.2";
const OID_SHA512_STR: &str = "2.16.840.1.101.3.4.2.3";

const OID_RSA_ENC_STR: &str = "1.2.840.113549.1.1.1";
const OID_RSA_SHA256_STR: &str = "1.2.840.113549.1.1.11";
const OID_RSA_SHA384_STR: &str = "1.2.840.113549.1.1.12";
const OID_RSA_SHA512_STR: &str = "1.2.840.113549.1.1.13";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfSigIntegrity {
    Valid,
    Modified,
    UnknownAlgorithm,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PdfSignatureRecord {
    pub page_index: usize,
    pub rect: Option<[f32; 4]>,
    pub field_name: String,
    pub signer_name: String,
    pub cert: CertInfo,
    pub cert_der: Vec<u8>,
    pub signing_time: Option<String>,
    pub reason: Option<String>,
    pub location: Option<String>,
    pub has_timestamp_token: bool,
    pub integrity: PdfSigIntegrity,
    pub covers_whole_document: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SupportedHash {
    Sha256,
    Sha384,
    Sha512,
}

struct PageGeometry {
    page_index: usize,
    page_box: [f32; 4],
    rotation_deg: i64,
}

struct RawSigCandidate<'a> {
    sig_id: Option<ObjectId>,
    page_index: usize,
    rect: Option<[f32; 4]>,
    field_name: String,
    sig_dict: &'a Dictionary,
}

struct ParsedCmsVerifyData {
    cert: CertInfo,
    cert_der: Vec<u8>,
    signing_time: Option<String>,
    has_timestamp_token: bool,
    digest_alg_oid: Option<String>,
    sig_alg_oid: Option<String>,
    message_digest: Option<Vec<u8>>,
    signed_attrs_set_der: Option<Vec<u8>>,
    signature_bytes: Option<Vec<u8>>,
}

fn pdf_number(obj: &Object) -> Option<f32> {
    match obj {
        Object::Integer(val) => Some(*val as f32),
        Object::Real(val) => Some(*val),
        _ => None,
    }
}

fn decode_pdf_text_string(raw: &[u8]) -> String {
    let text = if let Some(rest) = raw.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_be_bytes(*pair))
            .collect();
        String::from_utf16_lossy(&units)
    } else if let Some(rest) = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else {
        String::from_utf8_lossy(raw).into_owned()
    };
    text.trim_matches('\0').trim().to_string()
}

fn dict_text_field(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<String> {
    let raw = dict.get(key).ok()?;
    let Object::String(bytes, _) = resolve_obj(doc, raw)? else {
        return None;
    };
    let decoded = decode_pdf_text_string(bytes);
    (!decoded.is_empty()).then_some(decoded)
}

fn parse_pdf_date_string(raw: &str) -> Option<String> {
    let digits: String = raw
        .trim()
        .strip_prefix("D:")
        .unwrap_or_else(|| raw.trim())
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    if digits.len() < 8 {
        return None;
    }
    let year = &digits[0..4];
    let month = &digits[4..6];
    let day = &digits[6..8];
    if digits.len() >= 14 {
        let hour = &digits[8..10];
        let minute = &digits[10..12];
        let second = &digits[12..14];
        Some(format!("{day}.{month}.{year} {hour}:{minute}:{second}"))
    } else {
        Some(format!("{day}.{month}.{year}"))
    }
}

fn extract_pdf_rect(doc: &Document, dict: &Dictionary) -> Option<[f32; 4]> {
    let raw = dict.get(b"Rect").ok()?;
    let Object::Array(items) = resolve_obj(doc, raw)? else {
        return None;
    };
    if items.len() != 4 {
        return None;
    }
    let left = pdf_number(&items[0])?;
    let bottom = pdf_number(&items[1])?;
    let right = pdf_number(&items[2])?;
    let top = pdf_number(&items[3])?;
    Some([
        left.min(right),
        bottom.min(top),
        left.max(right),
        bottom.max(top),
    ])
}

fn pdf_rect_to_normalized(rect_pt: [f32; 4], geom: &PageGeometry) -> Option<[f32; 4]> {
    let [rect_left, rect_bottom, rect_right, rect_top] = rect_pt;
    if (rect_right - rect_left).abs() < 0.5 || (rect_top - rect_bottom).abs() < 0.5 {
        return None;
    }
    let [box_left, box_bottom, box_right, box_top] = geom.page_box;
    let box_width = (box_right - box_left).max(1.0);
    let box_height = (box_top - box_bottom).max(1.0);
    let project = |px: f32, py: f32| -> (f32, f32) {
        match geom.rotation_deg.rem_euclid(360) {
            90 => ((py - box_bottom) / box_height, (px - box_left) / box_width),
            180 => ((box_right - px) / box_width, (py - box_bottom) / box_height),
            270 => ((box_top - py) / box_height, (box_right - px) / box_width),
            _ => ((px - box_left) / box_width, (box_top - py) / box_height),
        }
    };
    let (first_u, first_v) = project(rect_left, rect_bottom);
    let (second_u, second_v) = project(rect_right, rect_top);
    let norm_left = first_u.min(second_u).clamp(0.0, 1.0);
    let norm_right = first_u.max(second_u).clamp(0.0, 1.0);
    let norm_top = first_v.min(second_v).clamp(0.0, 1.0);
    let norm_bottom = first_v.max(second_v).clamp(0.0, 1.0);
    let norm_width = norm_right - norm_left;
    let norm_height = norm_bottom - norm_top;
    if norm_width < 0.002 || norm_height < 0.002 {
        return None;
    }
    Some([norm_left, norm_top, norm_width, norm_height])
}

fn extract_byte_range(doc: &Document, sig_dict: &Dictionary) -> Option<[usize; 4]> {
    let raw = sig_dict.get(b"ByteRange").ok()?;
    let Object::Array(items) = resolve_obj(doc, raw)? else {
        return None;
    };
    if items.len() != 4 {
        return None;
    }
    let mut out = [0usize; 4];
    for (idx, item) in items.iter().enumerate() {
        let Object::Integer(val) = item else {
            return None;
        };
        out[idx] = usize::try_from(*val).ok()?;
    }
    Some(out)
}

fn extract_contents_bytes(doc: &Document, sig_dict: &Dictionary) -> Option<Vec<u8>> {
    let raw = sig_dict.get(b"Contents").ok()?;
    let Object::String(bytes, _) = resolve_obj(doc, raw)? else {
        return None;
    };
    (!bytes.is_empty()).then(|| bytes.clone())
}

fn extract_cert_spki_der(cert_der: &[u8]) -> Option<&[u8]> {
    let (cert_seq, _) = read_ber(cert_der).ok()?;
    let cert_parts = read_children(cert_seq.content).ok()?;
    let tbs = cert_parts.first()?;
    let fields = read_children(tbs.content).ok()?;
    let offset = usize::from(fields.first().is_some_and(|elem| elem.tag == 0xA0));
    fields.get(offset + 5).map(|elem| elem.raw)
}

fn parse_signed_attrs_meta(attrs_elem: &BerElement<'_>) -> (Option<Vec<u8>>, Option<String>) {
    let mut message_digest = None;
    let mut signing_time = None;
    let Ok(attrs) = read_children(attrs_elem.content) else {
        return (None, None);
    };
    for attr in attrs {
        if attr.tag != TAG_SEQUENCE {
            continue;
        }
        let Ok(parts) = read_children(attr.content) else {
            continue;
        };
        if parts.len() < 2 || parts[0].tag != TAG_OID {
            continue;
        }
        let Some(oid) = decode_oid(parts[0].content) else {
            continue;
        };
        if oid == OID_MESSAGE_DIGEST_STR
            && let Ok(values) = read_children(parts[1].content)
            && let Some(first_val) = values.first()
            && let Ok(digest_bytes) = collect_octet_bytes(first_val)
        {
            message_digest = Some(digest_bytes);
        } else if oid == OID_SIGNING_TIME_STR
            && let Ok(values) = read_children(parts[1].content)
            && let Some(first_val) = values.first()
            && let Some(dt_utc) = parse_asn1_time(first_val)
        {
            let local_dt = DateTime::<Local>::from(dt_utc);
            signing_time = Some(local_dt.format("%d.%m.%Y %H:%M:%S").to_string());
        }
    }
    (message_digest, signing_time)
}

fn has_tsp_attribute(attrs_elem: &BerElement<'_>) -> bool {
    let Ok(attrs) = read_children(attrs_elem.content) else {
        return false;
    };
    attrs.iter().any(|attr| {
        attr.tag == TAG_SEQUENCE
            && read_children(attr.content).is_ok_and(|parts| {
                parts.first().is_some_and(|oid_elem| {
                    oid_elem.tag == TAG_OID
                        && decode_oid(oid_elem.content).as_deref() == Some(OID_TSP_TOKEN_STR)
                })
            })
    })
}

fn first_oid_from_alg_id(alg_elem: &BerElement<'_>) -> Option<String> {
    if alg_elem.tag != TAG_SEQUENCE {
        return None;
    }
    let parts = read_children(alg_elem.content).ok()?;
    let oid_elem = parts.first().filter(|elem| elem.tag == TAG_OID)?;
    decode_oid(oid_elem.content)
}

struct ParsedSignerFields {
    issuer_and_serial: Option<(Vec<u8>, Vec<u8>)>,
    digest_alg_oid: Option<String>,
    sig_alg_oid: Option<String>,
    message_digest: Option<Vec<u8>>,
    signed_attrs_set_der: Option<Vec<u8>>,
    signature_bytes: Option<Vec<u8>>,
    signing_time: Option<String>,
    has_timestamp_token: bool,
}

fn parse_signer_info_fields(signer_infos_set: &BerElement<'_>) -> ParsedSignerFields {
    let mut out = ParsedSignerFields {
        issuer_and_serial: None,
        digest_alg_oid: None,
        sig_alg_oid: None,
        message_digest: None,
        signed_attrs_set_der: None,
        signature_bytes: None,
        signing_time: None,
        has_timestamp_token: false,
    };
    let Ok(signers) = read_children(signer_infos_set.content) else {
        return out;
    };
    let Some(first) = signers.first().filter(|elem| elem.tag == TAG_SEQUENCE) else {
        return out;
    };
    let Ok(fields) = read_children(first.content) else {
        return out;
    };
    if let Some(sid) = fields.get(1)
        && sid.tag == TAG_SEQUENCE
        && let Ok(sid_parts) = read_children(sid.content)
        && sid_parts.len() >= 2
    {
        out.issuer_and_serial = Some((sid_parts[0].raw.to_vec(), sid_parts[1].raw.to_vec()));
    }
    if let Some(digest_alg) = fields.get(2) {
        out.digest_alg_oid = first_oid_from_alg_id(digest_alg);
    }
    let mut cursor = 3usize;
    if let Some(signed_attrs) = fields.get(cursor)
        && signed_attrs.tag == 0xA0
    {
        let (digest, time) = parse_signed_attrs_meta(signed_attrs);
        out.message_digest = digest;
        out.signing_time = time;
        out.signed_attrs_set_der = Some(der_tlv(TAG_SET, signed_attrs.content));
        cursor += 1;
    }
    if let Some(sig_alg) = fields.get(cursor) {
        out.sig_alg_oid = first_oid_from_alg_id(sig_alg);
        cursor += 1;
    }
    if let Some(sig_elem) = fields.get(cursor)
        && (sig_elem.tag == TAG_OCTET_STRING || sig_elem.tag == (TAG_OCTET_STRING | 0x20))
    {
        out.signature_bytes = collect_octet_bytes(sig_elem).ok();
        cursor += 1;
    }
    if let Some(unsigned_attrs) = fields.get(cursor)
        && unsigned_attrs.tag == 0xA1
    {
        out.has_timestamp_token = has_tsp_attribute(unsigned_attrs);
    }
    out
}

fn parse_cms_for_verification(contents: &[u8]) -> Option<ParsedCmsVerifyData> {
    let (root, _) = read_ber(contents).ok()?;
    if root.tag != TAG_SEQUENCE {
        return None;
    }
    let root_parts = read_children(root.content).ok()?;
    if root_parts.len() < 2 || root_parts[0].tag != TAG_OID {
        return None;
    }
    if decode_oid(root_parts[0].content).as_deref() != Some(OID_SIGNED_DATA_STR) {
        return None;
    }
    let (signed_data, _) = read_ber(root_parts[1].content).ok()?;
    if signed_data.tag != TAG_SEQUENCE {
        return None;
    }
    let sd_parts = read_children(signed_data.content).ok()?;
    let mut certs: Vec<(CertInfo, Vec<u8>)> = Vec::new();
    let mut signer_opt: Option<ParsedSignerFields> = None;
    for part in sd_parts.iter().skip(3) {
        if part.tag == 0xA0 {
            for cert_elem in read_children(part.content).ok()? {
                if cert_elem.tag == TAG_SEQUENCE
                    && let Ok(parsed) = parse_x509_cert_info(cert_elem.raw)
                {
                    certs.push((parsed, cert_elem.raw.to_vec()));
                }
            }
        } else if part.tag == TAG_SET && signer_opt.is_none() {
            signer_opt = Some(parse_signer_info_fields(part));
        }
    }
    if certs.is_empty() {
        return None;
    }
    let signer = signer_opt?;
    let chosen_idx = signer
        .issuer_and_serial
        .as_ref()
        .and_then(|(issuer, serial)| {
            certs.iter().position(|(info, _)| {
                info.issuer_raw_der == *issuer && info.serial_raw_der == *serial
            })
        })
        .unwrap_or(0);
    let (cert, cert_der) = certs.swap_remove(chosen_idx);
    Some(ParsedCmsVerifyData {
        cert,
        cert_der,
        signing_time: signer.signing_time,
        has_timestamp_token: signer.has_timestamp_token,
        digest_alg_oid: signer.digest_alg_oid,
        sig_alg_oid: signer.sig_alg_oid,
        message_digest: signer.message_digest,
        signed_attrs_set_der: signer.signed_attrs_set_der,
        signature_bytes: signer.signature_bytes,
    })
}

fn map_supported_hash(digest_oid: &str) -> Option<SupportedHash> {
    match digest_oid {
        OID_SHA256_STR => Some(SupportedHash::Sha256),
        OID_SHA384_STR => Some(SupportedHash::Sha384),
        OID_SHA512_STR => Some(SupportedHash::Sha512),
        _ => None,
    }
}

fn is_supported_rsa_sig_oid(sig_oid: &str) -> bool {
    matches!(
        sig_oid,
        OID_RSA_ENC_STR | OID_RSA_SHA256_STR | OID_RSA_SHA384_STR | OID_RSA_SHA512_STR
    )
}

fn hash_byte_range(pdf_bytes: &[u8], byte_range: &[usize; 4], alg: SupportedHash) -> Vec<u8> {
    let [off0, len0, off1, len1] = *byte_range;
    let first = &pdf_bytes[off0..off0 + len0];
    let second = &pdf_bytes[off1..off1 + len1];
    match alg {
        SupportedHash::Sha256 => {
            let mut hasher = Sha256::new();
            hasher.update(first);
            hasher.update(second);
            hasher.finalize().to_vec()
        }
        SupportedHash::Sha384 => {
            let mut hasher = Sha384::new();
            hasher.update(first);
            hasher.update(second);
            hasher.finalize().to_vec()
        }
        SupportedHash::Sha512 => {
            let mut hasher = Sha512::new();
            hasher.update(first);
            hasher.update(second);
            hasher.finalize().to_vec()
        }
    }
}

fn verify_rsa_pkcs1v15(
    public_key: &PublicKey,
    alg: SupportedHash,
    payload: &[u8],
    signature: &[u8],
) -> bool {
    match alg {
        SupportedHash::Sha256 => public_key
            .pkcs1v15_verify::<Sha256>(payload, signature)
            .is_ok(),
        SupportedHash::Sha384 => public_key
            .pkcs1v15_verify::<Sha384>(payload, signature)
            .is_ok(),
        SupportedHash::Sha512 => public_key
            .pkcs1v15_verify::<Sha512>(payload, signature)
            .is_ok(),
    }
}

fn verify_cms_integrity(
    pdf_bytes: &[u8],
    byte_range: Option<[usize; 4]>,
    cms: &ParsedCmsVerifyData,
) -> (PdfSigIntegrity, bool) {
    let Some(range) = byte_range else {
        return (PdfSigIntegrity::Modified, false);
    };
    let [off0, len0, off1, len1] = range;
    let first_end = off0.checked_add(len0);
    let second_end = off1.checked_add(len1);
    let valid_bounds = off0 == 0
        && first_end.is_some_and(|end0| end0 < off1)
        && second_end.is_some_and(|end1| end1 <= pdf_bytes.len());
    if !valid_bounds {
        return (PdfSigIntegrity::Modified, false);
    }
    let tail = &pdf_bytes[off1 + len1..];
    let covers_whole = tail.iter().all(u8::is_ascii_whitespace);

    let Some(hash_alg) = cms.digest_alg_oid.as_deref().and_then(map_supported_hash) else {
        return (PdfSigIntegrity::UnknownAlgorithm, covers_whole);
    };
    if !cms
        .sig_alg_oid
        .as_deref()
        .is_some_and(is_supported_rsa_sig_oid)
    {
        return (PdfSigIntegrity::UnknownAlgorithm, covers_whole);
    }
    let Some(spki_der) = extract_cert_spki_der(&cms.cert_der) else {
        return (PdfSigIntegrity::UnknownAlgorithm, covers_whole);
    };
    let Ok(public_key) = PublicKey::from_public_key_der(spki_der) else {
        return (PdfSigIntegrity::UnknownAlgorithm, covers_whole);
    };
    let Some(sig_bytes) = cms.signature_bytes.as_deref() else {
        return (PdfSigIntegrity::Modified, covers_whole);
    };

    if let Some(signed_attrs_der) = cms.signed_attrs_set_der.as_deref() {
        let computed = hash_byte_range(pdf_bytes, &range, hash_alg);
        if cms.message_digest.as_deref() != Some(computed.as_slice()) {
            return (PdfSigIntegrity::Modified, covers_whole);
        }
        let ok = verify_rsa_pkcs1v15(&public_key, hash_alg, signed_attrs_der, sig_bytes);
        let status = if ok {
            PdfSigIntegrity::Valid
        } else {
            PdfSigIntegrity::Modified
        };
        return (status, covers_whole);
    }

    let mut combined = Vec::with_capacity(len0 + len1);
    combined.extend_from_slice(&pdf_bytes[off0..off0 + len0]);
    combined.extend_from_slice(&pdf_bytes[off1..off1 + len1]);
    let status = if verify_rsa_pkcs1v15(&public_key, hash_alg, &combined, sig_bytes) {
        PdfSigIntegrity::Valid
    } else {
        PdfSigIntegrity::Modified
    };
    (status, covers_whole)
}

fn is_sig_field_dict(doc: &Document, dict: &Dictionary) -> bool {
    let is_ft_sig = |d: &Dictionary| {
        d.get(b"FT")
            .ok()
            .and_then(|o| resolve_obj(doc, o))
            .and_then(|o| o.as_name().ok())
            == Some(b"Sig")
    };
    if is_ft_sig(dict) {
        return true;
    }
    dict.get(b"Parent")
        .ok()
        .and_then(|o| resolve_obj(doc, o))
        .and_then(|o| o.as_dict().ok())
        .is_some_and(is_ft_sig)
}

fn resolve_sig_value<'a>(
    doc: &'a Document,
    field_dict: &'a Dictionary,
) -> Option<(Option<ObjectId>, &'a Dictionary)> {
    let val_obj = field_dict.get(b"V").ok()?;
    let val_id = val_obj.as_reference().ok();
    let sig_dict = resolve_obj(doc, val_obj)?.as_dict().ok()?;
    let has_sig_type = sig_dict
        .get(b"Type")
        .ok()
        .and_then(|o| resolve_obj(doc, o))
        .and_then(|o| o.as_name().ok())
        == Some(b"Sig");
    let has_sig_keys = sig_dict.get(b"ByteRange").is_ok() && sig_dict.get(b"Contents").is_ok();
    (has_sig_type || has_sig_keys).then_some((val_id, sig_dict))
}

fn resolve_field_name(doc: &Document, dict: &Dictionary) -> String {
    if let Some(name) = dict_text_field(doc, dict, b"T") {
        return name;
    }
    dict.get(b"Parent")
        .ok()
        .and_then(|o| resolve_obj(doc, o))
        .and_then(|o| o.as_dict().ok())
        .and_then(|parent| dict_text_field(doc, parent, b"T"))
        .unwrap_or_default()
}

fn collect_page_annots<'a>(
    doc: &'a Document,
    page_map: &HashMap<ObjectId, PageGeometry>,
    seen_ids: &mut HashSet<ObjectId>,
    out: &mut Vec<RawSigCandidate<'a>>,
) {
    let mut ordered_pages: Vec<(ObjectId, &PageGeometry)> =
        page_map.iter().map(|(&id, geom)| (id, geom)).collect();
    ordered_pages.sort_by_key(|(_, geom)| geom.page_index);

    for (page_id, geom) in ordered_pages {
        let Ok(page_dict) = doc.get_object(page_id).and_then(Object::as_dict) else {
            continue;
        };
        let Some(Object::Array(annots)) = page_dict
            .get(b"Annots")
            .ok()
            .and_then(|raw| resolve_obj(doc, raw))
        else {
            continue;
        };
        for annot_ref in annots {
            let Some(annot_dict) = resolve_obj(doc, annot_ref).and_then(|o| o.as_dict().ok())
            else {
                continue;
            };
            if !is_sig_field_dict(doc, annot_dict) {
                continue;
            }
            let Some((sig_id, sig_dict)) = resolve_sig_value(doc, annot_dict) else {
                continue;
            };
            if let Some(id) = sig_id
                && !seen_ids.insert(id)
            {
                continue;
            }
            let rect = extract_pdf_rect(doc, annot_dict)
                .and_then(|rect_pt| pdf_rect_to_normalized(rect_pt, geom));
            out.push(RawSigCandidate {
                sig_id,
                page_index: geom.page_index,
                rect,
                field_name: resolve_field_name(doc, annot_dict),
                sig_dict,
            });
        }
    }
}

fn collect_acroform_fields<'a>(
    doc: &'a Document,
    fields: &'a [Object],
    page_map: &HashMap<ObjectId, PageGeometry>,
    seen_ids: &mut HashSet<ObjectId>,
    out: &mut Vec<RawSigCandidate<'a>>,
    depth: u8,
) {
    if depth >= 8 {
        return;
    }
    for field_ref in fields {
        let Some(field_dict) = resolve_obj(doc, field_ref).and_then(|o| o.as_dict().ok()) else {
            continue;
        };
        if is_sig_field_dict(doc, field_dict)
            && let Some((sig_id, sig_dict)) = resolve_sig_value(doc, field_dict)
            && sig_id.is_none_or(|id| seen_ids.insert(id))
        {
            let geom = field_dict
                .get(b"P")
                .ok()
                .and_then(|o| o.as_reference().ok())
                .and_then(|pid| page_map.get(&pid));
            let page_index = geom.map_or(0, |g| g.page_index);
            let rect = geom.and_then(|g| {
                extract_pdf_rect(doc, field_dict).and_then(|r| pdf_rect_to_normalized(r, g))
            });
            out.push(RawSigCandidate {
                sig_id,
                page_index,
                rect,
                field_name: resolve_field_name(doc, field_dict),
                sig_dict,
            });
        }
        if let Some(Object::Array(kids)) = field_dict
            .get(b"Kids")
            .ok()
            .and_then(|raw| resolve_obj(doc, raw))
        {
            collect_acroform_fields(doc, kids, page_map, seen_ids, out, depth + 1);
        }
    }
}

pub fn inspect_pdf_signatures(bytes: &[u8]) -> Result<Vec<PdfSignatureRecord>, PdfEditError> {
    let doc = Document::load_mem(bytes).map_err(|err| map_lopdf_open_error(&err))?;
    if doc.is_encrypted() {
        return Err(PdfEditError::Encrypted);
    }
    let mut page_map = HashMap::new();
    for (page_num, page_id) in doc.get_pages() {
        let page_index = (page_num as usize).saturating_sub(1);
        let page_box = inherited_page_box(&doc, page_id, b"CropBox")
            .or_else(|| inherited_page_box(&doc, page_id, b"MediaBox"))
            .unwrap_or([0.0, 0.0, 595.0, 842.0]);
        let rotation_deg = inherited_page_rotation(&doc, page_id);
        page_map.insert(
            page_id,
            PageGeometry {
                page_index,
                page_box,
                rotation_deg,
            },
        );
    }

    let mut seen_ids = HashSet::new();
    let mut candidates = Vec::new();
    collect_page_annots(&doc, &page_map, &mut seen_ids, &mut candidates);

    if let Ok(root_ref) = doc.trailer.get(b"Root")
        && let Some(Object::Dictionary(catalog)) = resolve_obj(&doc, root_ref)
        && let Ok(acro_raw) = catalog.get(b"AcroForm")
        && let Some(Object::Dictionary(acro)) = resolve_obj(&doc, acro_raw)
        && let Ok(fields_raw) = acro.get(b"Fields")
        && let Some(Object::Array(fields)) = resolve_obj(&doc, fields_raw)
    {
        collect_acroform_fields(&doc, fields, &page_map, &mut seen_ids, &mut candidates, 0);
    }

    for (&obj_id, obj) in &doc.objects {
        if seen_ids.contains(&obj_id) {
            continue;
        }
        if let Ok(sig_dict) = obj.as_dict()
            && sig_dict
                .get(b"Type")
                .ok()
                .and_then(|o| resolve_obj(&doc, o))
                .and_then(|o| o.as_name().ok())
                == Some(b"Sig")
            && sig_dict.get(b"ByteRange").is_ok()
            && sig_dict.get(b"Contents").is_ok()
        {
            seen_ids.insert(obj_id);
            candidates.push(RawSigCandidate {
                sig_id: Some(obj_id),
                page_index: 0,
                rect: None,
                field_name: String::new(),
                sig_dict,
            });
        }
    }

    let mut parsed_with_order: Vec<(usize, PdfSignatureRecord)> = Vec::new();
    for candidate in candidates {
        let _ = candidate.sig_id;
        let Some(contents) = extract_contents_bytes(&doc, candidate.sig_dict) else {
            continue;
        };
        let Some(cms) = parse_cms_for_verification(&contents) else {
            continue;
        };
        let byte_range = extract_byte_range(&doc, candidate.sig_dict);
        let order_key = byte_range.map_or(usize::MAX, |br| br[2].saturating_add(br[3]));
        let (integrity, covers_whole_document) = verify_cms_integrity(bytes, byte_range, &cms);
        let pdf_name = dict_text_field(&doc, candidate.sig_dict, b"Name");
        let signer_name = pdf_name
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| cms.cert.owner_name.clone());
        let signing_time = cms.signing_time.or_else(|| {
            dict_text_field(&doc, candidate.sig_dict, b"M")
                .and_then(|raw| parse_pdf_date_string(&raw))
        });
        let reason = dict_text_field(&doc, candidate.sig_dict, b"Reason");
        let location = dict_text_field(&doc, candidate.sig_dict, b"Location");
        parsed_with_order.push((
            order_key,
            PdfSignatureRecord {
                page_index: candidate.page_index,
                rect: candidate.rect,
                field_name: candidate.field_name,
                signer_name,
                cert: cms.cert,
                cert_der: cms.cert_der,
                signing_time,
                reason,
                location,
                has_timestamp_token: cms.has_timestamp_token,
                integrity,
                covers_whole_document,
            },
        ));
    }
    parsed_with_order.sort_by_key(|(order_key, _)| *order_key);
    Ok(parsed_with_order.into_iter().map(|(_, rec)| rec).collect())
}

pub fn inspect_pdf_signatures_file(path: &Path) -> Result<Vec<PdfSignatureRecord>, PdfEditError> {
    let bytes = fs::read(to_fs_path(path)).map_err(|err| PdfEditError::Io(err.to_string()))?;
    inspect_pdf_signatures(&bytes)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use lopdf::{Dictionary, Document, Object, Stream, StringFormat};

    use super::{PdfSigIntegrity, inspect_pdf_signatures};
    use crate::pdf_crypto::asn1::{
        der_ctx_explicit, der_ctx_implicit, der_integer_u64, der_null, der_octet_string, der_oid,
        der_seq, der_set_sorted,
    };
    use crate::pdf_crypto::{
        PdfCryptoSignRequest, PdfCryptoVisual, SelfSignedCertParams, generate_pfx_bundle,
        generate_self_signed_identity, sign_pdf_bytes_with_progress,
    };
    use crate::pdf_stamp::{
        PdfStampPlacement, VectorStampEntry, VectorStampSpec, VectorStampStyle, parse_hex_color_rgb,
    };

    fn build_sample_pdf(rotate: Option<i64>) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_tree_id = doc.new_object_id();
        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            b"BT (Original content line) Tj ET".to_vec(),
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
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_tree_id));
        let cat_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(cat_id));
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        bytes
    }

    fn sample_spec(owner: &str, serial: &str) -> VectorStampSpec {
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

    #[test]
    fn inspects_valid_single_and_double_signatures_with_rotation_and_cert_der() {
        let base_pdf = build_sample_pdf(Some(90));
        let params_one = SelfSignedCertParams {
            common_name: "Иванов Иван Иванович".to_string(),
            title: "Директор".to_string(),
            organization: "МБОУ СОШ № 1".to_string(),
            ..SelfSignedCertParams::default()
        };
        let (_, identity_one) = generate_pfx_bundle(&params_one, "pass1").unwrap();
        let spec_one = sample_spec(&identity_one.info.owner_name, &identity_one.info.serial_hex);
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
            reason: Some("Утверждение"),
            location: Some("Москва"),
        };
        let cancel = AtomicBool::new(false);
        let first_signed =
            sign_pdf_bytes_with_progress(&base_pdf, &req_one, &cancel, |_| {}).unwrap();

        let records = inspect_pdf_signatures(&first_signed.bytes).unwrap();
        assert_eq!(records.len(), 1);
        let rec = &records[0];
        assert_eq!(rec.page_index, 0);
        assert_eq!(rec.field_name, "KadrjSigField0");
        assert_eq!(rec.signer_name, "Иванов Иван Иванович");
        assert_eq!(rec.cert.title, "Директор");
        assert_eq!(rec.cert.organization, "МБОУ СОШ № 1");
        assert_eq!(rec.cert.serial_hex, identity_one.info.serial_hex);
        assert_eq!(rec.cert_der, identity_one.cert_der);
        assert_eq!(rec.reason.as_deref(), Some("Утверждение"));
        assert_eq!(rec.location.as_deref(), Some("Москва"));
        assert!(rec.signing_time.is_some());
        assert_eq!(rec.integrity, PdfSigIntegrity::Valid);
        assert!(rec.covers_whole_document);
        let rect = rec.rect.unwrap();
        assert!((rect[0] - 0.55).abs() < 1e-3);
        assert!((rect[1] - 0.72).abs() < 1e-3);
        assert!((rect[2] - 0.36).abs() < 1e-3);
        assert!((rect[3] - 0.14).abs() < 1e-3);

        // Second signature (flattened onto page layer -> rect is None).
        let params_two = SelfSignedCertParams {
            common_name: "Петрова Мария Сергеевна".to_string(),
            title: "Заместитель директора".to_string(),
            ..SelfSignedCertParams::default()
        };
        let (_, identity_two) = generate_pfx_bundle(&params_two, "pass2").unwrap();
        let spec_two = sample_spec(&identity_two.info.owner_name, &identity_two.info.serial_hex);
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
        let both = inspect_pdf_signatures(&second_signed.bytes).unwrap();
        assert_eq!(both.len(), 2);
        assert_eq!(both[0].integrity, PdfSigIntegrity::Valid);
        assert!(!both[0].covers_whole_document);
        assert!(both[0].rect.is_some());
        assert_eq!(both[1].integrity, PdfSigIntegrity::Valid);
        assert!(both[1].covers_whole_document);
        assert!(both[1].rect.is_none());
        assert_eq!(both[1].signer_name, "Петрова Мария Сергеевна");
    }

    #[test]
    fn detects_tampered_document_bytes_as_modified() {
        let base_pdf = build_sample_pdf(None);
        let params = SelfSignedCertParams {
            common_name: "Сидоров Павел Петрович".to_string(),
            ..SelfSignedCertParams::default()
        };
        let (_, identity) = generate_pfx_bundle(&params, "secret").unwrap();
        let spec = sample_spec(&identity.info.owner_name, &identity.info.serial_hex);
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
        let mut signed =
            sign_pdf_bytes_with_progress(&base_pdf, &req, &AtomicBool::new(false), |_| {})
                .unwrap()
                .bytes;
        let needle = b"Original content";
        let pos = signed
            .windows(needle.len())
            .position(|win| win == needle)
            .unwrap();
        signed[pos] = b'X';
        let records = inspect_pdf_signatures(&signed).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].integrity, PdfSigIntegrity::Modified);
    }

    #[test]
    fn reports_unknown_algorithm_for_gost_oid_while_preserving_cert_info() {
        let params = SelfSignedCertParams {
            common_name: "Смирнов Алексей Викторович".to_string(),
            organization: "ГБОУ Школа № 5".to_string(),
            ..SelfSignedCertParams::default()
        };
        let identity = generate_self_signed_identity(&params).unwrap();

        // Synthetic CMS SignedData with GOST R 34.11-2012 (256-bit) digest OID.
        let gost_digest_alg = der_seq(&[&der_oid(&[1, 2, 643, 7, 1, 1, 2, 2]), &der_null()]);
        let gost_sig_alg = der_seq(&[&der_oid(&[1, 2, 643, 7, 1, 1, 1, 1]), &der_null()]);
        let sid = der_seq(&[&identity.info.issuer_raw_der, &identity.info.serial_raw_der]);
        let signer_info = der_seq(&[
            &der_integer_u64(1),
            &sid,
            &gost_digest_alg,
            &gost_sig_alg,
            &der_octet_string(&[0xAB; 64]),
        ]);
        let signed_data = der_seq(&[
            &der_integer_u64(1),
            &der_set_sorted(&[gost_digest_alg]),
            &der_seq(&[&der_oid(&[1, 2, 840, 113_549, 1, 7, 1])]),
            &der_ctx_implicit(0, true, &identity.cert_der),
            &der_set_sorted(&[signer_info]),
        ]);
        let cms_der = der_seq(&[
            &der_oid(&[1, 2, 840, 113_549, 1, 7, 2]),
            &der_ctx_explicit(0, &signed_data),
        ]);

        let mut doc = Document::load_mem(&build_sample_pdf(None)).unwrap();
        let mut sig_dict = Dictionary::new();
        sig_dict.set("Type", Object::Name(b"Sig".to_vec()));
        sig_dict.set(
            "ByteRange",
            Object::Array(vec![0.into(), 10.into(), 20.into(), 30.into()]),
        );
        sig_dict.set(
            "Contents",
            Object::String(cms_der, StringFormat::Hexadecimal),
        );
        sig_dict.set(
            "M",
            Object::String(b"D:20260315102030+03'00'".to_vec(), StringFormat::Literal),
        );
        doc.add_object(Object::Dictionary(sig_dict));
        let mut pdf_bytes = Vec::new();
        doc.save_to(&mut pdf_bytes).unwrap();

        let records = inspect_pdf_signatures(&pdf_bytes).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].integrity, PdfSigIntegrity::UnknownAlgorithm);
        assert_eq!(records[0].signer_name, "Смирнов Алексей Викторович");
        assert_eq!(records[0].cert.organization, "ГБОУ Школа № 5");
        assert_eq!(records[0].cert_der, identity.cert_der);
        assert_eq!(
            records[0].signing_time.as_deref(),
            Some("15.03.2026 10:20:30")
        );
    }
}
