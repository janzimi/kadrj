//! `ISO BMFF` container inspection, `irot` / `imir` rotation composition, and `EXIF` orientation
//! reset for lossless `HEIC` / `HEIF` (`HIF`) rotation.

mod encode;
mod parse;
mod patch;

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;
use std::path::Path;

pub use self::encode::{HeifRgbaInput, encode_heif_rgba, has_hevc_encoder, save_heif_rgba_atomic};
use self::parse::{ParsedHeif, parse_heif_container, parse_heif_file};
pub use self::patch::{HeifWriteOutcome, rotate_heif_bytes_lossless, rotate_heif_file_lossless};

/// Byte range and four-character type of an `ISO BMFF` box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoxSpan {
    pub start: usize,
    pub header_len: usize,
    pub end: usize,
    pub box_type: [u8; 4],
}

impl BoxSpan {
    #[must_use]
    pub const fn data_start(self) -> usize {
        self.start + self.header_len
    }

    #[must_use]
    pub const fn len(self) -> usize {
        self.end.saturating_sub(self.start)
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.end <= self.start
    }
}

/// Property entry inside `ipco` (`1`-based index).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpcoProperty {
    pub index: u16,
    pub span: BoxSpan,
    pub angle_ccw: Option<u8>,
}

/// Single property association inside `ipma`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpmaAssoc {
    pub essential: bool,
    pub property_index: u16,
}

/// Item entry inside `ipma`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpmaEntry {
    pub item_id: u32,
    pub associations: Vec<IpmaAssoc>,
}

/// Parsed `ipma` box metadata and item associations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpmaBox {
    pub span: BoxSpan,
    pub version: u8,
    pub flags: u32,
    pub entries: Vec<IpmaEntry>,
}

/// Single extent inside an `iloc` item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IlocExtent {
    pub extent_index: u64,
    pub extent_offset: u64,
    pub extent_length: u64,
}

/// Item location entry inside `iloc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IlocItem {
    pub item_id: u32,
    pub construction_method: u8,
    pub data_reference_index: u16,
    pub base_offset: u64,
    pub extents: Vec<IlocExtent>,
}

/// Parsed `iloc` box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IlocBox {
    pub span: BoxSpan,
    pub version: u8,
    pub flags: u32,
    pub offset_size: u8,
    pub length_size: u8,
    pub base_offset_size: u8,
    pub index_size: u8,
    pub items: Vec<IlocItem>,
}

/// Reason why lossless in-place `HEIC`/`HEIF` patching is conservatively refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeifRefusalReason {
    HasMovieTrack,
    HasCleanAperture,
    ExternalDataReference,
    UnsupportedStructure,
}

/// Error returned by `HEIC`/`HEIF` inspection, lossless rotation, or encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeifError {
    Cancelled,
    Refused(HeifRefusalReason),
    ParseFailed(String),
    VerifyFailed(String),
    EncodeUnavailable,
    EncodeFailed(String),
    BackupFailed(String),
    IoFailed(String),
}

impl fmt::Display for HeifError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(formatter, "HEIF operation cancelled"),
            Self::Refused(reason) => write!(formatter, "HEIF in-place edit refused ({reason:?})"),
            Self::ParseFailed(msg) => write!(formatter, "failed to parse HEIF container: {msg}"),
            Self::VerifyFailed(msg) => write!(formatter, "HEIF verification failed: {msg}"),
            Self::EncodeUnavailable => {
                write!(
                    formatter,
                    "HEVC encoder is unavailable in this libheif build"
                )
            }
            Self::EncodeFailed(msg) => write!(formatter, "failed to encode HEIF image: {msg}"),
            Self::BackupFailed(msg) => write!(formatter, "failed to back up original HEIF: {msg}"),
            Self::IoFailed(msg) => write!(formatter, "HEIF I/O error: {msg}"),
        }
    }
}

impl Error for HeifError {}

impl From<std::io::Error> for HeifError {
    fn from(err: std::io::Error) -> Self {
        Self::IoFailed(err.to_string())
    }
}

/// Rotation state of one target item (`primary`, `thmb`, `auxl`, or related `tmap` / gain map).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeifTargetPlan {
    pub item_id: u32,
    pub irot_prop_index: Option<u16>,
    pub current_irot_ccw: u8,
    pub flip_parity_after_irot: bool,
}

/// Validated structural snapshot of a `HEIC`/`HEIF` container ready for `irot` patching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeifInspection {
    pub primary_item_id: u32,
    pub meta_span: BoxSpan,
    pub iprp_span: BoxSpan,
    pub ipco_span: BoxSpan,
    pub idat_span: Option<BoxSpan>,
    pub properties: Vec<IpcoProperty>,
    pub ipma_boxes: Vec<IpmaBox>,
    pub iloc: IlocBox,
    pub target_items: Vec<HeifTargetPlan>,
    pub exif_item_ids: Vec<u32>,
    pub fast_path_ready: bool,
}

/// Composes an existing `ISO/IEC 23008-12` `irot` angle (`0..=3`, counter-clockwise 90-degree
/// steps) with `quarter_turns_cw` clockwise 90-degree turns.
///
/// When an odd number of `imir` mirror properties follow `irot` in `ipma`, the dihedral relation
/// `R_user * M = M * R_user^{-1}` flips the sign of the rotation delta.
#[must_use]
pub const fn compose_irot_angle(
    current_ccw: u8,
    quarter_turns_cw: u8,
    mirror_after_irot: bool,
) -> u8 {
    let base = current_ccw & 0x03;
    let turns_cw = quarter_turns_cw % 4;
    if mirror_after_irot {
        (base + turns_cw) % 4
    } else {
        (base + 4 - turns_cw) % 4
    }
}

fn push_unique_id(ids: &mut Vec<u32>, id: u32) {
    if !ids.contains(&id) {
        ids.push(id);
    }
}

fn collect_target_ids(parsed: &ParsedHeif) -> Result<Vec<u32>, HeifError> {
    let mut targets = vec![parsed.primary_item_id];
    for item_ref in &parsed.refs {
        if matches!(&item_ref.ref_type, b"thmb" | b"auxl")
            && item_ref.to_item_ids.contains(&parsed.primary_item_id)
        {
            push_unique_id(&mut targets, item_ref.from_item_id);
        }
    }
    for item in &parsed.items {
        if &item.item_type != b"tmap" || item.item_id == parsed.primary_item_id {
            continue;
        }
        for item_ref in &parsed.refs {
            if &item_ref.ref_type == b"dimg"
                && item_ref.from_item_id == item.item_id
                && item_ref.to_item_ids.contains(&parsed.primary_item_id)
            {
                for &input_id in &item_ref.to_item_ids {
                    push_unique_id(&mut targets, input_id);
                }
            }
        }
    }
    for item in &parsed.items {
        if targets.contains(&item.item_id) && item.protection_index != 0 {
            return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
        }
    }
    Ok(targets)
}

fn collect_exif_ids(parsed: &ParsedHeif, targets: &[u32]) -> Vec<u32> {
    let exif_candidates: HashSet<u32> = parsed
        .items
        .iter()
        .filter(|item| &item.item_type == b"Exif")
        .map(|item| item.item_id)
        .collect();
    let mut out = Vec::new();
    for item_ref in &parsed.refs {
        if &item_ref.ref_type == b"cdsc"
            && exif_candidates.contains(&item_ref.from_item_id)
            && item_ref.to_item_ids.iter().any(|id| targets.contains(id))
        {
            push_unique_id(&mut out, item_ref.from_item_id);
        }
    }
    out
}

fn plan_for_target_item(
    item_id: u32,
    properties: &[IpcoProperty],
    ipma_boxes: &[IpmaBox],
) -> Result<HeifTargetPlan, HeifError> {
    let mut last_irot: Option<(u16, u8)> = None;
    let mut imir_after_irot = 0usize;
    let mut clap_after_irot = false;
    for ipma in ipma_boxes {
        for entry in &ipma.entries {
            if entry.item_id != item_id {
                continue;
            }
            for assoc in &entry.associations {
                let Some(prop_idx) = assoc.property_index.checked_sub(1) else {
                    continue;
                };
                let Some(prop) = properties.get(usize::from(prop_idx)) else {
                    continue;
                };
                if &prop.span.box_type == b"irot" {
                    last_irot = Some((prop.index, prop.angle_ccw.unwrap_or(0)));
                    imir_after_irot = 0;
                    clap_after_irot = false;
                } else if &prop.span.box_type == b"imir" && last_irot.is_some() {
                    imir_after_irot += 1;
                } else if &prop.span.box_type == b"clap" && last_irot.is_some() {
                    clap_after_irot = true;
                }
            }
        }
    }
    if clap_after_irot {
        return Err(HeifError::Refused(HeifRefusalReason::HasCleanAperture));
    }
    Ok(HeifTargetPlan {
        item_id,
        irot_prop_index: last_irot.map(|(idx, _)| idx),
        current_irot_ccw: last_irot.map_or(0, |(_, angle)| angle),
        flip_parity_after_irot: !imir_after_irot.is_multiple_of(2),
    })
}

fn build_target_plans(
    targets: &[u32],
    properties: &[IpcoProperty],
    ipma_boxes: &[IpmaBox],
) -> Result<Vec<HeifTargetPlan>, HeifError> {
    let mut plans = Vec::with_capacity(targets.len());
    for &item_id in targets {
        plans.push(plan_for_target_item(item_id, properties, ipma_boxes)?);
    }
    Ok(plans)
}

fn check_fast_path_ready(target_items: &[HeifTargetPlan], ipma_boxes: &[IpmaBox]) -> bool {
    if target_items.is_empty() {
        return false;
    }
    let mut target_ids = HashSet::with_capacity(target_items.len());
    let mut irot_parity: HashMap<u16, bool> = HashMap::with_capacity(target_items.len());
    for plan in target_items {
        let Some(prop_idx) = plan.irot_prop_index else {
            return false;
        };
        target_ids.insert(plan.item_id);
        if let Some(&prev_parity) = irot_parity.get(&prop_idx)
            && prev_parity != plan.flip_parity_after_irot
        {
            return false;
        }
        irot_parity.insert(prop_idx, plan.flip_parity_after_irot);
    }
    for ipma in ipma_boxes {
        for entry in &ipma.entries {
            if target_ids.contains(&entry.item_id) {
                continue;
            }
            if entry
                .associations
                .iter()
                .any(|assoc| irot_parity.contains_key(&assoc.property_index))
            {
                return false;
            }
        }
    }
    true
}

fn finish_inspection(parsed: ParsedHeif) -> Result<HeifInspection, HeifError> {
    let target_ids = collect_target_ids(&parsed)?;
    let exif_item_ids = collect_exif_ids(&parsed, &target_ids);
    let target_items = build_target_plans(&target_ids, &parsed.properties, &parsed.ipma_boxes)?;
    let fast_path_ready = check_fast_path_ready(&target_items, &parsed.ipma_boxes);
    Ok(HeifInspection {
        primary_item_id: parsed.primary_item_id,
        meta_span: parsed.meta_span,
        iprp_span: parsed.iprp_span,
        ipco_span: parsed.ipco_span,
        idat_span: parsed.idat_span,
        properties: parsed.properties,
        ipma_boxes: parsed.ipma_boxes,
        iloc: parsed.iloc,
        target_items,
        exif_item_ids,
        fast_path_ready,
    })
}

/// Inspects an in-memory `HEIC`/`HEIF`/`AVIF` container and validates whether lossless `irot`
/// rotation is supported.
pub fn inspect_heif_bytes(data: &[u8]) -> Result<HeifInspection, HeifError> {
    finish_inspection(parse_heif_container(data)?)
}

/// Inspects a `HEIC`/`HEIF`/`AVIF` file on disk by reading only container metadata (`ftyp`,
/// `meta`, and top-level box headers) without loading `mdat` pixel payloads.
pub fn inspect_heif_file(path: &Path) -> Result<HeifInspection, HeifError> {
    finish_inspection(parse_heif_file(path)?)
}

fn read_tiff_u16(buf: &[u8], pos: usize, little_endian: bool) -> Option<u16> {
    let bytes = buf.get(pos..pos + 2)?;
    let pair = [bytes[0], bytes[1]];
    Some(if little_endian {
        u16::from_le_bytes(pair)
    } else {
        u16::from_be_bytes(pair)
    })
}

fn read_tiff_u32(buf: &[u8], pos: usize, little_endian: bool) -> Option<u32> {
    let bytes = buf.get(pos..pos + 4)?;
    let quad = [bytes[0], bytes[1], bytes[2], bytes[3]];
    Some(if little_endian {
        u32::from_le_bytes(quad)
    } else {
        u32::from_be_bytes(quad)
    })
}

/// Resets `EXIF` `IFD0` tag `274` (`Orientation`) to `1` in-place inside a `HEIF` `Exif` item
/// payload (`4`-byte `BE` `TIFF` header offset followed by optional `Exif\0\0` and `TIFF` header).
/// Returns `true` if a non-`1` orientation tag was updated.
pub fn reset_exif_orientation_payload(payload: &mut [u8]) -> bool {
    let Some(hdr_bytes) = payload.get(0..4) else {
        return false;
    };
    let tiff_rel = u32::from_be_bytes([hdr_bytes[0], hdr_bytes[1], hdr_bytes[2], hdr_bytes[3]]);
    let Some(tiff_start) = 4usize.checked_add(tiff_rel as usize) else {
        return false;
    };
    let Some(magic) = payload.get(tiff_start..tiff_start + 4) else {
        return false;
    };
    let little_endian = match magic {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return false,
    };
    let Some(ifd0_rel) = read_tiff_u32(payload, tiff_start + 4, little_endian) else {
        return false;
    };
    let Some(ifd0_pos) = tiff_start.checked_add(ifd0_rel as usize) else {
        return false;
    };
    let Some(entry_count) = read_tiff_u16(payload, ifd0_pos, little_endian) else {
        return false;
    };
    let mut cursor = ifd0_pos.saturating_add(2);
    for _ in 0..entry_count {
        let Some(end) = cursor.checked_add(12) else {
            return false;
        };
        if end > payload.len() {
            return false;
        }
        let tag = read_tiff_u16(payload, cursor, little_endian).unwrap_or(0);
        let field_type = read_tiff_u16(payload, cursor + 2, little_endian).unwrap_or(0);
        let count = read_tiff_u32(payload, cursor + 4, little_endian).unwrap_or(0);
        if tag == 274 && count == 1 {
            if field_type == 3 {
                let cur_val = read_tiff_u16(payload, cursor + 8, little_endian).unwrap_or(1);
                if cur_val == 1 {
                    return false;
                }
                let one = if little_endian {
                    1u16.to_le_bytes()
                } else {
                    1u16.to_be_bytes()
                };
                payload[cursor + 8..cursor + 10].copy_from_slice(&one);
                return true;
            }
            if field_type == 4 {
                let cur_val = read_tiff_u32(payload, cursor + 8, little_endian).unwrap_or(1);
                if cur_val == 1 {
                    return false;
                }
                let one = if little_endian {
                    1u32.to_le_bytes()
                } else {
                    1u32.to_be_bytes()
                };
                payload[cursor + 8..cursor + 12].copy_from_slice(&one);
                return true;
            }
            return false;
        }
        cursor = end;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{
        HeifError, HeifRefusalReason, compose_irot_angle, inspect_heif_bytes,
        reset_exif_orientation_payload,
    };

    fn make_box(box_type: [u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
        out.extend_from_slice(&box_type);
        out.extend_from_slice(payload);
        out
    }

    fn make_full_box(box_type: [u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
        let mut body = Vec::with_capacity(4 + payload.len());
        body.push(version);
        body.push(((flags >> 16) & 0xFF) as u8);
        body.push(((flags >> 8) & 0xFF) as u8);
        body.push((flags & 0xFF) as u8);
        body.extend_from_slice(payload);
        make_box(box_type, &body)
    }

    fn make_minimal_heic(
        brand: [u8; 4],
        extra_top_box: Option<Vec<u8>>,
        ipco_props: &[Vec<u8>],
        ipma_entries: &[(u16, &[(bool, u8)])],
        extra_meta_boxes: &[Vec<u8>],
    ) -> Vec<u8> {
        let mut ftyp_body = Vec::new();
        ftyp_body.extend_from_slice(&brand);
        ftyp_body.extend_from_slice(&0u32.to_be_bytes());
        ftyp_body.extend_from_slice(b"mif1");
        ftyp_body.extend_from_slice(&brand);

        let mut hdlr_body = vec![0u8; 4];
        hdlr_body.extend_from_slice(b"pict");
        hdlr_body.extend_from_slice(&[0u8; 13]);
        let hdlr = make_full_box(*b"hdlr", 0, 0, &hdlr_body);
        let pitm = make_full_box(*b"pitm", 0, 0, &1u16.to_be_bytes());

        let mut ipco_body = Vec::new();
        for prop in ipco_props {
            ipco_body.extend_from_slice(prop);
        }
        let ipco = make_box(*b"ipco", &ipco_body);

        let mut ipma_body = Vec::new();
        ipma_body.extend_from_slice(&(ipma_entries.len() as u32).to_be_bytes());
        for &(item_id, assocs) in ipma_entries {
            ipma_body.extend_from_slice(&item_id.to_be_bytes());
            ipma_body.push(assocs.len() as u8);
            for &(essential, prop_idx) in assocs {
                let byte = if essential { 0x80 } else { 0 } | (prop_idx & 0x7F);
                ipma_body.push(byte);
            }
        }
        let ipma = make_full_box(*b"ipma", 0, 0, &ipma_body);
        let mut iprp_body = ipco;
        iprp_body.extend_from_slice(&ipma);
        let iprp = make_box(*b"iprp", &iprp_body);

        let mut iloc_body = vec![0x44, 0x00];
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&0u16.to_be_bytes());
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&200u32.to_be_bytes());
        iloc_body.extend_from_slice(&4u32.to_be_bytes());
        let iloc = make_full_box(*b"iloc", 0, 0, &iloc_body);

        let mut meta_body = Vec::new();
        meta_body.extend_from_slice(&hdlr);
        meta_body.extend_from_slice(&pitm);
        meta_body.extend_from_slice(&iprp);
        meta_body.extend_from_slice(&iloc);
        for extra in extra_meta_boxes {
            meta_body.extend_from_slice(extra);
        }
        let meta = make_full_box(*b"meta", 0, 0, &meta_body);

        let mut file = make_box(*b"ftyp", &ftyp_body);
        file.extend_from_slice(&meta);
        if let Some(top) = extra_top_box {
            file.extend_from_slice(&top);
        }
        file.extend_from_slice(&make_box(*b"mdat", &[1, 2, 3, 4]));
        file
    }

    #[test]
    fn compose_irot_angle_handles_normal_and_mirrored_parity() {
        assert_eq!(compose_irot_angle(0, 1, false), 3);
        assert_eq!(compose_irot_angle(3, 1, false), 2);
        assert_eq!(compose_irot_angle(0, 3, false), 1);
        assert_eq!(compose_irot_angle(0, 1, true), 1);
        assert_eq!(compose_irot_angle(1, 3, true), 0);
        assert_eq!(compose_irot_angle(2, 2, true), 0);
    }

    #[test]
    fn inspects_fast_path_shared_ipma_and_refusal_cases() {
        let irot = make_box(*b"irot", &[3]);
        let imir = make_box(*b"imir", &[1]);
        let fast_bytes = make_minimal_heic(
            *b"heic",
            None,
            &[irot.clone(), imir],
            &[(1, &[(true, 1), (true, 2)])],
            &[],
        );
        let info = inspect_heif_bytes(&fast_bytes).unwrap();
        assert_eq!(info.primary_item_id, 1);
        assert!(info.fast_path_ready);
        assert_eq!(info.target_items[0].current_irot_ccw, 3);
        assert!(info.target_items[0].flip_parity_after_irot);

        let shared_bytes = make_minimal_heic(
            *b"heic",
            None,
            std::slice::from_ref(&irot),
            &[(1, &[(true, 1)]), (9, &[(true, 1)])],
            &[],
        );
        assert!(!inspect_heif_bytes(&shared_bytes).unwrap().fast_path_ready);

        let moov_bytes = make_minimal_heic(*b"heic", Some(make_box(*b"moov", &[])), &[], &[], &[]);
        assert_eq!(
            inspect_heif_bytes(&moov_bytes),
            Err(HeifError::Refused(HeifRefusalReason::HasMovieTrack))
        );

        let clap = make_box(*b"clap", &[0u8; 32]);
        let clap_before_irot = make_minimal_heic(
            *b"heic",
            None,
            &[clap.clone(), irot.clone()],
            &[(1, &[(true, 1), (true, 2)])],
            &[],
        );
        assert!(inspect_heif_bytes(&clap_before_irot).is_ok());

        let clap_without_irot = make_minimal_heic(
            *b"heic",
            None,
            std::slice::from_ref(&clap),
            &[(1, &[(true, 1)])],
            &[],
        );
        assert!(inspect_heif_bytes(&clap_without_irot).is_ok());

        let clap_after_irot = make_minimal_heic(
            *b"heic",
            None,
            &[irot.clone(), clap],
            &[(1, &[(true, 1), (true, 2)])],
            &[],
        );
        assert_eq!(
            inspect_heif_bytes(&clap_after_irot),
            Err(HeifError::Refused(HeifRefusalReason::HasCleanAperture))
        );

        let ext_url = make_full_box(*b"url ", 0, 0, b"file.bin\0");
        let mut dref_body = 1u32.to_be_bytes().to_vec();
        dref_body.extend_from_slice(&ext_url);
        let dinf = make_box(*b"dinf", &make_full_box(*b"dref", 0, 0, &dref_body));
        let ext_bytes = make_minimal_heic(*b"heic", None, &[irot], &[(1, &[(true, 1)])], &[dinf]);
        assert_eq!(
            inspect_heif_bytes(&ext_bytes),
            Err(HeifError::Refused(HeifRefusalReason::ExternalDataReference))
        );

        let avif_bytes = make_minimal_heic(*b"avif", None, &[], &[], &[]);
        assert!(inspect_heif_bytes(&avif_bytes).is_ok());

        let animated_avif = make_minimal_heic(*b"avis", None, &[], &[], &[]);
        assert_eq!(
            inspect_heif_bytes(&animated_avif),
            Err(HeifError::Refused(HeifRefusalReason::HasMovieTrack))
        );

        let mut mp4_bytes = make_box(*b"ftyp", b"mp42\0\0\0\0isommp42");
        mp4_bytes.extend_from_slice(&make_box(*b"mdat", &[1, 2, 3, 4]));
        assert_eq!(
            inspect_heif_bytes(&mp4_bytes),
            Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure))
        );
    }

    #[test]
    fn tmap_target_selection_ignores_unrelated_tone_maps() {
        let make_infe = |id: u16, kind: [u8; 4]| -> Vec<u8> {
            let mut body = Vec::new();
            body.extend_from_slice(&id.to_be_bytes());
            body.extend_from_slice(&0u16.to_be_bytes());
            body.extend_from_slice(&kind);
            make_full_box(*b"infe", 2, 0, &body)
        };
        let mut iinf_body = 4u16.to_be_bytes().to_vec();
        iinf_body.extend_from_slice(&make_infe(1, *b"hvc1"));
        iinf_body.extend_from_slice(&make_infe(2, *b"hvc1"));
        iinf_body.extend_from_slice(&make_infe(3, *b"tmap"));
        iinf_body.extend_from_slice(&make_infe(4, *b"tmap"));
        let iinf = make_full_box(*b"iinf", 0, 0, &iinf_body);

        let mut dimg_body = 3u16.to_be_bytes().to_vec();
        dimg_body.extend_from_slice(&2u16.to_be_bytes());
        dimg_body.extend_from_slice(&1u16.to_be_bytes());
        dimg_body.extend_from_slice(&2u16.to_be_bytes());
        let iref = make_full_box(*b"iref", 0, 0, &make_box(*b"dimg", &dimg_body));

        let raw = make_minimal_heic(*b"heic", None, &[], &[], &[iinf, iref]);
        let info = inspect_heif_bytes(&raw).unwrap();
        let ids: Vec<u32> = info.target_items.iter().map(|t| t.item_id).collect();
        assert_eq!(ids, vec![1, 2]);
    }

    #[test]
    fn reset_exif_orientation_payload_updates_le_and_be_ifd0() {
        let mut le_payload = Vec::new();
        le_payload.extend_from_slice(&6u32.to_be_bytes());
        le_payload.extend_from_slice(b"Exif\0\0");
        le_payload.extend_from_slice(b"II*\0");
        le_payload.extend_from_slice(&8u32.to_le_bytes());
        le_payload.extend_from_slice(&1u16.to_le_bytes());
        le_payload.extend_from_slice(&274u16.to_le_bytes());
        le_payload.extend_from_slice(&3u16.to_le_bytes());
        le_payload.extend_from_slice(&1u32.to_le_bytes());
        le_payload.extend_from_slice(&6u16.to_le_bytes());
        le_payload.extend_from_slice(&0u16.to_le_bytes());

        assert!(reset_exif_orientation_payload(&mut le_payload));
        assert_eq!(&le_payload[28..30], &1u16.to_le_bytes());
        assert!(!reset_exif_orientation_payload(&mut le_payload));

        let mut be_payload = Vec::new();
        be_payload.extend_from_slice(&0u32.to_be_bytes());
        be_payload.extend_from_slice(b"MM\0*");
        be_payload.extend_from_slice(&8u32.to_be_bytes());
        be_payload.extend_from_slice(&1u16.to_be_bytes());
        be_payload.extend_from_slice(&274u16.to_be_bytes());
        be_payload.extend_from_slice(&3u16.to_be_bytes());
        be_payload.extend_from_slice(&1u32.to_be_bytes());
        be_payload.extend_from_slice(&8u16.to_be_bytes());
        be_payload.extend_from_slice(&0u16.to_be_bytes());

        assert!(reset_exif_orientation_payload(&mut be_payload));
        assert_eq!(&be_payload[22..24], &1u16.to_be_bytes());
    }
}
