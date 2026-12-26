//! Pure-Rust PDF compression via `lopdf`, `FlateDecode`/`DCTDecode` recompression, and `SMask` downscaling.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use image::{GrayImage, ImageFormat, RgbImage};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId};
use rayon::prelude::*;

use crate::fs_ops::to_fs_path;
use crate::jpeg_opt::{encode_jpeg_gray, encode_jpeg_rgb};
use crate::resize::{resize_gray_fast, resize_rgb_fast};
use crate::settings::MessageLocale;

const MAX_DECOMPRESSED_BYTES: usize = 256 * 1024 * 1024;
const MAX_FORM_DEPTH: usize = 16;
const MAX_STATE_STACK: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfCompressOptions {
    pub dpi: u32,
    pub quality: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfCompressOutcome {
    Compressed {
        bytes: Vec<u8>,
        original_bytes: u64,
        compressed_bytes: u64,
        images_optimized: usize,
    },
    NotSmaller {
        original_bytes: u64,
        candidate_bytes: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PdfFilter {
    Flate,
    Dct,
}

#[derive(Debug, Clone)]
enum PdfColorSpace {
    Gray,
    Rgb,
    Cmyk,
    Indexed {
        base_channels: usize,
        hival: u8,
        palette: Vec<u8>,
    },
}

#[derive(Debug, Clone, Copy)]
struct FlateParms {
    predictor: u32,
    colors: Option<usize>,
    bpc: usize,
    columns: Option<usize>,
}

struct SmaskJob<'a> {
    id: ObjectId,
    width: u32,
    height: u32,
    bpc: usize,
    filters: Vec<PdfFilter>,
    flate_parms: Option<FlateParms>,
    raw_content: &'a [u8],
    orig_len: usize,
}

struct ImageJob<'a> {
    id: ObjectId,
    width: u32,
    height: u32,
    bpc: usize,
    color_space: PdfColorSpace,
    preserve_color_space: bool,
    invert_cmyk: bool,
    filters: Vec<PdfFilter>,
    flate_parms: Option<FlateParms>,
    raw_content: &'a [u8],
    orig_len: usize,
    display_pt: Option<(f64, f64)>,
    smask: Option<SmaskJob<'a>>,
}

struct UpdatedSmask {
    id: ObjectId,
    width: u32,
    height: u32,
    flate_bytes: Vec<u8>,
}

struct CompressedImage {
    id: ObjectId,
    width: u32,
    height: u32,
    cs_name: &'static [u8],
    preserve_color_space: bool,
    jpeg_bytes: Vec<u8>,
    updated_smask: Option<UpdatedSmask>,
}

enum DecodedRaster {
    Rgb(RgbImage),
    Gray(GrayImage),
}

struct WalkContext<'a> {
    doc: &'a Document,
    user_unit: f64,
    usage: &'a mut HashMap<ObjectId, (f64, f64)>,
    visited_forms: &'a mut HashSet<ObjectId>,
}

impl DecodedRaster {
    fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Rgb(img) => img.dimensions(),
            Self::Gray(img) => img.dimensions(),
        }
    }

    fn downscale_to_fit(self, max_w: u32, max_h: u32) -> (Self, bool) {
        let (width, height) = self.dimensions();
        if width == 0 || height == 0 || (width <= max_w && height <= max_h) {
            return (self, false);
        }

        let scale = (f64::from(max_w) / f64::from(width)).max(f64::from(max_h) / f64::from(height));
        if !scale.is_finite() || scale >= 1.0 {
            return (self, false);
        }

        let new_w = ((f64::from(width) * scale).round() as u32).clamp(1, width);
        let new_h = ((f64::from(height) * scale).round() as u32).clamp(1, height);
        if new_w == width && new_h == height {
            return (self, false);
        }

        let resized = match self {
            Self::Rgb(img) => Self::Rgb(resize_rgb_fast(&img, new_w, new_h)),
            Self::Gray(img) => Self::Gray(resize_gray_fast(&img, new_w, new_h)),
        };
        (resized, true)
    }

    fn encode_jpeg(&self, quality: u8) -> Option<(Vec<u8>, &'static [u8])> {
        let mut out = Vec::new();
        match self {
            Self::Rgb(img) => {
                encode_jpeg_rgb(img, &mut out, quality).ok()?;
                Some((out, b"DeviceRGB"))
            }
            Self::Gray(img) => {
                encode_jpeg_gray(img, &mut out, quality).ok()?;
                Some((out, b"DeviceGray"))
            }
        }
    }
}

#[must_use]
pub fn format_compressed_stem(stem: &str, dpi: u32, quality: u8) -> String {
    format!("{stem}_{dpi}_{quality}")
}

fn object_as_f64(obj: &Object) -> Option<f64> {
    match obj {
        Object::Integer(val) => Some(*val as f64),
        Object::Real(val) => Some(f64::from(*val)),
        _ => None,
    }
}

fn mat_mul(lhs: [f64; 6], rhs: [f64; 6]) -> [f64; 6] {
    [
        lhs[0] * rhs[0] + lhs[1] * rhs[2],
        lhs[0] * rhs[1] + lhs[1] * rhs[3],
        lhs[2] * rhs[0] + lhs[3] * rhs[2],
        lhs[2] * rhs[1] + lhs[3] * rhs[3],
        lhs[4] * rhs[0] + lhs[5] * rhs[2] + rhs[4],
        lhs[4] * rhs[1] + lhs[5] * rhs[3] + rhs[5],
    ]
}

fn resolve_obj<'a>(doc: &'a Document, mut obj: &'a Object) -> Option<&'a Object> {
    for _ in 0..8 {
        match obj {
            Object::Reference(id) => {
                obj = doc.get_object(*id).ok()?;
            }
            other => return Some(other),
        }
    }
    None
}

fn dict_i64(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<i64> {
    dict.get(key)
        .ok()
        .and_then(|obj| resolve_obj(doc, obj))
        .and_then(|obj| obj.as_i64().ok())
}

fn dict_u32(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<u32> {
    dict_i64(doc, dict, key).and_then(|val| u32::try_from(val).ok())
}

fn dict_usize(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<usize> {
    dict_i64(doc, dict, key).and_then(|val| usize::try_from(val).ok())
}

fn get_page_resources_dict(doc: &Document, page_id: ObjectId) -> Option<&Dictionary> {
    let mut current_id = Some(page_id);
    for _ in 0..16 {
        let id = current_id?;
        let dict = doc.get_object(id).ok()?.as_dict().ok()?;
        if let Ok(res_obj) = dict.get(b"Resources")
            && let Some(res_dict) = resolve_obj(doc, res_obj).and_then(|o| o.as_dict().ok())
        {
            return Some(res_dict);
        }
        current_id = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
    None
}

fn parse_matrix(obj: &Object) -> Option<[f64; 6]> {
    let arr = obj.as_array().ok()?;
    if arr.len() != 6 {
        return None;
    }
    let mut matrix = [0.0f64; 6];
    for (slot, item) in matrix.iter_mut().zip(arr.iter()) {
        let val = object_as_f64(item)?;
        if !val.is_finite() {
            return None;
        }
        *slot = val;
    }
    Some(matrix)
}

fn parse_cm_operands(operands: &[Object]) -> Option<[f64; 6]> {
    if operands.len() != 6 {
        return None;
    }
    let mut matrix = [0.0f64; 6];
    for (slot, operand) in matrix.iter_mut().zip(operands.iter()) {
        let val = object_as_f64(operand)?;
        if !val.is_finite() {
            return None;
        }
        *slot = val;
    }
    Some(matrix)
}

fn handle_do_operator(
    ctx: &mut WalkContext<'_>,
    op: &Operation,
    resources: Option<&Dictionary>,
    ctm: [f64; 6],
    depth: usize,
) {
    let Some(Object::Name(name)) = op.operands.first() else {
        return;
    };
    let Some(res_dict) = resources else {
        return;
    };
    let Some(xobjects) = res_dict
        .get(b"XObject")
        .ok()
        .and_then(|o| resolve_obj(ctx.doc, o))
        .and_then(|o| o.as_dict().ok())
    else {
        return;
    };
    let Some(xobj_id) = xobjects.get(name).ok().and_then(|o| o.as_reference().ok()) else {
        return;
    };
    let Some(stream) = ctx
        .doc
        .get_object(xobj_id)
        .ok()
        .and_then(|o| o.as_stream().ok())
    else {
        return;
    };
    let Some(subtype) = stream
        .dict
        .get(b"Subtype")
        .ok()
        .and_then(|o| resolve_obj(ctx.doc, o))
        .and_then(|o| o.as_name().ok())
    else {
        return;
    };

    if subtype == b"Image" {
        let width_pt = (ctm[0].hypot(ctm[1]) * ctx.user_unit).abs();
        let height_pt = (ctm[2].hypot(ctm[3]) * ctx.user_unit).abs();
        if width_pt.is_finite() && height_pt.is_finite() && width_pt > 0.0 && height_pt > 0.0 {
            ctx.usage
                .entry(xobj_id)
                .and_modify(|(max_w, max_h)| {
                    *max_w = max_w.max(width_pt);
                    *max_h = max_h.max(height_pt);
                })
                .or_insert((width_pt, height_pt));
        }
    } else if subtype == b"Form" && depth < MAX_FORM_DEPTH && ctx.visited_forms.insert(xobj_id) {
        let form_ctm = stream
            .dict
            .get(b"Matrix")
            .ok()
            .and_then(|o| resolve_obj(ctx.doc, o))
            .and_then(parse_matrix)
            .map_or(ctm, |m| mat_mul(m, ctm));
        let form_res = stream
            .dict
            .get(b"Resources")
            .ok()
            .and_then(|o| resolve_obj(ctx.doc, o))
            .and_then(|o| o.as_dict().ok())
            .or(resources);
        let form_bytes = if stream.dict.get(b"Filter").is_err() {
            Some(stream.content.clone())
        } else {
            stream.decompressed_content().ok()
        };
        if let Some(bytes) = form_bytes {
            walk_content_stream(ctx, &bytes, form_res, form_ctm, depth + 1);
        }
        ctx.visited_forms.remove(&xobj_id);
    }
}

fn walk_content_stream(
    ctx: &mut WalkContext<'_>,
    bytes: &[u8],
    resources: Option<&Dictionary>,
    initial_ctm: [f64; 6],
    depth: usize,
) {
    let Ok(content) = Content::decode(bytes) else {
        return;
    };

    let mut stack = Vec::with_capacity(8);
    stack.push(initial_ctm);
    let mut overflow_depth: usize = 0;

    for op in &content.operations {
        match op.operator.as_str() {
            "q" => {
                if overflow_depth == 0
                    && stack.len() < MAX_STATE_STACK
                    && let Some(&top) = stack.last()
                {
                    stack.push(top);
                } else {
                    overflow_depth = overflow_depth.saturating_add(1);
                }
            }
            "Q" => {
                if overflow_depth > 0 {
                    overflow_depth -= 1;
                } else if stack.len() > 1 {
                    stack.pop();
                }
            }
            "cm" if overflow_depth == 0 => {
                if let Some(matrix) = parse_cm_operands(&op.operands)
                    && let Some(top) = stack.last_mut()
                {
                    *top = mat_mul(matrix, *top);
                }
            }
            "Do" if overflow_depth == 0 => {
                let ctm = *stack.last().unwrap_or(&initial_ctm);
                handle_do_operator(ctx, op, resources, ctm, depth);
            }
            _ => {}
        }
    }
}

fn collect_image_display_sizes(doc: &Document) -> HashMap<ObjectId, (f64, f64)> {
    let mut usage = HashMap::new();
    let mut visited_forms = HashSet::new();

    for page_id in doc.get_pages().into_values() {
        let page_bytes = doc.get_page_content(page_id);
        if page_bytes.is_empty() {
            continue;
        }
        let user_unit = doc
            .get_object(page_id)
            .ok()
            .and_then(|o| o.as_dict().ok())
            .and_then(|d| d.get(b"UserUnit").ok())
            .and_then(|o| resolve_obj(doc, o))
            .and_then(object_as_f64)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(1.0);
        let resources = get_page_resources_dict(doc, page_id);
        let mut ctx = WalkContext {
            doc,
            user_unit,
            usage: &mut usage,
            visited_forms: &mut visited_forms,
        };
        walk_content_stream(
            &mut ctx,
            &page_bytes,
            resources,
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            0,
        );
    }

    usage
}

fn parse_filter_name(name: &[u8]) -> Option<PdfFilter> {
    match name {
        b"FlateDecode" | b"Fl" => Some(PdfFilter::Flate),
        b"DCTDecode" | b"DCT" => Some(PdfFilter::Dct),
        _ => None,
    }
}

fn extract_filters(doc: &Document, dict: &Dictionary) -> Option<Vec<PdfFilter>> {
    let Ok(filter_obj) = dict.get(b"Filter") else {
        return Some(Vec::new());
    };
    let resolved = resolve_obj(doc, filter_obj)?;
    match resolved {
        Object::Name(name) => Some(vec![parse_filter_name(name)?]),
        Object::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let name = resolve_obj(doc, item)?.as_name().ok()?;
                out.push(parse_filter_name(name)?);
            }
            Some(out)
        }
        _ => None,
    }
}

fn decode_parms_at<'a>(
    doc: &'a Document,
    dict: &'a Dictionary,
    filter_index: usize,
) -> Option<&'a Dictionary> {
    let parms_obj = dict.get(b"DecodeParms").ok()?;
    let resolved = resolve_obj(doc, parms_obj)?;
    match resolved {
        Object::Dictionary(d) if filter_index == 0 => Some(d),
        Object::Array(arr) => {
            let item = arr.get(filter_index)?;
            resolve_obj(doc, item)?.as_dict().ok()
        }
        _ => None,
    }
}

fn extract_flate_parms(
    doc: &Document,
    dict: &Dictionary,
    filter_index: usize,
) -> Option<FlateParms> {
    let parms_dict = decode_parms_at(doc, dict, filter_index)?;
    Some(FlateParms {
        predictor: dict_u32(doc, parms_dict, b"Predictor").unwrap_or(1),
        colors: dict_usize(doc, parms_dict, b"Colors"),
        bpc: dict_usize(doc, parms_dict, b"BitsPerComponent").unwrap_or(8),
        columns: dict_usize(doc, parms_dict, b"Columns"),
    })
}

fn dct_has_zero_color_transform(doc: &Document, dict: &Dictionary, dct_index: usize) -> bool {
    let Some(parms_dict) = decode_parms_at(doc, dict, dct_index) else {
        return false;
    };
    dict_i64(doc, parms_dict, b"ColorTransform") == Some(0)
}

fn smask_has_matte(doc: &Document, dict: &Dictionary) -> bool {
    let Ok(smask_obj) = dict.get(b"SMask") else {
        return false;
    };
    resolve_obj(doc, smask_obj)
        .and_then(|o| o.as_stream().ok())
        .is_some_and(|s| s.dict.get(b"Matte").is_ok())
}

fn decompress_zlib_limited(input: &[u8], max_bytes: usize) -> Option<Vec<u8>> {
    let mut decoder = ZlibDecoder::new(input).take((max_bytes as u64).saturating_add(1));
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).ok()?;
    if out.len() > max_bytes {
        return None;
    }
    Some(out)
}

fn icc_range_is_unit(doc: &Document, dict: &Dictionary, channels: usize) -> bool {
    let Ok(range_obj) = dict.get(b"Range") else {
        return true;
    };
    let Some(arr) = resolve_obj(doc, range_obj).and_then(|o| o.as_array().ok()) else {
        return false;
    };
    if arr.len() != channels * 2 {
        return false;
    }
    for pair in arr.as_chunks::<2>().0 {
        let Some(range_min) = resolve_obj(doc, &pair[0]).and_then(object_as_f64) else {
            return false;
        };
        let Some(range_max) = resolve_obj(doc, &pair[1]).and_then(object_as_f64) else {
            return false;
        };
        if range_min.abs() > 1e-4 || (range_max - 1.0).abs() > 1e-4 {
            return false;
        }
    }
    true
}

fn parse_icc_color_space(doc: &Document, arr: &[Object]) -> Option<(PdfColorSpace, bool)> {
    let icc_stream = resolve_obj(doc, arr.get(1)?)?.as_stream().ok()?;
    let components = dict_i64(doc, &icc_stream.dict, b"N")?;
    match components {
        1 if icc_range_is_unit(doc, &icc_stream.dict, 1) => Some((PdfColorSpace::Gray, true)),
        3 if icc_range_is_unit(doc, &icc_stream.dict, 3) => Some((PdfColorSpace::Rgb, true)),
        4 if icc_range_is_unit(doc, &icc_stream.dict, 4) => Some((PdfColorSpace::Cmyk, false)),
        _ => None,
    }
}

fn parse_indexed_color_space(doc: &Document, arr: &[Object]) -> Option<(PdfColorSpace, bool)> {
    let (base, _) = parse_color_space(doc, arr.get(1)?)?;
    let base_channels = match base {
        PdfColorSpace::Gray => 1,
        PdfColorSpace::Rgb => 3,
        _ => return None,
    };
    let hival_raw = resolve_obj(doc, arr.get(2)?)?.as_i64().ok()?;
    let hival = u8::try_from(hival_raw).ok()?;
    let needed = (usize::from(hival) + 1) * base_channels;
    let lookup = resolve_obj(doc, arr.get(3)?)?;
    let palette = match lookup {
        Object::String(bytes, _) => bytes.clone(),
        Object::Stream(stream) => {
            let filters = extract_filters(doc, &stream.dict)?;
            match filters.as_slice() {
                [] => stream.content.clone(),
                [PdfFilter::Flate] => decompress_zlib_limited(&stream.content, needed + 4096)?,
                _ => return None,
            }
        }
        _ => return None,
    };
    if palette.len() < needed {
        return None;
    }
    Some((
        PdfColorSpace::Indexed {
            base_channels,
            hival,
            palette,
        },
        false,
    ))
}

fn parse_color_space(doc: &Document, obj: &Object) -> Option<(PdfColorSpace, bool)> {
    let resolved = resolve_obj(doc, obj)?;
    match resolved {
        Object::Name(name) => match name.as_slice() {
            b"DeviceRGB" | b"RGB" => Some((PdfColorSpace::Rgb, false)),
            b"DeviceGray" | b"G" => Some((PdfColorSpace::Gray, false)),
            b"DeviceCMYK" | b"CMYK" => Some((PdfColorSpace::Cmyk, false)),
            _ => None,
        },
        Object::Array(arr) => {
            let cs_name = resolve_obj(doc, arr.first()?)?.as_name().ok()?;
            match cs_name {
                b"DeviceRGB" | b"RGB" => Some((PdfColorSpace::Rgb, false)),
                b"CalRGB" => Some((PdfColorSpace::Rgb, true)),
                b"DeviceGray" | b"G" => Some((PdfColorSpace::Gray, false)),
                b"CalGray" => Some((PdfColorSpace::Gray, true)),
                b"DeviceCMYK" | b"CMYK" => Some((PdfColorSpace::Cmyk, false)),
                b"ICCBased" => parse_icc_color_space(doc, arr),
                b"Indexed" | b"I" => parse_indexed_color_space(doc, arr),
                _ => None,
            }
        }
        _ => None,
    }
}

fn check_decode_array(
    doc: &Document,
    dict: &Dictionary,
    channels: usize,
    allow_inverted_cmyk: bool,
) -> Option<bool> {
    let Ok(decode_obj) = dict.get(b"Decode") else {
        return Some(false);
    };
    let arr = resolve_obj(doc, decode_obj)?.as_array().ok()?;
    if arr.len() != channels * 2 {
        return None;
    }

    let mut all_standard = true;
    let mut all_inverted = true;
    for pair in arr.as_chunks::<2>().0 {
        let decode_min = resolve_obj(doc, &pair[0]).and_then(object_as_f64)?;
        let decode_max = resolve_obj(doc, &pair[1]).and_then(object_as_f64)?;
        if decode_min.abs() > 1e-4 || (decode_max - 1.0).abs() > 1e-4 {
            all_standard = false;
        }
        if (decode_min - 1.0).abs() > 1e-4 || decode_max.abs() > 1e-4 {
            all_inverted = false;
        }
    }

    if all_standard {
        Some(false)
    } else if allow_inverted_cmyk && channels == 4 && all_inverted {
        Some(true)
    } else {
        None
    }
}

fn paeth_predictor(left: u8, up: u8, up_left: u8) -> u8 {
    let left_i = i32::from(left);
    let up_i = i32::from(up);
    let up_left_i = i32::from(up_left);
    let pred = left_i + up_i - up_left_i;
    let dist_left = (pred - left_i).abs();
    let dist_up = (pred - up_i).abs();
    let dist_up_left = (pred - up_left_i).abs();
    if dist_left <= dist_up && dist_left <= dist_up_left {
        left
    } else if dist_up <= dist_up_left {
        up
    } else {
        up_left
    }
}

fn unfilter_png(data: &[u8], height: usize, row_bytes: usize, bpp: usize) -> Option<Vec<u8>> {
    let stride = row_bytes.checked_add(1)?;
    let total_in = stride.checked_mul(height)?;
    if data.len() < total_in {
        return None;
    }

    let total_out = row_bytes.checked_mul(height)?;
    let mut out = vec![0u8; total_out];

    for row_idx in 0..height {
        let src_start = row_idx * stride;
        let filter_type = data[src_start];
        let src = &data[src_start + 1..src_start + 1 + row_bytes];
        let dst_start = row_idx * row_bytes;

        for col_idx in 0..row_bytes {
            let left = if col_idx >= bpp {
                out[dst_start + col_idx - bpp]
            } else {
                0
            };
            let up = if row_idx > 0 {
                out[dst_start - row_bytes + col_idx]
            } else {
                0
            };
            let up_left = if row_idx > 0 && col_idx >= bpp {
                out[dst_start - row_bytes + col_idx - bpp]
            } else {
                0
            };

            let val = match filter_type {
                0 => src[col_idx],
                1 => src[col_idx].wrapping_add(left),
                2 => src[col_idx].wrapping_add(up),
                3 => src[col_idx].wrapping_add(left.midpoint(up)),
                4 => src[col_idx].wrapping_add(paeth_predictor(left, up, up_left)),
                _ => return None,
            };
            out[dst_start + col_idx] = val;
        }
    }

    Some(out)
}

fn unfilter_tiff_8(data: &[u8], height: usize, row_bytes: usize, colors: usize) -> Option<Vec<u8>> {
    let total = row_bytes.checked_mul(height)?;
    if data.len() < total {
        return None;
    }

    let mut out = data[..total].to_vec();
    for row_idx in 0..height {
        let row = &mut out[row_idx * row_bytes..(row_idx + 1) * row_bytes];
        for col_idx in colors..row_bytes {
            row[col_idx] = row[col_idx].wrapping_add(row[col_idx - colors]);
        }
    }

    Some(out)
}

fn decode_flate_pixels(
    compressed: &[u8],
    parms: Option<FlateParms>,
    width: u32,
    height: u32,
    image_channels: usize,
    image_bpc: usize,
) -> Option<Vec<u8>> {
    let height_usize = height as usize;
    if width == 0 || height_usize == 0 || image_channels == 0 || image_bpc != 8 {
        return None;
    }

    let expected_image_row = (width as usize).checked_mul(image_channels)?;
    let expected_bytes = expected_image_row.checked_mul(height_usize)?;
    if expected_bytes == 0 || expected_bytes > MAX_DECOMPRESSED_BYTES {
        return None;
    }

    let predictor = parms.map_or(1, |p| p.predictor);
    if predictor == 1 {
        let decompressed =
            decompress_zlib_limited(compressed, expected_bytes.saturating_add(4096))?;
        if decompressed.len() < expected_bytes {
            return None;
        }
        return Some(decompressed[..expected_bytes].to_vec());
    }

    let flate_parms = parms?;
    if flate_parms.bpc != 8 {
        return None;
    }
    if predictor == 2 && flate_parms.columns.is_none() && width > 1 {
        return None;
    }

    let colors = flate_parms.colors.unwrap_or(1);
    let columns = flate_parms.columns.unwrap_or(1);
    if colors == 0 || columns == 0 {
        return None;
    }

    let pred_row_bytes = columns.checked_mul(colors)?;
    if !expected_bytes.is_multiple_of(pred_row_bytes) {
        return None;
    }
    let pred_rows = expected_bytes / pred_row_bytes;

    let is_png = (10..=15).contains(&predictor);
    let in_row = if is_png {
        pred_row_bytes.checked_add(1)?
    } else {
        pred_row_bytes
    };
    let expected_in = in_row.checked_mul(pred_rows)?;
    if expected_in == 0 || expected_in > MAX_DECOMPRESSED_BYTES {
        return None;
    }

    let decompressed = decompress_zlib_limited(compressed, expected_in.saturating_add(4096))?;
    if is_png {
        if decompressed.len() != expected_in {
            return None;
        }
        unfilter_png(&decompressed, pred_rows, pred_row_bytes, colors)
    } else if predictor == 2 {
        if decompressed.len() < expected_in {
            return None;
        }
        unfilter_tiff_8(&decompressed, pred_rows, pred_row_bytes, colors)
    } else {
        None
    }
}

fn decode_cmyk_to_rgb(
    raw: &[u8],
    width: u32,
    height: u32,
    pixel_count: usize,
    invert_cmyk: bool,
) -> Option<DecodedRaster> {
    let needed = pixel_count.checked_mul(4)?;
    if raw.len() < needed {
        return None;
    }
    let mut rgb = Vec::with_capacity(pixel_count.checked_mul(3)?);
    for px in raw[..needed].as_chunks::<4>().0 {
        let (cyan, magenta, yellow, black) = if invert_cmyk {
            (255 - px[0], 255 - px[1], 255 - px[2], 255 - px[3])
        } else {
            (px[0], px[1], px[2], px[3])
        };
        let inv_black = u16::from(255 - black);
        let red = ((u16::from(255 - cyan) * inv_black + 127) / 255) as u8;
        let green = ((u16::from(255 - magenta) * inv_black + 127) / 255) as u8;
        let blue = ((u16::from(255 - yellow) * inv_black + 127) / 255) as u8;
        rgb.push(red);
        rgb.push(green);
        rgb.push(blue);
    }
    RgbImage::from_raw(width, height, rgb).map(DecodedRaster::Rgb)
}

fn decode_indexed_to_raster(
    raw: &[u8],
    width: u32,
    height: u32,
    pixel_count: usize,
    base_channels: usize,
    hival: u8,
    palette: &[u8],
) -> Option<DecodedRaster> {
    if raw.len() < pixel_count {
        return None;
    }
    if base_channels == 1 {
        let mut gray = Vec::with_capacity(pixel_count);
        for &idx in &raw[..pixel_count] {
            gray.push(*palette.get(usize::from(idx.min(hival)))?);
        }
        GrayImage::from_raw(width, height, gray).map(DecodedRaster::Gray)
    } else if base_channels == 3 {
        let mut rgb = Vec::with_capacity(pixel_count.checked_mul(3)?);
        for &idx in &raw[..pixel_count] {
            let base = usize::from(idx.min(hival)) * 3;
            let slice = palette.get(base..base + 3)?;
            rgb.extend_from_slice(slice);
        }
        RgbImage::from_raw(width, height, rgb).map(DecodedRaster::Rgb)
    } else {
        None
    }
}

fn decode_raw_to_raster(
    raw: &[u8],
    width: u32,
    height: u32,
    cs: &PdfColorSpace,
    invert_cmyk: bool,
) -> Option<DecodedRaster> {
    let pixel_count = (width as usize).checked_mul(height as usize)?;
    match cs {
        PdfColorSpace::Gray => {
            if raw.len() < pixel_count {
                return None;
            }
            GrayImage::from_raw(width, height, raw[..pixel_count].to_vec()).map(DecodedRaster::Gray)
        }
        PdfColorSpace::Rgb => {
            let needed = pixel_count.checked_mul(3)?;
            if raw.len() < needed {
                return None;
            }
            RgbImage::from_raw(width, height, raw[..needed].to_vec()).map(DecodedRaster::Rgb)
        }
        PdfColorSpace::Cmyk => decode_cmyk_to_rgb(raw, width, height, pixel_count, invert_cmyk),
        PdfColorSpace::Indexed {
            base_channels,
            hival,
            palette,
        } => decode_indexed_to_raster(
            raw,
            width,
            height,
            pixel_count,
            *base_channels,
            *hival,
            palette,
        ),
    }
}

fn decode_image_job(job: &ImageJob<'_>) -> Option<DecodedRaster> {
    let raw_channels = match &job.color_space {
        PdfColorSpace::Gray | PdfColorSpace::Indexed { .. } => 1,
        PdfColorSpace::Rgb => 3,
        PdfColorSpace::Cmyk => 4,
    };

    match job.filters.as_slice() {
        [PdfFilter::Dct] => {
            let img =
                image::load_from_memory_with_format(job.raw_content, ImageFormat::Jpeg).ok()?;
            match job.color_space {
                PdfColorSpace::Gray => Some(DecodedRaster::Gray(img.to_luma8())),
                PdfColorSpace::Rgb => Some(DecodedRaster::Rgb(img.to_rgb8())),
                _ => None,
            }
        }
        [PdfFilter::Flate, PdfFilter::Dct] => {
            let jpeg_bytes = decompress_zlib_limited(job.raw_content, MAX_DECOMPRESSED_BYTES)?;
            let img = image::load_from_memory_with_format(&jpeg_bytes, ImageFormat::Jpeg).ok()?;
            match job.color_space {
                PdfColorSpace::Gray => Some(DecodedRaster::Gray(img.to_luma8())),
                PdfColorSpace::Rgb => Some(DecodedRaster::Rgb(img.to_rgb8())),
                _ => None,
            }
        }
        [PdfFilter::Flate] if job.bpc == 8 => {
            let raw = decode_flate_pixels(
                job.raw_content,
                job.flate_parms,
                job.width,
                job.height,
                raw_channels,
                job.bpc,
            )?;
            decode_raw_to_raster(
                &raw,
                job.width,
                job.height,
                &job.color_space,
                job.invert_cmyk,
            )
        }
        [] if job.bpc == 8 => decode_raw_to_raster(
            job.raw_content,
            job.width,
            job.height,
            &job.color_space,
            job.invert_cmyk,
        ),
        _ => None,
    }
}

fn resize_smask_job(smask: &SmaskJob<'_>, target_w: u32, target_h: u32) -> Option<UpdatedSmask> {
    if smask.bpc != 8 {
        return None;
    }
    let new_w = smask.width.clamp(1, target_w.max(1));
    let new_h = smask.height.clamp(1, target_h.max(1));
    if new_w == smask.width && new_h == smask.height {
        return None;
    }

    let decoded_buf;
    let raw: &[u8] = match smask.filters.as_slice() {
        [PdfFilter::Flate] => {
            decoded_buf = decode_flate_pixels(
                smask.raw_content,
                smask.flate_parms,
                smask.width,
                smask.height,
                1,
                8,
            )?;
            &decoded_buf
        }
        [] => smask.raw_content,
        _ => return None,
    };

    let pixel_count = (smask.width as usize).checked_mul(smask.height as usize)?;
    if raw.len() < pixel_count {
        return None;
    }

    let gray = GrayImage::from_raw(smask.width, smask.height, raw[..pixel_count].to_vec())?;
    let resized = resize_gray_fast(&gray, new_w, new_h);

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(resized.as_raw()).ok()?;
    let flate_bytes = encoder.finish().ok()?;
    if flate_bytes.len() >= smask.orig_len {
        return None;
    }

    Some(UpdatedSmask {
        id: smask.id,
        width: new_w,
        height: new_h,
        flate_bytes,
    })
}

fn process_image_job(job: &ImageJob<'_>, dpi: u32, quality: u8) -> Option<CompressedImage> {
    let decoded = decode_image_job(job)?;
    let (raster, resized) = if let Some((width_pt, height_pt)) = job.display_pt {
        let max_w = ((width_pt / 72.0) * f64::from(dpi)).ceil().max(1.0) as u32;
        let max_h = ((height_pt / 72.0) * f64::from(dpi)).ceil().max(1.0) as u32;
        decoded.downscale_to_fit(max_w, max_h)
    } else {
        (decoded, false)
    };

    let (new_w, new_h) = raster.dimensions();
    let (jpeg_bytes, cs_name) = raster.encode_jpeg(quality)?;
    if jpeg_bytes.len() >= job.orig_len {
        return None;
    }

    let updated_smask = if resized {
        job.smask
            .as_ref()
            .and_then(|s| resize_smask_job(s, new_w, new_h))
    } else {
        None
    };

    Some(CompressedImage {
        id: job.id,
        width: new_w,
        height: new_h,
        cs_name,
        preserve_color_space: job.preserve_color_space,
        jpeg_bytes,
        updated_smask,
    })
}

fn build_smask_job(doc: &Document, smask_id: ObjectId) -> Option<SmaskJob<'_>> {
    let stream = doc.get_object(smask_id).ok()?.as_stream().ok()?;
    if stream.dict.get(b"F").is_ok() || stream.dict.get(b"Matte").is_ok() {
        return None;
    }
    if let Ok(cs_obj) = stream.dict.get(b"ColorSpace")
        && !matches!(
            resolve_obj(doc, cs_obj).and_then(|o| o.as_name().ok()),
            Some(b"DeviceGray" | b"G")
        )
    {
        return None;
    }
    let width = dict_u32(doc, &stream.dict, b"Width").filter(|&v| v > 0)?;
    let height = dict_u32(doc, &stream.dict, b"Height").filter(|&v| v > 0)?;
    let bpc = dict_usize(doc, &stream.dict, b"BitsPerComponent").unwrap_or(8);
    if bpc != 8 || stream.dict.get(b"Decode").is_ok() {
        return None;
    }

    let filters = extract_filters(doc, &stream.dict)?;
    if !matches!(filters.as_slice(), [] | [PdfFilter::Flate]) {
        return None;
    }
    let flate_parms = extract_flate_parms(doc, &stream.dict, 0);

    Some(SmaskJob {
        id: smask_id,
        width,
        height,
        bpc,
        filters,
        flate_parms,
        orig_len: stream.content.len(),
        raw_content: &stream.content,
    })
}

fn collect_image_candidates(
    doc: &Document,
) -> (Vec<ObjectId>, HashMap<ObjectId, usize>, HashSet<ObjectId>) {
    let mut smask_counts: HashMap<ObjectId, usize> = HashMap::new();
    let mut mask_ids: HashSet<ObjectId> = HashSet::new();
    let mut image_ids = Vec::new();

    for (&id, obj) in &doc.objects {
        let Ok(stream) = obj.as_stream() else {
            continue;
        };
        let is_image = stream
            .dict
            .get(b"Subtype")
            .ok()
            .and_then(|o| resolve_obj(doc, o))
            .and_then(|o| o.as_name().ok())
            == Some(b"Image");
        if !is_image {
            continue;
        }
        image_ids.push(id);
        if let Ok(smask) = stream.dict.get(b"SMask")
            && let Ok(smask_id) = smask.as_reference()
        {
            *smask_counts.entry(smask_id).or_insert(0) += 1;
        }
        if let Ok(mask) = stream.dict.get(b"Mask")
            && let Ok(mask_id) = mask.as_reference()
        {
            mask_ids.insert(mask_id);
        }
    }

    image_ids.retain(|id| !smask_counts.contains_key(id) && !mask_ids.contains(id));
    (image_ids, smask_counts, mask_ids)
}

fn build_image_job<'a>(
    doc: &'a Document,
    id: ObjectId,
    display_sizes: &HashMap<ObjectId, (f64, f64)>,
    smask_counts: &HashMap<ObjectId, usize>,
) -> Option<ImageJob<'a>> {
    let stream = doc.get_object(id).ok()?.as_stream().ok()?;
    let is_image_mask = stream
        .dict
        .get(b"ImageMask")
        .ok()
        .and_then(|o| resolve_obj(doc, o))
        .and_then(|o| o.as_bool().ok())
        == Some(true);
    if stream.dict.get(b"F").is_ok()
        || is_image_mask
        || stream.dict.get(b"Mask").is_ok()
        || smask_has_matte(doc, &stream.dict)
    {
        return None;
    }

    let width = dict_u32(doc, &stream.dict, b"Width").filter(|&v| v > 0)?;
    let height = dict_u32(doc, &stream.dict, b"Height").filter(|&v| v > 0)?;
    let bpc = dict_usize(doc, &stream.dict, b"BitsPerComponent").unwrap_or(8);
    if bpc != 8 {
        return None;
    }

    let filters = extract_filters(doc, &stream.dict)?;
    let is_dct = matches!(
        filters.as_slice(),
        [PdfFilter::Dct] | [PdfFilter::Flate, PdfFilter::Dct]
    );
    let is_raw_or_flate = matches!(filters.as_slice(), [] | [PdfFilter::Flate]);
    if (!is_dct && !is_raw_or_flate)
        || (matches!(filters.as_slice(), [PdfFilter::Flate, PdfFilter::Dct])
            && extract_flate_parms(doc, &stream.dict, 0).is_some_and(|p| p.predictor != 1))
    {
        return None;
    }

    let cs_obj = stream.dict.get(b"ColorSpace").ok()?;
    let (color_space, preserve_color_space) = parse_color_space(doc, cs_obj)?;
    if is_dct && !matches!(color_space, PdfColorSpace::Rgb | PdfColorSpace::Gray) {
        return None;
    }
    if let Some(dct_idx) = filters.iter().position(|f| *f == PdfFilter::Dct)
        && matches!(color_space, PdfColorSpace::Rgb)
        && dct_has_zero_color_transform(doc, &stream.dict, dct_idx)
    {
        return None;
    }

    let decode_channels = match &color_space {
        PdfColorSpace::Gray | PdfColorSpace::Indexed { .. } => 1,
        PdfColorSpace::Rgb => 3,
        PdfColorSpace::Cmyk => 4,
    };
    let invert_cmyk = match &color_space {
        PdfColorSpace::Indexed { .. } => {
            if stream.dict.get(b"Decode").is_ok() {
                return None;
            }
            false
        }
        _ => check_decode_array(doc, &stream.dict, decode_channels, !is_dct)?,
    };

    let flate_parms = if is_raw_or_flate {
        extract_flate_parms(doc, &stream.dict, 0)
    } else {
        None
    };
    let smask = stream
        .dict
        .get(b"SMask")
        .ok()
        .and_then(|o| o.as_reference().ok())
        .filter(|sid| smask_counts.get(sid).copied() == Some(1) && !display_sizes.contains_key(sid))
        .and_then(|sid| build_smask_job(doc, sid));

    Some(ImageJob {
        id,
        width,
        height,
        bpc,
        color_space,
        preserve_color_space,
        invert_cmyk,
        filters,
        flate_parms,
        orig_len: stream.content.len(),
        raw_content: &stream.content,
        display_pt: display_sizes.get(&id).copied(),
        smask,
    })
}

fn apply_compressed_image(doc: &mut Document, upd: CompressedImage) {
    if let Ok(Object::Stream(stream)) = doc.get_object_mut(upd.id) {
        let new_len = upd.jpeg_bytes.len() as i64;
        stream.content = upd.jpeg_bytes;
        stream.allows_compression = false;
        stream
            .dict
            .set("Width", Object::Integer(i64::from(upd.width)));
        stream
            .dict
            .set("Height", Object::Integer(i64::from(upd.height)));
        stream.dict.set("BitsPerComponent", Object::Integer(8));
        if !upd.preserve_color_space {
            stream
                .dict
                .set("ColorSpace", Object::Name(upd.cs_name.to_vec()));
            stream.dict.remove(b"Intent");
        }
        stream
            .dict
            .set("Filter", Object::Name(b"DCTDecode".to_vec()));
        stream.dict.set("Length", Object::Integer(new_len));
        stream.dict.remove(b"DecodeParms");
        stream.dict.remove(b"Decode");
        stream.dict.remove(b"ColorTransform");
        stream.dict.remove(b"JBIG2Globals");
    }

    if let Some(smask) = upd.updated_smask
        && let Ok(Object::Stream(stream)) = doc.get_object_mut(smask.id)
    {
        let new_len = smask.flate_bytes.len() as i64;
        stream.content = smask.flate_bytes;
        stream.allows_compression = false;
        stream
            .dict
            .set("Width", Object::Integer(i64::from(smask.width)));
        stream
            .dict
            .set("Height", Object::Integer(i64::from(smask.height)));
        stream.dict.set("BitsPerComponent", Object::Integer(8));
        stream
            .dict
            .set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        stream
            .dict
            .set("Filter", Object::Name(b"FlateDecode".to_vec()));
        stream.dict.set("Length", Object::Integer(new_len));
        stream.dict.remove(b"DecodeParms");
        stream.dict.remove(b"Decode");
    }
}

fn format_lopdf_open_error(err: &lopdf::Error, locale: MessageLocale) -> String {
    let lower = err.to_string().to_ascii_lowercase();
    if lower.contains("decrypt") || lower.contains("encrypt") || lower.contains("password") {
        return locale
            .pick("PDF защищён паролем", "PDF is password-protected")
            .to_string();
    }
    let prefix = locale.pick("Не удалось открыть PDF", "Failed to open PDF");
    format!("{prefix}: {err}")
}

pub fn compress_pdf_bytes_with_progress<F>(
    input: &[u8],
    options: PdfCompressOptions,
    locale: MessageLocale,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<Option<PdfCompressOutcome>, String>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let original_bytes = input.len() as u64;
    let dpi = options.dpi.clamp(36, 600);
    let quality = options.quality.clamp(1, 100);

    let mut doc = Document::load_mem(input).map_err(|e| format_lopdf_open_error(&e, locale))?;
    if doc.is_encrypted() {
        return Err(locale
            .pick("PDF защищён паролем", "PDF is password-protected")
            .to_string());
    }
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    on_progress(10);

    let display_sizes = collect_image_display_sizes(&doc);
    let (candidate_ids, smask_counts, _mask_ids) = collect_image_candidates(&doc);
    on_progress(15);
    let chunk_size = (rayon::current_num_threads() * 2).clamp(4, 16);
    let total_candidates = candidate_ids.len().max(1);
    let mut processed = 0usize;
    let mut images_optimized = 0usize;

    for chunk in candidate_ids.chunks(chunk_size) {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let updates: Vec<CompressedImage> = {
            let jobs: Vec<ImageJob<'_>> = chunk
                .iter()
                .filter_map(|&id| build_image_job(&doc, id, &display_sizes, &smask_counts))
                .collect();
            jobs.par_iter()
                .filter_map(|job| {
                    if cancel.load(Ordering::Relaxed) {
                        return None;
                    }
                    process_image_job(job, dpi, quality)
                })
                .collect()
        };

        images_optimized += updates.len();
        for upd in updates {
            apply_compressed_image(&mut doc, upd);
        }
        processed += chunk.len();
        let pct = 15 + ((processed * 70) / total_candidates) as u8;
        on_progress(pct.min(85));
    }

    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    on_progress(90);
    // Do not call doc.prune_objects() in lopdf 0.47 when mutating image streams in place.
    doc.compress();
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }

    let mut out_bytes = Vec::new();
    doc.save_to(&mut out_bytes).map_err(|e| {
        let prefix = locale.pick("Не удалось сохранить PDF", "Failed to save PDF");
        format!("{prefix}: {e}")
    })?;

    on_progress(100);
    let compressed_bytes = out_bytes.len() as u64;
    if compressed_bytes >= original_bytes {
        return Ok(Some(PdfCompressOutcome::NotSmaller {
            original_bytes,
            candidate_bytes: compressed_bytes,
        }));
    }

    Ok(Some(PdfCompressOutcome::Compressed {
        bytes: out_bytes,
        original_bytes,
        compressed_bytes,
        images_optimized,
    }))
}

pub fn compress_pdf_bytes(
    input: &[u8],
    options: PdfCompressOptions,
    locale: MessageLocale,
) -> Result<PdfCompressOutcome, String> {
    let never_cancel = AtomicBool::new(false);
    match compress_pdf_bytes_with_progress(input, options, locale, &never_cancel, |_| {})? {
        Some(outcome) => Ok(outcome),
        None => Err(locale
            .pick("Операция отменена", "Operation cancelled")
            .to_string()),
    }
}

pub fn compress_pdf_file_with_progress<F>(
    file_path: &Path,
    options: PdfCompressOptions,
    locale: MessageLocale,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<Option<PdfCompressOutcome>, String>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    on_progress(2);
    let bytes = fs::read(to_fs_path(file_path)).map_err(|e| {
        let prefix = locale.pick("Не удалось прочитать PDF", "Failed to read PDF");
        format!("{prefix}: {e}")
    })?;
    compress_pdf_bytes_with_progress(&bytes, options, locale, cancel, on_progress)
}

pub fn compress_pdf_file_to_bytes(
    file_path: &Path,
    options: PdfCompressOptions,
    locale: MessageLocale,
) -> Result<PdfCompressOutcome, String> {
    let bytes = fs::read(to_fs_path(file_path)).map_err(|e| {
        let prefix = locale.pick("Не удалось прочитать PDF", "Failed to read PDF");
        format!("{prefix}: {e}")
    })?;
    compress_pdf_bytes(&bytes, options, locale)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;
    use std::sync::atomic::AtomicBool;

    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use image::RgbImage;
    use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

    use crate::jpeg_opt::encode_jpeg_rgb;
    use crate::settings::MessageLocale;

    use super::{
        FlateParms, MAX_STATE_STACK, PdfCompressOptions, PdfCompressOutcome,
        collect_image_display_sizes, compress_pdf_bytes, compress_pdf_bytes_with_progress,
        decode_flate_pixels, format_compressed_stem, paeth_predictor, unfilter_png,
        unfilter_tiff_8,
    };

    fn flate_compress(data: &[u8]) -> Vec<u8> {
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).unwrap();
        enc.finish().unwrap()
    }

    fn make_noisy_rgb_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity((width * height * 3) as usize);
        let mut state = 0x1234_5678u32;
        for row in 0..height {
            for col in 0..width {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = ((state >> 24) as u8) & 0x1F;
                let red = ((col * 255 / width.max(1)) as u8).saturating_add(noise);
                let green = ((row * 255 / height.max(1)) as u8).saturating_add(noise);
                let blue =
                    (((col + row) * 127 / (width + height).max(1)) as u8).saturating_add(noise);
                out.push(red);
                out.push(green);
                out.push(blue);
            }
        }
        out
    }

    fn make_noisy_gray_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity((width * height) as usize);
        let mut state = 0x8765_4321u32;
        for row in 0..height {
            for col in 0..width {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = ((state >> 24) as u8) & 0x1F;
                out.push((((col ^ row) & 0xFF) as u8).wrapping_add(noise));
            }
        }
        out
    }

    fn make_image_stream(
        width: i64,
        height: i64,
        color_space: Object,
        bpc: i64,
        filter: &[u8],
        content: Vec<u8>,
    ) -> Stream {
        let mut dict = Dictionary::new();
        dict.set("Type", Object::Name(b"XObject".to_vec()));
        dict.set("Subtype", Object::Name(b"Image".to_vec()));
        dict.set("Width", Object::Integer(width));
        dict.set("Height", Object::Integer(height));
        dict.set("ColorSpace", color_space);
        dict.set("BitsPerComponent", Object::Integer(bpc));
        dict.set("Filter", Object::Name(filter.to_vec()));
        dict.set("Length", Object::Integer(content.len() as i64));
        let mut stream = Stream::new(dict, content);
        stream.allows_compression = false;
        stream
    }

    fn build_single_page_pdf<F>(
        content_stream: &[u8],
        precompress: bool,
        add_xobjects: F,
    ) -> Vec<u8>
    where
        F: FnOnce(&mut Document) -> Vec<(&'static str, ObjectId)>,
    {
        let mut doc = Document::with_version("1.5");
        let pages_tree_id = doc.new_object_id();

        let mut font_dict = Dictionary::new();
        font_dict.set("Type", Object::Name(b"Font".to_vec()));
        font_dict.set("Subtype", Object::Name(b"Type1".to_vec()));
        font_dict.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
        let font_id = doc.add_object(Object::Dictionary(font_dict));

        let xobjects = add_xobjects(&mut doc);
        let mut xobj_dict = Dictionary::new();
        for (name, id) in xobjects {
            xobj_dict.set(name, Object::Reference(id));
        }

        let mut font_resources = Dictionary::new();
        font_resources.set("F1", Object::Reference(font_id));

        let mut resources = Dictionary::new();
        resources.set("Font", Object::Dictionary(font_resources));
        if !xobj_dict.is_empty() {
            resources.set("XObject", Object::Dictionary(xobj_dict));
        }

        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            content_stream.to_vec(),
        )));

        let mut page_dict = Dictionary::new();
        page_dict.set("Type", Object::Name(b"Page".to_vec()));
        page_dict.set("Parent", Object::Reference(pages_tree_id));
        page_dict.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 595.into(), 842.into()]),
        );
        page_dict.set("Resources", Object::Dictionary(resources));
        page_dict.set("Contents", Object::Reference(content_id));
        let page_id = doc.add_object(Object::Dictionary(page_dict));

        let mut pages_tree_dict = Dictionary::new();
        pages_tree_dict.set("Type", Object::Name(b"Pages".to_vec()));
        pages_tree_dict.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        pages_tree_dict.set("Count", Object::Integer(1));
        doc.objects
            .insert(pages_tree_id, Object::Dictionary(pages_tree_dict));

        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_tree_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        if precompress {
            doc.compress();
        }

        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn format_compressed_stem_matches_pattern() {
        assert_eq!(format_compressed_stem("Отчёт", 144, 75), "Отчёт_144_75");
        assert_eq!(format_compressed_stem("scan", 96, 60), "scan_96_60");
    }

    #[test]
    fn unfilter_png_predictors_all_five_modes() {
        let row0 = [10u8, 20, 30, 40, 50, 60];
        let row1 = [15u8, 25, 35, 45, 55, 65];
        let bpp = 3usize;
        let row_bytes = 6usize;

        let mut sub_enc = vec![0];
        sub_enc.extend_from_slice(&row0);
        sub_enc.push(1);
        for col in 0..row_bytes {
            let left = if col >= bpp { row1[col - bpp] } else { 0 };
            sub_enc.push(row1[col].wrapping_sub(left));
        }
        let sub_dec = unfilter_png(&sub_enc, 2, row_bytes, bpp).unwrap();
        assert_eq!(&sub_dec[..6], &row0);
        assert_eq!(&sub_dec[6..12], &row1);

        let mut up_enc = vec![0];
        up_enc.extend_from_slice(&row0);
        up_enc.push(2);
        for col in 0..row_bytes {
            up_enc.push(row1[col].wrapping_sub(row0[col]));
        }
        assert_eq!(
            &unfilter_png(&up_enc, 2, row_bytes, bpp).unwrap()[6..12],
            &row1
        );

        let mut avg_enc = vec![0];
        avg_enc.extend_from_slice(&row0);
        avg_enc.push(3);
        for col in 0..row_bytes {
            let left = if col >= bpp { row1[col - bpp] } else { 0 };
            let avg = left.midpoint(row0[col]);
            avg_enc.push(row1[col].wrapping_sub(avg));
        }
        assert_eq!(
            &unfilter_png(&avg_enc, 2, row_bytes, bpp).unwrap()[6..12],
            &row1
        );

        let mut paeth_enc = vec![0];
        paeth_enc.extend_from_slice(&row0);
        paeth_enc.push(4);
        for col in 0..row_bytes {
            let left = if col >= bpp { row1[col - bpp] } else { 0 };
            let up = row0[col];
            let up_left = if col >= bpp { row0[col - bpp] } else { 0 };
            paeth_enc.push(row1[col].wrapping_sub(paeth_predictor(left, up, up_left)));
        }
        assert_eq!(
            &unfilter_png(&paeth_enc, 2, row_bytes, bpp).unwrap()[6..12],
            &row1
        );
    }

    #[test]
    fn unfilter_tiff_predictor_restores_deltas() {
        let orig = [10u8, 20, 30, 15, 25, 40];
        let encoded = [10u8, 20, 30, 5, 5, 10];
        let decoded = unfilter_tiff_8(&encoded, 1, 6, 3).unwrap();
        assert_eq!(decoded, orig);

        let compressed = flate_compress(&encoded);
        let missing_cols = FlateParms {
            predictor: 2,
            colors: Some(3),
            bpc: 8,
            columns: None,
        };
        assert!(decode_flate_pixels(&compressed, Some(missing_cols), 2, 1, 3, 8).is_none());
    }

    #[test]
    fn decode_flate_pixels_supports_omitted_colors_and_rejects_row_mismatch() {
        let row0 = [10u8, 20, 30, 40, 50, 60];
        let mut png_bytes = vec![0];
        png_bytes.extend_from_slice(&row0);
        let compressed = flate_compress(&png_bytes);

        let parms_byte_cols = FlateParms {
            predictor: 12,
            colors: None,
            bpc: 8,
            columns: Some(6),
        };
        let decoded = decode_flate_pixels(&compressed, Some(parms_byte_cols), 2, 1, 3, 8).unwrap();
        assert_eq!(decoded, row0);

        let parms_mismatch = FlateParms {
            predictor: 12,
            colors: Some(1),
            bpc: 8,
            columns: Some(8),
        };
        assert!(decode_flate_pixels(&compressed, Some(parms_mismatch), 2, 1, 3, 8).is_none());
    }

    #[test]
    fn walk_content_stream_handles_deep_q_nesting_without_ctm_drift() {
        let flate_rgb = flate_compress(&make_noisy_rgb_bytes(4, 4));
        let img_stream = make_image_stream(
            4,
            4,
            Object::Name(b"DeviceRGB".to_vec()),
            8,
            b"FlateDecode",
            flate_rgb,
        );

        let mut content = String::from("q 0.5 0 0 0.5 0 0 cm ");
        for _ in 0..(MAX_STATE_STACK + 20) {
            content.push_str("q ");
        }
        content.push_str("4 0 0 4 0 0 cm ");
        for _ in 0..(MAX_STATE_STACK + 20) {
            content.push_str("Q ");
        }
        content.push_str("288 0 0 288 0 0 cm /Im0 Do Q");

        let mut img_id: ObjectId = (0, 0);
        let pdf_bytes = build_single_page_pdf(content.as_bytes(), false, |doc| {
            img_id = doc.add_object(Object::Stream(img_stream));
            vec![("Im0", img_id)]
        });

        let doc = Document::load_mem(&pdf_bytes).unwrap();
        let sizes = collect_image_display_sizes(&doc);
        let (width_pt, height_pt) = sizes.get(&img_id).copied().expect("image display size");
        assert!((width_pt - 144.0).abs() < 1e-3);
        assert!((height_pt - 144.0).abs() < 1e-3);
    }

    #[test]
    fn compress_pdf_shrinks_high_res_image_and_preserves_text() {
        let flate_rgb = flate_compress(&make_noisy_rgb_bytes(600, 600));
        let img_stream = make_image_stream(
            600,
            600,
            Object::Name(b"DeviceRGB".to_vec()),
            8,
            b"FlateDecode",
            flate_rgb,
        );

        let content =
            b"q 144 0 0 144 72 400 cm /Im0 Do Q BT /F1 12 Tf 72 720 Td (Hello Selectable Text) Tj ET";
        let mut img_id: ObjectId = (0, 0);
        let input_pdf = build_single_page_pdf(content, true, |doc| {
            img_id = doc.add_object(Object::Stream(img_stream));
            vec![("Im0", img_id)]
        });

        let outcome = compress_pdf_bytes(
            &input_pdf,
            PdfCompressOptions {
                dpi: 144,
                quality: 75,
            },
            MessageLocale::En,
        )
        .unwrap();

        let PdfCompressOutcome::Compressed {
            bytes,
            original_bytes,
            compressed_bytes,
            images_optimized,
        } = outcome
        else {
            panic!("expected PDF to compress significantly");
        };

        assert_eq!(images_optimized, 1);
        assert!(compressed_bytes * 2 < original_bytes);

        let reloaded = Document::load_mem(&bytes).unwrap();
        let page_id = *reloaded.get_pages().values().next().unwrap();
        let page_content = reloaded.get_page_content(page_id);
        let content_str = String::from_utf8_lossy(&page_content);
        assert!(content_str.contains("Hello Selectable Text"));

        let updated_img = reloaded.get_object(img_id).unwrap().as_stream().unwrap();
        assert_eq!(
            updated_img.dict.get(b"Filter").unwrap().as_name().unwrap(),
            b"DCTDecode"
        );
        assert_eq!(
            updated_img.dict.get(b"Width").unwrap().as_i64().unwrap(),
            288
        );
        assert_eq!(
            updated_img.dict.get(b"Height").unwrap().as_i64().unwrap(),
            288
        );
    }

    #[test]
    fn compress_pdf_resizes_smask_alongside_base_image() {
        let flate_rgb = flate_compress(&make_noisy_rgb_bytes(600, 600));
        let flate_alpha = flate_compress(&make_noisy_gray_bytes(600, 600));
        let smask_stream = make_image_stream(
            600,
            600,
            Object::Name(b"DeviceGray".to_vec()),
            8,
            b"FlateDecode",
            flate_alpha,
        );

        let content = b"q 144 0 0 144 72 400 cm /Im0 Do Q";
        let mut smask_id: ObjectId = (0, 0);
        let input_pdf = build_single_page_pdf(content, true, |doc| {
            smask_id = doc.add_object(Object::Stream(smask_stream));
            let mut img_stream = make_image_stream(
                600,
                600,
                Object::Name(b"DeviceRGB".to_vec()),
                8,
                b"FlateDecode",
                flate_rgb,
            );
            img_stream.dict.set("SMask", Object::Reference(smask_id));
            let img_id = doc.add_object(Object::Stream(img_stream));
            vec![("Im0", img_id)]
        });

        let PdfCompressOutcome::Compressed { bytes, .. } = compress_pdf_bytes(
            &input_pdf,
            PdfCompressOptions {
                dpi: 144,
                quality: 75,
            },
            MessageLocale::En,
        )
        .unwrap() else {
            panic!("expected PDF with SMask to compress");
        };

        let reloaded = Document::load_mem(&bytes).unwrap();
        let smask_obj = reloaded.get_object(smask_id).unwrap().as_stream().unwrap();
        assert_eq!(
            smask_obj.dict.get(b"Filter").unwrap().as_name().unwrap(),
            b"FlateDecode"
        );
        assert_eq!(
            smask_obj
                .dict
                .get(b"ColorSpace")
                .unwrap()
                .as_name()
                .unwrap(),
            b"DeviceGray"
        );
        assert_eq!(smask_obj.dict.get(b"Width").unwrap().as_i64().unwrap(), 288);
        assert_eq!(
            smask_obj.dict.get(b"Height").unwrap().as_i64().unwrap(),
            288
        );
    }

    #[test]
    fn compress_pdf_skips_smask_with_matte_and_dct_zero_color_transform() {
        let flate_rgb = flate_compress(&make_noisy_rgb_bytes(600, 600));
        let flate_alpha = flate_compress(&make_noisy_gray_bytes(600, 600));
        let mut smask_stream = make_image_stream(
            600,
            600,
            Object::Name(b"DeviceGray".to_vec()),
            8,
            b"FlateDecode",
            flate_alpha,
        );
        smask_stream
            .dict
            .set("Matte", Object::Array(vec![1.into(), 1.into(), 1.into()]));

        let rgb_img = RgbImage::from_raw(600, 600, make_noisy_rgb_bytes(600, 600)).unwrap();
        let mut jpeg_bytes = Vec::new();
        encode_jpeg_rgb(&rgb_img, &mut jpeg_bytes, 95).unwrap();
        let mut dct_parms = Dictionary::new();
        dct_parms.set("ColorTransform", Object::Integer(0));
        let mut dct_stream = make_image_stream(
            600,
            600,
            Object::Name(b"DeviceRGB".to_vec()),
            8,
            b"DCTDecode",
            jpeg_bytes,
        );
        dct_stream
            .dict
            .set("DecodeParms", Object::Dictionary(dct_parms));

        let pdf = build_single_page_pdf(
            b"q 144 0 0 144 10 10 cm /Im0 Do Q q 144 0 0 144 200 10 cm /Im1 Do Q",
            true,
            |doc| {
                let smask_id = doc.add_object(Object::Stream(smask_stream));
                let mut matte_img = make_image_stream(
                    600,
                    600,
                    Object::Name(b"DeviceRGB".to_vec()),
                    8,
                    b"FlateDecode",
                    flate_rgb,
                );
                matte_img.dict.set("SMask", Object::Reference(smask_id));
                let matte_id = doc.add_object(Object::Stream(matte_img));
                let dct_id = doc.add_object(Object::Stream(dct_stream));
                vec![("Im0", matte_id), ("Im1", dct_id)]
            },
        );

        let res = compress_pdf_bytes(
            &pdf,
            PdfCompressOptions {
                dpi: 144,
                quality: 75,
            },
            MessageLocale::En,
        )
        .unwrap();
        assert!(matches!(res, PdfCompressOutcome::NotSmaller { .. }));
    }

    #[test]
    fn compress_pdf_returns_not_smaller_for_text_only_and_protected_images() {
        let text_only = sample_text_only_pdf();
        let res = compress_pdf_bytes(
            &text_only,
            PdfCompressOptions {
                dpi: 144,
                quality: 75,
            },
            MessageLocale::En,
        )
        .unwrap();
        assert!(matches!(res, PdfCompressOutcome::NotSmaller { .. }));

        let mono_bytes = flate_compress(&vec![0xAA; 64 * 8]);
        let mono_stream = make_image_stream(
            64,
            64,
            Object::Name(b"DeviceGray".to_vec()),
            1,
            b"FlateDecode",
            mono_bytes,
        );

        let masked_bytes = flate_compress(&make_noisy_rgb_bytes(100, 100));
        let mut masked_stream = make_image_stream(
            100,
            100,
            Object::Name(b"DeviceRGB".to_vec()),
            8,
            b"FlateDecode",
            masked_bytes,
        );
        masked_stream.dict.set(
            "Mask",
            Object::Array(vec![
                255.into(),
                255.into(),
                255.into(),
                255.into(),
                255.into(),
                255.into(),
            ]),
        );

        let protected_pdf = build_single_page_pdf(
            b"q 72 0 0 72 10 10 cm /Im0 Do Q q 72 0 0 72 90 10 cm /Im1 Do Q",
            true,
            |doc| {
                let mono_id = doc.add_object(Object::Stream(mono_stream));
                let masked_id = doc.add_object(Object::Stream(masked_stream));
                vec![("Im0", mono_id), ("Im1", masked_id)]
            },
        );
        let res_protected = compress_pdf_bytes(
            &protected_pdf,
            PdfCompressOptions {
                dpi: 144,
                quality: 75,
            },
            MessageLocale::En,
        )
        .unwrap();
        assert!(matches!(
            res_protected,
            PdfCompressOutcome::NotSmaller { .. }
        ));
    }

    #[test]
    fn decode_flate_pixels_uses_spec_default_colors_one_for_rgb_stream() {
        let raw = [10u8, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];
        let mut png_bytes = Vec::new();
        for row in raw.as_chunks::<2>().0 {
            png_bytes.push(0);
            png_bytes.extend_from_slice(row);
        }
        let compressed = flate_compress(&png_bytes);

        let parms = FlateParms {
            predictor: 12,
            colors: None,
            bpc: 8,
            columns: Some(2),
        };
        let decoded = decode_flate_pixels(&compressed, Some(parms), 2, 2, 3, 8).unwrap();
        assert_eq!(decoded, raw);
    }

    #[test]
    fn compress_pdf_preserves_icc_rgb_and_skips_non_unit_icc_range() {
        let flate_rgb = flate_compress(&make_noisy_rgb_bytes(600, 600));
        let flate_lab = flate_compress(&make_noisy_rgb_bytes(600, 600));

        let mut icc_rgb_id: ObjectId = (0, 0);
        let mut img_rgb_id: ObjectId = (0, 0);
        let mut img_lab_id: ObjectId = (0, 0);

        let pdf = build_single_page_pdf(
            b"q 144 0 0 144 10 10 cm /Im0 Do Q q 144 0 0 144 200 10 cm /Im1 Do Q",
            true,
            |doc| {
                let mut icc_rgb_dict = Dictionary::new();
                icc_rgb_dict.set("N", Object::Integer(3));
                icc_rgb_id = doc.add_object(Object::Stream(Stream::new(icc_rgb_dict, vec![0; 16])));

                let mut icc_lab_dict = Dictionary::new();
                icc_lab_dict.set("N", Object::Integer(3));
                icc_lab_dict.set(
                    "Range",
                    Object::Array(vec![
                        0.into(),
                        100.into(),
                        (-128).into(),
                        127.into(),
                        (-128).into(),
                        127.into(),
                    ]),
                );
                let icc_lab_id =
                    doc.add_object(Object::Stream(Stream::new(icc_lab_dict, vec![0; 16])));

                let rgb_cs = Object::Array(vec![
                    Object::Name(b"ICCBased".to_vec()),
                    Object::Reference(icc_rgb_id),
                ]);
                let lab_cs = Object::Array(vec![
                    Object::Name(b"ICCBased".to_vec()),
                    Object::Reference(icc_lab_id),
                ]);
                img_rgb_id = doc.add_object(Object::Stream(make_image_stream(
                    600,
                    600,
                    rgb_cs,
                    8,
                    b"FlateDecode",
                    flate_rgb,
                )));
                img_lab_id = doc.add_object(Object::Stream(make_image_stream(
                    600,
                    600,
                    lab_cs,
                    8,
                    b"FlateDecode",
                    flate_lab,
                )));

                vec![("Im0", img_rgb_id), ("Im1", img_lab_id)]
            },
        );

        let PdfCompressOutcome::Compressed {
            bytes,
            images_optimized,
            ..
        } = compress_pdf_bytes(
            &pdf,
            PdfCompressOptions {
                dpi: 144,
                quality: 75,
            },
            MessageLocale::En,
        )
        .unwrap()
        else {
            panic!("expected ICC RGB image to compress");
        };

        assert_eq!(images_optimized, 1);
        let reloaded = Document::load_mem(&bytes).unwrap();

        let rgb_stream = reloaded
            .get_object(img_rgb_id)
            .unwrap()
            .as_stream()
            .unwrap();
        assert_eq!(
            rgb_stream.dict.get(b"Filter").unwrap().as_name().unwrap(),
            b"DCTDecode"
        );
        let cs_arr = rgb_stream
            .dict
            .get(b"ColorSpace")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(cs_arr[0].as_name().unwrap(), b"ICCBased");
        assert_eq!(cs_arr[1].as_reference().unwrap(), icc_rgb_id);

        let lab_stream = reloaded
            .get_object(img_lab_id)
            .unwrap()
            .as_stream()
            .unwrap();
        assert_eq!(
            lab_stream.dict.get(b"Filter").unwrap().as_name().unwrap(),
            b"FlateDecode"
        );
    }

    #[test]
    fn compress_pdf_reports_monotonic_progress_and_honors_cancel() {
        let input = sample_compressible_pdf();
        let opts = PdfCompressOptions {
            dpi: 144,
            quality: 75,
        };
        let cancel = AtomicBool::new(false);
        let mut steps = Vec::new();
        let res =
            compress_pdf_bytes_with_progress(&input, opts, MessageLocale::En, &cancel, |pct| {
                steps.push(pct);
            })
            .unwrap();
        assert!(matches!(res, Some(PdfCompressOutcome::Compressed { .. })));
        assert_eq!(steps.last().copied(), Some(100));
        assert!(steps.windows(2).all(|w| w[0] <= w[1]));

        let cancelled = AtomicBool::new(true);
        let aborted =
            compress_pdf_bytes_with_progress(&input, opts, MessageLocale::En, &cancelled, |_| {})
                .unwrap();
        assert!(aborted.is_none());
    }

    pub(crate) fn sample_compressible_pdf() -> Vec<u8> {
        let flate_rgb = flate_compress(&make_noisy_rgb_bytes(600, 600));
        let img_stream = make_image_stream(
            600,
            600,
            Object::Name(b"DeviceRGB".to_vec()),
            8,
            b"FlateDecode",
            flate_rgb,
        );
        let content =
            b"q 144 0 0 144 72 400 cm /Im0 Do Q BT /F1 12 Tf 72 720 Td (Sample Text) Tj ET";
        build_single_page_pdf(content, true, |doc| {
            let img_id = doc.add_object(Object::Stream(img_stream));
            vec![("Im0", img_id)]
        })
    }

    pub(crate) fn sample_text_only_pdf() -> Vec<u8> {
        build_single_page_pdf(
            b"BT /F1 12 Tf 72 720 Td (Pure vector text) Tj ET",
            true,
            |_| Vec::new(),
        )
    }
}
