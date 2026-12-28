//! Multi-page and single-page `TIFF` writer supporting `Classic` and `BigTIFF`
//! (little- and big-endian):
//! - lossless `EXIF` `Orientation` rotation (fast-path inline patch + slow-path raw-copy rebuild),
//! - single-page `RGBA` replacement (`Deflate` + `Predictor = 2`) with raw-copy of untouched pages,
//! - single-page deletion with raw-copy of remaining pages,
//! - automatic `Classic -> BigTIFF` upgrade, `index_tiff_document` verification, and cooperative cancel.

use std::collections::HashSet;
use std::error::Error;
use std::fmt;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use flate2::Compression;
use flate2::write::ZlibEncoder;

use crate::fs_ops::{commit_temp_file, next_temp_path, to_fs_path};
use crate::tiff_io::{TiffRgbaPage, index_tiff_document};

const MAX_TIFF_PAGES: usize = 4096;
const MAX_IFD_ENTRIES: usize = 4096;
const MAX_OUT_OF_LINE_TAG_BYTES: u64 = 64 * 1024 * 1024;
const COPY_BUF_LEN: usize = 256 * 1024;
const STRIP_TARGET_BYTES: usize = 256 * 1024;
const CLASSIC_TIFF_SIZE_LIMIT: u64 = 4_000_000_000;

const TIFF_CLASSIC_MAGIC: u16 = 42;
const TIFF_BIG_MAGIC: u16 = 43;

const TIFF_TYPE_SHORT: u16 = 3;
const TIFF_TYPE_LONG: u16 = 4;
const TIFF_TYPE_IFD: u16 = 13;
const TIFF_TYPE_LONG8: u16 = 16;
const TIFF_TYPE_IFD8: u16 = 18;

const TAG_IMAGE_WIDTH: u16 = 256;
const TAG_IMAGE_LENGTH: u16 = 257;
const TAG_BITS_PER_SAMPLE: u16 = 258;
const TAG_COMPRESSION: u16 = 259;
const TAG_PHOTOMETRIC: u16 = 262;
const TAG_STRIP_OFFSETS: u16 = 273;
const TAG_ORIENTATION: u16 = 274;
const TAG_SAMPLES_PER_PIXEL: u16 = 277;
const TAG_ROWS_PER_STRIP: u16 = 278;
const TAG_STRIP_BYTE_COUNTS: u16 = 279;
const TAG_X_RESOLUTION: u16 = 282;
const TAG_Y_RESOLUTION: u16 = 283;
const TAG_PLANAR_CONFIG: u16 = 284;
const TAG_FREE_OFFSETS: u16 = 288;
const TAG_FREE_BYTE_COUNTS: u16 = 289;
const TAG_RESOLUTION_UNIT: u16 = 296;
const TAG_PREDICTOR: u16 = 317;
const TAG_TILE_OFFSETS: u16 = 324;
const TAG_TILE_BYTE_COUNTS: u16 = 325;
const TAG_SUB_IFDS: u16 = 330;
const TAG_EXTRA_SAMPLES: u16 = 338;
const TAG_GLOBAL_PARAMS_IFD: u16 = 400;
const TAG_JPEG_INTERCHANGE_FORMAT: u16 = 513;
const TAG_JPEG_INTERCHANGE_FORMAT_LEN: u16 = 514;
const TAG_EXIF_IFD: u16 = 34_665;
const TAG_GPS_INFO_IFD: u16 = 34_853;
const TAG_INTEROP_IFD: u16 = 40_965;

const COMPRESSION_ADOBE_DEFLATE: u16 = 8;
const PHOTOMETRIC_RGB: u16 = 2;
const PLANAR_CHUNKY: u16 = 1;
const PREDICTOR_HORIZONTAL: u16 = 2;
const EXTRA_SAMPLES_UNASSOC_ALPHA: u16 = 2;

pub type BackupCallback<'a> = &'a mut dyn FnMut(&Path) -> Result<bool, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffWriteOutcome {
    pub bytes_written: u64,
    pub page_count: usize,
    pub is_bigtiff: bool,
    pub backed_up_original: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TiffWriteError {
    Cancelled,
    PageOutOfBounds {
        page_index: usize,
        page_count: usize,
    },
    CannotDeleteLastPage,
    InvalidFrame(String),
    ParseFailed(String),
    VerifyFailed(String),
    BackupFailed(String),
    IoFailed(String),
}

impl fmt::Display for TiffWriteError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(formatter, "TIFF write cancelled"),
            Self::PageOutOfBounds {
                page_index,
                page_count,
            } => write!(
                formatter,
                "TIFF page index {page_index} out of bounds ({page_count})"
            ),
            Self::CannotDeleteLastPage => {
                write!(formatter, "cannot delete the only page of a TIFF file")
            }
            Self::InvalidFrame(msg) => write!(formatter, "invalid TIFF RGBA frame: {msg}"),
            Self::ParseFailed(msg) => write!(formatter, "failed to parse TIFF structure: {msg}"),
            Self::VerifyFailed(msg) => write!(formatter, "TIFF verification failed: {msg}"),
            Self::BackupFailed(msg) => write!(formatter, "failed to back up original TIFF: {msg}"),
            Self::IoFailed(msg) => write!(formatter, "TIFF I/O error: {msg}"),
        }
    }
}

impl Error for TiffWriteError {}

impl From<std::io::Error> for TiffWriteError {
    fn from(err: std::io::Error) -> Self {
        Self::IoFailed(err.to_string())
    }
}

/// Composes an `EXIF` `Orientation` code (`1..=8`) with `quarter_turns_cw` clockwise 90-degree turns.
#[must_use]
pub const fn compose_exif_orientation(current: u16, quarter_turns_cw: u8) -> u16 {
    let mut code = if matches!(current, 1..=8) { current } else { 1 };
    let mut turns = quarter_turns_cw % 4;
    while turns > 0 {
        code = match code {
            1 => 6,
            6 => 3,
            3 => 8,
            2 => 7,
            7 => 4,
            4 => 5,
            5 => 2,
            _ => 1,
        };
        turns -= 1;
    }
    code
}

fn io_err(err: std::io::Error) -> TiffWriteError {
    TiffWriteError::from(err)
}

fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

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

const fn write_u16_endian(val: u16, little_endian: bool) -> [u8; 2] {
    if little_endian {
        val.to_le_bytes()
    } else {
        val.to_be_bytes()
    }
}

const fn write_u32_endian(val: u32, little_endian: bool) -> [u8; 4] {
    if little_endian {
        val.to_le_bytes()
    } else {
        val.to_be_bytes()
    }
}

const fn write_u64_endian(val: u64, little_endian: bool) -> [u8; 8] {
    if little_endian {
        val.to_le_bytes()
    } else {
        val.to_be_bytes()
    }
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

struct CountingWriter<W> {
    inner: W,
    pos: u64,
}

impl<W: Write> CountingWriter<W> {
    fn new(inner: W) -> Self {
        Self { inner, pos: 0 }
    }

    fn write_bytes(&mut self, data: &[u8]) -> Result<(), TiffWriteError> {
        self.inner.write_all(data).map_err(io_err)?;
        self.pos = self.pos.saturating_add(data.len() as u64);
        Ok(())
    }

    fn align_even(&mut self) -> Result<(), TiffWriteError> {
        if !self.pos.is_multiple_of(2) {
            self.write_bytes(&[0u8])?;
        }
        Ok(())
    }

    fn into_inner(mut self) -> Result<W, TiffWriteError> {
        self.inner.flush().map_err(io_err)?;
        Ok(self.inner)
    }
}

struct ProgressReporter<'a> {
    last_emitted: u8,
    callback: &'a mut dyn FnMut(u8),
}

impl<'a> ProgressReporter<'a> {
    fn new(callback: &'a mut dyn FnMut(u8)) -> Self {
        Self {
            last_emitted: 0,
            callback,
        }
    }

    fn report(&mut self, pct: u8) {
        let clamped = pct.min(100);
        if clamped > self.last_emitted || (clamped == 0 && self.last_emitted == 0) {
            self.last_emitted = clamped;
            (self.callback)(clamped);
        }
    }
}

#[derive(Debug, Clone)]
struct ParsedTag {
    tag_id: u16,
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
struct ParsedIfd {
    entries: Vec<ParsedTag>,
}

#[derive(Debug)]
struct ParsedTiffFile {
    little_endian: bool,
    is_bigtiff: bool,
    file_len: u64,
    ifds: Vec<ParsedIfd>,
}

#[derive(Debug, Clone, Copy)]
struct OrientationSlot {
    file_offset: u64,
    field_type: u16,
    current_code: u16,
}

#[derive(Debug, Clone)]
enum TagPayload {
    Owned(Vec<u8>),
    SourceSlice { offset: u64, len: u64 },
}

#[derive(Debug, Clone)]
struct OutTag {
    tag_id: u16,
    field_type: u16,
    count: u64,
    payload: TagPayload,
}

impl OutTag {
    fn scalar_short(tag_id: u16, val: u16, little_endian: bool) -> Self {
        Self {
            tag_id,
            field_type: TIFF_TYPE_SHORT,
            count: 1,
            payload: TagPayload::Owned(write_u16_endian(val, little_endian).to_vec()),
        }
    }

    fn scalar_long(tag_id: u16, val: u32, little_endian: bool) -> Self {
        Self {
            tag_id,
            field_type: TIFF_TYPE_LONG,
            count: 1,
            payload: TagPayload::Owned(write_u32_endian(val, little_endian).to_vec()),
        }
    }

    fn shorts(tag_id: u16, vals: &[u16], little_endian: bool) -> Self {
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

    fn offsets_or_counts(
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

    fn byte_len(&self) -> u64 {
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

fn parse_tiff_file(file: &mut File) -> Result<ParsedTiffFile, TiffWriteError> {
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

fn find_inline_orientation_slot(ifd: &ParsedIfd, little_endian: bool) -> Option<OrientationSlot> {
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

fn read_tag_u64_vec(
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

const fn is_dropped_pointer_tag(entry: &ParsedTag) -> bool {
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

const fn is_chunk_or_jpeg_tag(tag_id: u16) -> bool {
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

fn copy_file_slice(
    source_file: &mut File,
    writer: &mut CountingWriter<BufWriter<File>>,
    read_offset: u64,
    len: u64,
    copy_buf: &mut [u8],
    cancel: &AtomicBool,
) -> Result<(), TiffWriteError> {
    source_file
        .seek(SeekFrom::Start(read_offset))
        .map_err(io_err)?;
    let mut remaining = len;
    while remaining > 0 {
        if is_cancelled(cancel) {
            return Err(TiffWriteError::Cancelled);
        }
        let want = remaining.min(copy_buf.len() as u64) as usize;
        source_file
            .read_exact(&mut copy_buf[..want])
            .map_err(io_err)?;
        writer.write_bytes(&copy_buf[..want])?;
        remaining -= want as u64;
    }
    Ok(())
}

struct ChunkCopyCtx<'a> {
    source_file: &'a mut File,
    writer: &'a mut CountingWriter<BufWriter<File>>,
    copy_buf: &'a mut [u8],
    little_endian: bool,
    out_bigtiff: bool,
    file_len: u64,
    cancel: &'a AtomicBool,
}

fn copy_chunk_pair(
    ctx: &mut ChunkCopyCtx<'_>,
    ifd: &ParsedIfd,
    offset_tag: u16,
    count_tag: u16,
    out_tags: &mut Vec<OutTag>,
) -> Result<bool, TiffWriteError> {
    let Some(off_entry) = ifd.entries.iter().find(|e| e.tag_id == offset_tag) else {
        return Ok(false);
    };
    let Some(cnt_entry) = ifd.entries.iter().find(|e| e.tag_id == count_tag) else {
        return Ok(false);
    };
    let src_offsets =
        read_tag_u64_vec(ctx.source_file, off_entry, ctx.little_endian, ctx.file_len)?;
    let src_lens = read_tag_u64_vec(ctx.source_file, cnt_entry, ctx.little_endian, ctx.file_len)?;
    if src_offsets.len() != src_lens.len() || src_offsets.is_empty() {
        return Err(TiffWriteError::ParseFailed(format!(
            "TIFF chunk offsets/counts mismatch for tags {offset_tag}/{count_tag}"
        )));
    }
    let mut new_offsets = Vec::with_capacity(src_offsets.len());
    for (&src_off, &chunk_len) in src_offsets.iter().zip(src_lens.iter()) {
        if is_cancelled(ctx.cancel) {
            return Err(TiffWriteError::Cancelled);
        }
        if chunk_len == 0 {
            new_offsets.push(0);
            continue;
        }
        if src_off
            .checked_add(chunk_len)
            .is_none_or(|end| end > ctx.file_len)
        {
            return Err(TiffWriteError::ParseFailed(
                "TIFF pixel chunk extends past end of file".to_string(),
            ));
        }
        ctx.writer.align_even()?;
        let write_pos = ctx.writer.pos;
        copy_file_slice(
            ctx.source_file,
            ctx.writer,
            src_off,
            chunk_len,
            ctx.copy_buf,
            ctx.cancel,
        )?;
        new_offsets.push(write_pos);
    }
    out_tags.push(OutTag::offsets_or_counts(
        offset_tag,
        &new_offsets,
        ctx.little_endian,
        ctx.out_bigtiff,
    )?);
    out_tags.push(OutTag::offsets_or_counts(
        count_tag,
        &src_lens,
        ctx.little_endian,
        ctx.out_bigtiff,
    )?);
    Ok(true)
}

fn convert_generic_tag(entry: &ParsedTag, little_endian: bool, file_len: u64) -> Option<OutTag> {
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

fn collect_raw_copy_page_tags(
    ctx: &mut ChunkCopyCtx<'_>,
    ifd: &ParsedIfd,
    orientation_override: Option<u16>,
) -> Result<Vec<OutTag>, TiffWriteError> {
    let mut out_tags = Vec::with_capacity(ifd.entries.len() + 1);
    let copied_strips = copy_chunk_pair(
        ctx,
        ifd,
        TAG_STRIP_OFFSETS,
        TAG_STRIP_BYTE_COUNTS,
        &mut out_tags,
    )?;
    let copied_tiles = copy_chunk_pair(
        ctx,
        ifd,
        TAG_TILE_OFFSETS,
        TAG_TILE_BYTE_COUNTS,
        &mut out_tags,
    )?;
    let copied_jpeg = copy_chunk_pair(
        ctx,
        ifd,
        TAG_JPEG_INTERCHANGE_FORMAT,
        TAG_JPEG_INTERCHANGE_FORMAT_LEN,
        &mut out_tags,
    )?;
    if !copied_strips && !copied_tiles && !copied_jpeg {
        return Err(TiffWriteError::ParseFailed(
            "TIFF page has no strips or tiles".to_string(),
        ));
    }
    for entry in &ifd.entries {
        if is_dropped_pointer_tag(entry) || is_chunk_or_jpeg_tag(entry.tag_id) {
            continue;
        }
        if orientation_override.is_some() && entry.tag_id == TAG_ORIENTATION {
            continue;
        }
        if let Some(tag) = convert_generic_tag(entry, ctx.little_endian, ctx.file_len) {
            out_tags.push(tag);
        }
    }
    if let Some(code) = orientation_override {
        out_tags.push(OutTag::scalar_short(
            TAG_ORIENTATION,
            code,
            ctx.little_endian,
        ));
    }
    Ok(out_tags)
}

fn encode_rgba_strip_deflate(
    pixels: &[u8],
    width: usize,
    start_row: usize,
    strip_rows: usize,
    has_alpha: bool,
) -> Result<Vec<u8>, TiffWriteError> {
    let spp = if has_alpha { 4 } else { 3 };
    let row_bytes = width * spp;
    let mut diff_buf = Vec::with_capacity(strip_rows * row_bytes);
    for row_offset in 0..strip_rows {
        let rgba_start = (start_row + row_offset) * width * 4;
        let row_rgba = &pixels[rgba_start..rgba_start + width * 4];
        let mut prev = [0u8; 4];
        for (col, px) in row_rgba.as_chunks::<4>().0.iter().enumerate() {
            if col == 0 {
                diff_buf.push(px[0]);
                diff_buf.push(px[1]);
                diff_buf.push(px[2]);
                if has_alpha {
                    diff_buf.push(px[3]);
                }
            } else {
                diff_buf.push(px[0].wrapping_sub(prev[0]));
                diff_buf.push(px[1].wrapping_sub(prev[1]));
                diff_buf.push(px[2].wrapping_sub(prev[2]));
                if has_alpha {
                    diff_buf.push(px[3].wrapping_sub(prev[3]));
                }
            }
            prev = *px;
        }
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&diff_buf).map_err(io_err)?;
    encoder.finish().map_err(io_err)
}

fn write_encoded_rgba_page_tags(
    ctx: &mut ChunkCopyCtx<'_>,
    src_ifd: &ParsedIfd,
    frame: &TiffRgbaPage,
) -> Result<Vec<OutTag>, TiffWriteError> {
    let width = frame.width as usize;
    let height = frame.height as usize;
    let expected_len = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| TiffWriteError::InvalidFrame("dimensions overflow".to_string()))?;
    if frame.width == 0 || frame.height == 0 || frame.pixels.len() != expected_len {
        return Err(TiffWriteError::InvalidFrame(
            "RGBA buffer size mismatch".to_string(),
        ));
    }
    let has_alpha = frame
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .any(|px| px[3] != 255);
    let spp: u16 = if has_alpha { 4 } else { 3 };
    let row_bytes = width * usize::from(spp);
    let rows_per_strip = (STRIP_TARGET_BYTES / row_bytes.max(1)).clamp(1, height);
    let strip_count = height.div_ceil(rows_per_strip);

    let mut strip_offsets = Vec::with_capacity(strip_count);
    let mut strip_lens = Vec::with_capacity(strip_count);
    for strip_idx in 0..strip_count {
        if is_cancelled(ctx.cancel) {
            return Err(TiffWriteError::Cancelled);
        }
        let start_row = strip_idx * rows_per_strip;
        let strip_rows = (height - start_row).min(rows_per_strip);
        let compressed =
            encode_rgba_strip_deflate(&frame.pixels, width, start_row, strip_rows, has_alpha)?;
        ctx.writer.align_even()?;
        strip_offsets.push(ctx.writer.pos);
        strip_lens.push(compressed.len() as u64);
        ctx.writer.write_bytes(&compressed)?;
    }

    let le = ctx.little_endian;
    let bps: &[u16] = if has_alpha { &[8, 8, 8, 8] } else { &[8, 8, 8] };
    let mut out_tags = vec![
        OutTag::scalar_long(TAG_IMAGE_WIDTH, frame.width, le),
        OutTag::scalar_long(TAG_IMAGE_LENGTH, frame.height, le),
        OutTag::shorts(TAG_BITS_PER_SAMPLE, bps, le),
        OutTag::scalar_short(TAG_COMPRESSION, COMPRESSION_ADOBE_DEFLATE, le),
        OutTag::scalar_short(TAG_PHOTOMETRIC, PHOTOMETRIC_RGB, le),
        OutTag::offsets_or_counts(TAG_STRIP_OFFSETS, &strip_offsets, le, ctx.out_bigtiff)?,
        OutTag::scalar_short(TAG_ORIENTATION, 1, le),
        OutTag::scalar_short(TAG_SAMPLES_PER_PIXEL, spp, le),
        OutTag::scalar_long(TAG_ROWS_PER_STRIP, rows_per_strip as u32, le),
        OutTag::offsets_or_counts(TAG_STRIP_BYTE_COUNTS, &strip_lens, le, ctx.out_bigtiff)?,
        OutTag::scalar_short(TAG_PLANAR_CONFIG, PLANAR_CHUNKY, le),
        OutTag::scalar_short(TAG_PREDICTOR, PREDICTOR_HORIZONTAL, le),
    ];
    if has_alpha {
        out_tags.push(OutTag::scalar_short(
            TAG_EXTRA_SAMPLES,
            EXTRA_SAMPLES_UNASSOC_ALPHA,
            le,
        ));
    }
    for res_tag_id in [TAG_X_RESOLUTION, TAG_Y_RESOLUTION, TAG_RESOLUTION_UNIT] {
        if let Some(entry) = src_ifd.entries.iter().find(|e| e.tag_id == res_tag_id)
            && let Some(tag) = convert_generic_tag(entry, le, ctx.file_len)
        {
            out_tags.push(tag);
        }
    }
    Ok(out_tags)
}

fn write_ifd_block(
    ctx: &mut ChunkCopyCtx<'_>,
    mut tags: Vec<OutTag>,
) -> Result<(u64, u64), TiffWriteError> {
    tags.sort_by_key(|tag| tag.tag_id);
    tags.dedup_by_key(|tag| tag.tag_id);
    let inline_cap: u64 = if ctx.out_bigtiff { 8 } else { 4 };

    let mut resolved_values: Vec<[u8; 8]> = Vec::with_capacity(tags.len());
    for tag in &tags {
        if is_cancelled(ctx.cancel) {
            return Err(TiffWriteError::Cancelled);
        }
        let len = tag.byte_len();
        let mut slot = [0u8; 8];
        if len <= inline_cap {
            match &tag.payload {
                TagPayload::Owned(buf) => slot[..buf.len()].copy_from_slice(buf),
                TagPayload::SourceSlice { offset, len } => {
                    ctx.source_file
                        .seek(SeekFrom::Start(*offset))
                        .map_err(io_err)?;
                    ctx.source_file
                        .read_exact(&mut slot[..*len as usize])
                        .map_err(io_err)?;
                }
            }
        } else {
            ctx.writer.align_even()?;
            let write_pos = ctx.writer.pos;
            match &tag.payload {
                TagPayload::Owned(buf) => ctx.writer.write_bytes(buf)?,
                TagPayload::SourceSlice { offset, len } => {
                    copy_file_slice(
                        ctx.source_file,
                        ctx.writer,
                        *offset,
                        *len,
                        ctx.copy_buf,
                        ctx.cancel,
                    )?;
                }
            }
            if ctx.out_bigtiff {
                slot = write_u64_endian(write_pos, ctx.little_endian);
            } else {
                let pos32 = u32::try_from(write_pos).map_err(|_| {
                    TiffWriteError::IoFailed("Classic TIFF out-of-line offset overflow".to_string())
                })?;
                slot[0..4].copy_from_slice(&write_u32_endian(pos32, ctx.little_endian));
            }
        }
        resolved_values.push(slot);
    }

    ctx.writer.align_even()?;
    let ifd_pos = ctx.writer.pos;
    let le = ctx.little_endian;
    if ctx.out_bigtiff {
        ctx.writer
            .write_bytes(&write_u64_endian(tags.len() as u64, le))?;
        for (tag, slot) in tags.iter().zip(resolved_values.iter()) {
            ctx.writer.write_bytes(&write_u16_endian(tag.tag_id, le))?;
            ctx.writer
                .write_bytes(&write_u16_endian(tag.field_type, le))?;
            ctx.writer.write_bytes(&write_u64_endian(tag.count, le))?;
            ctx.writer.write_bytes(slot)?;
        }
        let next_link_pos = ctx.writer.pos;
        ctx.writer.write_bytes(&[0u8; 8])?;
        Ok((ifd_pos, next_link_pos))
    } else {
        let count16 = u16::try_from(tags.len()).map_err(|_| {
            TiffWriteError::ParseFailed("Classic TIFF IFD entry count exceeds u16".to_string())
        })?;
        ctx.writer.write_bytes(&write_u16_endian(count16, le))?;
        for (tag, slot) in tags.iter().zip(resolved_values.iter()) {
            let count32 = u32::try_from(tag.count).map_err(|_| {
                TiffWriteError::ParseFailed("Classic TIFF tag count exceeds u32".to_string())
            })?;
            ctx.writer.write_bytes(&write_u16_endian(tag.tag_id, le))?;
            ctx.writer
                .write_bytes(&write_u16_endian(tag.field_type, le))?;
            ctx.writer.write_bytes(&write_u32_endian(count32, le))?;
            ctx.writer.write_bytes(&slot[0..4])?;
        }
        let next_link_pos = ctx.writer.pos;
        ctx.writer.write_bytes(&[0u8; 4])?;
        Ok((ifd_pos, next_link_pos))
    }
}

enum PagePlan<'a> {
    RawCopy {
        src_index: usize,
        orientation_override: Option<u16>,
    },
    ReplaceRgba {
        src_index: usize,
        frame: &'a TiffRgbaPage,
    },
}

enum VerifyExpectation {
    Orientation {
        page_index: usize,
        expected_orientation: u16,
    },
    Dimensions {
        page_index: usize,
        width: u32,
        height: u32,
    },
    CountOnly,
}

fn estimate_output_bytes(parsed: &ParsedTiffFile, plan: &[PagePlan<'_>]) -> u64 {
    let mut total = parsed.file_len.saturating_add(65_536);
    for step in plan {
        if let PagePlan::ReplaceRgba { frame, .. } = step {
            let raw_page = u64::from(frame.width)
                .saturating_mul(u64::from(frame.height))
                .saturating_mul(4);
            total = total.saturating_add(raw_page).saturating_add(65_536);
        }
    }
    total
}

fn write_tiff_header(
    writer: &mut CountingWriter<BufWriter<File>>,
    little_endian: bool,
    is_bigtiff: bool,
) -> Result<u64, TiffWriteError> {
    writer.write_bytes(if little_endian { b"II" } else { b"MM" })?;
    if is_bigtiff {
        writer.write_bytes(&write_u16_endian(TIFF_BIG_MAGIC, little_endian))?;
        writer.write_bytes(&write_u16_endian(8, little_endian))?;
        writer.write_bytes(&write_u16_endian(0, little_endian))?;
        let first_link = writer.pos;
        writer.write_bytes(&[0u8; 8])?;
        Ok(first_link)
    } else {
        writer.write_bytes(&write_u16_endian(TIFF_CLASSIC_MAGIC, little_endian))?;
        let first_link = writer.pos;
        writer.write_bytes(&[0u8; 4])?;
        Ok(first_link)
    }
}

fn patch_ifd_links(
    file: &mut File,
    links: &[(u64, u64)],
    little_endian: bool,
    is_bigtiff: bool,
) -> Result<(), TiffWriteError> {
    for &(slot_pos, target_pos) in links {
        file.seek(SeekFrom::Start(slot_pos)).map_err(io_err)?;
        if is_bigtiff {
            file.write_all(&write_u64_endian(target_pos, little_endian))
                .map_err(io_err)?;
        } else {
            let pos32 = u32::try_from(target_pos).map_err(|_| {
                TiffWriteError::IoFailed("Classic TIFF IFD link offset overflow".to_string())
            })?;
            file.write_all(&write_u32_endian(pos32, little_endian))
                .map_err(io_err)?;
        }
    }
    file.flush().map_err(io_err)?;
    Ok(())
}

fn verify_written_tiff(
    tmp_path: &Path,
    expected_pages: usize,
    expected_bigtiff: bool,
    expectation: &VerifyExpectation,
) -> Result<(), TiffWriteError> {
    let verified = index_tiff_document(tmp_path).map_err(TiffWriteError::VerifyFailed)?;
    if verified.page_count() != expected_pages {
        return Err(TiffWriteError::VerifyFailed(format!(
            "expected {expected_pages} pages, found {}",
            verified.page_count()
        )));
    }
    if verified.is_bigtiff() != expected_bigtiff {
        return Err(TiffWriteError::VerifyFailed(
            "BigTIFF header mismatch after write".to_string(),
        ));
    }
    match *expectation {
        VerifyExpectation::Orientation {
            page_index,
            expected_orientation,
        } => {
            let actual = verified.page_info(page_index).map(|p| p.orientation);
            if actual != Some(expected_orientation) {
                return Err(TiffWriteError::VerifyFailed(format!(
                    "expected orientation {expected_orientation} on page {page_index}, got {actual:?}"
                )));
            }
        }
        VerifyExpectation::Dimensions {
            page_index,
            width,
            height,
        } => {
            let actual = verified
                .page_info(page_index)
                .map(|p| (p.width, p.height, p.orientation));
            if actual != Some((width, height, 1)) {
                return Err(TiffWriteError::VerifyFailed(format!(
                    "expected {width}x{height} (orientation 1) on page {page_index}, got {actual:?}"
                )));
            }
        }
        VerifyExpectation::CountOnly => {}
    }
    Ok(())
}

struct FinalizeSpec<'a, 'b> {
    target_path: &'a Path,
    expected_pages: usize,
    expected_bigtiff: bool,
    expectation: VerifyExpectation,
    backup_original: Option<BackupCallback<'b>>,
}

fn commit_verified_temp(
    tmp_guard: &mut TempFileGuard,
    spec: FinalizeSpec<'_, '_>,
    cancel: &AtomicBool,
    progress: &mut ProgressReporter<'_>,
) -> Result<TiffWriteOutcome, TiffWriteError> {
    if is_cancelled(cancel) {
        return Err(TiffWriteError::Cancelled);
    }
    verify_written_tiff(
        &tmp_guard.path,
        spec.expected_pages,
        spec.expected_bigtiff,
        &spec.expectation,
    )?;
    progress.report(96);
    if is_cancelled(cancel) {
        return Err(TiffWriteError::Cancelled);
    }
    let bytes_written = fs::metadata(to_fs_path(&tmp_guard.path))
        .map_err(io_err)?
        .len();
    let backed_up_original = if let Some(backup_fn) = spec.backup_original {
        backup_fn(spec.target_path).map_err(TiffWriteError::BackupFailed)?
    } else {
        false
    };
    commit_temp_file(&tmp_guard.path, spec.target_path).map_err(io_err)?;
    tmp_guard.disarm();
    progress.report(100);
    Ok(TiffWriteOutcome {
        bytes_written,
        page_count: spec.expected_pages,
        is_bigtiff: spec.expected_bigtiff,
        backed_up_original,
    })
}

struct FastPatchSpec<'a, 'b> {
    file_path: &'a Path,
    parsed: &'a ParsedTiffFile,
    page_index: usize,
    slot: OrientationSlot,
    new_orientation: u16,
    backup_original: Option<BackupCallback<'b>>,
}

fn fast_patch_orientation(
    spec: FastPatchSpec<'_, '_>,
    cancel: &AtomicBool,
    progress: &mut ProgressReporter<'_>,
) -> Result<TiffWriteOutcome, TiffWriteError> {
    let parent = spec.file_path.parent().unwrap_or_else(|| Path::new(""));
    let mut tmp_guard = TempFileGuard::new(next_temp_path(parent));
    {
        let mut src_file = File::open(to_fs_path(spec.file_path)).map_err(io_err)?;
        let mut dst_file = File::create(to_fs_path(&tmp_guard.path)).map_err(io_err)?;
        let mut copy_buf = vec![0u8; COPY_BUF_LEN];
        let mut copied = 0u64;
        loop {
            if is_cancelled(cancel) {
                return Err(TiffWriteError::Cancelled);
            }
            let read_n = src_file.read(&mut copy_buf).map_err(io_err)?;
            if read_n == 0 {
                break;
            }
            dst_file.write_all(&copy_buf[..read_n]).map_err(io_err)?;
            copied = copied.saturating_add(read_n as u64);
            let pct = 5 + ((copied.saturating_mul(80)) / spec.parsed.file_len.max(1)) as u8;
            progress.report(pct.min(85));
        }
        dst_file
            .seek(SeekFrom::Start(spec.slot.file_offset))
            .map_err(io_err)?;
        match spec.slot.field_type {
            TIFF_TYPE_SHORT => dst_file
                .write_all(&write_u16_endian(
                    spec.new_orientation,
                    spec.parsed.little_endian,
                ))
                .map_err(io_err)?,
            TIFF_TYPE_LONG => dst_file
                .write_all(&write_u32_endian(
                    u32::from(spec.new_orientation),
                    spec.parsed.little_endian,
                ))
                .map_err(io_err)?,
            TIFF_TYPE_LONG8 => dst_file
                .write_all(&write_u64_endian(
                    u64::from(spec.new_orientation),
                    spec.parsed.little_endian,
                ))
                .map_err(io_err)?,
            _ => {
                return Err(TiffWriteError::ParseFailed(
                    "unsupported orientation field type".to_string(),
                ));
            }
        }
        dst_file.flush().map_err(io_err)?;
    }
    progress.report(90);
    commit_verified_temp(
        &mut tmp_guard,
        FinalizeSpec {
            target_path: spec.file_path,
            expected_pages: spec.parsed.ifds.len(),
            expected_bigtiff: spec.parsed.is_bigtiff,
            expectation: VerifyExpectation::Orientation {
                page_index: spec.page_index,
                expected_orientation: spec.new_orientation,
            },
            backup_original: spec.backup_original,
        },
        cancel,
        progress,
    )
}

struct RebuildRequest<'a, 'b, 'c> {
    file_path: &'a Path,
    parsed: &'a ParsedTiffFile,
    plan: &'a [PagePlan<'b>],
    force_bigtiff: bool,
    expectation: VerifyExpectation,
    backup_original: Option<BackupCallback<'c>>,
}

fn rebuild_tiff_document(
    req: RebuildRequest<'_, '_, '_>,
    cancel: &AtomicBool,
    progress: &mut ProgressReporter<'_>,
) -> Result<TiffWriteOutcome, TiffWriteError> {
    let estimated = estimate_output_bytes(req.parsed, req.plan);
    let out_bigtiff =
        req.force_bigtiff || req.parsed.is_bigtiff || estimated > CLASSIC_TIFF_SIZE_LIMIT;
    let parent = req.file_path.parent().unwrap_or_else(|| Path::new(""));
    let mut tmp_guard = TempFileGuard::new(next_temp_path(parent));

    {
        let mut source_file = File::open(to_fs_path(req.file_path)).map_err(io_err)?;
        let out_file = File::create(to_fs_path(&tmp_guard.path)).map_err(io_err)?;
        let mut writer = CountingWriter::new(BufWriter::with_capacity(COPY_BUF_LEN, out_file));
        let mut copy_buf = vec![0u8; COPY_BUF_LEN];

        let mut prev_link_pos =
            write_tiff_header(&mut writer, req.parsed.little_endian, out_bigtiff)?;
        let mut ifd_links: Vec<(u64, u64)> = Vec::with_capacity(req.plan.len());
        let total_pages = req.plan.len().max(1);

        for (out_idx, step) in req.plan.iter().enumerate() {
            if is_cancelled(cancel) {
                return Err(TiffWriteError::Cancelled);
            }
            let mut ctx = ChunkCopyCtx {
                source_file: &mut source_file,
                writer: &mut writer,
                copy_buf: &mut copy_buf,
                little_endian: req.parsed.little_endian,
                out_bigtiff,
                file_len: req.parsed.file_len,
                cancel,
            };
            let tags = match step {
                PagePlan::RawCopy {
                    src_index,
                    orientation_override,
                } => collect_raw_copy_page_tags(
                    &mut ctx,
                    &req.parsed.ifds[*src_index],
                    *orientation_override,
                )?,
                PagePlan::ReplaceRgba { src_index, frame } => {
                    write_encoded_rgba_page_tags(&mut ctx, &req.parsed.ifds[*src_index], frame)?
                }
            };
            let (ifd_pos, next_link_pos) = write_ifd_block(&mut ctx, tags)?;
            ifd_links.push((prev_link_pos, ifd_pos));
            prev_link_pos = next_link_pos;
            let pct = 5 + (((out_idx + 1) * 85) / total_pages) as u8;
            progress.report(pct.min(90));
        }

        let mut raw_out = writer
            .into_inner()?
            .into_inner()
            .map_err(|err| TiffWriteError::IoFailed(err.into_error().to_string()))?;
        patch_ifd_links(
            &mut raw_out,
            &ifd_links,
            req.parsed.little_endian,
            out_bigtiff,
        )?;
    }
    progress.report(92);

    commit_verified_temp(
        &mut tmp_guard,
        FinalizeSpec {
            target_path: req.file_path,
            expected_pages: req.plan.len(),
            expected_bigtiff: out_bigtiff,
            expectation: req.expectation,
            backup_original: req.backup_original,
        },
        cancel,
        progress,
    )
}

/// Losslessly rotates a single page (`0`-based) of a 1-page or multi-page `TIFF` by
/// `quarter_turns_cw` clockwise 90-degree increments by updating its `EXIF` `Orientation` tag.
pub fn rotate_tiff_page_lossless(
    file_path: &Path,
    page_index: usize,
    quarter_turns_cw: u8,
    backup_original: Option<BackupCallback<'_>>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<TiffWriteOutcome, TiffWriteError> {
    if is_cancelled(cancel) {
        return Err(TiffWriteError::Cancelled);
    }
    let mut progress = ProgressReporter::new(&mut on_progress);
    progress.report(2);
    let parsed = {
        let mut file = File::open(to_fs_path(file_path)).map_err(io_err)?;
        parse_tiff_file(&mut file)?
    };
    if page_index >= parsed.ifds.len() {
        return Err(TiffWriteError::PageOutOfBounds {
            page_index,
            page_count: parsed.ifds.len(),
        });
    }
    if quarter_turns_cw.is_multiple_of(4) {
        progress.report(100);
        return Ok(TiffWriteOutcome {
            bytes_written: parsed.file_len,
            page_count: parsed.ifds.len(),
            is_bigtiff: parsed.is_bigtiff,
            backed_up_original: false,
        });
    }
    progress.report(5);
    if let Some(slot) = find_inline_orientation_slot(&parsed.ifds[page_index], parsed.little_endian)
    {
        let new_code = compose_exif_orientation(slot.current_code, quarter_turns_cw);
        return fast_patch_orientation(
            FastPatchSpec {
                file_path,
                parsed: &parsed,
                page_index,
                slot,
                new_orientation: new_code,
                backup_original,
            },
            cancel,
            &mut progress,
        );
    }
    let new_code = compose_exif_orientation(1, quarter_turns_cw);
    let plan: Vec<PagePlan<'_>> = (0..parsed.ifds.len())
        .map(|idx| PagePlan::RawCopy {
            src_index: idx,
            orientation_override: (idx == page_index).then_some(new_code),
        })
        .collect();
    rebuild_tiff_document(
        RebuildRequest {
            file_path,
            parsed: &parsed,
            plan: &plan,
            force_bigtiff: false,
            expectation: VerifyExpectation::Orientation {
                page_index,
                expected_orientation: new_code,
            },
            backup_original,
        },
        cancel,
        &mut progress,
    )
}

/// Replaces a single page (`0`-based) of a `TIFF` with an `RGBA8` frame encoded as `Deflate`
/// (`Compression = 8`, `Predictor = 2`), raw-copying all untouched pages without re-encoding.
pub fn replace_tiff_page_rgba(
    file_path: &Path,
    page_index: usize,
    frame: &TiffRgbaPage,
    backup_original: Option<BackupCallback<'_>>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<TiffWriteOutcome, TiffWriteError> {
    replace_tiff_page_rgba_inner(
        file_path,
        page_index,
        frame,
        false,
        backup_original,
        cancel,
        &mut on_progress,
    )
}

fn replace_tiff_page_rgba_inner(
    file_path: &Path,
    page_index: usize,
    frame: &TiffRgbaPage,
    force_bigtiff: bool,
    backup_original: Option<BackupCallback<'_>>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u8),
) -> Result<TiffWriteOutcome, TiffWriteError> {
    if is_cancelled(cancel) {
        return Err(TiffWriteError::Cancelled);
    }
    let mut progress = ProgressReporter::new(on_progress);
    progress.report(2);
    let parsed = {
        let mut file = File::open(to_fs_path(file_path)).map_err(io_err)?;
        parse_tiff_file(&mut file)?
    };
    if page_index >= parsed.ifds.len() {
        return Err(TiffWriteError::PageOutOfBounds {
            page_index,
            page_count: parsed.ifds.len(),
        });
    }
    progress.report(5);
    let plan: Vec<PagePlan<'_>> = (0..parsed.ifds.len())
        .map(|idx| {
            if idx == page_index {
                PagePlan::ReplaceRgba {
                    src_index: idx,
                    frame,
                }
            } else {
                PagePlan::RawCopy {
                    src_index: idx,
                    orientation_override: None,
                }
            }
        })
        .collect();
    rebuild_tiff_document(
        RebuildRequest {
            file_path,
            parsed: &parsed,
            plan: &plan,
            force_bigtiff,
            expectation: VerifyExpectation::Dimensions {
                page_index,
                width: frame.width,
                height: frame.height,
            },
            backup_original,
        },
        cancel,
        &mut progress,
    )
}

/// Deletes a single page (`0`-based) from a multi-page `TIFF`, raw-copying all remaining pages.
pub fn delete_tiff_page(
    file_path: &Path,
    page_index: usize,
    backup_original: Option<BackupCallback<'_>>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<TiffWriteOutcome, TiffWriteError> {
    if is_cancelled(cancel) {
        return Err(TiffWriteError::Cancelled);
    }
    let mut progress = ProgressReporter::new(&mut on_progress);
    progress.report(2);
    let parsed = {
        let mut file = File::open(to_fs_path(file_path)).map_err(io_err)?;
        parse_tiff_file(&mut file)?
    };
    if parsed.ifds.len() <= 1 {
        return Err(TiffWriteError::CannotDeleteLastPage);
    }
    if page_index >= parsed.ifds.len() {
        return Err(TiffWriteError::PageOutOfBounds {
            page_index,
            page_count: parsed.ifds.len(),
        });
    }
    progress.report(5);
    let plan: Vec<PagePlan<'_>> = (0..parsed.ifds.len())
        .filter(|&idx| idx != page_index)
        .map(|idx| PagePlan::RawCopy {
            src_index: idx,
            orientation_override: None,
        })
        .collect();
    rebuild_tiff_document(
        RebuildRequest {
            file_path,
            parsed: &parsed,
            plan: &plan,
            force_bigtiff: false,
            expectation: VerifyExpectation::CountOnly,
            backup_original,
        },
        cancel,
        &mut progress,
    )
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use image::metadata::Orientation;
    use image::{DynamicImage, RgbaImage};
    use tiff::decoder::Decoder;
    use tiff::encoder::TiffEncoder;
    use tiff::encoder::colortype::RGB8;
    use tiff::tags::Tag;

    use crate::tiff_io::{TiffRgbaPage, decode_tiff_page, index_tiff_document};

    use super::{
        TiffWriteError, compose_exif_orientation, delete_tiff_page, replace_tiff_page_rgba,
        replace_tiff_page_rgba_inner, rotate_tiff_page_lossless, write_u16_endian,
        write_u32_endian,
    };

    static TIFF_WRITE_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TIFF_WRITE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_tiff_write_test_{label}_{}_{seq}",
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

    const fn exif_to_image_orientation(code: u16) -> Orientation {
        match code {
            2 => Orientation::FlipHorizontal,
            3 => Orientation::Rotate180,
            4 => Orientation::FlipVertical,
            5 => Orientation::Rotate90FlipH,
            6 => Orientation::Rotate90,
            7 => Orientation::Rotate270FlipH,
            8 => Orientation::Rotate270,
            _ => Orientation::NoTransforms,
        }
    }

    fn push_classic_entry(
        buf: &mut Vec<u8>,
        le: bool,
        tag: u16,
        field_type: u16,
        count: u32,
        val_bytes: [u8; 4],
    ) {
        buf.extend_from_slice(&write_u16_endian(tag, le));
        buf.extend_from_slice(&write_u16_endian(field_type, le));
        buf.extend_from_slice(&write_u32_endian(count, le));
        buf.extend_from_slice(&val_bytes);
    }

    fn inline_short(val: u16, le: bool) -> [u8; 4] {
        let b = write_u16_endian(val, le);
        [b[0], b[1], 0, 0]
    }

    fn build_two_page_1bit_and_rgb_tiff(le: bool, include_sub_ifd: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(if le { b"II" } else { b"MM" });
        bytes.extend_from_slice(&write_u16_endian(42, le));
        bytes.extend_from_slice(&write_u32_endian(8, le));

        // Page 0: 4x2 1-bit WhiteIsZero WITHOUT Orientation tag (triggers slow-path).
        let p0_entries: u16 = if include_sub_ifd { 11 } else { 9 };
        let p0_ifd_len = 2u32 + u32::from(p0_entries) * 12 + 4;
        let p0_px_off = 8 + p0_ifd_len;
        let p1_ifd_off = p0_px_off + 2; // 2 rows * 1 byte

        // Page 1: 2x1 RGB8 WITH Orientation=1, XResolution=300/1, YResolution=300/1, ResolutionUnit=2.
        let p1_entries: u16 = 13;
        let p1_ifd_len = 2u32 + u32::from(p1_entries) * 12 + 4;
        let p1_bps_off = p1_ifd_off + p1_ifd_len;
        let p1_horiz_res_off = p1_bps_off + 6;
        let p1_vert_res_off = p1_horiz_res_off + 8;
        let p1_px_off = p1_vert_res_off + 8;

        bytes.extend_from_slice(&write_u16_endian(p0_entries, le));
        push_classic_entry(&mut bytes, le, 256, 4, 1, write_u32_endian(4, le));
        push_classic_entry(&mut bytes, le, 257, 4, 1, write_u32_endian(2, le));
        push_classic_entry(&mut bytes, le, 258, 3, 1, inline_short(1, le));
        push_classic_entry(&mut bytes, le, 259, 3, 1, inline_short(1, le));
        push_classic_entry(&mut bytes, le, 262, 3, 1, inline_short(0, le));
        push_classic_entry(&mut bytes, le, 273, 4, 1, write_u32_endian(p0_px_off, le));
        push_classic_entry(&mut bytes, le, 277, 3, 1, inline_short(1, le));
        push_classic_entry(&mut bytes, le, 278, 4, 1, write_u32_endian(2, le));
        push_classic_entry(&mut bytes, le, 279, 4, 1, write_u32_endian(2, le));
        if include_sub_ifd {
            push_classic_entry(&mut bytes, le, 330, 4, 1, write_u32_endian(999_999, le));
            push_classic_entry(&mut bytes, le, 34_665, 4, 1, write_u32_endian(888_888, le));
        }
        bytes.extend_from_slice(&write_u32_endian(p1_ifd_off, le));
        // Row 0: black, white, white, white (0b1000_0000); Row 1: all white (0b0000_0000).
        bytes.extend_from_slice(&[0b1000_0000, 0b0000_0000]);

        bytes.extend_from_slice(&write_u16_endian(p1_entries, le));
        push_classic_entry(&mut bytes, le, 256, 4, 1, write_u32_endian(2, le));
        push_classic_entry(&mut bytes, le, 257, 4, 1, write_u32_endian(1, le));
        push_classic_entry(&mut bytes, le, 258, 3, 3, write_u32_endian(p1_bps_off, le));
        push_classic_entry(&mut bytes, le, 259, 3, 1, inline_short(1, le));
        push_classic_entry(&mut bytes, le, 262, 3, 1, inline_short(2, le));
        push_classic_entry(&mut bytes, le, 273, 4, 1, write_u32_endian(p1_px_off, le));
        push_classic_entry(&mut bytes, le, 274, 3, 1, inline_short(1, le));
        push_classic_entry(&mut bytes, le, 277, 3, 1, inline_short(3, le));
        push_classic_entry(&mut bytes, le, 278, 4, 1, write_u32_endian(1, le));
        push_classic_entry(&mut bytes, le, 279, 4, 1, write_u32_endian(6, le));
        push_classic_entry(
            &mut bytes,
            le,
            282,
            5,
            1,
            write_u32_endian(p1_horiz_res_off, le),
        );
        push_classic_entry(
            &mut bytes,
            le,
            283,
            5,
            1,
            write_u32_endian(p1_vert_res_off, le),
        );
        push_classic_entry(&mut bytes, le, 296, 3, 1, inline_short(2, le));
        bytes.extend_from_slice(&write_u32_endian(0, le));

        for _ in 0..3 {
            bytes.extend_from_slice(&write_u16_endian(8, le));
        }
        for _ in 0..2 {
            bytes.extend_from_slice(&write_u32_endian(300, le));
            bytes.extend_from_slice(&write_u32_endian(1, le));
        }
        bytes.extend_from_slice(&[240, 10, 20, 30, 220, 40]);
        bytes
    }

    #[test]
    fn compose_exif_orientation_matches_image_crate_for_all_32_combinations() {
        let mut base = RgbaImage::new(3, 2);
        for y in 0..2u32 {
            for x in 0..3u32 {
                base.put_pixel(
                    x,
                    y,
                    image::Rgba([
                        (x * 60 + 10) as u8,
                        (y * 100 + 20) as u8,
                        (x + y * 3) as u8,
                        255,
                    ]),
                );
            }
        }
        for start_code in 1..=8u16 {
            for turns in 0..4u8 {
                let mut expected = DynamicImage::ImageRgba8(base.clone());
                expected.apply_orientation(exif_to_image_orientation(start_code));
                for _ in 0..turns {
                    expected = expected.rotate90();
                }
                let composed = compose_exif_orientation(start_code, turns);
                let mut actual = DynamicImage::ImageRgba8(base.clone());
                actual.apply_orientation(exif_to_image_orientation(composed));
                assert_eq!(
                    actual.to_rgba8(),
                    expected.to_rgba8(),
                    "mismatch for start={start_code}, turns={turns}, composed={composed}"
                );
            }
        }
    }

    #[test]
    fn lossless_rotate_handles_fast_path_and_slow_path_without_bloating_1bit() {
        let dir = TempDir::new("rotate");
        let path = dir.path.join("scan.tif");
        let initial = build_two_page_1bit_and_rgb_tiff(true, false);
        fs::write(&path, &initial).unwrap();
        let cancel = AtomicBool::new(false);

        // Fast-path on page 1 (already has Orientation = 1): size stays byte-identical.
        let fast_out = rotate_tiff_page_lossless(&path, 1, 1, None, &cancel, |_| {}).unwrap();
        assert_eq!(fast_out.bytes_written, initial.len() as u64);
        let idx = index_tiff_document(&path).unwrap();
        assert_eq!(
            idx.page_info(1).map(|p| (p.width, p.height, p.orientation)),
            Some((1, 2, 6))
        );
        let p1 = decode_tiff_page(&path, 1).unwrap();
        assert_eq!((p1.width, p1.height), (1, 2));
        assert_eq!(&p1.pixels[0..4], &[240, 10, 20, 255]);
        assert_eq!(&p1.pixels[4..8], &[30, 220, 40, 255]);

        // Slow-path on page 0 (no Orientation tag): adds tag without inflating 1-bit strip.
        let slow_out = rotate_tiff_page_lossless(&path, 0, 1, None, &cancel, |_| {}).unwrap();
        assert!(slow_out.bytes_written < initial.len() as u64 + 64);
        let p0 = decode_tiff_page(&path, 0).unwrap();
        assert_eq!((p0.width, p0.height), (2, 4));
        // Top-left black pixel rotated +90 CW moves to top-right (x=1, y=0).
        assert_eq!(&p0.pixels[0..4], &[255, 255, 255, 255]);
        assert_eq!(&p0.pixels[4..8], &[0, 0, 0, 255]);

        // 3 more CW turns bring page 0 back to Orientation = 1 (now using fast-path).
        let back = rotate_tiff_page_lossless(&path, 0, 3, None, &cancel, |_| {}).unwrap();
        assert_eq!(back.bytes_written, slow_out.bytes_written);
        assert_eq!(
            index_tiff_document(&path)
                .unwrap()
                .page_info(0)
                .unwrap()
                .orientation,
            1
        );
    }

    #[test]
    fn replace_page_deflate_rgb_and_rgba_preserves_resolution_and_strips_dangling_subifds() {
        let dir = TempDir::new("replace");
        let path = dir.path.join("doc.tif");
        fs::write(&path, build_two_page_1bit_and_rgb_tiff(true, true)).unwrap();
        let cancel = AtomicBool::new(false);

        // Replace page 1 with opaque RGB gradient (should encode as 3-channel Deflate + Predictor=2).
        let mut rgb_pixels = Vec::with_capacity(6 * 4 * 4);
        for y in 0..4u8 {
            for x in 0..6u8 {
                rgb_pixels.extend_from_slice(&[x * 40, y * 60, x * 20 + y * 30, 255]);
            }
        }
        let opaque_frame = TiffRgbaPage {
            width: 6,
            height: 4,
            pixels: rgb_pixels.clone(),
        };
        let mut steps = Vec::new();
        let out = replace_tiff_page_rgba(&path, 1, &opaque_frame, None, &cancel, |p| steps.push(p))
            .unwrap();
        assert_eq!(out.page_count, 2);
        assert_eq!(steps.last().copied(), Some(100));

        let decoded_p1 = decode_tiff_page(&path, 1).unwrap();
        assert_eq!((decoded_p1.width, decoded_p1.height), (6, 4));
        assert_eq!(decoded_p1.pixels, rgb_pixels);
        let decoded_p0 = decode_tiff_page(&path, 0).unwrap();
        assert_eq!((decoded_p0.width, decoded_p0.height), (4, 2));
        assert_eq!(&decoded_p0.pixels[0..4], &[0, 0, 0, 255]);

        // Verify compression, predictor, preserved resolution, and stripped dangling SubIFD/ExifIFD.
        let mut dec = Decoder::new(File::open(&path).unwrap()).unwrap();
        assert!(dec.get_tag(Tag::Unknown(330)).is_err());
        assert!(dec.get_tag(Tag::Unknown(34_665)).is_err());
        dec.next_image().unwrap();
        assert_eq!(dec.get_tag_u32(Tag::Compression).unwrap(), 8);
        assert_eq!(dec.get_tag_u32(Tag::Predictor).unwrap(), 2);
        assert_eq!(dec.get_tag_u32(Tag::SamplesPerPixel).unwrap(), 3);
        assert_eq!(dec.get_tag_u32(Tag::ResolutionUnit).unwrap(), 2);
        assert!(dec.get_tag(Tag::XResolution).is_ok());
        assert!(dec.get_tag(Tag::YResolution).is_ok());
        drop(dec);

        // Replace page 1 with semi-transparent RGBA (should encode as 4-channel with ExtraSamples=2).
        let alpha_pixels = vec![
            10, 20, 30, 128, 200, 150, 100, 255, 50, 60, 70, 0, 255, 0, 128, 64,
        ];
        let alpha_frame = TiffRgbaPage {
            width: 2,
            height: 2,
            pixels: alpha_pixels.clone(),
        };
        replace_tiff_page_rgba(&path, 1, &alpha_frame, None, &cancel, |_| {}).unwrap();
        let decoded_alpha = decode_tiff_page(&path, 1).unwrap();
        assert_eq!(decoded_alpha.pixels, alpha_pixels);
        let mut dec2 = Decoder::new(File::open(&path).unwrap()).unwrap();
        dec2.next_image().unwrap();
        assert_eq!(dec2.get_tag_u32(Tag::SamplesPerPixel).unwrap(), 4);
        assert_eq!(dec2.get_tag_u32(Tag::ExtraSamples).unwrap(), 2);
    }

    #[test]
    fn delete_page_removes_target_and_rejects_last_page() {
        let dir = TempDir::new("delete");
        let path = dir.path.join("three.tif");
        {
            let mut file = File::create(&path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            enc.write_image::<RGB8>(4, 4, &[210, 10, 10].repeat(16))
                .unwrap();
            enc.write_image::<RGB8>(6, 4, &[10, 210, 10].repeat(24))
                .unwrap();
            enc.write_image::<RGB8>(4, 6, &[10, 10, 210].repeat(24))
                .unwrap();
        }
        let cancel = AtomicBool::new(false);
        let out = delete_tiff_page(&path, 1, None, &cancel, |_| {}).unwrap();
        assert_eq!(out.page_count, 2);
        let p0 = decode_tiff_page(&path, 0).unwrap();
        let p1 = decode_tiff_page(&path, 1).unwrap();
        assert_eq!((p0.width, p0.height), (4, 4));
        assert_eq!(&p0.pixels[0..4], &[210, 10, 10, 255]);
        assert_eq!((p1.width, p1.height), (4, 6));
        assert_eq!(&p1.pixels[0..4], &[10, 10, 210, 255]);

        let out2 = delete_tiff_page(&path, 0, None, &cancel, |_| {}).unwrap();
        assert_eq!(out2.page_count, 1);
        assert_eq!(
            delete_tiff_page(&path, 0, None, &cancel, |_| {}),
            Err(TiffWriteError::CannotDeleteLastPage)
        );
    }

    #[test]
    fn big_endian_and_classic_to_bigtiff_upgrade_roundtrip() {
        let dir = TempDir::new("be_bigtiff");
        let path = dir.path.join("be.tif");
        fs::write(&path, build_two_page_1bit_and_rgb_tiff(false, false)).unwrap();
        let cancel = AtomicBool::new(false);

        // Rotate Big-Endian page 1 via fast-path.
        rotate_tiff_page_lossless(&path, 1, 2, None, &cancel, |_| {}).unwrap();
        let p1_rot = decode_tiff_page(&path, 1).unwrap();
        assert_eq!(&p1_rot.pixels[0..4], &[30, 220, 40, 255]);
        assert_eq!(&p1_rot.pixels[4..8], &[240, 10, 20, 255]);

        // Force Classic -> BigTIFF upgrade while replacing page 0.
        let frame = TiffRgbaPage {
            width: 3,
            height: 2,
            pixels: [90, 140, 200, 255].repeat(6),
        };
        let out = replace_tiff_page_rgba_inner(&path, 0, &frame, true, None, &cancel, &mut |_| {})
            .unwrap();
        assert!(out.is_bigtiff);
        assert_eq!(out.page_count, 2);
        let idx = index_tiff_document(&path).unwrap();
        assert!(idx.is_bigtiff());
        let p0 = decode_tiff_page(&path, 0).unwrap();
        assert_eq!((p0.width, p0.height), (3, 2));
        assert_eq!(&p0.pixels[0..4], &[90, 140, 200, 255]);
        let p1 = decode_tiff_page(&path, 1).unwrap();
        assert_eq!(&p1.pixels[0..4], &[30, 220, 40, 255]);
    }

    #[test]
    fn cancel_and_backup_failure_preserve_original_and_clean_temp_files() {
        let dir = TempDir::new("cancel_backup");
        let path = dir.path.join("guard.tif");
        let original = build_two_page_1bit_and_rgb_tiff(true, false);
        fs::write(&path, &original).unwrap();

        let backup_called = AtomicBool::new(false);
        let mid_cancel = AtomicBool::new(false);
        let mut backup_ok = |_: &std::path::Path| {
            backup_called.store(true, Ordering::Relaxed);
            Ok(true)
        };
        let res =
            rotate_tiff_page_lossless(&path, 1, 1, Some(&mut backup_ok), &mid_cancel, |pct| {
                if pct >= 85 {
                    mid_cancel.store(true, Ordering::Relaxed);
                }
            });
        assert_eq!(res, Err(TiffWriteError::Cancelled));
        assert!(!backup_called.load(Ordering::Relaxed));
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 1);

        let no_cancel = AtomicBool::new(false);
        let mut backup_err = |_: &std::path::Path| Err("trash unavailable".to_string());
        let err_res = delete_tiff_page(&path, 0, Some(&mut backup_err), &no_cancel, |_| {});
        assert_eq!(
            err_res,
            Err(TiffWriteError::BackupFailed(
                "trash unavailable".to_string()
            ))
        );
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 1);
    }
}
