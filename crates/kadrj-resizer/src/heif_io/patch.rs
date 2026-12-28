//! Lossless `irot` patching (fast-path and slow-path with `iloc` relocation) and `libheif`
//! pre-commit verification for `HEIC` / `HEIF` (`HIF`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use libheif_rs::HeifContext;

use crate::fs_ops::{commit_temp_file, next_temp_path, to_fs_path};
use crate::image_io::decode_heif_bytes;
use crate::settings::MessageLocale;
use crate::tiff_write::BackupCallback;

use super::parse::iter_child_boxes;
use super::{
    BoxSpan, HeifError, HeifInspection, HeifRefusalReason, IlocBox, IpmaAssoc, IpmaBox, IpmaEntry,
    compose_irot_angle, inspect_heif_bytes, reset_exif_orientation_payload,
};

/// Result of a lossless `HEIC`/`HEIF` rotation or re-encoded write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeifWriteOutcome {
    pub bytes_written: u64,
    pub backed_up_original: bool,
    pub used_fast_path: bool,
}

struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(to_fs_path(&self.path));
        }
    }
}

fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

fn box_header_len(payload_len: usize) -> usize {
    if u32::try_from(payload_len.saturating_add(8)).is_ok() {
        8
    } else {
        16
    }
}

fn serialize_box(box_type: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let total_u64 = (payload.len() as u64).saturating_add(8);
    if let Ok(size32) = u32::try_from(total_u64) {
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(&size32.to_be_bytes());
        out.extend_from_slice(&box_type);
        out.extend_from_slice(payload);
        out
    } else {
        let large = (payload.len() as u64).saturating_add(16);
        let mut out = Vec::with_capacity(16 + payload.len());
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(&box_type);
        out.extend_from_slice(&large.to_be_bytes());
        out.extend_from_slice(payload);
        out
    }
}

fn serialize_full_box(box_type: [u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + payload.len());
    body.push(version);
    body.push(((flags >> 16) & 0xFF) as u8);
    body.push(((flags >> 8) & 0xFF) as u8);
    body.push((flags & 0xFF) as u8);
    body.extend_from_slice(payload);
    serialize_box(box_type, &body)
}

fn write_uint_be(out: &mut Vec<u8>, value: u64, width: u8) -> Result<(), HeifError> {
    match width {
        0 => Ok(()),
        4 => {
            let val32 = u32::try_from(value)
                .map_err(|_| HeifError::ParseFailed("iloc 32-bit field overflow".to_string()))?;
            out.extend_from_slice(&val32.to_be_bytes());
            Ok(())
        }
        8 => {
            out.extend_from_slice(&value.to_be_bytes());
            Ok(())
        }
        _ => Err(HeifError::ParseFailed(
            "unsupported iloc integer width".to_string(),
        )),
    }
}

fn serialize_ipma(ipma: &IpmaBox) -> Result<Vec<u8>, HeifError> {
    let needs_u32_id = ipma
        .entries
        .iter()
        .any(|entry| entry.item_id > u32::from(u16::MAX));
    let version = if needs_u32_id {
        ipma.version.max(1)
    } else {
        ipma.version
    };
    let needs_large_idx = ipma
        .entries
        .iter()
        .flat_map(|entry| entry.associations.iter())
        .any(|assoc| assoc.property_index > 0x7F);
    let flags = if needs_large_idx {
        ipma.flags | 1
    } else {
        ipma.flags
    };
    let large_idx = (flags & 1) != 0;
    let count32 = u32::try_from(ipma.entries.len())
        .map_err(|_| HeifError::Refused(HeifRefusalReason::UnsupportedStructure))?;
    let mut body = Vec::new();
    body.extend_from_slice(&count32.to_be_bytes());
    for entry in &ipma.entries {
        if version < 1 {
            body.extend_from_slice(&(entry.item_id as u16).to_be_bytes());
        } else {
            body.extend_from_slice(&entry.item_id.to_be_bytes());
        }
        let assoc_count = u8::try_from(entry.associations.len())
            .map_err(|_| HeifError::Refused(HeifRefusalReason::UnsupportedStructure))?;
        body.push(assoc_count);
        for assoc in &entry.associations {
            if large_idx {
                let raw =
                    (if assoc.essential { 0x8000 } else { 0 }) | (assoc.property_index & 0x7FFF);
                body.extend_from_slice(&raw.to_be_bytes());
            } else {
                let raw = (if assoc.essential { 0x80 } else { 0 })
                    | ((assoc.property_index as u8) & 0x7F);
                body.push(raw);
            }
        }
    }
    Ok(serialize_full_box(*b"ipma", version, flags, &body))
}

fn serialize_iloc(iloc: &IlocBox) -> Result<Vec<u8>, HeifError> {
    let mut body = Vec::new();
    body.push((iloc.offset_size << 4) | (iloc.length_size & 0x0F));
    let low_nibble = if iloc.version == 1 || iloc.version == 2 {
        iloc.index_size & 0x0F
    } else {
        0
    };
    body.push((iloc.base_offset_size << 4) | low_nibble);
    if iloc.version < 2 {
        let count16 = u16::try_from(iloc.items.len())
            .map_err(|_| HeifError::Refused(HeifRefusalReason::UnsupportedStructure))?;
        body.extend_from_slice(&count16.to_be_bytes());
    } else {
        let count32 = u32::try_from(iloc.items.len())
            .map_err(|_| HeifError::Refused(HeifRefusalReason::UnsupportedStructure))?;
        body.extend_from_slice(&count32.to_be_bytes());
    }
    for item in &iloc.items {
        if iloc.version < 2 {
            let id16 = u16::try_from(item.item_id)
                .map_err(|_| HeifError::Refused(HeifRefusalReason::UnsupportedStructure))?;
            body.extend_from_slice(&id16.to_be_bytes());
        } else {
            body.extend_from_slice(&item.item_id.to_be_bytes());
        }
        if iloc.version == 1 || iloc.version == 2 {
            body.extend_from_slice(&u16::from(item.construction_method & 0x0F).to_be_bytes());
        }
        body.extend_from_slice(&item.data_reference_index.to_be_bytes());
        write_uint_be(&mut body, item.base_offset, iloc.base_offset_size)?;
        let ext_count = u16::try_from(item.extents.len())
            .map_err(|_| HeifError::Refused(HeifRefusalReason::UnsupportedStructure))?;
        body.extend_from_slice(&ext_count.to_be_bytes());
        for ext in &item.extents {
            if (iloc.version == 1 || iloc.version == 2) && iloc.index_size > 0 {
                write_uint_be(&mut body, ext.extent_index, iloc.index_size)?;
            }
            write_uint_be(&mut body, ext.extent_offset, iloc.offset_size)?;
            write_uint_be(&mut body, ext.extent_length, iloc.length_size)?;
        }
    }
    Ok(serialize_full_box(
        *b"iloc",
        iloc.version,
        iloc.flags,
        &body,
    ))
}

fn reset_exif_items_in_place(buf: &mut [u8], info: &HeifInspection) {
    for &exif_id in &info.exif_item_ids {
        let Some(item) = info.iloc.items.iter().find(|it| it.item_id == exif_id) else {
            continue;
        };
        if item.extents.len() != 1 {
            continue;
        }
        let ext = item.extents[0];
        let Ok(len) = usize::try_from(ext.extent_length) else {
            continue;
        };
        let start_opt = match item.construction_method {
            0 => item
                .base_offset
                .checked_add(ext.extent_offset)
                .and_then(|v| usize::try_from(v).ok()),
            1 => info.idat_span.and_then(|idat| {
                (idat.data_start() as u64)
                    .checked_add(item.base_offset)
                    .and_then(|v| v.checked_add(ext.extent_offset))
                    .and_then(|v| usize::try_from(v).ok())
                    .filter(|&start| start.checked_add(len).is_some_and(|end| end <= idat.end))
            }),
            _ => None,
        };
        if let Some(start) = start_opt
            && let Some(slice) = buf.get_mut(start..start.saturating_add(len))
        {
            let _ = reset_exif_orientation_payload(slice);
        }
    }
}

fn apply_fast_path(
    work: &mut [u8],
    info: &HeifInspection,
    quarter_turns_cw: u8,
) -> Result<(), HeifError> {
    let mut patched_props = HashSet::with_capacity(info.target_items.len());
    for plan in &info.target_items {
        let Some(prop_idx) = plan.irot_prop_index else {
            return Err(HeifError::ParseFailed(
                "fast-path target missing irot index".to_string(),
            ));
        };
        if !patched_props.insert(prop_idx) {
            continue;
        }
        let Some(prop) = info.properties.get(usize::from(prop_idx.saturating_sub(1))) else {
            return Err(HeifError::ParseFailed(
                "irot property index out of range".to_string(),
            ));
        };
        let angle_pos = prop.span.data_start();
        let Some(slot) = work.get_mut(angle_pos) else {
            return Err(HeifError::ParseFailed(
                "irot payload byte out of bounds".to_string(),
            ));
        };
        let new_angle = compose_irot_angle(
            plan.current_irot_ccw,
            quarter_turns_cw,
            plan.flip_parity_after_irot,
        );
        *slot = (*slot & !0x03) | (new_angle & 0x03);
    }
    Ok(())
}

fn replace_or_append_ipma_irot(
    ipma_boxes: &mut Vec<IpmaBox>,
    item_id: u32,
    old_irot_idx: Option<u16>,
    new_prop_idx: u16,
) -> Result<(), HeifError> {
    if let Some(old_idx) = old_irot_idx {
        for ipma in ipma_boxes.iter_mut().rev() {
            for entry in ipma.entries.iter_mut().rev() {
                if entry.item_id != item_id {
                    continue;
                }
                if let Some(assoc) = entry
                    .associations
                    .iter_mut()
                    .rev()
                    .find(|a| a.property_index == old_idx)
                {
                    assoc.essential = true;
                    assoc.property_index = new_prop_idx;
                    return Ok(());
                }
            }
        }
    }
    for ipma in ipma_boxes.iter_mut().rev() {
        if let Some(entry) = ipma.entries.iter_mut().rev().find(|e| e.item_id == item_id) {
            if entry.associations.len() >= usize::from(u8::MAX) {
                return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
            }
            entry.associations.push(IpmaAssoc {
                essential: true,
                property_index: new_prop_idx,
            });
            return Ok(());
        }
    }
    if ipma_boxes.is_empty() {
        ipma_boxes.push(IpmaBox {
            span: BoxSpan {
                start: 0,
                header_len: 8,
                end: 8,
                box_type: *b"ipma",
            },
            version: 0,
            flags: 0,
            entries: Vec::new(),
        });
    }
    if let Some(last_ipma) = ipma_boxes.last_mut() {
        last_ipma.entries.push(IpmaEntry {
            item_id,
            associations: vec![IpmaAssoc {
                essential: true,
                property_index: new_prop_idx,
            }],
        });
    }
    Ok(())
}

fn rebuild_iprp_for_slow_path(
    src: &[u8],
    info: &HeifInspection,
    quarter_turns_cw: u8,
) -> Result<Vec<u8>, HeifError> {
    let mut ipco_payload = src[info.ipco_span.data_start()..info.ipco_span.end].to_vec();
    let mut next_prop_idx = u16::try_from(info.properties.len() + 1)
        .map_err(|_| HeifError::Refused(HeifRefusalReason::UnsupportedStructure))?;
    let mut created_irots: HashMap<(u8, bool), u16> = HashMap::new();
    let mut updated_ipmas = info.ipma_boxes.clone();

    for plan in &info.target_items {
        let new_angle = compose_irot_angle(
            plan.current_irot_ccw,
            quarter_turns_cw,
            plan.flip_parity_after_irot,
        );
        let key = (new_angle, plan.flip_parity_after_irot);
        let prop_idx = if let Some(&existing) = created_irots.get(&key) {
            existing
        } else {
            if next_prop_idx > 0x7FFF {
                return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
            }
            let assigned = next_prop_idx;
            next_prop_idx = next_prop_idx.saturating_add(1);
            ipco_payload.extend_from_slice(&serialize_box(*b"irot", &[new_angle & 0x03]));
            created_irots.insert(key, assigned);
            assigned
        };
        replace_or_append_ipma_irot(
            &mut updated_ipmas,
            plan.item_id,
            plan.irot_prop_index,
            prop_idx,
        )?;
    }

    let new_ipco = serialize_box(*b"ipco", &ipco_payload);
    let mut ipma_serialized = Vec::with_capacity(updated_ipmas.len());
    for ipma in &updated_ipmas {
        ipma_serialized.push(serialize_ipma(ipma)?);
    }

    let children = iter_child_boxes(src, info.iprp_span.data_start(), info.iprp_span.end)?;
    let mut iprp_payload = Vec::new();
    let mut ipma_cursor = 0usize;
    for child in children {
        match &child.box_type {
            b"ipco" => iprp_payload.extend_from_slice(&new_ipco),
            b"ipma" => {
                if let Some(bytes) = ipma_serialized.get(ipma_cursor) {
                    iprp_payload.extend_from_slice(bytes);
                }
                ipma_cursor += 1;
            }
            _ => iprp_payload.extend_from_slice(&src[child.start..child.end]),
        }
    }
    while ipma_cursor < ipma_serialized.len() {
        iprp_payload.extend_from_slice(&ipma_serialized[ipma_cursor]);
        ipma_cursor += 1;
    }
    Ok(serialize_box(*b"iprp", &iprp_payload))
}

fn checked_shift_u64(base: u64, delta: i64) -> Result<u64, HeifError> {
    if delta >= 0 {
        base.checked_add(delta as u64)
            .ok_or_else(|| HeifError::ParseFailed("iloc offset addition overflow".to_string()))
    } else {
        base.checked_sub(delta.unsigned_abs())
            .ok_or_else(|| HeifError::ParseFailed("iloc offset subtraction underflow".to_string()))
    }
}

fn width_can_hold(value: u64, width: u8) -> bool {
    match width {
        0 => value == 0,
        4 => u32::try_from(value).is_ok(),
        8 => true,
        _ => false,
    }
}

struct MetaShiftPlan {
    meta_start: u64,
    meta_end: u64,
    meta_delta: i64,
    idat_span: Option<BoxSpan>,
    idat_delta: i64,
}

impl MetaShiftPlan {
    fn shift_for_offset(&self, abs_off: u64) -> Result<i64, HeifError> {
        if abs_off < self.meta_start {
            Ok(0)
        } else if abs_off >= self.meta_end {
            Ok(self.meta_delta)
        } else if let Some(idat) = self.idat_span
            && abs_off >= idat.start as u64
            && abs_off < idat.end as u64
        {
            Ok(self.idat_delta)
        } else {
            Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure))
        }
    }
}

fn shift_iloc_for_layout(
    original: &IlocBox,
    offset_size: u8,
    base_offset_size: u8,
    plan: &MetaShiftPlan,
) -> Result<(IlocBox, u8, u8), HeifError> {
    let mut out = original.clone();
    out.offset_size = offset_size;
    out.base_offset_size = base_offset_size;
    let mut req_off_size = offset_size;
    let mut req_base_size = base_offset_size;

    for item in &mut out.items {
        if item.construction_method != 0 {
            continue;
        }
        let mut extent_shifts = Vec::with_capacity(item.extents.len());
        let mut common_shift: Option<i64> = None;
        let mut all_same_shift = true;
        for ext in &item.extents {
            if ext.extent_length == 0 && ext.extent_offset == 0 && item.base_offset == 0 {
                extent_shifts.push(0);
                continue;
            }
            let abs_off = item
                .base_offset
                .checked_add(ext.extent_offset)
                .ok_or_else(|| {
                    HeifError::ParseFailed("iloc extent address overflow".to_string())
                })?;
            let shift = plan.shift_for_offset(abs_off)?;
            match common_shift {
                None => common_shift = Some(shift),
                Some(prev) if prev != shift => all_same_shift = false,
                Some(_) => {}
            }
            extent_shifts.push(shift);
        }
        let Some(shared_delta) = common_shift else {
            continue;
        };
        if req_off_size == 0 || (all_same_shift && item.base_offset > 0) {
            if !all_same_shift {
                return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
            }
            if let Ok(new_base) = checked_shift_u64(item.base_offset, shared_delta) {
                if !width_can_hold(new_base, req_base_size) {
                    req_base_size = if u32::try_from(new_base).is_ok() {
                        4
                    } else {
                        8
                    };
                }
                item.base_offset = new_base;
                continue;
            }
            if req_off_size == 0 {
                return Err(HeifError::ParseFailed(
                    "iloc base_offset underflow".to_string(),
                ));
            }
        }
        for (ext, shift) in item.extents.iter_mut().zip(extent_shifts) {
            if shift == 0 {
                continue;
            }
            let new_ext = checked_shift_u64(ext.extent_offset, shift)?;
            if !width_can_hold(new_ext, req_off_size) {
                req_off_size = if u32::try_from(new_ext).is_ok() { 4 } else { 8 };
            }
            ext.extent_offset = new_ext;
        }
    }
    Ok((out, req_off_size, req_base_size))
}

fn rebuild_meta_and_file(
    src: &[u8],
    info: &HeifInspection,
    new_iprp: &[u8],
) -> Result<Vec<u8>, HeifError> {
    let meta = info.meta_span;
    let meta_fullbox_hdr = &src[meta.data_start()..meta.data_start() + 4];
    let children = iter_child_boxes(src, meta.data_start() + 4, meta.end)?;

    let mut offset_size = info.iloc.offset_size;
    let mut base_offset_size = info.iloc.base_offset_size;
    let mut assumed_iloc_len = info.iloc.span.len();

    let mut final_iloc_bytes = None;
    for _ in 0..4 {
        let mut body_len = 4usize;
        let mut idat_rel_in_body = None;
        for child in &children {
            if &child.box_type == b"idat" {
                idat_rel_in_body = Some(body_len);
            }
            let child_len = match &child.box_type {
                b"iprp" => new_iprp.len(),
                b"iloc" => assumed_iloc_len,
                _ => child.len(),
            };
            body_len = body_len
                .checked_add(child_len)
                .ok_or_else(|| HeifError::ParseFailed("meta box length overflow".to_string()))?;
        }
        let new_meta_hdr_len = box_header_len(body_len);
        let new_meta_len = new_meta_hdr_len.saturating_add(body_len);
        let meta_delta = new_meta_len as i64 - meta.len() as i64;
        let idat_delta = match (info.idat_span, idat_rel_in_body) {
            (Some(old_idat), Some(rel)) => {
                let new_idat_start = meta
                    .start
                    .saturating_add(new_meta_hdr_len)
                    .saturating_add(rel);
                new_idat_start as i64 - old_idat.start as i64
            }
            _ => 0,
        };
        let shift_plan = MetaShiftPlan {
            meta_start: meta.start as u64,
            meta_end: meta.end as u64,
            meta_delta,
            idat_span: info.idat_span,
            idat_delta,
        };
        let (shifted_iloc, req_off, req_base) =
            shift_iloc_for_layout(&info.iloc, offset_size, base_offset_size, &shift_plan)?;
        if req_off != offset_size || req_base != base_offset_size {
            offset_size = req_off;
            base_offset_size = req_base;
            let mut resized = shifted_iloc;
            resized.offset_size = offset_size;
            resized.base_offset_size = base_offset_size;
            assumed_iloc_len = serialize_iloc(&resized)?.len();
            continue;
        }
        let iloc_bytes = serialize_iloc(&shifted_iloc)?;
        if iloc_bytes.len() == assumed_iloc_len {
            final_iloc_bytes = Some(iloc_bytes);
            break;
        }
        assumed_iloc_len = iloc_bytes.len();
    }

    let iloc_bytes = final_iloc_bytes
        .ok_or_else(|| HeifError::ParseFailed("iloc relocation did not converge".to_string()))?;
    let mut meta_payload = Vec::with_capacity(meta.len() + new_iprp.len());
    meta_payload.extend_from_slice(meta_fullbox_hdr);
    for child in &children {
        match &child.box_type {
            b"iprp" => meta_payload.extend_from_slice(new_iprp),
            b"iloc" => meta_payload.extend_from_slice(&iloc_bytes),
            _ => meta_payload.extend_from_slice(&src[child.start..child.end]),
        }
    }
    let new_meta = serialize_box(*b"meta", &meta_payload);
    let mut out = Vec::with_capacity(src.len().saturating_sub(meta.len()) + new_meta.len());
    out.extend_from_slice(&src[..meta.start]);
    out.extend_from_slice(&new_meta);
    out.extend_from_slice(&src[meta.end..]);
    Ok(out)
}

/// Losslessly rotates an in-memory `HEIC`/`HEIF` container by `quarter_turns_cw` clockwise
/// 90-degree increments, resetting `EXIF` `Orientation -> 1`. Returns `(patched_bytes, used_fast_path)`.
pub fn rotate_heif_bytes_lossless(
    data: &[u8],
    quarter_turns_cw: u8,
) -> Result<(Vec<u8>, bool), HeifError> {
    let info = inspect_heif_bytes(data)?;
    if quarter_turns_cw.is_multiple_of(4) {
        return Ok((data.to_vec(), true));
    }
    let mut work = data.to_vec();
    reset_exif_items_in_place(&mut work, &info);
    if info.fast_path_ready {
        apply_fast_path(&mut work, &info, quarter_turns_cw)?;
        return Ok((work, true));
    }
    let new_iprp = rebuild_iprp_for_slow_path(&work, &info, quarter_turns_cw)?;
    let rebuilt = rebuild_meta_and_file(&work, &info, &new_iprp)?;
    Ok((rebuilt, false))
}

fn probe_primary_dimensions(bytes: &[u8]) -> Result<(u32, u32), HeifError> {
    let ctx = HeifContext::read_from_bytes(bytes)
        .map_err(|err| HeifError::VerifyFailed(format!("libheif read failed: {err}")))?;
    let handle = ctx
        .primary_image_handle()
        .map_err(|err| HeifError::VerifyFailed(format!("libheif handle failed: {err}")))?;
    Ok((handle.width(), handle.height()))
}

fn verify_heif_bytes(
    bytes: &[u8],
    expected_dims: (u32, u32),
    full_decode: bool,
) -> Result<(), HeifError> {
    let _ = inspect_heif_bytes(bytes)?;
    let probed_dims = probe_primary_dimensions(bytes)?;
    if probed_dims != expected_dims {
        return Err(HeifError::VerifyFailed(format!(
            "expected {expected_dims:?} from libheif header, got {probed_dims:?}"
        )));
    }
    if full_decode {
        let decoded = decode_heif_bytes(bytes, MessageLocale::En)
            .map_err(|err| HeifError::VerifyFailed(format!("libheif decode failed: {err}")))?;
        let actual_dims = (decoded.width(), decoded.height());
        if actual_dims != expected_dims {
            return Err(HeifError::VerifyFailed(format!(
                "expected {expected_dims:?} from libheif decode, got {actual_dims:?}"
            )));
        }
    }
    Ok(())
}

/// Losslessly rotates a `HEIC`/`HEIF` (`HIF`) file on disk by `quarter_turns_cw` clockwise
/// 90-degree turns, verifies the patched result with `libheif`, backs up the original if
/// requested, and atomically replaces the target file.
pub fn rotate_heif_file_lossless(
    file_path: &Path,
    quarter_turns_cw: u8,
    backup_original: Option<BackupCallback<'_>>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<HeifWriteOutcome, HeifError> {
    if is_cancelled(cancel) {
        return Err(HeifError::Cancelled);
    }
    on_progress(5);
    let src_bytes = fs::read(to_fs_path(file_path))?;
    if is_cancelled(cancel) {
        return Err(HeifError::Cancelled);
    }
    let _ = inspect_heif_bytes(&src_bytes)?;
    if quarter_turns_cw.is_multiple_of(4) {
        on_progress(100);
        return Ok(HeifWriteOutcome {
            bytes_written: src_bytes.len() as u64,
            backed_up_original: false,
            used_fast_path: true,
        });
    }
    let orig_dims = probe_primary_dimensions(&src_bytes)?;
    let expected_dims = if quarter_turns_cw.is_multiple_of(2) {
        orig_dims
    } else {
        (orig_dims.1, orig_dims.0)
    };
    on_progress(20);
    if is_cancelled(cancel) {
        return Err(HeifError::Cancelled);
    }
    let (patched_bytes, used_fast_path) = rotate_heif_bytes_lossless(&src_bytes, quarter_turns_cw)?;
    on_progress(45);
    if is_cancelled(cancel) {
        return Err(HeifError::Cancelled);
    }
    verify_heif_bytes(&patched_bytes, expected_dims, !used_fast_path)?;
    on_progress(75);
    if is_cancelled(cancel) {
        return Err(HeifError::Cancelled);
    }
    let parent = file_path.parent().unwrap_or_else(|| Path::new(""));
    let mut tmp_guard = TempFileGuard::new(next_temp_path(parent));
    fs::write(to_fs_path(&tmp_guard.path), &patched_bytes)?;
    on_progress(90);
    if is_cancelled(cancel) {
        return Err(HeifError::Cancelled);
    }
    let backed_up_original = if let Some(backup_fn) = backup_original {
        backup_fn(file_path).map_err(HeifError::BackupFailed)?
    } else {
        false
    };
    commit_temp_file(&tmp_guard.path, file_path)?;
    tmp_guard.disarm();
    on_progress(100);
    Ok(HeifWriteOutcome {
        bytes_written: patched_bytes.len() as u64,
        backed_up_original,
        used_fast_path,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use image::{DynamicImage, Rgb, RgbImage};

    use crate::encode::encode_image_to_vec;
    use crate::heif_io::inspect_heif_file;
    use crate::image_io::decode_heif_bytes;
    use crate::settings::{MessageLocale, OutputFormat};

    use super::{
        HeifError, inspect_heif_bytes, rotate_heif_bytes_lossless, rotate_heif_file_lossless,
        serialize_box, serialize_full_box,
    };

    static PATCH_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = PATCH_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_heif_patch_test_{label}_{}_{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn make_exif_payload(orientation: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&6u32.to_be_bytes());
        out.extend_from_slice(b"Exif\0\0");
        out.extend_from_slice(b"II*\0");
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&274u16.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&orientation.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn make_infe_v2(item_id: u16, item_type: [u8; 4]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&item_id.to_be_bytes());
        body.extend_from_slice(&0u16.to_be_bytes());
        body.extend_from_slice(&item_type);
        serialize_full_box(*b"infe", 2, 0, &body)
    }

    fn make_iref_entry(ref_type: [u8; 4], from_id: u16, to_id: u16) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&from_id.to_be_bytes());
        body.extend_from_slice(&1u16.to_be_bytes());
        body.extend_from_slice(&to_id.to_be_bytes());
        serialize_box(ref_type, &body)
    }

    struct SyntheticSpec<'a> {
        ipco_props: &'a [Vec<u8>],
        ipma_entries: &'a [(u16, &'a [(bool, u8)])],
        items: &'a [(u16, [u8; 4])],
        refs: &'a [([u8; 4], u16, u16)],
        mdat_before_meta: bool,
        exif_payload: Option<Vec<u8>>,
    }

    fn build_synthetic_heic(spec: &SyntheticSpec<'_>) -> Vec<u8> {
        let mut ftyp_body = Vec::new();
        ftyp_body.extend_from_slice(b"heic");
        ftyp_body.extend_from_slice(&0u32.to_be_bytes());
        ftyp_body.extend_from_slice(b"mif1heic");
        let ftyp = serialize_box(*b"ftyp", &ftyp_body);

        let mut hdlr_body = vec![0u8; 4];
        hdlr_body.extend_from_slice(b"pict");
        hdlr_body.extend_from_slice(&[0u8; 13]);
        let hdlr = serialize_full_box(*b"hdlr", 0, 0, &hdlr_body);
        let pitm = serialize_full_box(*b"pitm", 0, 0, &1u16.to_be_bytes());

        let mut iinf_body = (spec.items.len() as u16).to_be_bytes().to_vec();
        for &(id, kind) in spec.items {
            iinf_body.extend_from_slice(&make_infe_v2(id, kind));
        }
        let iinf = serialize_full_box(*b"iinf", 0, 0, &iinf_body);

        let mut iref_body = Vec::new();
        for &(rtype, from_id, to_id) in spec.refs {
            iref_body.extend_from_slice(&make_iref_entry(rtype, from_id, to_id));
        }
        let iref = serialize_full_box(*b"iref", 0, 0, &iref_body);

        let mut ipco_body = Vec::new();
        for prop in spec.ipco_props {
            ipco_body.extend_from_slice(prop);
        }
        let ipco = serialize_box(*b"ipco", &ipco_body);

        let mut ipma_body = (spec.ipma_entries.len() as u32).to_be_bytes().to_vec();
        for &(item_id, assocs) in spec.ipma_entries {
            ipma_body.extend_from_slice(&item_id.to_be_bytes());
            ipma_body.push(assocs.len() as u8);
            for &(essential, idx) in assocs {
                ipma_body.push((if essential { 0x80 } else { 0 }) | (idx & 0x7F));
            }
        }
        let ipma = serialize_full_box(*b"ipma", 0, 0, &ipma_body);
        let mut iprp_body = ipco;
        iprp_body.extend_from_slice(&ipma);
        let iprp = serialize_box(*b"iprp", &iprp_body);

        let primary_payload = b"PRIMARY_PAYLOAD!";
        let mut mdat_payload = primary_payload.to_vec();
        let exif_rel = mdat_payload.len();
        let exif_len = spec.exif_payload.as_ref().map_or(0, Vec::len);
        if let Some(exif) = &spec.exif_payload {
            mdat_payload.extend_from_slice(exif);
        }
        let mdat = serialize_box(*b"mdat", &mdat_payload);
        let idat = serialize_box(*b"idat", b"IDAT_ITEM");

        let item_count: u16 = if spec.exif_payload.is_some() { 3 } else { 2 };
        let build_iloc = |mdat_data_start: u32| -> Vec<u8> {
            let mut iloc_body = vec![0x44, 0x00];
            iloc_body.extend_from_slice(&item_count.to_be_bytes());
            // item 1: construction_method=0 pointing to mdat primary payload
            iloc_body.extend_from_slice(&1u16.to_be_bytes());
            iloc_body.extend_from_slice(&0u16.to_be_bytes());
            iloc_body.extend_from_slice(&0u16.to_be_bytes());
            iloc_body.extend_from_slice(&1u16.to_be_bytes());
            iloc_body.extend_from_slice(&mdat_data_start.to_be_bytes());
            iloc_body.extend_from_slice(&(primary_payload.len() as u32).to_be_bytes());
            // item 2: construction_method=1 pointing inside idat
            iloc_body.extend_from_slice(&2u16.to_be_bytes());
            iloc_body.extend_from_slice(&1u16.to_be_bytes());
            iloc_body.extend_from_slice(&0u16.to_be_bytes());
            iloc_body.extend_from_slice(&1u16.to_be_bytes());
            iloc_body.extend_from_slice(&0u32.to_be_bytes());
            iloc_body.extend_from_slice(&9u32.to_be_bytes());
            if exif_len > 0 {
                iloc_body.extend_from_slice(&3u16.to_be_bytes());
                iloc_body.extend_from_slice(&0u16.to_be_bytes());
                iloc_body.extend_from_slice(&0u16.to_be_bytes());
                iloc_body.extend_from_slice(&1u16.to_be_bytes());
                iloc_body.extend_from_slice(&(mdat_data_start + exif_rel as u32).to_be_bytes());
                iloc_body.extend_from_slice(&(exif_len as u32).to_be_bytes());
            }
            serialize_full_box(*b"iloc", 1, 0, &iloc_body)
        };

        let dummy_iloc = build_iloc(0);
        let meta_size = 12
            + hdlr.len()
            + pitm.len()
            + iinf.len()
            + iref.len()
            + iprp.len()
            + dummy_iloc.len()
            + idat.len();
        let mdat_data_start = if spec.mdat_before_meta {
            (ftyp.len() + 8) as u32
        } else {
            (ftyp.len() + meta_size + 8) as u32
        };
        let iloc = build_iloc(mdat_data_start);
        let mut meta_body = Vec::new();
        meta_body.extend_from_slice(&hdlr);
        meta_body.extend_from_slice(&pitm);
        meta_body.extend_from_slice(&iinf);
        meta_body.extend_from_slice(&iref);
        meta_body.extend_from_slice(&iprp);
        meta_body.extend_from_slice(&iloc);
        meta_body.extend_from_slice(&idat);
        let meta = serialize_full_box(*b"meta", 0, 0, &meta_body);

        let mut file = ftyp;
        if spec.mdat_before_meta {
            file.extend_from_slice(&mdat);
            file.extend_from_slice(&meta);
        } else {
            file.extend_from_slice(&meta);
            file.extend_from_slice(&mdat);
        }
        file
    }

    #[test]
    fn fast_path_updates_shared_target_irot_once_and_resets_exif() {
        let irot = serialize_box(*b"irot", &[0]);
        let imir = serialize_box(*b"imir", &[0]);
        let raw = build_synthetic_heic(&SyntheticSpec {
            ipco_props: &[irot, imir],
            ipma_entries: &[
                (1, &[(false, 1), (false, 2)]),
                (2, &[(false, 1), (false, 2)]),
            ],
            items: &[(1, *b"hvc1"), (2, *b"hvc1"), (3, *b"Exif")],
            refs: &[(*b"thmb", 2, 1), (*b"cdsc", 3, 1)],
            mdat_before_meta: false,
            exif_payload: Some(make_exif_payload(6)),
        });
        let (rotated, used_fast) = rotate_heif_bytes_lossless(&raw, 1).unwrap();
        assert!(used_fast);
        assert_eq!(rotated.len(), raw.len());
        let info = inspect_heif_bytes(&rotated).unwrap();
        assert_eq!(info.target_items.len(), 2);
        assert_eq!(info.target_items[0].current_irot_ccw, 1);
        assert_eq!(info.target_items[1].current_irot_ccw, 1);
        let exif_item = info.iloc.items.iter().find(|it| it.item_id == 3).unwrap();
        let start = exif_item.extents[0].extent_offset as usize;
        let len = exif_item.extents[0].extent_length as usize;
        assert_eq!(&rotated[start + 28..start + 30], &1u16.to_le_bytes());
        assert_eq!(len, make_exif_payload(1).len());
    }

    #[test]
    fn slow_path_inserts_irot_shifts_iloc_and_preserves_untargeted_shared_items() {
        let shared_irot = serialize_box(*b"irot", &[1]);
        for mdat_before_meta in [false, true] {
            let raw = build_synthetic_heic(&SyntheticSpec {
                ipco_props: std::slice::from_ref(&shared_irot),
                ipma_entries: &[(1, &[(true, 1)]), (9, &[(true, 1)])],
                items: &[(1, *b"hvc1"), (2, *b"hvc1"), (9, *b"hvc1")],
                refs: &[(*b"auxl", 2, 1)],
                mdat_before_meta,
                exif_payload: None,
            });
            let orig_info = inspect_heif_bytes(&raw).unwrap();
            assert!(!orig_info.fast_path_ready);

            let (rotated, used_fast) = rotate_heif_bytes_lossless(&raw, 1).unwrap();
            assert!(!used_fast);
            let new_info = inspect_heif_bytes(&rotated).unwrap();
            assert!(new_info.fast_path_ready);
            assert_eq!(new_info.target_items[0].current_irot_ccw, 0);
            assert_eq!(new_info.target_items[1].current_irot_ccw, 3);
            // Untargeted item 9 still points to property #1 whose angle remained 1.
            assert_eq!(new_info.properties[0].angle_ccw, Some(1));

            // Verify item 1 payload at relocated iloc offset is intact.
            let item1 = new_info
                .iloc
                .items
                .iter()
                .find(|it| it.item_id == 1)
                .unwrap();
            let off = item1.extents[0].extent_offset as usize;
            let len = item1.extents[0].extent_length as usize;
            assert_eq!(&rotated[off..off + len], b"PRIMARY_PAYLOAD!");

            // Verify item 2 (idat-relative) kept offset 0 intact.
            let item2 = new_info
                .iloc
                .items
                .iter()
                .find(|it| it.item_id == 2)
                .unwrap();
            assert_eq!(item2.extents[0].extent_offset, 0);
            let idat = new_info.idat_span.unwrap();
            assert_eq!(&rotated[idat.data_start()..idat.end], b"IDAT_ITEM");
        }
    }

    #[test]
    fn slow_path_upgrades_ipma_to_15bit_beyond_127_properties() {
        let props: Vec<Vec<u8>> = (0..128)
            .map(|_| serialize_box(*b"ispe", &[0u8; 12]))
            .collect();
        let raw = build_synthetic_heic(&SyntheticSpec {
            ipco_props: &props,
            ipma_entries: &[(1, &[(false, 1)])],
            items: &[(1, *b"hvc1")],
            refs: &[],
            mdat_before_meta: false,
            exif_payload: None,
        });
        let (rotated, used_fast) = rotate_heif_bytes_lossless(&raw, 3).unwrap();
        assert!(!used_fast);
        let info = inspect_heif_bytes(&rotated).unwrap();
        assert!(info.fast_path_ready);
        assert_eq!(info.target_items[0].irot_prop_index, Some(129));
        assert_eq!(info.target_items[0].current_irot_ccw, 1);
        assert_eq!(info.ipma_boxes[0].flags & 1, 1);
    }

    #[test]
    fn rotate_heif_file_lossless_honors_cancel_without_temp_leftovers() {
        let dir = TempDir::new("cancel");
        let target = dir.path.join("sample.heic");
        let sentinel = b"not-even-read-when-pre-cancelled";
        fs::write(&target, sentinel).unwrap();
        let cancel = AtomicBool::new(true);
        let err = rotate_heif_file_lossless(&target, 1, None, &cancel, |_| {}).unwrap_err();
        assert_eq!(err, HeifError::Cancelled);
        assert_eq!(fs::read(&target).unwrap(), sentinel);
        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 1);
    }

    #[test]
    fn inspect_heif_file_matches_bytes_without_reading_mdat() {
        let dir = TempDir::new("stream_inspect");
        let irot = serialize_box(*b"irot", &[2]);
        for mdat_before_meta in [false, true] {
            let raw = build_synthetic_heic(&SyntheticSpec {
                ipco_props: std::slice::from_ref(&irot),
                ipma_entries: &[(1, &[(true, 1)])],
                items: &[(1, *b"hvc1")],
                refs: &[],
                mdat_before_meta,
                exif_payload: None,
            });
            let target = dir.path.join(if mdat_before_meta {
                "mdat_first.heic"
            } else {
                "meta_first.heic"
            });
            fs::write(&target, &raw).unwrap();
            assert_eq!(
                inspect_heif_file(&target).unwrap(),
                inspect_heif_bytes(&raw).unwrap()
            );
        }
    }

    #[test]
    fn rotate_static_avif_file_lossless_slow_and_fast_paths() {
        let dir = TempDir::new("avif_rotate");
        let target = dir.path.join("sample.avif");
        let solid = DynamicImage::ImageRgb8(RgbImage::from_pixel(100, 60, Rgb([30, 140, 210])));
        let raw = encode_image_to_vec(&solid, OutputFormat::Avif, 80, MessageLocale::En).unwrap();
        fs::write(&target, &raw).unwrap();

        let cancel = AtomicBool::new(false);
        let first = rotate_heif_file_lossless(&target, 1, None, &cancel, |_| {}).unwrap();
        assert!(!first.used_fast_path);
        let img1 = decode_heif_bytes(&fs::read(&target).unwrap(), MessageLocale::En).unwrap();
        assert_eq!((img1.width(), img1.height()), (60, 100));

        let second = rotate_heif_file_lossless(&target, 1, None, &cancel, |_| {}).unwrap();
        assert!(second.used_fast_path);
        let img2 = decode_heif_bytes(&fs::read(&target).unwrap(), MessageLocale::En).unwrap();
        assert_eq!((img2.width(), img2.height()), (100, 60));
    }
}
