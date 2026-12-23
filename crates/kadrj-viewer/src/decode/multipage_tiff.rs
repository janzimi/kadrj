//! Lazy multi-page `TIFF` decoder: fast `IFD` directory indexing + on-demand page decoding.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use image::{DynamicImage, RgbaImage};
use kadrj_resizer::fs_ops::to_fs_path;
use tiff::ColorType;
use tiff::decoder::{Decoder, DecodingResult, Limits};
use tiff::tags::Tag;

use super::exif_meta::{apply_exif_orientation, orientation_swaps_axes};
use super::{DecodeError, DecodedMedia, RgbaFrame};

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
) -> Result<BytePatch, DecodeError> {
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
        _ => Err(DecodeError::new(
            "unsupported TIFF PhotometricInterpretation field type",
        )),
    }
}

fn scan_classic_ifd(
    reader: &mut BufReader<File>,
    mut ifd_offset: u64,
    page_index: usize,
    little_endian: bool,
) -> Result<BytePatch, DecodeError> {
    for current_idx in 0..=page_index {
        if ifd_offset == 0 {
            return Err(DecodeError::new("TIFF IFD offset missing for target page"));
        }
        reader
            .seek(SeekFrom::Start(ifd_offset))
            .map_err(|err| DecodeError::new(format!("TIFF IFD seek failed: {err}")))?;
        let mut count_buf = [0u8; 2];
        reader
            .read_exact(&mut count_buf)
            .map_err(|err| DecodeError::new(format!("TIFF IFD count read failed: {err}")))?;
        let entry_count = u64::from(read_u16_endian(count_buf, little_endian));

        if current_idx == page_index {
            for idx in 0..entry_count {
                let entry_offset = ifd_offset + 2 + idx * 12;
                let mut entry = [0u8; 12];
                reader.read_exact(&mut entry).map_err(|err| {
                    DecodeError::new(format!("TIFF IFD entry read failed: {err}"))
                })?;
                let tag_id = read_u16_endian([entry[0], entry[1]], little_endian);
                let field_type = read_u16_endian([entry[2], entry[3]], little_endian);
                let count =
                    read_u32_endian([entry[4], entry[5], entry[6], entry[7]], little_endian);
                if tag_id == TAG_PHOTOMETRIC && count == 1 {
                    return make_black_is_zero_patch(entry_offset + 8, field_type, little_endian);
                }
            }
            return Err(DecodeError::new(
                "TIFF PhotometricInterpretation tag not found",
            ));
        }
        reader
            .seek(SeekFrom::Start(ifd_offset + 2 + entry_count * 12))
            .map_err(|err| DecodeError::new(format!("TIFF next IFD seek failed: {err}")))?;
        let mut next_buf = [0u8; 4];
        reader
            .read_exact(&mut next_buf)
            .map_err(|err| DecodeError::new(format!("TIFF next IFD read failed: {err}")))?;
        ifd_offset = u64::from(read_u32_endian(next_buf, little_endian));
    }
    Err(DecodeError::new("TIFF target IFD not found"))
}

fn scan_bigtiff_ifd(
    reader: &mut BufReader<File>,
    mut ifd_offset: u64,
    page_index: usize,
    little_endian: bool,
) -> Result<BytePatch, DecodeError> {
    for current_idx in 0..=page_index {
        if ifd_offset == 0 {
            return Err(DecodeError::new(
                "BigTIFF IFD offset missing for target page",
            ));
        }
        reader
            .seek(SeekFrom::Start(ifd_offset))
            .map_err(|err| DecodeError::new(format!("BigTIFF IFD seek failed: {err}")))?;
        let mut count_buf = [0u8; 8];
        reader
            .read_exact(&mut count_buf)
            .map_err(|err| DecodeError::new(format!("BigTIFF IFD count read failed: {err}")))?;
        let entry_count = read_u64_endian(count_buf, little_endian);

        if current_idx == page_index {
            for idx in 0..entry_count {
                let entry_offset = ifd_offset + 8 + idx * 20;
                let mut entry = [0u8; 20];
                reader.read_exact(&mut entry).map_err(|err| {
                    DecodeError::new(format!("BigTIFF IFD entry read failed: {err}"))
                })?;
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
            return Err(DecodeError::new(
                "BigTIFF PhotometricInterpretation tag not found",
            ));
        }
        reader
            .seek(SeekFrom::Start(ifd_offset + 8 + entry_count * 20))
            .map_err(|err| DecodeError::new(format!("BigTIFF next IFD seek failed: {err}")))?;
        let mut next_buf = [0u8; 8];
        reader
            .read_exact(&mut next_buf)
            .map_err(|err| DecodeError::new(format!("BigTIFF next IFD read failed: {err}")))?;
        ifd_offset = read_u64_endian(next_buf, little_endian);
    }
    Err(DecodeError::new("BigTIFF target IFD not found"))
}

fn find_photometric_patch(path: &Path, page_index: usize) -> Result<BytePatch, DecodeError> {
    let file = File::open(to_fs_path(path))
        .map_err(|err| DecodeError::new(format!("TIFF open failed: {err}")))?;
    let mut reader = BufReader::new(file);
    let mut hdr = [0u8; 4];
    reader
        .read_exact(&mut hdr)
        .map_err(|err| DecodeError::new(format!("TIFF header read failed: {err}")))?;
    let little_endian = match &hdr[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Err(DecodeError::new("invalid TIFF byte order header")),
    };
    match read_u16_endian([hdr[2], hdr[3]], little_endian) {
        TIFF_CLASSIC_MAGIC => {
            let mut first = [0u8; 4];
            reader
                .read_exact(&mut first)
                .map_err(|err| DecodeError::new(format!("TIFF IFD offset read failed: {err}")))?;
            let offset = u64::from(read_u32_endian(first, little_endian));
            scan_classic_ifd(&mut reader, offset, page_index, little_endian)
        }
        TIFF_BIG_MAGIC => {
            let mut extra = [0u8; 12];
            reader
                .read_exact(&mut extra)
                .map_err(|err| DecodeError::new(format!("BigTIFF header read failed: {err}")))?;
            let offset = read_u64_endian(
                [
                    extra[4], extra[5], extra[6], extra[7], extra[8], extra[9], extra[10],
                    extra[11],
                ],
                little_endian,
            );
            scan_bigtiff_ifd(&mut reader, offset, page_index, little_endian)
        }
        _ => Err(DecodeError::new("unsupported TIFF version magic")),
    }
}

fn decode_patched_ifd_samples(
    path: &Path,
    page_index: usize,
) -> Result<DecodingResult, DecodeError> {
    let byte_override = find_photometric_patch(path, page_index)?;
    let file = File::open(to_fs_path(path))
        .map_err(|err| DecodeError::new(format!("TIFF open failed: {err}")))?;
    let patched = PatchedReader {
        inner: BufReader::new(file),
        pos: 0,
        patch: byte_override,
    };
    let mut decoder = Decoder::new(patched)
        .map(|dec| dec.with_limits(tiff_limits()))
        .map_err(|err| DecodeError::new(format!("TIFF patched decoder init failed: {err}")))?;
    if page_index > 0 {
        decoder.seek_to_image(page_index).map_err(|err| {
            DecodeError::new(format!(
                "TIFF patched seek to page {page_index} failed: {err}"
            ))
        })?;
    }
    decoder
        .read_image()
        .map_err(|err| DecodeError::new(format!("TIFF palette/mask decode failed: {err}")))
}

fn tiff_limits() -> Limits {
    let mut limits = Limits::default();
    limits.decoding_buffer_size = 512 * 1024 * 1024;
    limits.intermediate_buffer_size = 256 * 1024 * 1024;
    limits.ifd_value_size = 16 * 1024 * 1024;
    limits
}

fn open_tiff_decoder(path: &Path) -> Result<Decoder<BufReader<File>>, DecodeError> {
    let file = File::open(to_fs_path(path))
        .map_err(|err| DecodeError::new(format!("TIFF open failed: {err}")))?;
    Decoder::new(BufReader::new(file))
        .map(|dec| dec.with_limits(tiff_limits()))
        .map_err(|err| DecodeError::new(format!("TIFF header parse failed: {err}")))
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

fn read_ifd_page_info(decoder: &mut Decoder<BufReader<File>>) -> Result<TiffPageInfo, DecodeError> {
    let (raw_w, raw_h) = decoder
        .dimensions()
        .map_err(|err| DecodeError::new(format!("TIFF dimensions failed: {err}")))?;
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

pub fn index_tiff_pages(path: &Path) -> Result<Vec<TiffPageInfo>, DecodeError> {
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
        return Err(DecodeError::new("TIFF contains zero readable pages"));
    }
    Ok(pages)
}

fn float_to_u8(val: f64) -> u8 {
    if val.is_finite() {
        (val.clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        0
    }
}

fn result_to_u8_samples(result: DecodingResult) -> Result<Vec<u8>, DecodeError> {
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
        DecodingResult::I64(_) => Err(DecodeError::new(
            "unsupported 64-bit signed TIFF pixel format",
        )),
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
    if matches!(bits, 1 | 2 | 4) && samples.len() < pixel_count {
        let unpacked = unpack_subbyte_rows(samples, raw_w, raw_h, u16::from(bits), fill_lsb);
        let max_val = u16::from((1u8 << bits) - 1);
        for val in unpacked.into_iter().take(pixel_count) {
            let gray = ((u16::from(val) * 255) / max_val) as u8;
            rgba.extend_from_slice(&[gray, gray, gray, 255]);
        }
        return rgba;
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
) -> Result<Vec<u8>, DecodeError> {
    if color_map.len() < 3 || !color_map.len().is_multiple_of(3) {
        return Err(DecodeError::new("invalid TIFF palette color map"));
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
) -> Result<Vec<u8>, DecodeError> {
    let color_map = decoder
        .get_tag(Tag::ColorMap)
        .and_then(tiff::decoder::ifd::Value::into_u16_vec)
        .map_err(|err| DecodeError::new(format!("TIFF ColorMap read failed: {err}")))?;
    let (raw_w, raw_h) = dims;
    let pixel_count = (raw_w as usize)
        .checked_mul(raw_h as usize)
        .ok_or_else(|| DecodeError::new("TIFF page dimensions overflow"))?;

    match raw_image {
        DecodingResult::U16(indices) => palette_indices_to_rgba(
            indices.into_iter().map(usize::from),
            pixel_count,
            &color_map,
        ),
        other => {
            let bytes = result_to_u8_samples(other)?;
            if matches!(bits_per_sample, 1 | 2 | 4) && bytes.len() < pixel_count {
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
) -> Result<Vec<u8>, DecodeError> {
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
        _ => Err(DecodeError::new(format!(
            "unsupported TIFF color type: {color_type:?}"
        ))),
    }
}

fn decode_current_ifd_frame(
    decoder: &mut Decoder<BufReader<File>>,
    path: &Path,
    page_index: usize,
) -> Result<RgbaFrame, DecodeError> {
    let (raw_w, raw_h) = decoder
        .dimensions()
        .map_err(|err| DecodeError::new(format!("TIFF page dimensions failed: {err}")))?;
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
            .map_err(|err| DecodeError::new(format!("TIFF color type failed: {err}")))?;
        let raw_image = decoder
            .read_image()
            .map_err(|err| DecodeError::new(format!("TIFF page decode failed: {err}")))?;
        if matches!(color_type, ColorType::Palette(_)) {
            decode_palette_rgba(decoder, dims, bits_per_sample, fill_lsb, raw_image)?
        } else {
            let samples = result_to_u8_samples(raw_image)?;
            samples_to_rgba(color_type, &samples, dims, fill_lsb)?
        }
    };

    if orientation == 1 {
        return RgbaFrame::new(raw_w, raw_h, rgba);
    }

    let img = RgbaImage::from_raw(raw_w, raw_h, rgba)
        .ok_or_else(|| DecodeError::new("TIFF RGBA buffer size mismatch"))?;
    let oriented = apply_exif_orientation(DynamicImage::ImageRgba8(img), orientation);
    Ok(RgbaFrame::from_dynamic_image(&oriented))
}

#[derive(Debug, Clone)]
pub struct LazyTiffDocument {
    path: PathBuf,
    pages: Vec<TiffPageInfo>,
    first_page: RgbaFrame,
}

impl LazyTiffDocument {
    pub fn decode_first_page(path: &Path) -> Result<RgbaFrame, DecodeError> {
        let mut decoder = open_tiff_decoder(path)?;
        decode_current_ifd_frame(&mut decoder, path, 0)
    }

    pub fn open(path: &Path) -> Result<Self, DecodeError> {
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

        Ok(Self {
            path: path.to_path_buf(),
            pages,
            first_page,
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn pages(&self) -> &[TiffPageInfo] {
        &self.pages
    }

    #[must_use]
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    #[must_use]
    pub fn page_dimensions(&self, page_index: usize) -> Option<(u32, u32)> {
        self.pages
            .get(page_index)
            .map(|info| (info.width, info.height))
    }

    #[must_use]
    pub const fn first_page(&self) -> &RgbaFrame {
        &self.first_page
    }

    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        self.first_page.estimated_bytes()
    }

    pub fn decode_page(&self, page_index: usize) -> Result<RgbaFrame, DecodeError> {
        if page_index >= self.pages.len() {
            return Err(DecodeError::new(format!(
                "TIFF page index {page_index} out of bounds ({})",
                self.pages.len()
            )));
        }
        if page_index == 0 {
            return Ok(self.first_page.clone());
        }
        let mut decoder = open_tiff_decoder(&self.path)?;
        decoder.seek_to_image(page_index).map_err(|err| {
            DecodeError::new(format!("TIFF seek to page {page_index} failed: {err}"))
        })?;
        decode_current_ifd_frame(&mut decoder, &self.path, page_index)
    }
}

pub fn probe_tiff_dimensions(path: &Path) -> Result<(u32, u32), DecodeError> {
    let mut decoder = open_tiff_decoder(path)?;
    let info = read_ifd_page_info(&mut decoder)?;
    Ok((info.width, info.height))
}

pub fn decode_tiff_path(path: &Path) -> Result<DecodedMedia, DecodeError> {
    let doc = LazyTiffDocument::open(path)?;
    if doc.page_count() <= 1 {
        return Ok(DecodedMedia::Static(doc.first_page));
    }
    Ok(DecodedMedia::MultiPageTiff(doc))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tiff::encoder::TiffEncoder;
    use tiff::encoder::colortype::RGB8;

    use crate::decode::DecodedMedia;

    use super::{LazyTiffDocument, decode_tiff_path, index_tiff_pages};

    static TIFF_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TIFF_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_tiff_test_{label}_{}_{seq}",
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
    fn indexes_and_lazily_decodes_multipage_tiff_pages() {
        let dir = TempDir::new("multipage");
        let tiff_path = dir.path.join("scan.tif");
        {
            let mut file = File::create(&tiff_path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            enc.write_image::<RGB8>(16, 10, &[200, 10, 10].repeat(16 * 10))
                .unwrap();
            enc.write_image::<RGB8>(24, 12, &[10, 200, 10].repeat(24 * 12))
                .unwrap();
            enc.write_image::<RGB8>(12, 20, &[10, 10, 200].repeat(12 * 20))
                .unwrap();
        }

        let indexed = index_tiff_pages(&tiff_path).unwrap();
        assert_eq!(indexed.len(), 3);
        assert_eq!((indexed[0].width, indexed[0].height), (16, 10));
        assert_eq!((indexed[1].width, indexed[1].height), (24, 12));
        assert_eq!((indexed[2].width, indexed[2].height), (12, 20));

        let doc = LazyTiffDocument::open(&tiff_path).unwrap();
        assert_eq!(doc.page_count(), 3);
        assert_eq!(&doc.first_page().pixels[0..4], &[200, 10, 10, 255]);

        let page1 = doc.decode_page(1).unwrap();
        assert_eq!((page1.width, page1.height), (24, 12));
        assert_eq!(&page1.pixels[0..4], &[10, 200, 10, 255]);

        let page2 = doc.decode_page(2).unwrap();
        assert_eq!((page2.width, page2.height), (12, 20));
        assert_eq!(&page2.pixels[0..4], &[10, 10, 200, 255]);

        assert!(doc.decode_page(3).is_err());

        let media = decode_tiff_path(&tiff_path).unwrap();
        assert_eq!(media.page_count(), 3);
        assert!(matches!(media, DecodedMedia::MultiPageTiff(_)));
    }

    fn push_ifd_entry(buf: &mut Vec<u8>, tag: u16, field_type: u16, count: u32, value: u32) {
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&field_type.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn decodes_8bit_rgb_palette_tiff_despite_tiff_colortype_rejection() {
        let dir = TempDir::new("palette8");
        let tiff_path = dir.path.join("palette.tiff");

        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"II");
        bytes.extend_from_slice(&42u16.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());

        let num_entries: u16 = 10;
        let pixel_offset = 8u32 + 2 + u32::from(num_entries) * 12 + 4;
        let colormap_offset = pixel_offset + 4;
        bytes.extend_from_slice(&num_entries.to_le_bytes());
        push_ifd_entry(&mut bytes, 256, 4, 1, 2); // ImageWidth = 2
        push_ifd_entry(&mut bytes, 257, 4, 1, 2); // ImageLength = 2
        push_ifd_entry(&mut bytes, 258, 3, 1, 8); // BitsPerSample = 8
        push_ifd_entry(&mut bytes, 259, 3, 1, 1); // Compression = None
        push_ifd_entry(&mut bytes, 262, 3, 1, 3); // Photometric = RGBPalette
        push_ifd_entry(&mut bytes, 273, 4, 1, pixel_offset); // StripOffsets
        push_ifd_entry(&mut bytes, 277, 3, 1, 1); // SamplesPerPixel = 1
        push_ifd_entry(&mut bytes, 278, 4, 1, 2); // RowsPerStrip = 2
        push_ifd_entry(&mut bytes, 279, 4, 1, 4); // StripByteCounts = 4
        push_ifd_entry(&mut bytes, 320, 3, 768, colormap_offset); // ColorMap
        bytes.extend_from_slice(&0u32.to_le_bytes());

        // 2x2 palette indices: [0 (red), 1 (green), 2 (blue), 0 (red)]
        bytes.extend_from_slice(&[0u8, 1, 2, 0]);
        let mut cmap = vec![0u16; 768];
        cmap[0] = 65535; // red channel for idx 0
        cmap[256 + 1] = 65535; // green channel for idx 1
        cmap[512 + 2] = 65535; // blue channel for idx 2
        for val in cmap {
            bytes.extend_from_slice(&val.to_le_bytes());
        }
        fs::write(&tiff_path, &bytes).unwrap();

        let media = decode_tiff_path(&tiff_path).unwrap();
        let frame = media.primary_frame();
        assert_eq!((frame.width, frame.height), (2, 2));
        assert_eq!(&frame.pixels[0..4], &[255, 0, 0, 255]);
        assert_eq!(&frame.pixels[4..8], &[0, 255, 0, 255]);
        assert_eq!(&frame.pixels[8..12], &[0, 0, 255, 255]);
        assert_eq!(&frame.pixels[12..16], &[255, 0, 0, 255]);
    }

    #[test]
    fn decodes_1bit_white_is_zero_packed_tiff() {
        let dir = TempDir::new("gray1");
        let tiff_path = dir.path.join("bilevel.tif");

        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"II");
        bytes.extend_from_slice(&42u16.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());

        let num_entries: u16 = 9;
        let pixel_offset = 8u32 + 2 + u32::from(num_entries) * 12 + 4;
        bytes.extend_from_slice(&num_entries.to_le_bytes());
        push_ifd_entry(&mut bytes, 256, 4, 1, 4); // ImageWidth = 4
        push_ifd_entry(&mut bytes, 257, 4, 1, 1); // ImageLength = 1
        push_ifd_entry(&mut bytes, 258, 3, 1, 1); // BitsPerSample = 1
        push_ifd_entry(&mut bytes, 259, 3, 1, 1); // Compression = None
        push_ifd_entry(&mut bytes, 262, 3, 1, 0); // Photometric = WhiteIsZero
        push_ifd_entry(&mut bytes, 273, 4, 1, pixel_offset);
        push_ifd_entry(&mut bytes, 277, 3, 1, 1);
        push_ifd_entry(&mut bytes, 278, 4, 1, 1);
        push_ifd_entry(&mut bytes, 279, 4, 1, 1);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        // Bits: 1010_0000 -> WhiteIsZero: [black, white, black, white]
        bytes.push(0b1010_0000);
        fs::write(&tiff_path, &bytes).unwrap();

        let media = decode_tiff_path(&tiff_path).unwrap();
        let frame = media.primary_frame();
        assert_eq!((frame.width, frame.height), (4, 1));
        assert_eq!(&frame.pixels[0..4], &[0, 0, 0, 255]);
        assert_eq!(&frame.pixels[4..8], &[255, 255, 255, 255]);
        assert_eq!(&frame.pixels[8..12], &[0, 0, 0, 255]);
        assert_eq!(&frame.pixels[12..16], &[255, 255, 255, 255]);
    }
}
