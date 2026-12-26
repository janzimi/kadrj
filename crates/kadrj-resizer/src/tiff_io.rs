//! Shared multi-page `TIFF` decoding (`PatchedReader` for `RGBPalette`/`TransparencyMask`,
//! Classic and `BigTIFF`, 1/2/4-bit `Gray`/`Palette`, `CMYK`/`YCbCr`/`Multiband`) and
//! single-pass parallel `TIFF -> compressed PDF` export for both GUI and `kadrj-worker`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};

use image::metadata::Orientation;
use image::{DynamicImage, RgbaImage};
use rayon::prelude::*;
use tiff::ColorType;
use tiff::decoder::{Decoder, DecodingResult, Limits};
use tiff::tags::Tag;

use crate::encode::save_image_atomic;
use crate::fs_ops::{panic_message, reserve_named_output_path, reserve_output_dir, to_fs_path};
use crate::pdf_merge::{PreparedPage, prepare_dynamic_page_for_dpi, save_pdf_pages_atomic};
use crate::pdf_render::{format_page_filename, format_page_stem};
use crate::resize::resize_to_target;
use crate::settings::{MessageLocale, OutputFormat, ResizeMode, ResizerSettings};

const MAX_TIFF_PAGES: usize = 4096;
const PHOTOMETRIC_PALETTE: u32 = 3;
const PHOTOMETRIC_TRANSPARENCY_MASK: u32 = 4;
const TAG_PHOTOMETRIC: u16 = 262;
const TIFF_TYPE_SHORT: u16 = 3;
const TIFF_TYPE_LONG: u16 = 4;
const TIFF_CLASSIC_MAGIC: u16 = 42;
const TIFF_BIG_MAGIC: u16 = 43;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TiffPageInfo {
    pub width: u32,
    pub height: u32,
    pub orientation: u16,
}

#[derive(Debug, Clone)]
pub struct TiffRgbaPage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
pub struct TiffToPdfRequest<'a> {
    pub source_path: &'a Path,
    pub target_path: Option<&'a Path>,
    pub dpi: u32,
    pub quality: u8,
    pub locale: MessageLocale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffToPdfOutcome {
    pub output_path: PathBuf,
    pub pages_exported: usize,
    pub original_bytes: u64,
    pub output_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TiffToImagesTarget {
    SingleFile(PathBuf),
    Directory {
        base_dir: PathBuf,
        use_subfolder: bool,
    },
}

#[derive(Debug, Clone)]
pub struct TiffToImagesRequest<'a> {
    pub source_path: &'a Path,
    pub single_page_index: Option<usize>,
    pub target: TiffToImagesTarget,
    pub format: OutputFormat,
    pub quality: u8,
    pub resize_target: Option<(u32, ResizeMode)>,
    pub locale: MessageLocale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffToImagesOutcome {
    pub output_location: PathBuf,
    pub pages_exported: usize,
    pub output_bytes: u64,
}

#[derive(Debug, Clone, Copy)]
struct BytePatch {
    offset: u64,
    bytes: [u8; 4],
    len: usize,
}

struct PatchedReader<R> {
    inner: R,
    pos: u64,
    patch: BytePatch,
}

impl<R: Read> Read for PatchedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read_start = self.pos;
        let count = self.inner.read(buf)?;
        self.pos = self.pos.saturating_add(count as u64);

        let read_end = read_start.saturating_add(count as u64);
        let patch_start = self.patch.offset;
        let patch_end = patch_start.saturating_add(self.patch.len as u64);
        let overlap_start = read_start.max(patch_start);
        let overlap_end = read_end.min(patch_end);
        if overlap_start < overlap_end {
            let dst_start = (overlap_start - read_start) as usize;
            let src_start = (overlap_start - patch_start) as usize;
            let copy_len = (overlap_end - overlap_start) as usize;
            buf[dst_start..dst_start + copy_len]
                .copy_from_slice(&self.patch.bytes[src_start..src_start + copy_len]);
        }
        Ok(count)
    }
}

impl<R: Seek> Seek for PatchedReader<R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let next = self.inner.seek(pos)?;
        self.pos = next;
        Ok(next)
    }
}

const fn orientation_from_exif(code: u16) -> Orientation {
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

const fn orientation_swaps_axes(code: u16) -> bool {
    matches!(code, 5..=8)
}

fn read_u16_endian(bytes: [u8; 2], little_endian: bool) -> u16 {
    if little_endian {
        u16::from_le_bytes(bytes)
    } else {
        u16::from_be_bytes(bytes)
    }
}

fn read_u32_endian(bytes: [u8; 4], little_endian: bool) -> u32 {
    if little_endian {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    }
}

fn read_u64_endian(bytes: [u8; 8], little_endian: bool) -> u64 {
    if little_endian {
        u64::from_le_bytes(bytes)
    } else {
        u64::from_be_bytes(bytes)
    }
}

fn make_black_is_zero_patch(
    offset: u64,
    field_type: u16,
    little_endian: bool,
) -> Result<BytePatch, String> {
    match field_type {
        TIFF_TYPE_SHORT => {
            let encoded = if little_endian {
                1u16.to_le_bytes()
            } else {
                1u16.to_be_bytes()
            };
            Ok(BytePatch {
                offset,
                bytes: [encoded[0], encoded[1], 0, 0],
                len: 2,
            })
        }
        TIFF_TYPE_LONG => {
            let encoded = if little_endian {
                1u32.to_le_bytes()
            } else {
                1u32.to_be_bytes()
            };
            Ok(BytePatch {
                offset,
                bytes: encoded,
                len: 4,
            })
        }
        _ => Err("unsupported TIFF PhotometricInterpretation field type".to_string()),
    }
}

fn scan_classic_ifd(
    reader: &mut BufReader<File>,
    mut ifd_offset: u64,
    page_index: usize,
    little_endian: bool,
) -> Result<BytePatch, String> {
    for current_idx in 0..=page_index {
        if ifd_offset == 0 {
            return Err("TIFF IFD offset missing for target page".to_string());
        }
        reader
            .seek(SeekFrom::Start(ifd_offset))
            .map_err(|err| format!("TIFF IFD seek failed: {err}"))?;
        let mut count_buf = [0u8; 2];
        reader
            .read_exact(&mut count_buf)
            .map_err(|err| format!("TIFF IFD count read failed: {err}"))?;
        let entry_count = u64::from(read_u16_endian(count_buf, little_endian));

        if current_idx == page_index {
            for idx in 0..entry_count {
                let entry_offset = ifd_offset + 2 + idx * 12;
                let mut entry = [0u8; 12];
                reader
                    .read_exact(&mut entry)
                    .map_err(|err| format!("TIFF IFD entry read failed: {err}"))?;
                let tag_id = read_u16_endian([entry[0], entry[1]], little_endian);
                let field_type = read_u16_endian([entry[2], entry[3]], little_endian);
                let count =
                    read_u32_endian([entry[4], entry[5], entry[6], entry[7]], little_endian);
                if tag_id == TAG_PHOTOMETRIC && count == 1 {
                    return make_black_is_zero_patch(entry_offset + 8, field_type, little_endian);
                }
            }
            return Err("TIFF PhotometricInterpretation tag not found".to_string());
        }
        reader
            .seek(SeekFrom::Start(ifd_offset + 2 + entry_count * 12))
            .map_err(|err| format!("TIFF next IFD seek failed: {err}"))?;
        let mut next_buf = [0u8; 4];
        reader
            .read_exact(&mut next_buf)
            .map_err(|err| format!("TIFF next IFD read failed: {err}"))?;
        ifd_offset = u64::from(read_u32_endian(next_buf, little_endian));
    }
    Err("TIFF target IFD not found".to_string())
}

fn scan_bigtiff_ifd(
    reader: &mut BufReader<File>,
    mut ifd_offset: u64,
    page_index: usize,
    little_endian: bool,
) -> Result<BytePatch, String> {
    for current_idx in 0..=page_index {
        if ifd_offset == 0 {
            return Err("BigTIFF IFD offset missing for target page".to_string());
        }
        reader
            .seek(SeekFrom::Start(ifd_offset))
            .map_err(|err| format!("BigTIFF IFD seek failed: {err}"))?;
        let mut count_buf = [0u8; 8];
        reader
            .read_exact(&mut count_buf)
            .map_err(|err| format!("BigTIFF IFD count read failed: {err}"))?;
        let entry_count = read_u64_endian(count_buf, little_endian);

        if current_idx == page_index {
            for idx in 0..entry_count {
                let entry_offset = ifd_offset + 8 + idx * 20;
                let mut entry = [0u8; 20];
                reader
                    .read_exact(&mut entry)
                    .map_err(|err| format!("BigTIFF IFD entry read failed: {err}"))?;
                let tag_id = read_u16_endian([entry[0], entry[1]], little_endian);
                let field_type = read_u16_endian([entry[2], entry[3]], little_endian);
                let count = read_u64_endian(
                    [
                        entry[4], entry[5], entry[6], entry[7], entry[8], entry[9], entry[10],
                        entry[11],
                    ],
                    little_endian,
                );
                if tag_id == TAG_PHOTOMETRIC && count == 1 {
                    return make_black_is_zero_patch(entry_offset + 12, field_type, little_endian);
                }
            }
            return Err("BigTIFF PhotometricInterpretation tag not found".to_string());
        }
        reader
            .seek(SeekFrom::Start(ifd_offset + 8 + entry_count * 20))
            .map_err(|err| format!("BigTIFF next IFD seek failed: {err}"))?;
        let mut next_buf = [0u8; 8];
        reader
            .read_exact(&mut next_buf)
            .map_err(|err| format!("BigTIFF next IFD read failed: {err}"))?;
        ifd_offset = read_u64_endian(next_buf, little_endian);
    }
    Err("BigTIFF target IFD not found".to_string())
}

fn find_photometric_patch(path: &Path, page_index: usize) -> Result<BytePatch, String> {
    let file = File::open(to_fs_path(path)).map_err(|err| format!("TIFF open failed: {err}"))?;
    let mut reader = BufReader::new(file);
    let mut hdr = [0u8; 4];
    reader
        .read_exact(&mut hdr)
        .map_err(|err| format!("TIFF header read failed: {err}"))?;
    let little_endian = match &hdr[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Err("invalid TIFF byte order header".to_string()),
    };
    match read_u16_endian([hdr[2], hdr[3]], little_endian) {
        TIFF_CLASSIC_MAGIC => {
            let mut first = [0u8; 4];
            reader
                .read_exact(&mut first)
                .map_err(|err| format!("TIFF IFD offset read failed: {err}"))?;
            let offset = u64::from(read_u32_endian(first, little_endian));
            scan_classic_ifd(&mut reader, offset, page_index, little_endian)
        }
        TIFF_BIG_MAGIC => {
            let mut extra = [0u8; 12];
            reader
                .read_exact(&mut extra)
                .map_err(|err| format!("BigTIFF header read failed: {err}"))?;
            let offset = read_u64_endian(
                [
                    extra[4], extra[5], extra[6], extra[7], extra[8], extra[9], extra[10],
                    extra[11],
                ],
                little_endian,
            );
            scan_bigtiff_ifd(&mut reader, offset, page_index, little_endian)
        }
        _ => Err("unsupported TIFF version magic".to_string()),
    }
}

fn tiff_limits() -> Limits {
    let mut limits = Limits::default();
    limits.decoding_buffer_size = 512 * 1024 * 1024;
    limits.intermediate_buffer_size = 256 * 1024 * 1024;
    limits.ifd_value_size = 16 * 1024 * 1024;
    limits
}

fn open_tiff_decoder(path: &Path) -> Result<Decoder<BufReader<File>>, String> {
    let file = File::open(to_fs_path(path)).map_err(|err| format!("TIFF open failed: {err}"))?;
    Decoder::new(BufReader::new(file))
        .map(|dec| dec.with_limits(tiff_limits()))
        .map_err(|err| format!("TIFF header parse failed: {err}"))
}

fn decode_patched_ifd_samples(path: &Path, page_index: usize) -> Result<DecodingResult, String> {
    let byte_override = find_photometric_patch(path, page_index)?;
    let file = File::open(to_fs_path(path)).map_err(|err| format!("TIFF open failed: {err}"))?;
    let patched = PatchedReader {
        inner: BufReader::new(file),
        pos: 0,
        patch: byte_override,
    };
    let mut decoder = Decoder::new(patched)
        .map(|dec| dec.with_limits(tiff_limits()))
        .map_err(|err| format!("TIFF patched decoder init failed: {err}"))?;
    if page_index > 0 {
        decoder
            .seek_to_image(page_index)
            .map_err(|err| format!("TIFF patched seek to page {page_index} failed: {err}"))?;
    }
    decoder
        .read_image()
        .map_err(|err| format!("TIFF palette/mask decode failed: {err}"))
}

fn read_ifd_orientation(decoder: &mut Decoder<BufReader<File>>) -> u16 {
    decoder
        .get_tag_u32(Tag::Orientation)
        .ok()
        .and_then(|val| u16::try_from(val).ok())
        .filter(|val| (1..=8).contains(val))
        .unwrap_or(1)
}

fn read_bits_per_sample(decoder: &mut Decoder<BufReader<File>>) -> u16 {
    decoder
        .get_tag(Tag::BitsPerSample)
        .and_then(tiff::decoder::ifd::Value::into_u16_vec)
        .ok()
        .and_then(|vals| vals.first().copied())
        .filter(|&bits| bits > 0)
        .unwrap_or(8)
}

fn read_ifd_page_info(decoder: &mut Decoder<BufReader<File>>) -> Result<TiffPageInfo, String> {
    let (raw_w, raw_h) = decoder
        .dimensions()
        .map_err(|err| format!("TIFF dimensions failed: {err}"))?;
    let orientation = read_ifd_orientation(decoder);
    let (width, height) = if orientation_swaps_axes(orientation) {
        (raw_h, raw_w)
    } else {
        (raw_w, raw_h)
    };
    Ok(TiffPageInfo {
        width,
        height,
        orientation,
    })
}

fn float_to_u8(val: f64) -> u8 {
    if val.is_finite() {
        (val.clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        0
    }
}

fn result_to_u8_samples(result: DecodingResult) -> Result<Vec<u8>, String> {
    match result {
        DecodingResult::U8(buf) => Ok(buf),
        DecodingResult::U16(buf) => Ok(buf.into_iter().map(|val| (val >> 8) as u8).collect()),
        DecodingResult::U32(buf) => Ok(buf.into_iter().map(|val| (val >> 24) as u8).collect()),
        DecodingResult::U64(buf) => Ok(buf.into_iter().map(|val| (val >> 56) as u8).collect()),
        DecodingResult::I8(buf) => Ok(buf
            .into_iter()
            .map(|val| (i16::from(val) + 128) as u8)
            .collect()),
        DecodingResult::I16(buf) => Ok(buf
            .into_iter()
            .map(|val| ((i32::from(val) + 32_768) >> 8) as u8)
            .collect()),
        DecodingResult::I32(buf) => Ok(buf
            .into_iter()
            .map(|val| ((i64::from(val) + (1_i64 << 31)) >> 24) as u8)
            .collect()),
        DecodingResult::F16(buf) => Ok(buf
            .into_iter()
            .map(|val| float_to_u8(f64::from(val.to_f32())))
            .collect()),
        DecodingResult::F32(buf) => Ok(buf
            .into_iter()
            .map(|val| float_to_u8(f64::from(val)))
            .collect()),
        DecodingResult::F64(buf) => Ok(buf.into_iter().map(float_to_u8).collect()),
        DecodingResult::I64(_) => Err("unsupported 64-bit signed TIFF pixel format".to_string()),
    }
}

fn unpack_subbyte_rows(
    packed: &[u8],
    width: u32,
    height: u32,
    bits: u16,
    fill_lsb: bool,
) -> Vec<u8> {
    let bits_usize = usize::from(bits);
    let row_bytes = (width as usize).saturating_mul(bits_usize).div_ceil(8);
    let mask = ((1u16 << bits) - 1) as u8;
    let mut out = Vec::with_capacity((width as usize).saturating_mul(height as usize));

    for row_idx in 0..height as usize {
        let row_start = row_idx.saturating_mul(row_bytes);
        for col in 0..width as usize {
            let bit_pos = col * bits_usize;
            let byte = packed.get(row_start + bit_pos / 8).copied().unwrap_or(0);
            let shift = if fill_lsb {
                bit_pos % 8
            } else {
                8 - bits_usize - (bit_pos % 8)
            };
            out.push((byte >> shift) & mask);
        }
    }
    out
}

fn cmyk_to_rgba(samples: &[u8], pixel_count: usize) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pixel_count * 4);
    for quad in samples.as_chunks::<4>().0.iter().take(pixel_count) {
        let inv_k = 255 - u16::from(quad[3]);
        let red = (((255 - u16::from(quad[0])) * inv_k + 127) / 255) as u8;
        let green = (((255 - u16::from(quad[1])) * inv_k + 127) / 255) as u8;
        let blue = (((255 - u16::from(quad[2])) * inv_k + 127) / 255) as u8;
        rgba.extend_from_slice(&[red, green, blue, 255]);
    }
    rgba
}

fn cmyka_to_rgba(samples: &[u8], pixel_count: usize) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pixel_count * 4);
    for chunk in samples.as_chunks::<5>().0.iter().take(pixel_count) {
        let inv_k = 255 - u16::from(chunk[3]);
        let red = (((255 - u16::from(chunk[0])) * inv_k + 127) / 255) as u8;
        let green = (((255 - u16::from(chunk[1])) * inv_k + 127) / 255) as u8;
        let blue = (((255 - u16::from(chunk[2])) * inv_k + 127) / 255) as u8;
        rgba.extend_from_slice(&[red, green, blue, chunk[4]]);
    }
    rgba
}

fn ycbcr_to_rgba(samples: &[u8], pixel_count: usize) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pixel_count * 4);
    for triple in samples.as_chunks::<3>().0.iter().take(pixel_count) {
        let luma = f32::from(triple[0]);
        let chroma_b = f32::from(triple[1]) - 128.0;
        let chroma_r = f32::from(triple[2]) - 128.0;
        let red = (luma + 1.402 * chroma_r).clamp(0.0, 255.0).round() as u8;
        let green = (luma - 0.344_136 * chroma_b - 0.714_136 * chroma_r)
            .clamp(0.0, 255.0)
            .round() as u8;
        let blue = (luma + 1.772 * chroma_b).clamp(0.0, 255.0).round() as u8;
        rgba.extend_from_slice(&[red, green, blue, 255]);
    }
    rgba
}

fn multiband_to_rgba(samples: &[u8], pixel_count: usize, num_samples: usize) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pixel_count * 4);
    if num_samples == 0 {
        return rgba;
    }
    for px in samples.chunks_exact(num_samples).take(pixel_count) {
        match num_samples {
            1 => rgba.extend_from_slice(&[px[0], px[0], px[0], 255]),
            2 => rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]),
            3 => rgba.extend_from_slice(&[px[0], px[1], px[2], 255]),
            _ => rgba.extend_from_slice(&[px[0], px[1], px[2], px[3]]),
        }
    }
    rgba
}

fn gray_to_rgba(samples: &[u8], dims: (u32, u32), bits: u8, fill_lsb: bool) -> Vec<u8> {
    let (raw_w, raw_h) = dims;
    let pixel_count = (raw_w as usize).saturating_mul(raw_h as usize);
    let mut rgba = Vec::with_capacity(pixel_count * 4);
    if matches!(bits, 1 | 2 | 4) {
        let packed_len = (raw_w as usize)
            .saturating_mul(usize::from(bits))
            .div_ceil(8)
            .saturating_mul(raw_h as usize);
        if samples.len() < pixel_count || samples.len() == packed_len {
            let unpacked = unpack_subbyte_rows(samples, raw_w, raw_h, u16::from(bits), fill_lsb);
            let max_val = u16::from((1u8 << bits) - 1);
            for val in unpacked.into_iter().take(pixel_count) {
                let gray = ((u16::from(val) * 255) / max_val) as u8;
                rgba.extend_from_slice(&[gray, gray, gray, 255]);
            }
            return rgba;
        }
    }
    for &gray in samples.iter().take(pixel_count) {
        rgba.extend_from_slice(&[gray, gray, gray, 255]);
    }
    rgba
}

fn palette_indices_to_rgba(
    indices: impl Iterator<Item = usize>,
    pixel_count: usize,
    color_map: &[u16],
) -> Result<Vec<u8>, String> {
    if color_map.len() < 3 || !color_map.len().is_multiple_of(3) {
        return Err("invalid TIFF palette color map".to_string());
    }
    let entries = color_map.len() / 3;
    let reds = &color_map[..entries];
    let greens = &color_map[entries..entries * 2];
    let blues = &color_map[entries * 2..];

    let mut rgba = Vec::with_capacity(pixel_count * 4);
    for idx in indices.take(pixel_count) {
        let pos = idx.min(entries - 1);
        rgba.extend_from_slice(&[
            (reds[pos] >> 8) as u8,
            (greens[pos] >> 8) as u8,
            (blues[pos] >> 8) as u8,
            255,
        ]);
    }
    Ok(rgba)
}

fn decode_palette_rgba(
    decoder: &mut Decoder<BufReader<File>>,
    dims: (u32, u32),
    bits_per_sample: u16,
    fill_lsb: bool,
    raw_image: DecodingResult,
) -> Result<Vec<u8>, String> {
    let color_map = decoder
        .get_tag(Tag::ColorMap)
        .and_then(tiff::decoder::ifd::Value::into_u16_vec)
        .map_err(|err| format!("TIFF ColorMap read failed: {err}"))?;
    let (raw_w, raw_h) = dims;
    let pixel_count = (raw_w as usize)
        .checked_mul(raw_h as usize)
        .ok_or_else(|| "TIFF page dimensions overflow".to_string())?;

    match raw_image {
        DecodingResult::U16(indices) => palette_indices_to_rgba(
            indices.into_iter().map(usize::from),
            pixel_count,
            &color_map,
        ),
        other => {
            let bytes = result_to_u8_samples(other)?;
            let packed_len = (raw_w as usize)
                .saturating_mul(usize::from(bits_per_sample))
                .div_ceil(8)
                .saturating_mul(raw_h as usize);
            if matches!(bits_per_sample, 1 | 2 | 4)
                && (bytes.len() < pixel_count || bytes.len() == packed_len)
            {
                let unpacked = unpack_subbyte_rows(&bytes, raw_w, raw_h, bits_per_sample, fill_lsb);
                palette_indices_to_rgba(
                    unpacked.into_iter().map(usize::from),
                    pixel_count,
                    &color_map,
                )
            } else {
                palette_indices_to_rgba(bytes.into_iter().map(usize::from), pixel_count, &color_map)
            }
        }
    }
}

fn samples_to_rgba(
    color_type: ColorType,
    samples: &[u8],
    dims: (u32, u32),
    fill_lsb: bool,
) -> Result<Vec<u8>, String> {
    let pixel_count = (dims.0 as usize).saturating_mul(dims.1 as usize);
    match color_type {
        ColorType::Gray(bits) => Ok(gray_to_rgba(samples, dims, bits, fill_lsb)),
        ColorType::GrayA(_) => {
            let mut rgba = Vec::with_capacity(pixel_count * 4);
            for pair in samples.as_chunks::<2>().0.iter().take(pixel_count) {
                rgba.extend_from_slice(&[pair[0], pair[0], pair[0], pair[1]]);
            }
            Ok(rgba)
        }
        ColorType::RGB(_) => {
            let mut rgba = Vec::with_capacity(pixel_count * 4);
            for triple in samples.as_chunks::<3>().0.iter().take(pixel_count) {
                rgba.extend_from_slice(&[triple[0], triple[1], triple[2], 255]);
            }
            Ok(rgba)
        }
        ColorType::RGBA(_) => Ok(samples.iter().copied().take(pixel_count * 4).collect()),
        ColorType::CMYK(_) => Ok(cmyk_to_rgba(samples, pixel_count)),
        ColorType::CMYKA(_) => Ok(cmyka_to_rgba(samples, pixel_count)),
        ColorType::YCbCr(_) => Ok(ycbcr_to_rgba(samples, pixel_count)),
        ColorType::Multiband { num_samples, .. } => Ok(multiband_to_rgba(
            samples,
            pixel_count,
            usize::from(num_samples),
        )),
        _ => Err(format!("unsupported TIFF color type: {color_type:?}")),
    }
}

fn decode_current_ifd_frame(
    decoder: &mut Decoder<BufReader<File>>,
    path: &Path,
    page_index: usize,
) -> Result<TiffRgbaPage, String> {
    let (raw_w, raw_h) = decoder
        .dimensions()
        .map_err(|err| format!("TIFF page dimensions failed: {err}"))?;
    let orientation = read_ifd_orientation(decoder);
    let photometric = decoder.get_tag_u32(Tag::PhotometricInterpretation).ok();
    let bits_per_sample = read_bits_per_sample(decoder);
    let fill_lsb = decoder.get_tag_u32(Tag::FillOrder).ok() == Some(2);
    let dims = (raw_w, raw_h);

    let rgba = if photometric == Some(PHOTOMETRIC_PALETTE) {
        let raw_image = decode_patched_ifd_samples(path, page_index)?;
        decode_palette_rgba(decoder, dims, bits_per_sample, fill_lsb, raw_image)?
    } else if photometric == Some(PHOTOMETRIC_TRANSPARENCY_MASK) {
        let raw_image = decode_patched_ifd_samples(path, page_index)?;
        let samples = result_to_u8_samples(raw_image)?;
        gray_to_rgba(&samples, dims, bits_per_sample as u8, fill_lsb)
    } else {
        let color_type = decoder
            .colortype()
            .map_err(|err| format!("TIFF color type failed: {err}"))?;
        let raw_image = decoder
            .read_image()
            .map_err(|err| format!("TIFF page decode failed: {err}"))?;
        if matches!(color_type, ColorType::Palette(_)) {
            decode_palette_rgba(decoder, dims, bits_per_sample, fill_lsb, raw_image)?
        } else {
            let samples = result_to_u8_samples(raw_image)?;
            samples_to_rgba(color_type, &samples, dims, fill_lsb)?
        }
    };

    let expected_len = (raw_w as usize)
        .checked_mul(raw_h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "TIFF RGBA buffer overflow".to_string())?;
    if rgba.len() != expected_len {
        return Err("TIFF RGBA buffer size mismatch".to_string());
    }

    if orientation == 1 {
        return Ok(TiffRgbaPage {
            width: raw_w,
            height: raw_h,
            pixels: rgba,
        });
    }

    let img = RgbaImage::from_raw(raw_w, raw_h, rgba)
        .ok_or_else(|| "TIFF RGBA buffer size mismatch".to_string())?;
    let mut oriented = DynamicImage::ImageRgba8(img);
    oriented.apply_orientation(orientation_from_exif(orientation));
    let out_rgba = oriented.to_rgba8();
    Ok(TiffRgbaPage {
        width: out_rgba.width(),
        height: out_rgba.height(),
        pixels: out_rgba.into_raw(),
    })
}

pub fn index_tiff_pages(path: &Path) -> Result<Vec<TiffPageInfo>, String> {
    let mut decoder = open_tiff_decoder(path)?;
    let mut pages = Vec::new();
    loop {
        pages.push(read_ifd_page_info(&mut decoder)?);
        if pages.len() >= MAX_TIFF_PAGES || !decoder.more_images() {
            break;
        }
        if decoder.next_image().is_err() {
            break;
        }
    }
    if pages.is_empty() {
        return Err("TIFF contains zero readable pages".to_string());
    }
    Ok(pages)
}

pub fn open_tiff_with_first_page(path: &Path) -> Result<(Vec<TiffPageInfo>, TiffRgbaPage), String> {
    let mut decoder = open_tiff_decoder(path)?;
    let first_info = read_ifd_page_info(&mut decoder)?;
    let first_page = decode_current_ifd_frame(&mut decoder, path, 0)?;
    let mut pages = vec![first_info];
    while pages.len() < MAX_TIFF_PAGES && decoder.more_images() {
        if decoder.next_image().is_err() {
            break;
        }
        if let Ok(info) = read_ifd_page_info(&mut decoder) {
            pages.push(info);
        } else {
            break;
        }
    }
    Ok((pages, first_page))
}

pub fn probe_tiff_dimensions(path: &Path) -> Result<(u32, u32), String> {
    let mut decoder = open_tiff_decoder(path)?;
    let info = read_ifd_page_info(&mut decoder)?;
    Ok((info.width, info.height))
}

pub fn decode_tiff_first_page(path: &Path) -> Result<TiffRgbaPage, String> {
    let mut decoder = open_tiff_decoder(path)?;
    decode_current_ifd_frame(&mut decoder, path, 0)
}

pub fn decode_tiff_page(path: &Path, page_index: usize) -> Result<TiffRgbaPage, String> {
    let mut decoder = open_tiff_decoder(path)?;
    if page_index > 0 {
        decoder
            .seek_to_image(page_index)
            .map_err(|err| format!("TIFF seek to page {page_index} failed: {err}"))?;
    }
    decode_current_ifd_frame(&mut decoder, path, page_index)
}

fn catch_tiff_panic<T, F>(locale: MessageLocale, work: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    match panic::catch_unwind(AssertUnwindSafe(work)) {
        Ok(res) => res,
        Err(payload) => Err(format!(
            "{}: {}",
            locale.pick("Внутренняя ошибка", "Internal error"),
            panic_message(payload.as_ref())
        )),
    }
}

fn encode_tiff_rgba_page(
    frame: TiffRgbaPage,
    dpi: u32,
    quality: u8,
    locale: MessageLocale,
) -> Result<PreparedPage, String> {
    let rgba = RgbaImage::from_raw(frame.width, frame.height, frame.pixels).ok_or_else(|| {
        locale
            .pick("Некорректный кадр страницы TIFF", "Invalid TIFF page frame")
            .to_string()
    })?;
    let dyn_img = DynamicImage::ImageRgba8(rgba);
    prepare_dynamic_page_for_dpi(&dyn_img, dpi, quality, locale)
}

fn run_parallel_tiff_pipeline<F>(
    source_path: &Path,
    total_pages: usize,
    dpi: u32,
    quality: u8,
    locale: MessageLocale,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<Option<Vec<PreparedPage>>, String>
where
    F: FnMut(u8),
{
    let channel_cap = (rayon::current_num_threads() * 2).clamp(4, 12);
    let (raw_tx, raw_rx) = mpsc::sync_channel::<Result<(usize, TiffRgbaPage), String>>(channel_cap);
    let (done_tx, done_rx) = mpsc::channel::<(usize, Result<PreparedPage, String>)>();
    let failed_flag = AtomicBool::new(false);

    let mut slots: Vec<Option<PreparedPage>> = (0..total_pages).map(|_| None).collect();
    let mut first_error: Option<String> = None;
    let mut completed = 0usize;

    std::thread::scope(|scope| {
        let failed_ref = &failed_flag;
        scope.spawn(move || {
            let mut decoder = match open_tiff_decoder(source_path) {
                Ok(dec) => dec,
                Err(err) => {
                    let _ = raw_tx.send(Err(err));
                    return;
                }
            };
            for page_idx in 0..total_pages {
                if cancel.load(Ordering::Relaxed) || failed_ref.load(Ordering::Relaxed) {
                    break;
                }
                let page_res = catch_tiff_panic(locale, || {
                    decode_current_ifd_frame(&mut decoder, source_path, page_idx)
                });
                let is_err = page_res.is_err();
                if raw_tx
                    .send(page_res.map(|frame| (page_idx, frame)))
                    .is_err()
                    || is_err
                {
                    break;
                }
                if page_idx + 1 < total_pages
                    && let Err(err) = decoder.next_image()
                {
                    let _ = raw_tx.send(Err(format!(
                        "TIFF seek to page {} failed: {err}",
                        page_idx + 1
                    )));
                    break;
                }
            }
        });

        scope.spawn(move || {
            raw_rx
                .into_iter()
                .par_bridge()
                .for_each_with(done_tx, |tx, item| {
                    if cancel.load(Ordering::Relaxed) || failed_ref.load(Ordering::Relaxed) {
                        return;
                    }
                    match item {
                        Ok((idx, frame)) => {
                            let encoded = catch_tiff_panic(locale, || {
                                encode_tiff_rgba_page(frame, dpi, quality, locale)
                            });
                            if encoded.is_err() {
                                failed_ref.store(true, Ordering::Relaxed);
                            }
                            let _ = tx.send((idx, encoded));
                        }
                        Err(err) => {
                            failed_ref.store(true, Ordering::Relaxed);
                            let _ = tx.send((0, Err(err)));
                        }
                    }
                });
        });

        for (idx, res) in done_rx {
            match res {
                Ok(prepared) => {
                    if let Some(slot) = slots.get_mut(idx) {
                        *slot = Some(prepared);
                    }
                    completed += 1;
                    let pct = 5 + ((completed * 85) / total_pages.max(1)) as u8;
                    on_progress(pct.min(90));
                }
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(err);
                    }
                }
            }
        }
    });

    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    if let Some(err) = first_error {
        return Err(err);
    }
    let ordered: Vec<PreparedPage> = slots.into_iter().flatten().collect();
    if ordered.is_empty() {
        return Err(locale
            .pick("TIFF не содержит страниц", "TIFF contains no pages")
            .to_string());
    }
    Ok(Some(ordered))
}

pub fn export_tiff_to_pdf_with_progress<F>(
    req: &TiffToPdfRequest<'_>,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<Option<TiffToPdfOutcome>, String>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    on_progress(2);
    let original_bytes = fs::metadata(to_fs_path(req.source_path)).map_or(0, |meta| meta.len());
    let page_infos = index_tiff_pages(req.source_path)?;
    let total_pages = page_infos.len();
    on_progress(5);

    let safe_dpi = req.dpi.clamp(36, 600);
    let safe_quality = req.quality.clamp(1, 100);
    let Some(pages) = run_parallel_tiff_pipeline(
        req.source_path,
        total_pages,
        safe_dpi,
        safe_quality,
        req.locale,
        cancel,
        &mut on_progress,
    )?
    else {
        return Ok(None);
    };

    let pages_exported = pages.len();
    let output_path = if let Some(explicit) = req.target_path {
        explicit.to_path_buf()
    } else {
        let parent = req.source_path.parent().unwrap_or_else(|| Path::new(""));
        let stem = req.source_path.file_stem().map_or_else(
            || "document".to_string(),
            |s| s.to_string_lossy().into_owned(),
        );
        let reserved = Mutex::new(HashSet::new());
        reserve_named_output_path(parent, &stem, "pdf", &reserved)
    };

    on_progress(92);
    let output_bytes = save_pdf_pages_atomic(pages, &output_path, req.locale)?;
    on_progress(100);
    Ok(Some(TiffToPdfOutcome {
        output_path,
        pages_exported,
        original_bytes,
        output_bytes,
    }))
}

fn prepare_tiff_image_dir(
    target: &TiffToImagesTarget,
    stem: &str,
    expected_pages: usize,
    reserved: &Mutex<HashSet<String>>,
    locale: MessageLocale,
) -> Result<(Option<PathBuf>, Option<PathBuf>), String> {
    match target {
        TiffToImagesTarget::SingleFile(path) => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(to_fs_path(parent)).map_err(|err| err.to_string())?;
            }
            Ok((None, None))
        }
        TiffToImagesTarget::Directory {
            base_dir,
            use_subfolder,
        } => {
            if expected_pages > 1 && *use_subfolder {
                let anchor = base_dir.join(format!("{stem}.tif"));
                let created = reserve_output_dir(&anchor, reserved, locale)?;
                Ok((Some(created.clone()), Some(created)))
            } else {
                fs::create_dir_all(to_fs_path(base_dir)).map_err(|err| err.to_string())?;
                Ok((Some(base_dir.clone()), None))
            }
        }
    }
}

struct TiffImageSaveCtx<'a> {
    req: &'a TiffToImagesRequest<'a>,
    encode_settings: &'a ResizerSettings,
    out_dir: Option<&'a Path>,
    stem: &'a str,
    total_pages: usize,
    expected_pages: usize,
    reserved: &'a Mutex<HashSet<String>>,
    single_written: &'a Mutex<Option<PathBuf>>,
}

fn resolve_tiff_image_output_path(ctx: &TiffImageSaveCtx<'_>, page_index: usize) -> PathBuf {
    let ext = ctx.req.format.extension();
    match &ctx.req.target {
        TiffToImagesTarget::SingleFile(path) => path.clone(),
        TiffToImagesTarget::Directory { use_subfolder, .. } => {
            let dir = ctx.out_dir.unwrap_or_else(|| Path::new(""));
            let page_num = page_index + 1;
            if ctx.expected_pages > 1 && *use_subfolder {
                dir.join(format_page_filename(
                    ctx.stem,
                    page_num,
                    ctx.total_pages,
                    ext,
                ))
            } else if ctx.expected_pages == 1 && ctx.total_pages <= 1 {
                reserve_named_output_path(dir, ctx.stem, ext, ctx.reserved)
            } else {
                let page_stem = format_page_stem(ctx.stem, page_num, ctx.total_pages);
                reserve_named_output_path(dir, &page_stem, ext, ctx.reserved)
            }
        }
    }
}

fn save_tiff_frame_as_image(
    ctx: &TiffImageSaveCtx<'_>,
    page_index: usize,
    frame: TiffRgbaPage,
) -> Result<u64, String> {
    let rgba = RgbaImage::from_raw(frame.width, frame.height, frame.pixels).ok_or_else(|| {
        ctx.req
            .locale
            .pick("Некорректный кадр страницы TIFF", "Invalid TIFF page frame")
            .to_string()
    })?;
    let raw_img = DynamicImage::ImageRgba8(rgba);
    let prepared = if let Some((limit, mode)) = ctx.req.resize_target {
        resize_to_target(raw_img, limit.max(1), mode, true)
    } else {
        raw_img
    };
    let out_path = resolve_tiff_image_output_path(ctx, page_index);
    let written = save_image_atomic(&prepared, &out_path, ctx.encode_settings, ctx.req.locale)
        .map_err(|err| err.to_string())?;
    if ctx.expected_pages == 1 {
        let mut slot = ctx
            .single_written
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *slot = Some(out_path);
    }
    Ok(written)
}

fn run_parallel_tiff_images_pipeline<F>(
    ctx: &TiffImageSaveCtx<'_>,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<Option<(usize, u64)>, String>
where
    F: FnMut(u8),
{
    let channel_cap = (rayon::current_num_threads() * 2).clamp(4, 12);
    let (raw_tx, raw_rx) = mpsc::sync_channel::<Result<(usize, TiffRgbaPage), String>>(channel_cap);
    let (done_tx, done_rx) = mpsc::channel::<Result<u64, String>>();
    let failed_flag = AtomicBool::new(false);
    let output_bytes = AtomicU64::new(0);
    let mut completed = 0usize;
    let mut first_error: Option<String> = None;

    std::thread::scope(|scope| {
        let failed_ref = &failed_flag;
        scope.spawn(move || {
            if let Some(target_idx) = ctx.req.single_page_index {
                let page_res = catch_tiff_panic(ctx.req.locale, || {
                    decode_tiff_page(ctx.req.source_path, target_idx)
                });
                let _ = raw_tx.send(page_res.map(|frame| (target_idx, frame)));
                return;
            }
            let mut decoder = match open_tiff_decoder(ctx.req.source_path) {
                Ok(dec) => dec,
                Err(err) => {
                    let _ = raw_tx.send(Err(err));
                    return;
                }
            };
            for page_idx in 0..ctx.total_pages {
                if cancel.load(Ordering::Relaxed) || failed_ref.load(Ordering::Relaxed) {
                    break;
                }
                let page_res = catch_tiff_panic(ctx.req.locale, || {
                    decode_current_ifd_frame(&mut decoder, ctx.req.source_path, page_idx)
                });
                let is_err = page_res.is_err();
                if raw_tx
                    .send(page_res.map(|frame| (page_idx, frame)))
                    .is_err()
                    || is_err
                {
                    break;
                }
                if page_idx + 1 < ctx.total_pages
                    && let Err(err) = decoder.next_image()
                {
                    let _ = raw_tx.send(Err(format!(
                        "TIFF seek to page {} failed: {err}",
                        page_idx + 1
                    )));
                    break;
                }
            }
        });

        scope.spawn(move || {
            raw_rx
                .into_iter()
                .par_bridge()
                .for_each_with(done_tx, |tx, item| {
                    if cancel.load(Ordering::Relaxed) || failed_ref.load(Ordering::Relaxed) {
                        return;
                    }
                    let res = match item {
                        Ok((idx, frame)) => catch_tiff_panic(ctx.req.locale, || {
                            save_tiff_frame_as_image(ctx, idx, frame)
                        }),
                        Err(err) => Err(err),
                    };
                    if res.is_err() {
                        failed_ref.store(true, Ordering::Relaxed);
                    }
                    let _ = tx.send(res);
                });
        });

        for res in done_rx {
            match res {
                Ok(bytes) => {
                    completed += 1;
                    output_bytes.fetch_add(bytes, Ordering::Relaxed);
                    let pct = 5 + ((completed * 93) / ctx.expected_pages.max(1)) as u8;
                    on_progress(pct.min(98));
                }
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(err);
                    }
                }
            }
        }
    });

    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    if let Some(err) = first_error {
        return Err(err);
    }
    Ok(Some((completed, output_bytes.into_inner())))
}

pub fn export_tiff_to_images_with_progress<F>(
    req: &TiffToImagesRequest<'_>,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<Option<TiffToImagesOutcome>, String>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    on_progress(2);
    let page_infos = index_tiff_pages(req.source_path)?;
    let total_pages = page_infos.len();
    if let Some(idx) = req.single_page_index
        && idx >= total_pages
    {
        return Err(format!(
            "TIFF page index {idx} out of bounds ({total_pages})"
        ));
    }
    let expected_pages = if req.single_page_index.is_some() {
        1
    } else {
        total_pages
    };
    let stem = req.source_path.file_stem().map_or_else(
        || "document".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let reserved = Mutex::new(HashSet::new());
    let (out_dir, created_dir) =
        prepare_tiff_image_dir(&req.target, &stem, expected_pages, &reserved, req.locale)?;
    let (target_width, resize_mode) = req.resize_target.unwrap_or((1, ResizeMode::Width));
    let encode_settings = ResizerSettings {
        format: req.format,
        target_width: target_width.max(1),
        resize_mode,
        no_upscale: true,
        quality: req.quality.clamp(1, 100),
        ..ResizerSettings::default()
    };
    let single_written = Mutex::new(None);
    let ctx = TiffImageSaveCtx {
        req,
        encode_settings: &encode_settings,
        out_dir: out_dir.as_deref(),
        stem: &stem,
        total_pages,
        expected_pages,
        reserved: &reserved,
        single_written: &single_written,
    };
    on_progress(5);
    let run_res = run_parallel_tiff_images_pipeline(&ctx, cancel, &mut on_progress);
    let (pages_exported, output_bytes) = match run_res {
        Ok(Some(stats)) if stats.0 > 0 => stats,
        Ok(None) => {
            if let Some(dir) = created_dir {
                let _ = fs::remove_dir(to_fs_path(&dir));
            }
            return Ok(None);
        }
        Ok(Some(_)) => {
            if let Some(dir) = created_dir {
                let _ = fs::remove_dir(to_fs_path(&dir));
            }
            return Err(req
                .locale
                .pick("TIFF не содержит страниц", "TIFF contains no pages")
                .to_string());
        }
        Err(err) => {
            if let Some(dir) = created_dir {
                let _ = fs::remove_dir(to_fs_path(&dir));
            }
            return Err(err);
        }
    };

    on_progress(100);
    let output_location = match &req.target {
        TiffToImagesTarget::SingleFile(path) => path.clone(),
        TiffToImagesTarget::Directory { .. } => single_written
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
            .or(out_dir)
            .unwrap_or_default(),
    };
    Ok(Some(TiffToImagesOutcome {
        output_location,
        pages_exported,
        output_bytes,
    }))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use image::GenericImageView;
    use lopdf::Document;
    use tiff::encoder::TiffEncoder;
    use tiff::encoder::colortype::RGB8;

    use crate::settings::{MessageLocale, OutputFormat, ResizeMode};

    use super::{
        TiffToImagesRequest, TiffToImagesTarget, TiffToPdfRequest,
        export_tiff_to_images_with_progress, export_tiff_to_pdf_with_progress,
    };

    static TIFF_IO_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TIFF_IO_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_tiff_io_test_{label}_{}_{seq}",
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

    #[test]
    fn parallel_tiff_to_pdf_preserves_page_order_progress_and_cancel() {
        let dir = TempDir::new("parallel_pdf");
        let tiff_path = dir.path.join("multi.tif");
        {
            let mut file = File::create(&tiff_path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            enc.write_image::<RGB8>(120, 80, &[220, 20, 20].repeat(120 * 80))
                .unwrap();
            enc.write_image::<RGB8>(80, 120, &[20, 220, 20].repeat(80 * 120))
                .unwrap();
            enc.write_image::<RGB8>(100, 100, &[20, 20, 220].repeat(100 * 100))
                .unwrap();
        }

        let cancel = AtomicBool::new(false);
        let mut progress_steps = Vec::new();
        let req = TiffToPdfRequest {
            source_path: &tiff_path,
            target_path: None,
            dpi: 200,
            quality: 80,
            locale: MessageLocale::En,
        };
        let out = export_tiff_to_pdf_with_progress(&req, &cancel, |pct| progress_steps.push(pct))
            .unwrap()
            .expect("export should succeed");
        assert_eq!(out.pages_exported, 3);
        assert_eq!(out.output_path, dir.path.join("multi.pdf"));
        assert_eq!(progress_steps.last().copied(), Some(100));
        assert!(progress_steps.windows(2).all(|w| w[0] <= w[1]));

        let doc = Document::load(&out.output_path).unwrap();
        assert_eq!(doc.get_pages().len(), 3);

        let cancelled = AtomicBool::new(true);
        let aborted = export_tiff_to_pdf_with_progress(&req, &cancelled, |_| {}).unwrap();
        assert!(aborted.is_none());
    }

    #[test]
    fn parallel_tiff_to_images_exports_single_all_subfolder_and_honors_cancel() {
        let dir = TempDir::new("parallel_imgs");
        let tiff_path = dir.path.join("scan.tif");
        {
            let mut file = File::create(&tiff_path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            enc.write_image::<RGB8>(120, 80, &[220, 20, 20].repeat(120 * 80))
                .unwrap();
            enc.write_image::<RGB8>(80, 120, &[20, 220, 20].repeat(80 * 120))
                .unwrap();
        }

        let cancel = AtomicBool::new(false);
        let single_out = dir.path.join("page2.png");
        let single_req = TiffToImagesRequest {
            source_path: &tiff_path,
            single_page_index: Some(1),
            target: TiffToImagesTarget::SingleFile(single_out.clone()),
            format: OutputFormat::Png,
            quality: 90,
            resize_target: None,
            locale: MessageLocale::En,
        };
        let page_outcome = export_tiff_to_images_with_progress(&single_req, &cancel, |_| {})
            .unwrap()
            .expect("single page export should succeed");
        assert_eq!(page_outcome.pages_exported, 1);
        assert_eq!(image::open(&single_out).unwrap().dimensions(), (80, 120));

        let all_req = TiffToImagesRequest {
            source_path: &tiff_path,
            single_page_index: None,
            target: TiffToImagesTarget::Directory {
                base_dir: dir.path.clone(),
                use_subfolder: true,
            },
            format: OutputFormat::Jpg,
            quality: 85,
            resize_target: Some((60, ResizeMode::MaxSide)),
            locale: MessageLocale::En,
        };
        let mut steps = Vec::new();
        let batch_outcome =
            export_tiff_to_images_with_progress(&all_req, &cancel, |pct| steps.push(pct))
                .unwrap()
                .expect("all pages export should succeed");
        assert_eq!(batch_outcome.pages_exported, 2);
        assert_eq!(batch_outcome.output_location, dir.path.join("scan"));
        assert_eq!(
            image::open(dir.path.join("scan").join("scan_001.jpg"))
                .unwrap()
                .dimensions(),
            (60, 40)
        );
        assert_eq!(steps.last().copied(), Some(100));
        assert!(steps.windows(2).all(|win| win[0] <= win[1]));

        let cancelled = AtomicBool::new(true);
        assert!(
            export_tiff_to_images_with_progress(&all_req, &cancelled, |_| {})
                .unwrap()
                .is_none()
        );
    }
}
