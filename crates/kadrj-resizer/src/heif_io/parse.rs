//! Strict `ISO BMFF` box parser for `HEIC`/`HEIF`/`AVIF` (`ftyp`, `meta`, `hdlr`, `pitm`,
//! `dinf`/`dref`, `iinf`, `iref`, `iprp`/`ipco`/`ipma`, and `iloc`).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::fs_ops::to_fs_path;

use super::{
    BoxSpan, HeifError, HeifRefusalReason, IlocBox, IlocExtent, IlocItem, IpcoProperty, IpmaAssoc,
    IpmaBox, IpmaEntry,
};

const MAX_INSPECT_FTYP_BYTES: u64 = 1024 * 1024;
const MAX_INSPECT_META_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TOP_LEVEL_BOXES: usize = 4096;

#[derive(Debug, Clone, Copy)]
pub(super) struct ParsedItemInfo {
    pub(super) item_id: u32,
    pub(super) protection_index: u16,
    pub(super) item_type: [u8; 4],
}

#[derive(Debug, Clone)]
pub(super) struct ParsedItemRef {
    pub(super) ref_type: [u8; 4],
    pub(super) from_item_id: u32,
    pub(super) to_item_ids: Vec<u32>,
}

#[derive(Debug)]
pub(super) struct ParsedHeif {
    pub(super) meta_span: BoxSpan,
    pub(super) iprp_span: BoxSpan,
    pub(super) ipco_span: BoxSpan,
    pub(super) idat_span: Option<BoxSpan>,
    pub(super) primary_item_id: u32,
    pub(super) items: Vec<ParsedItemInfo>,
    pub(super) refs: Vec<ParsedItemRef>,
    pub(super) properties: Vec<IpcoProperty>,
    pub(super) ipma_boxes: Vec<IpmaBox>,
    pub(super) iloc: IlocBox,
}

fn parse_err(msg: &str) -> HeifError {
    HeifError::ParseFailed(msg.to_string())
}

fn read_u8(data: &[u8], pos: &mut usize, limit: usize) -> Result<u8, HeifError> {
    let end = pos
        .checked_add(1)
        .ok_or_else(|| parse_err("offset overflow"))?;
    if end > limit {
        return Err(parse_err("unexpected end of box"));
    }
    let val = data[*pos];
    *pos = end;
    Ok(val)
}

fn read_u16_be(data: &[u8], pos: &mut usize, limit: usize) -> Result<u16, HeifError> {
    let end = pos
        .checked_add(2)
        .ok_or_else(|| parse_err("offset overflow"))?;
    if end > limit {
        return Err(parse_err("unexpected end of box"));
    }
    let val = u16::from_be_bytes([data[*pos], data[*pos + 1]]);
    *pos = end;
    Ok(val)
}

fn read_u32_be(data: &[u8], pos: &mut usize, limit: usize) -> Result<u32, HeifError> {
    let end = pos
        .checked_add(4)
        .ok_or_else(|| parse_err("offset overflow"))?;
    if end > limit {
        return Err(parse_err("unexpected end of box"));
    }
    let val = u32::from_be_bytes([data[*pos], data[*pos + 1], data[*pos + 2], data[*pos + 3]]);
    *pos = end;
    Ok(val)
}

fn read_u64_be(data: &[u8], pos: &mut usize, limit: usize) -> Result<u64, HeifError> {
    let end = pos
        .checked_add(8)
        .ok_or_else(|| parse_err("offset overflow"))?;
    if end > limit {
        return Err(parse_err("unexpected end of box"));
    }
    let val = u64::from_be_bytes([
        data[*pos],
        data[*pos + 1],
        data[*pos + 2],
        data[*pos + 3],
        data[*pos + 4],
        data[*pos + 5],
        data[*pos + 6],
        data[*pos + 7],
    ]);
    *pos = end;
    Ok(val)
}

fn read_uint_be(data: &[u8], pos: &mut usize, limit: usize, width: u8) -> Result<u64, HeifError> {
    match width {
        0 => Ok(0),
        4 => Ok(u64::from(read_u32_be(data, pos, limit)?)),
        8 => read_u64_be(data, pos, limit),
        _ => Err(parse_err("unsupported iloc field width")),
    }
}

fn read_fullbox_header(data: &[u8], span: BoxSpan) -> Result<(u8, u32, usize), HeifError> {
    let mut pos = span.data_start();
    let version = read_u8(data, &mut pos, span.end)?;
    let f0 = u32::from(read_u8(data, &mut pos, span.end)?);
    let f1 = u32::from(read_u8(data, &mut pos, span.end)?);
    let f2 = u32::from(read_u8(data, &mut pos, span.end)?);
    Ok((version, (f0 << 16) | (f1 << 8) | f2, pos))
}

fn read_box_header(data: &[u8], start: usize, limit: usize) -> Result<BoxSpan, HeifError> {
    let mut pos = start;
    let raw_size = read_u32_be(data, &mut pos, limit)?;
    let end_type = pos
        .checked_add(4)
        .ok_or_else(|| parse_err("box type offset overflow"))?;
    if end_type > limit {
        return Err(parse_err("truncated box header"));
    }
    let box_type = [data[pos], data[pos + 1], data[pos + 2], data[pos + 3]];
    pos = end_type;

    let mut header_len = 8usize;
    let box_end = match raw_size {
        0 => limit,
        1 => {
            let large = read_u64_be(data, &mut pos, limit)?;
            header_len = 16;
            let size_usize =
                usize::try_from(large).map_err(|_| parse_err("64-bit box size exceeds memory"))?;
            start
                .checked_add(size_usize)
                .ok_or_else(|| parse_err("box end overflow"))?
        }
        n => start
            .checked_add(n as usize)
            .ok_or_else(|| parse_err("box end overflow"))?,
    };
    if &box_type == b"uuid" {
        header_len += 16;
    }
    if box_end > limit || box_end < start.saturating_add(header_len) {
        return Err(parse_err("invalid ISO BMFF box bounds"));
    }
    Ok(BoxSpan {
        start,
        header_len,
        end: box_end,
        box_type,
    })
}

pub(super) fn iter_child_boxes(
    data: &[u8],
    start: usize,
    limit: usize,
) -> Result<Vec<BoxSpan>, HeifError> {
    let mut boxes = Vec::new();
    let mut pos = start;
    while pos < limit {
        let span = read_box_header(data, pos, limit)?;
        pos = span.end;
        boxes.push(span);
    }
    Ok(boxes)
}

fn is_still_container_brand(brand: [u8; 4]) -> bool {
    matches!(
        &brand,
        b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"hevm" | b"hevs" | b"avif"
    )
}

fn validate_heif_ftyp_payload(payload: &[u8]) -> Result<(), HeifError> {
    if payload.len() < 8 {
        return Err(parse_err("truncated ftyp box"));
    }
    let major = [payload[0], payload[1], payload[2], payload[3]];
    if &major == b"avis" {
        return Err(HeifError::Refused(HeifRefusalReason::HasMovieTrack));
    }
    if matches!(&major, b"crx " | b"jxl ") {
        return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
    }
    let mut saw_supported = is_still_container_brand(major);
    let mut saw_generic = matches!(&major, b"mif1" | b"msf1" | b"miaf");
    for brand in payload[8..].as_chunks::<4>().0 {
        if brand == b"avis" {
            return Err(HeifError::Refused(HeifRefusalReason::HasMovieTrack));
        }
        if matches!(brand, b"crx " | b"jxl ") {
            return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
        }
        if is_still_container_brand(*brand) {
            saw_supported = true;
        } else if matches!(brand, b"mif1" | b"msf1" | b"miaf") {
            saw_generic = true;
        }
    }
    if !saw_supported && !saw_generic {
        return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
    }
    Ok(())
}

fn parse_hdlr_is_pict(data: &[u8], span: BoxSpan) -> Result<bool, HeifError> {
    let (_, _, mut pos) = read_fullbox_header(data, span)?;
    let _pre_defined = read_u32_be(data, &mut pos, span.end)?;
    let handler = read_u32_be(data, &mut pos, span.end)?;
    Ok(handler == u32::from_be_bytes(*b"pict"))
}

fn parse_pitm(data: &[u8], span: BoxSpan) -> Result<u32, HeifError> {
    let (version, _, mut pos) = read_fullbox_header(data, span)?;
    if version == 0 {
        Ok(u32::from(read_u16_be(data, &mut pos, span.end)?))
    } else {
        read_u32_be(data, &mut pos, span.end)
    }
}

fn validate_dinf(data: &[u8], span: BoxSpan) -> Result<usize, HeifError> {
    let mut entry_total = 0usize;
    for child in iter_child_boxes(data, span.data_start(), span.end)? {
        if &child.box_type != b"dref" {
            continue;
        }
        let (_, _, mut pos) = read_fullbox_header(data, child)?;
        let count = read_u32_be(data, &mut pos, child.end)? as usize;
        for _ in 0..count {
            let entry = read_box_header(data, pos, child.end)?;
            let (_, entry_flags, _) = read_fullbox_header(data, entry)?;
            if (entry_flags & 1) == 0 {
                return Err(HeifError::Refused(HeifRefusalReason::ExternalDataReference));
            }
            pos = entry.end;
            entry_total += 1;
        }
    }
    Ok(entry_total)
}

fn parse_iinf(data: &[u8], span: BoxSpan) -> Result<Vec<ParsedItemInfo>, HeifError> {
    let (version, _, mut pos) = read_fullbox_header(data, span)?;
    let count = if version == 0 {
        usize::from(read_u16_be(data, &mut pos, span.end)?)
    } else {
        read_u32_be(data, &mut pos, span.end)? as usize
    };
    let mut items = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let infe = read_box_header(data, pos, span.end)?;
        pos = infe.end;
        if &infe.box_type != b"infe" {
            continue;
        }
        let (infe_ver, _, mut cur) = read_fullbox_header(data, infe)?;
        let (item_id, protection_index, item_type) = match infe_ver {
            0 | 1 => {
                let id = u32::from(read_u16_be(data, &mut cur, infe.end)?);
                let prot = read_u16_be(data, &mut cur, infe.end)?;
                (id, prot, [0u8; 4])
            }
            2 => {
                let id = u32::from(read_u16_be(data, &mut cur, infe.end)?);
                let prot = read_u16_be(data, &mut cur, infe.end)?;
                let raw_type = read_u32_be(data, &mut cur, infe.end)?;
                (id, prot, raw_type.to_be_bytes())
            }
            3 => {
                let id = read_u32_be(data, &mut cur, infe.end)?;
                let prot = read_u16_be(data, &mut cur, infe.end)?;
                let raw_type = read_u32_be(data, &mut cur, infe.end)?;
                (id, prot, raw_type.to_be_bytes())
            }
            _ => return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure)),
        };
        items.push(ParsedItemInfo {
            item_id,
            protection_index,
            item_type,
        });
    }
    Ok(items)
}

fn parse_iref(data: &[u8], span: BoxSpan) -> Result<Vec<ParsedItemRef>, HeifError> {
    let (version, _, pos) = read_fullbox_header(data, span)?;
    let mut refs = Vec::new();
    for child in iter_child_boxes(data, pos, span.end)? {
        let mut cur = child.data_start();
        let from_item_id = if version == 0 {
            u32::from(read_u16_be(data, &mut cur, child.end)?)
        } else {
            read_u32_be(data, &mut cur, child.end)?
        };
        let ref_count = usize::from(read_u16_be(data, &mut cur, child.end)?);
        let mut to_item_ids = Vec::with_capacity(ref_count);
        for _ in 0..ref_count {
            let to_id = if version == 0 {
                u32::from(read_u16_be(data, &mut cur, child.end)?)
            } else {
                read_u32_be(data, &mut cur, child.end)?
            };
            to_item_ids.push(to_id);
        }
        refs.push(ParsedItemRef {
            ref_type: child.box_type,
            from_item_id,
            to_item_ids,
        });
    }
    Ok(refs)
}

fn parse_ipco(data: &[u8], span: BoxSpan) -> Result<Vec<IpcoProperty>, HeifError> {
    let children = iter_child_boxes(data, span.data_start(), span.end)?;
    let mut props = Vec::with_capacity(children.len());
    for (zero_idx, child) in children.into_iter().enumerate() {
        let index = u16::try_from(zero_idx + 1)
            .map_err(|_| HeifError::Refused(HeifRefusalReason::UnsupportedStructure))?;
        let angle_ccw = if &child.box_type == b"irot" {
            if child.end.saturating_sub(child.data_start()) != 1 {
                return Err(parse_err("invalid irot box payload length"));
            }
            Some(data[child.data_start()] & 0x03)
        } else {
            None
        };
        props.push(IpcoProperty {
            index,
            span: child,
            angle_ccw,
        });
    }
    Ok(props)
}

fn parse_ipma(data: &[u8], span: BoxSpan) -> Result<IpmaBox, HeifError> {
    let (version, flags, mut pos) = read_fullbox_header(data, span)?;
    let entry_count = read_u32_be(data, &mut pos, span.end)? as usize;
    let large_idx = (flags & 1) != 0;
    let mut entries = Vec::with_capacity(entry_count.min(4096));
    for _ in 0..entry_count {
        let item_id = if version < 1 {
            u32::from(read_u16_be(data, &mut pos, span.end)?)
        } else {
            read_u32_be(data, &mut pos, span.end)?
        };
        let assoc_count = usize::from(read_u8(data, &mut pos, span.end)?);
        let mut associations = Vec::with_capacity(assoc_count);
        for _ in 0..assoc_count {
            let (essential, property_index) = if large_idx {
                let raw = read_u16_be(data, &mut pos, span.end)?;
                ((raw & 0x8000) != 0, raw & 0x7FFF)
            } else {
                let raw = read_u8(data, &mut pos, span.end)?;
                ((raw & 0x80) != 0, u16::from(raw & 0x7F))
            };
            associations.push(IpmaAssoc {
                essential,
                property_index,
            });
        }
        entries.push(IpmaEntry {
            item_id,
            associations,
        });
    }
    Ok(IpmaBox {
        span,
        version,
        flags,
        entries,
    })
}

fn parse_iloc(data: &[u8], span: BoxSpan, dref_entries: usize) -> Result<IlocBox, HeifError> {
    let (version, flags, mut pos) = read_fullbox_header(data, span)?;
    if version > 2 {
        return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
    }
    let sizes0 = read_u8(data, &mut pos, span.end)?;
    let sizes1 = read_u8(data, &mut pos, span.end)?;
    let offset_size = sizes0 >> 4;
    let length_size = sizes0 & 0x0F;
    let base_offset_size = sizes1 >> 4;
    let index_size = if version == 1 || version == 2 {
        sizes1 & 0x0F
    } else {
        0
    };
    let item_count = if version < 2 {
        usize::from(read_u16_be(data, &mut pos, span.end)?)
    } else {
        read_u32_be(data, &mut pos, span.end)? as usize
    };
    let mut items = Vec::with_capacity(item_count.min(4096));
    for _ in 0..item_count {
        let item_id = if version < 2 {
            u32::from(read_u16_be(data, &mut pos, span.end)?)
        } else {
            read_u32_be(data, &mut pos, span.end)?
        };
        let construction_method = if version == 1 || version == 2 {
            let raw = read_u16_be(data, &mut pos, span.end)?;
            let method = (raw & 0x000F) as u8;
            if method > 2 {
                return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
            }
            method
        } else {
            0
        };
        let data_reference_index = read_u16_be(data, &mut pos, span.end)?;
        if data_reference_index != 0 && usize::from(data_reference_index) > dref_entries {
            return Err(HeifError::Refused(HeifRefusalReason::ExternalDataReference));
        }
        let base_offset = read_uint_be(data, &mut pos, span.end, base_offset_size)?;
        let extent_count = usize::from(read_u16_be(data, &mut pos, span.end)?);
        let mut extents = Vec::with_capacity(extent_count);
        for _ in 0..extent_count {
            let extent_index = if (version == 1 || version == 2) && index_size > 0 {
                read_uint_be(data, &mut pos, span.end, index_size)?
            } else {
                0
            };
            let extent_offset = read_uint_be(data, &mut pos, span.end, offset_size)?;
            let extent_length = read_uint_be(data, &mut pos, span.end, length_size)?;
            extents.push(IlocExtent {
                extent_index,
                extent_offset,
                extent_length,
            });
        }
        items.push(IlocItem {
            item_id,
            construction_method,
            data_reference_index,
            base_offset,
            extents,
        });
    }
    Ok(IlocBox {
        span,
        version,
        flags,
        offset_size,
        length_size,
        base_offset_size,
        index_size,
        items,
    })
}

fn shift_span(span: BoxSpan, offset: usize) -> Result<BoxSpan, HeifError> {
    let start = span
        .start
        .checked_add(offset)
        .ok_or_else(|| parse_err("box span start overflow"))?;
    let end = span
        .end
        .checked_add(offset)
        .ok_or_else(|| parse_err("box span end overflow"))?;
    Ok(BoxSpan {
        start,
        header_len: span.header_len,
        end,
        box_type: span.box_type,
    })
}

fn parse_meta_box(
    meta_bytes: &[u8],
    meta_header_len: usize,
    file_offset: usize,
) -> Result<ParsedHeif, HeifError> {
    let local_meta = BoxSpan {
        start: 0,
        header_len: meta_header_len,
        end: meta_bytes.len(),
        box_type: *b"meta",
    };
    let (_, _, meta_children_start) = read_fullbox_header(meta_bytes, local_meta)?;
    let meta_children = iter_child_boxes(meta_bytes, meta_children_start, local_meta.end)?;

    let mut is_pict = false;
    let mut primary_item_id = None;
    let mut dref_entries = 0usize;
    let mut items = Vec::new();
    let mut refs = Vec::new();
    let mut iprp_span = None;
    let mut iloc_span = None;
    let mut idat_span = None;

    for child in meta_children {
        match &child.box_type {
            b"hdlr" => is_pict = parse_hdlr_is_pict(meta_bytes, child)?,
            b"pitm" => primary_item_id = Some(parse_pitm(meta_bytes, child)?),
            b"dinf" => dref_entries = validate_dinf(meta_bytes, child)?,
            b"iinf" => items = parse_iinf(meta_bytes, child)?,
            b"iref" => refs = parse_iref(meta_bytes, child)?,
            b"iprp" => iprp_span = Some(child),
            b"iloc" => iloc_span = Some(child),
            b"idat" => idat_span = Some(child),
            _ => {}
        }
    }
    if !is_pict {
        return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
    }
    let primary_id = primary_item_id.ok_or_else(|| parse_err("missing pitm box"))?;
    let iprp = iprp_span.ok_or_else(|| parse_err("missing iprp box"))?;
    let iloc_box_span = iloc_span.ok_or_else(|| parse_err("missing iloc box"))?;
    let mut iloc = parse_iloc(meta_bytes, iloc_box_span, dref_entries)?;

    let mut ipco_span = None;
    let mut properties = Vec::new();
    let mut ipma_boxes = Vec::new();
    for child in iter_child_boxes(meta_bytes, iprp.data_start(), iprp.end)? {
        match &child.box_type {
            b"ipco" => {
                ipco_span = Some(child);
                properties = parse_ipco(meta_bytes, child)?;
            }
            b"ipma" => ipma_boxes.push(parse_ipma(meta_bytes, child)?),
            _ => {}
        }
    }
    let ipco = ipco_span.ok_or_else(|| parse_err("missing ipco box"))?;
    if file_offset != 0 {
        iloc.span = shift_span(iloc.span, file_offset)?;
        for prop in &mut properties {
            prop.span = shift_span(prop.span, file_offset)?;
        }
        for ipma in &mut ipma_boxes {
            ipma.span = shift_span(ipma.span, file_offset)?;
        }
    }
    Ok(ParsedHeif {
        meta_span: shift_span(local_meta, file_offset)?,
        iprp_span: shift_span(iprp, file_offset)?,
        ipco_span: shift_span(ipco, file_offset)?,
        idat_span: idat_span.map(|s| shift_span(s, file_offset)).transpose()?,
        primary_item_id: primary_id,
        items,
        refs,
        properties,
        ipma_boxes,
        iloc,
    })
}

pub(super) fn parse_heif_container(data: &[u8]) -> Result<ParsedHeif, HeifError> {
    let top_boxes = iter_child_boxes(data, 0, data.len())?;
    let mut ftyp_span = None;
    let mut meta_span = None;
    for top in top_boxes {
        match &top.box_type {
            b"ftyp" => ftyp_span = Some(top),
            b"moov" => return Err(HeifError::Refused(HeifRefusalReason::HasMovieTrack)),
            b"meta" => meta_span = Some(top),
            _ => {}
        }
    }
    let ftyp = ftyp_span.ok_or_else(|| parse_err("missing ftyp box"))?;
    validate_heif_ftyp_payload(&data[ftyp.data_start()..ftyp.end])?;
    let meta = meta_span.ok_or_else(|| parse_err("missing meta box"))?;
    parse_meta_box(&data[meta.start..meta.end], meta.header_len, meta.start)
}

#[derive(Clone, Copy)]
struct TopBoxBounds {
    start: u64,
    header_len: u64,
    end: u64,
    box_type: [u8; 4],
}

fn read_top_box_header(
    file: &mut File,
    start: u64,
    file_len: u64,
) -> Result<TopBoxBounds, HeifError> {
    if start.saturating_add(8) > file_len {
        return Err(parse_err("truncated box header"));
    }
    file.seek(SeekFrom::Start(start))?;
    let mut hdr = [0u8; 8];
    file.read_exact(&mut hdr)?;
    let raw_size = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let box_type = [hdr[4], hdr[5], hdr[6], hdr[7]];
    let mut header_len = 8u64;
    let end = match raw_size {
        0 => file_len,
        1 => {
            if start.saturating_add(16) > file_len {
                return Err(parse_err("truncated 64-bit box header"));
            }
            let mut large_buf = [0u8; 8];
            file.read_exact(&mut large_buf)?;
            header_len = 16;
            start
                .checked_add(u64::from_be_bytes(large_buf))
                .ok_or_else(|| parse_err("box end overflow"))?
        }
        n => start
            .checked_add(u64::from(n))
            .ok_or_else(|| parse_err("box end overflow"))?,
    };
    if &box_type == b"uuid" {
        header_len = header_len
            .checked_add(16)
            .ok_or_else(|| parse_err("box header overflow"))?;
    }
    if end > file_len || end < start.saturating_add(header_len) {
        return Err(parse_err("invalid ISO BMFF box bounds"));
    }
    Ok(TopBoxBounds {
        start,
        header_len,
        end,
        box_type,
    })
}

pub(super) fn parse_heif_file(path: &Path) -> Result<ParsedHeif, HeifError> {
    let mut file = File::open(to_fs_path(path))?;
    let file_len = file.metadata()?.len();
    let mut pos = 0u64;
    let mut seen_boxes = 0usize;
    let mut ftyp_payload: Option<Vec<u8>> = None;
    let mut found_meta: Option<(Vec<u8>, usize, usize)> = None;

    while pos < file_len {
        seen_boxes += 1;
        if seen_boxes > MAX_TOP_LEVEL_BOXES {
            return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
        }
        let bounds = read_top_box_header(&mut file, pos, file_len)?;
        match &bounds.box_type {
            b"moov" => return Err(HeifError::Refused(HeifRefusalReason::HasMovieTrack)),
            b"ftyp" => {
                let payload_len = bounds.end.saturating_sub(bounds.start + bounds.header_len);
                if payload_len > MAX_INSPECT_FTYP_BYTES {
                    return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
                }
                let len = usize::try_from(payload_len)
                    .map_err(|_| parse_err("ftyp size exceeds memory"))?;
                let mut buf = vec![0u8; len];
                file.read_exact(&mut buf)?;
                ftyp_payload = Some(buf);
            }
            b"meta" => {
                let box_len = bounds.end.saturating_sub(bounds.start);
                if box_len > MAX_INSPECT_META_BYTES {
                    return Err(HeifError::Refused(HeifRefusalReason::UnsupportedStructure));
                }
                let file_off = usize::try_from(bounds.start)
                    .map_err(|_| parse_err("meta offset exceeds memory"))?;
                let hdr_len = usize::try_from(bounds.header_len)
                    .map_err(|_| parse_err("meta header exceeds memory"))?;
                let len =
                    usize::try_from(box_len).map_err(|_| parse_err("meta size exceeds memory"))?;
                file.seek(SeekFrom::Start(bounds.start))?;
                let mut buf = vec![0u8; len];
                file.read_exact(&mut buf)?;
                found_meta = Some((buf, hdr_len, file_off));
            }
            _ => {}
        }
        pos = bounds.end;
    }

    let ftyp = ftyp_payload.ok_or_else(|| parse_err("missing ftyp box"))?;
    validate_heif_ftyp_payload(&ftyp)?;
    let (meta_bytes, meta_hdr_len, meta_file_off) =
        found_meta.ok_or_else(|| parse_err("missing meta box"))?;
    parse_meta_box(&meta_bytes, meta_hdr_len, meta_file_off)
}
