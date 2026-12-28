//! Binary `Classic` and `BigTIFF` header/IFD parser and tag encoding helpers.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use super::{
    TAG_JPEG_INTERCHANGE_FORMAT, TAG_JPEG_INTERCHANGE_FORMAT_LEN, TAG_ORIENTATION,
    TAG_STRIP_BYTE_COUNTS, TAG_STRIP_OFFSETS, TAG_TILE_BYTE_COUNTS, TAG_TILE_OFFSETS,
    TIFF_BIG_MAGIC, TIFF_CLASSIC_MAGIC, TIFF_TYPE_LONG, TIFF_TYPE_LONG8, TIFF_TYPE_SHORT,
    TiffWriteError, io_err,
};

const MAX_TIFF_PAGES: usize = 4096;
const MAX_IFD_ENTRIES: usize = 4096;
const MAX_OUT_OF_LINE_TAG_BYTES: u64 = 64 * 1024 * 1024;

const TIFF_TYPE_IFD: u16 = 13;
const TIFF_TYPE_IFD8: u16 = 18;

const TAG_FREE_OFFSETS: u16 = 288;
const TAG_FREE_BYTE_COUNTS: u16 = 289;
const TAG_SUB_IFDS: u16 = 330;
const TAG_GLOBAL_PARAMS_IFD: u16 = 400;
const TAG_EXIF_IFD: u16 = 34_665;
const TAG_GPS_INFO_IFD: u16 = 34_853;
const TAG_INTEROP_IFD: u16 = 40_965;

const fn tiff_type_size(field_type: u16) -> Option<u64> {
    match field_type {
        1 | 2 | 6 | 7 => Some(1),
        3 | 8 => Some(2),
        4 | 9 | 11 | 13 => Some(4),
        5 | 10 | 12 | 16..=18 => Some(8),
        _ => None,
    }
}

const fn read_u16_endian(bytes: [u8; 2], little_endian: bool) -> u16 {
    if little_endian {
        u16::from_le_bytes(bytes)
    } else {
        u16::from_be_bytes(bytes)
    }
}

const fn read_u32_endian(bytes: [u8; 4], little_endian: bool) -> u32 {
    if little_endian {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    }
}

const fn read_u64_endian(bytes: [u8; 8], little_endian: bool) -> u64 {
    if little_endian {
        u64::from_le_bytes(bytes)
    } else {
        u64::from_be_bytes(bytes)
    }
}

pub(super) const fn write_u16_endian(val: u16, little_endian: bool) -> [u8; 2] {
    if little_endian {
        val.to_le_bytes()
    } else {
        val.to_be_bytes()
    }
}

pub(super) const fn write_u32_endian(val: u32, little_endian: bool) -> [u8; 4] {
    if little_endian {
        val.to_le_bytes()
    } else {
        val.to_be_bytes()
    }
}

pub(super) const fn write_u64_endian(val: u64, little_endian: bool) -> [u8; 8] {
    if little_endian {
        val.to_le_bytes()
    } else {
        val.to_be_bytes()
    }
}

#[derive(Debug, Clone)]
pub(super) struct ParsedTag {
    pub(super) tag_id: u16,
    field_type: u16,
    count: u64,
    val_file_offset: u64,
    inline_slot: [u8; 8],
    inline_cap: usize,
}

impl ParsedTag {
    fn total_bytes(&self) -> Option<u64> {
        let elem = tiff_type_size(self.field_type)?;
        self.count.checked_mul(elem)
    }

    fn is_inline(&self) -> bool {
        self.total_bytes()
            .is_some_and(|total| total <= self.inline_cap as u64)
    }

    fn out_of_line_offset(&self, little_endian: bool) -> u64 {
        if self.inline_cap == 8 {
            read_u64_endian(self.inline_slot, little_endian)
        } else {
            u64::from(read_u32_endian(
                [
                    self.inline_slot[0],
                    self.inline_slot[1],
                    self.inline_slot[2],
                    self.inline_slot[3],
                ],
                little_endian,
            ))
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct ParsedIfd {
    pub(super) entries: Vec<ParsedTag>,
}

#[derive(Debug)]
pub(super) struct ParsedTiffFile {
    pub(super) little_endian: bool,
    pub(super) is_bigtiff: bool,
    pub(super) file_len: u64,
    pub(super) ifds: Vec<ParsedIfd>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct OrientationSlot {
    pub(super) file_offset: u64,
    pub(super) field_type: u16,
    pub(super) current_code: u16,
}

#[derive(Debug, Clone)]
pub(super) enum TagPayload {
    Owned(Vec<u8>),
    SourceSlice { offset: u64, len: u64 },
}

#[derive(Debug, Clone)]
pub(super) struct OutTag {
    pub(super) tag_id: u16,
    pub(super) field_type: u16,
    pub(super) count: u64,
    pub(super) payload: TagPayload,
}

impl OutTag {
    pub(super) fn scalar_short(tag_id: u16, val: u16, little_endian: bool) -> Self {
        Self {
            tag_id,
            field_type: TIFF_TYPE_SHORT,
            count: 1,
            payload: TagPayload::Owned(write_u16_endian(val, little_endian).to_vec()),
        }
    }

    pub(super) fn scalar_long(tag_id: u16, val: u32, little_endian: bool) -> Self {
        Self {
            tag_id,
            field_type: TIFF_TYPE_LONG,
            count: 1,
            payload: TagPayload::Owned(write_u32_endian(val, little_endian).to_vec()),
        }
    }

    pub(super) fn shorts(tag_id: u16, vals: &[u16], little_endian: bool) -> Self {
        let mut bytes = Vec::with_capacity(vals.len() * 2);
        for &v in vals {
            bytes.extend_from_slice(&write_u16_endian(v, little_endian));
        }
        Self {
            tag_id,
            field_type: TIFF_TYPE_SHORT,
            count: vals.len() as u64,
            payload: TagPayload::Owned(bytes),
        }
    }

    pub(super) fn offsets_or_counts(
        tag_id: u16,
        vals: &[u64],
        little_endian: bool,
        is_bigtiff: bool,
    ) -> Result<Self, TiffWriteError> {
        if is_bigtiff {
            let mut bytes = Vec::with_capacity(vals.len() * 8);
            for &v in vals {
                bytes.extend_from_slice(&write_u64_endian(v, little_endian));
            }
            return Ok(Self {
                tag_id,
                field_type: TIFF_TYPE_LONG8,
                count: vals.len() as u64,
                payload: TagPayload::Owned(bytes),
            });
        }
        let mut bytes = Vec::with_capacity(vals.len() * 4);
        for &v in vals {
            let narrowed = u32::try_from(v).map_err(|_| {
                TiffWriteError::IoFailed("Classic TIFF offset overflow".to_string())
            })?;
            bytes.extend_from_slice(&write_u32_endian(narrowed, little_endian));
        }
        Ok(Self {
            tag_id,
            field_type: TIFF_TYPE_LONG,
            count: vals.len() as u64,
            payload: TagPayload::Owned(bytes),
        })
    }

    pub(super) fn byte_len(&self) -> u64 {
        match &self.payload {
            TagPayload::Owned(buf) => buf.len() as u64,
            TagPayload::SourceSlice { len, .. } => *len,
        }
    }
}

fn parse_classic_ifd(
    file: &mut File,
    ifd_pos: u64,
    little_endian: bool,
) -> Result<(ParsedIfd, u64), TiffWriteError> {
    file.seek(SeekFrom::Start(ifd_pos)).map_err(io_err)?;
    let mut count_buf = [0u8; 2];
    file.read_exact(&mut count_buf).map_err(io_err)?;
    let entry_count = usize::from(read_u16_endian(count_buf, little_endian));
    if entry_count == 0 || entry_count > MAX_IFD_ENTRIES {
        return Err(TiffWriteError::ParseFailed(
            "Classic TIFF IFD entry count out of bounds".to_string(),
        ));
    }
    let mut raw_entries = vec![0u8; entry_count * 12];
    file.read_exact(&mut raw_entries).map_err(io_err)?;
    let mut next_buf = [0u8; 4];
    file.read_exact(&mut next_buf).map_err(io_err)?;
    let next_pos = u64::from(read_u32_endian(next_buf, little_endian));

    let mut entries = Vec::with_capacity(entry_count);
    for (idx, chunk) in raw_entries.as_chunks::<12>().0.iter().enumerate() {
        let mut inline_slot = [0u8; 8];
        inline_slot[0..4].copy_from_slice(&chunk[8..12]);
        entries.push(ParsedTag {
            tag_id: read_u16_endian([chunk[0], chunk[1]], little_endian),
            field_type: read_u16_endian([chunk[2], chunk[3]], little_endian),
            count: u64::from(read_u32_endian(
                [chunk[4], chunk[5], chunk[6], chunk[7]],
                little_endian,
            )),
            val_file_offset: ifd_pos + 2 + (idx as u64) * 12 + 8,
            inline_slot,
            inline_cap: 4,
        });
    }
    Ok((ParsedIfd { entries }, next_pos))
}

fn parse_bigtiff_ifd(
    file: &mut File,
    ifd_pos: u64,
    little_endian: bool,
) -> Result<(ParsedIfd, u64), TiffWriteError> {
    file.seek(SeekFrom::Start(ifd_pos)).map_err(io_err)?;
    let mut count_buf = [0u8; 8];
    file.read_exact(&mut count_buf).map_err(io_err)?;
    let raw_count = read_u64_endian(count_buf, little_endian);
    let entry_count = usize::try_from(raw_count)
        .ok()
        .filter(|&c| c > 0 && c <= MAX_IFD_ENTRIES)
        .ok_or_else(|| {
            TiffWriteError::ParseFailed("BigTIFF IFD entry count out of bounds".to_string())
        })?;
    let mut raw_entries = vec![0u8; entry_count * 20];
    file.read_exact(&mut raw_entries).map_err(io_err)?;
    let mut next_buf = [0u8; 8];
    file.read_exact(&mut next_buf).map_err(io_err)?;
    let next_pos = read_u64_endian(next_buf, little_endian);

    let mut entries = Vec::with_capacity(entry_count);
    for (idx, chunk) in raw_entries.as_chunks::<20>().0.iter().enumerate() {
        let mut inline_slot = [0u8; 8];
        inline_slot.copy_from_slice(&chunk[12..20]);
        entries.push(ParsedTag {
            tag_id: read_u16_endian([chunk[0], chunk[1]], little_endian),
            field_type: read_u16_endian([chunk[2], chunk[3]], little_endian),
            count: read_u64_endian(
                [
                    chunk[4], chunk[5], chunk[6], chunk[7], chunk[8], chunk[9], chunk[10],
                    chunk[11],
                ],
                little_endian,
            ),
            val_file_offset: ifd_pos + 8 + (idx as u64) * 20 + 12,
            inline_slot,
            inline_cap: 8,
        });
    }
    Ok((ParsedIfd { entries }, next_pos))
}

pub(super) fn parse_tiff_file(file: &mut File) -> Result<ParsedTiffFile, TiffWriteError> {
    let file_len = file.metadata().map_err(io_err)?.len();
    file.seek(SeekFrom::Start(0)).map_err(io_err)?;
    let mut hdr = [0u8; 4];
    file.read_exact(&mut hdr).map_err(io_err)?;
    let little_endian = match &hdr[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => {
            return Err(TiffWriteError::ParseFailed(
                "invalid TIFF byte order header".to_string(),
            ));
        }
    };
    let (is_bigtiff, mut ifd_pos) = match read_u16_endian([hdr[2], hdr[3]], little_endian) {
        TIFF_CLASSIC_MAGIC => {
            let mut first = [0u8; 4];
            file.read_exact(&mut first).map_err(io_err)?;
            (false, u64::from(read_u32_endian(first, little_endian)))
        }
        TIFF_BIG_MAGIC => {
            let mut extra = [0u8; 12];
            file.read_exact(&mut extra).map_err(io_err)?;
            let offset_size = read_u16_endian([extra[0], extra[1]], little_endian);
            let reserved = read_u16_endian([extra[2], extra[3]], little_endian);
            if offset_size != 8 || reserved != 0 {
                return Err(TiffWriteError::ParseFailed(
                    "unsupported BigTIFF header parameters".to_string(),
                ));
            }
            let first = read_u64_endian(
                [
                    extra[4], extra[5], extra[6], extra[7], extra[8], extra[9], extra[10],
                    extra[11],
                ],
                little_endian,
            );
            (true, first)
        }
        _ => {
            return Err(TiffWriteError::ParseFailed(
                "unsupported TIFF magic".to_string(),
            ));
        }
    };

    let mut ifds = Vec::new();
    let mut visited = HashSet::new();
    while ifd_pos != 0 && ifds.len() < MAX_TIFF_PAGES && visited.insert(ifd_pos) {
        if ifd_pos >= file_len {
            if ifds.is_empty() {
                return Err(TiffWriteError::ParseFailed(
                    "TIFF IFD offset past end of file".to_string(),
                ));
            }
            break;
        }
        let parsed = if is_bigtiff {
            parse_bigtiff_ifd(file, ifd_pos, little_endian)
        } else {
            parse_classic_ifd(file, ifd_pos, little_endian)
        };
        match parsed {
            Ok((ifd, next_pos)) => {
                ifds.push(ifd);
                ifd_pos = next_pos;
            }
            Err(err) if ifds.is_empty() => return Err(err),
            Err(_) => break,
        }
    }
    if ifds.is_empty() {
        return Err(TiffWriteError::ParseFailed(
            "TIFF contains zero IFDs".to_string(),
        ));
    }
    Ok(ParsedTiffFile {
        little_endian,
        is_bigtiff,
        file_len,
        ifds,
    })
}

pub(super) fn find_inline_orientation_slot(
    ifd: &ParsedIfd,
    little_endian: bool,
) -> Option<OrientationSlot> {
    let mut found: Option<OrientationSlot> = None;
    for entry in &ifd.entries {
        if entry.tag_id != TAG_ORIENTATION {
            continue;
        }
        if found.is_some() || entry.count != 1 {
            return None;
        }
        let code = match entry.field_type {
            TIFF_TYPE_SHORT => {
                read_u16_endian([entry.inline_slot[0], entry.inline_slot[1]], little_endian)
            }
            TIFF_TYPE_LONG => u16::try_from(read_u32_endian(
                [
                    entry.inline_slot[0],
                    entry.inline_slot[1],
                    entry.inline_slot[2],
                    entry.inline_slot[3],
                ],
                little_endian,
            ))
            .ok()?,
            TIFF_TYPE_LONG8 if entry.inline_cap == 8 => {
                u16::try_from(read_u64_endian(entry.inline_slot, little_endian)).ok()?
            }
            _ => return None,
        };
        if !(1..=8).contains(&code) {
            return None;
        }
        found = Some(OrientationSlot {
            file_offset: entry.val_file_offset,
            field_type: entry.field_type,
            current_code: code,
        });
    }
    found
}

pub(super) fn read_tag_u64_vec(
    file: &mut File,
    entry: &ParsedTag,
    little_endian: bool,
    file_len: u64,
) -> Result<Vec<u64>, TiffWriteError> {
    let elem_size = match entry.field_type {
        TIFF_TYPE_SHORT => 2usize,
        TIFF_TYPE_LONG => 4usize,
        TIFF_TYPE_LONG8 => 8usize,
        _ => {
            return Err(TiffWriteError::ParseFailed(format!(
                "unsupported integer array type {} for tag {}",
                entry.field_type, entry.tag_id
            )));
        }
    };
    let count = usize::try_from(entry.count)
        .map_err(|_| TiffWriteError::ParseFailed("TIFF tag count overflow".to_string()))?;
    let byte_len = (count as u64)
        .checked_mul(elem_size as u64)
        .ok_or_else(|| TiffWriteError::ParseFailed("TIFF tag byte length overflow".to_string()))?;
    if byte_len > MAX_OUT_OF_LINE_TAG_BYTES {
        return Err(TiffWriteError::ParseFailed(
            "TIFF offset/count array exceeds limit".to_string(),
        ));
    }
    let raw = if entry.is_inline() {
        entry.inline_slot[..byte_len as usize].to_vec()
    } else {
        let off = entry.out_of_line_offset(little_endian);
        if off.checked_add(byte_len).is_none_or(|end| end > file_len) {
            return Err(TiffWriteError::ParseFailed(format!(
                "TIFF tag {} out-of-line data out of bounds",
                entry.tag_id
            )));
        }
        file.seek(SeekFrom::Start(off)).map_err(io_err)?;
        let mut buf = vec![0u8; byte_len as usize];
        file.read_exact(&mut buf).map_err(io_err)?;
        buf
    };
    let mut out = Vec::with_capacity(count);
    match elem_size {
        2 => {
            for pair in raw.as_chunks::<2>().0 {
                out.push(u64::from(read_u16_endian(*pair, little_endian)));
            }
        }
        4 => {
            for quad in raw.as_chunks::<4>().0 {
                out.push(u64::from(read_u32_endian(*quad, little_endian)));
            }
        }
        8 => {
            for oct in raw.as_chunks::<8>().0 {
                out.push(read_u64_endian(*oct, little_endian));
            }
        }
        _ => unreachable!(),
    }
    Ok(out)
}

pub(super) const fn is_dropped_pointer_tag(entry: &ParsedTag) -> bool {
    matches!(
        entry.tag_id,
        TAG_FREE_OFFSETS
            | TAG_FREE_BYTE_COUNTS
            | TAG_SUB_IFDS
            | TAG_GLOBAL_PARAMS_IFD
            | TAG_EXIF_IFD
            | TAG_GPS_INFO_IFD
            | TAG_INTEROP_IFD
    ) || matches!(entry.field_type, TIFF_TYPE_IFD | TIFF_TYPE_IFD8)
}

pub(super) const fn is_chunk_or_jpeg_tag(tag_id: u16) -> bool {
    matches!(
        tag_id,
        TAG_STRIP_OFFSETS
            | TAG_STRIP_BYTE_COUNTS
            | TAG_TILE_OFFSETS
            | TAG_TILE_BYTE_COUNTS
            | TAG_JPEG_INTERCHANGE_FORMAT
            | TAG_JPEG_INTERCHANGE_FORMAT_LEN
    )
}

pub(super) fn convert_generic_tag(
    entry: &ParsedTag,
    little_endian: bool,
    file_len: u64,
) -> Option<OutTag> {
    let total_bytes = entry.total_bytes()?;
    if total_bytes > MAX_OUT_OF_LINE_TAG_BYTES {
        return None;
    }
    if entry.is_inline() {
        return Some(OutTag {
            tag_id: entry.tag_id,
            field_type: entry.field_type,
            count: entry.count,
            payload: TagPayload::Owned(entry.inline_slot[..total_bytes as usize].to_vec()),
        });
    }
    let off = entry.out_of_line_offset(little_endian);
    if off
        .checked_add(total_bytes)
        .is_none_or(|end| end > file_len)
    {
        return None;
    }
    Some(OutTag {
        tag_id: entry.tag_id,
        field_type: entry.field_type,
        count: entry.count,
        payload: TagPayload::SourceSlice {
            offset: off,
            len: total_bytes,
        },
    })
}
