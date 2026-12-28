//! Multi-page and single-page `TIFF` writer supporting `Classic` and `BigTIFF`
//! (little- and big-endian):
//! - lossless `EXIF` `Orientation` rotation (fast-path inline patch + slow-path raw-copy rebuild),
//! - single-page `RGBA` replacement (`Deflate` + `Predictor = 2`) with raw-copy of untouched pages,
//! - single-page deletion with raw-copy of remaining pages,
//! - automatic `Classic -> BigTIFF` upgrade, `index_tiff_document` verification, and cooperative cancel.

mod parse;

use self::parse::{
    OrientationSlot, OutTag, ParsedIfd, ParsedTiffFile, TagPayload, convert_generic_tag,
    find_inline_orientation_slot, is_chunk_or_jpeg_tag, is_dropped_pointer_tag, parse_tiff_file,
    read_tag_u64_vec, write_u16_endian, write_u32_endian, write_u64_endian,
};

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

const COPY_BUF_LEN: usize = 256 * 1024;
const STRIP_TARGET_BYTES: usize = 256 * 1024;
const CLASSIC_TIFF_SIZE_LIMIT: u64 = 4_000_000_000;

const TIFF_CLASSIC_MAGIC: u16 = 42;
const TIFF_BIG_MAGIC: u16 = 43;

const TIFF_TYPE_SHORT: u16 = 3;
const TIFF_TYPE_LONG: u16 = 4;
const TIFF_TYPE_LONG8: u16 = 16;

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
const TAG_RESOLUTION_UNIT: u16 = 296;
const TAG_PREDICTOR: u16 = 317;
const TAG_TILE_OFFSETS: u16 = 324;
const TAG_TILE_BYTE_COUNTS: u16 = 325;
const TAG_EXTRA_SAMPLES: u16 = 338;
const TAG_JPEG_INTERCHANGE_FORMAT: u16 = 513;
const TAG_JPEG_INTERCHANGE_FORMAT_LEN: u16 = 514;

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
mod tests;
