//! Visual PDF signature/stamp embedding via `lopdf` Image `XObject` + `SMask` and vector
//! `Form XObject` (`LiberationSerif` `TrueType` subset) without calling `doc.prune_objects()`.

mod font_subset;
pub mod vector;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::fs_ops::to_fs_path;
use crate::pdf_edit::{PdfEditError, inherited_page_rotation, map_lopdf_open_error, resolve_obj};

pub use self::font_subset::{measure_stamp_char_width, measure_stamp_text_width};
pub use self::vector::{
    BuiltVectorStamp, VectorStampEntry, VectorStampSpec, VectorStampStyle,
    build_vector_stamp_form_xobject, parse_hex_color_rgb,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfStampPlacement {
    pub page_index: usize,
    pub left_ratio: f32,
    pub top_ratio: f32,
    pub width_ratio: f32,
    pub height_ratio: f32,
}

impl PdfStampPlacement {
    #[must_use]
    pub fn clamped(self) -> Self {
        let width = self.width_ratio.clamp(0.01, 1.0);
        let height = self.height_ratio.clamp(0.01, 1.0);
        let left = self.left_ratio.clamp(0.0, (1.0 - width).max(0.0));
        let top = self.top_ratio.clamp(0.0, (1.0 - height).max(0.0));
        Self {
            page_index: self.page_index,
            left_ratio: left,
            top_ratio: top,
            width_ratio: width,
            height_ratio: height,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfStampImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl PdfStampImage {
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, PdfEditError> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| {
                PdfEditError::InvalidDocument("stamp dimensions overflow".to_string())
            })?;
        if width == 0 || height == 0 || rgba.len() != expected {
            return Err(PdfEditError::InvalidDocument(
                "invalid RGBA stamp buffer dimensions".to_string(),
            ));
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfStampOutcome {
    pub bytes: Vec<u8>,
    pub page_count: usize,
    pub stamped_count: usize,
}

pub(crate) fn zlib_compress(data: &[u8]) -> Result<Vec<u8>, PdfEditError> {
    let mut enc = ZlibEncoder::new(Vec::with_capacity(data.len() / 2), Compression::default());
    enc.write_all(data)
        .map_err(|err| PdfEditError::Io(err.to_string()))?;
    enc.finish()
        .map_err(|err| PdfEditError::Io(err.to_string()))
}

pub(crate) fn add_rgba_xobject(
    doc: &mut Document,
    img: &PdfStampImage,
) -> Result<ObjectId, PdfEditError> {
    let px_count = (img.width as usize).saturating_mul(img.height as usize);
    let mut rgb = Vec::with_capacity(px_count * 3);
    let mut alpha = Vec::with_capacity(px_count);
    for px in img.rgba.as_chunks::<4>().0 {
        rgb.extend_from_slice(&px[..3]);
        alpha.push(px[3]);
    }

    let alpha_zlib = zlib_compress(&alpha)?;
    let mut smask_dict = Dictionary::new();
    smask_dict.set("Type", Object::Name(b"XObject".to_vec()));
    smask_dict.set("Subtype", Object::Name(b"Image".to_vec()));
    smask_dict.set("Width", Object::Integer(i64::from(img.width)));
    smask_dict.set("Height", Object::Integer(i64::from(img.height)));
    smask_dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
    smask_dict.set("BitsPerComponent", Object::Integer(8));
    smask_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    let smask_id = doc.add_object(Object::Stream(Stream::new(smask_dict, alpha_zlib)));

    let rgb_zlib = zlib_compress(&rgb)?;
    let mut img_dict = Dictionary::new();
    img_dict.set("Type", Object::Name(b"XObject".to_vec()));
    img_dict.set("Subtype", Object::Name(b"Image".to_vec()));
    img_dict.set("Width", Object::Integer(i64::from(img.width)));
    img_dict.set("Height", Object::Integer(i64::from(img.height)));
    img_dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    img_dict.set("BitsPerComponent", Object::Integer(8));
    img_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    img_dict.set("SMask", Object::Reference(smask_id));
    Ok(doc.add_object(Object::Stream(Stream::new(img_dict, rgb_zlib))))
}

fn pdf_number(obj: &Object) -> Option<f32> {
    match obj {
        Object::Integer(v) => Some(*v as f32),
        Object::Real(v) => Some(*v),
        _ => None,
    }
}

pub(crate) fn inherited_page_box(
    doc: &Document,
    page_id: ObjectId,
    key: &[u8],
) -> Option<[f32; 4]> {
    let mut current_id = Some(page_id);
    for _ in 0..16 {
        let id = current_id?;
        let dict = doc.get_object(id).and_then(Object::as_dict).ok()?;
        if let Ok(raw) = dict.get(key)
            && let Some(Object::Array(arr)) = resolve_obj(doc, raw)
            && arr.len() == 4
            && let (Some(x0), Some(y0), Some(x1), Some(y1)) = (
                pdf_number(&arr[0]),
                pdf_number(&arr[1]),
                pdf_number(&arr[2]),
                pdf_number(&arr[3]),
            )
        {
            return Some([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]);
        }
        current_id = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
    None
}

pub fn pdf_page_sizes_pt_from_bytes(input: &[u8]) -> Result<Vec<(f32, f32)>, PdfEditError> {
    let doc = Document::load_mem(input).map_err(|err| map_lopdf_open_error(&err))?;
    if doc.is_encrypted() {
        return Err(PdfEditError::Encrypted);
    }
    let pages = doc.get_pages();
    let mut out = Vec::with_capacity(pages.len());
    for page_id in pages.values().copied() {
        let page_box = inherited_page_box(&doc, page_id, b"CropBox")
            .or_else(|| inherited_page_box(&doc, page_id, b"MediaBox"))
            .unwrap_or([0.0, 0.0, 595.0, 842.0]);
        let box_w = (page_box[2] - page_box[0]).max(1.0);
        let box_h = (page_box[3] - page_box[1]).max(1.0);
        let rot = inherited_page_rotation(&doc, page_id).rem_euclid(360);
        let dims = if rot == 90 || rot == 270 {
            (box_h, box_w)
        } else {
            (box_w, box_h)
        };
        out.push(dims);
    }
    Ok(out)
}

#[must_use]
pub fn compute_stamp_cm_matrix(
    page_box: [f32; 4],
    rotation_deg: i64,
    placement: PdfStampPlacement,
) -> [f32; 6] {
    let p = placement.clamped();
    let [x0, y0, x1, y1] = page_box;
    let bw = (x1 - x0).max(1.0);
    let bh = (y1 - y0).max(1.0);
    let u0 = p.left_ratio;
    let v0 = p.top_ratio;
    let uw = p.width_ratio;
    let vh = p.height_ratio;
    match rotation_deg.rem_euclid(360) {
        90 => [
            0.0,
            uw * bh,
            -vh * bw,
            0.0,
            x0 + (v0 + vh) * bw,
            y0 + u0 * bh,
        ],
        180 => [
            -uw * bw,
            0.0,
            0.0,
            -vh * bh,
            x1 - u0 * bw,
            y0 + (v0 + vh) * bh,
        ],
        270 => [
            0.0,
            -uw * bh,
            vh * bw,
            0.0,
            x1 - (v0 + vh) * bw,
            y1 - u0 * bh,
        ],
        _ => [
            uw * bw,
            0.0,
            0.0,
            vh * bh,
            x0 + u0 * bw,
            y1 - (v0 + vh) * bh,
        ],
    }
}

pub(crate) fn inherited_resources_dict(doc: &Document, page_id: ObjectId) -> Dictionary {
    let mut current_id = Some(page_id);
    for _ in 0..16 {
        let Some(id) = current_id else {
            break;
        };
        let Ok(dict) = doc.get_object(id).and_then(Object::as_dict) else {
            break;
        };
        if let Ok(raw) = dict.get(b"Resources")
            && let Some(Object::Dictionary(res)) = resolve_obj(doc, raw)
        {
            return res.clone();
        }
        current_id = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
    Dictionary::new()
}

pub(crate) fn attach_unique_xobject_resource(
    doc: &mut Document,
    page_id: ObjectId,
    xobj_id: ObjectId,
) -> Result<String, PdfEditError> {
    let mut res_dict = inherited_resources_dict(doc, page_id);
    let mut xobj_dict = res_dict
        .get(b"XObject")
        .ok()
        .and_then(|raw| resolve_obj(doc, raw))
        .and_then(|obj| obj.as_dict().ok())
        .cloned()
        .unwrap_or_default();
    let mut seq = 0u32;
    let res_name = loop {
        let candidate = format!("KadrjSig{seq}");
        if xobj_dict.get(candidate.as_bytes()).is_err() {
            break candidate;
        }
        seq = seq.saturating_add(1);
    };
    xobj_dict.set(res_name.as_bytes(), Object::Reference(xobj_id));
    res_dict.set("XObject", Object::Dictionary(xobj_dict));

    let page_dict = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|err| PdfEditError::InvalidDocument(err.to_string()))?;
    page_dict.set("Resources", Object::Dictionary(res_dict));
    Ok(res_name)
}

pub(crate) fn append_isolated_stamp_stream(
    doc: &mut Document,
    page_id: ObjectId,
    stamp_ops: &[u8],
) -> Result<(), PdfEditError> {
    let raw_contents = doc
        .get_object(page_id)
        .and_then(Object::as_dict)
        .map_err(|err| PdfEditError::InvalidDocument(err.to_string()))?
        .get(b"Contents")
        .ok()
        .cloned();
    let existing = match raw_contents {
        Some(Object::Reference(ref_id)) => {
            if let Ok(Object::Array(items)) = doc.get_object(ref_id) {
                items.clone()
            } else {
                vec![Object::Reference(ref_id)]
            }
        }
        Some(Object::Array(items)) => items,
        _ => Vec::new(),
    };

    if existing.is_empty() {
        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            stamp_ops.to_vec(),
        )));
        let page_dict = doc
            .get_object_mut(page_id)
            .and_then(Object::as_dict_mut)
            .map_err(|err| PdfEditError::InvalidDocument(err.to_string()))?;
        page_dict.set("Contents", Object::Reference(content_id));
        return Ok(());
    }

    let push_state_id = doc.add_object(Object::Stream(Stream::new(
        Dictionary::new(),
        b"q\n".to_vec(),
    )));
    let mut tail_bytes = Vec::with_capacity(stamp_ops.len() + 3);
    tail_bytes.extend_from_slice(b"\nQ\n");
    tail_bytes.extend_from_slice(stamp_ops);
    let stamp_stream_id =
        doc.add_object(Object::Stream(Stream::new(Dictionary::new(), tail_bytes)));

    let mut next_contents = Vec::with_capacity(existing.len() + 2);
    next_contents.push(Object::Reference(push_state_id));
    next_contents.extend(existing);
    next_contents.push(Object::Reference(stamp_stream_id));

    let page_dict = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|err| PdfEditError::InvalidDocument(err.to_string()))?;
    page_dict.set("Contents", Object::Array(next_contents));
    Ok(())
}

pub fn stamp_pdf_bytes_with_progress<F>(
    input: &[u8],
    stamps: &[(PdfStampPlacement, &PdfStampImage)],
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PdfStampOutcome, PdfEditError>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(10);

    let mut doc = Document::load_mem(input).map_err(|err| map_lopdf_open_error(&err))?;
    if doc.is_encrypted() {
        return Err(PdfEditError::Encrypted);
    }
    let pages = doc.get_pages();
    let total = pages.len();
    if stamps.is_empty() {
        on_progress(100);
        return Ok(PdfStampOutcome {
            bytes: input.to_vec(),
            page_count: total,
            stamped_count: 0,
        });
    }

    let stamp_total = stamps.len();
    for (idx, (placement, img)) in stamps.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(PdfEditError::Cancelled);
        }
        let page_num = u32::try_from(placement.page_index)
            .ok()
            .and_then(|p| p.checked_add(1))
            .ok_or(PdfEditError::PageOutOfBounds {
                index: placement.page_index,
                total,
            })?;
        let page_id = pages
            .get(&page_num)
            .copied()
            .ok_or(PdfEditError::PageOutOfBounds {
                index: placement.page_index,
                total,
            })?;

        let page_box = inherited_page_box(&doc, page_id, b"CropBox")
            .or_else(|| inherited_page_box(&doc, page_id, b"MediaBox"))
            .unwrap_or([0.0, 0.0, 595.0, 842.0]);
        let rot = inherited_page_rotation(&doc, page_id);
        let [m0, m1, m2, m3, tx, ty] = compute_stamp_cm_matrix(page_box, rot, *placement);

        let xobj_id = add_rgba_xobject(&mut doc, img)?;
        let res_name = attach_unique_xobject_resource(&mut doc, page_id, xobj_id)?;
        let ops =
            format!("q\n{m0:.4} {m1:.4} {m2:.4} {m3:.4} {tx:.4} {ty:.4} cm\n/{res_name} Do\nQ\n");
        append_isolated_stamp_stream(&mut doc, page_id, ops.as_bytes())?;

        let pct = 20 + ((idx + 1) * 60 / stamp_total) as u8;
        on_progress(pct.min(80));
    }

    // Never call doc.prune_objects() in lopdf 0.47 when modifying PDFs in place.
    let mut out_bytes = Vec::with_capacity(input.len() + 4096);
    doc.save_to(&mut out_bytes)
        .map_err(|err| PdfEditError::Io(err.to_string()))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(100);

    Ok(PdfStampOutcome {
        bytes: out_bytes,
        page_count: total,
        stamped_count: stamp_total,
    })
}

pub fn stamp_pdf_file_with_progress<F>(
    file_path: &Path,
    stamps: &[(PdfStampPlacement, &PdfStampImage)],
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PdfStampOutcome, PdfEditError>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(5);
    let input = fs::read(to_fs_path(file_path)).map_err(|err| PdfEditError::Io(err.to_string()))?;
    stamp_pdf_bytes_with_progress(&input, stamps, cancel, on_progress)
}

pub fn stamp_pdf_vector_bytes_with_progress<F>(
    input: &[u8],
    stamps: &[(PdfStampPlacement, &VectorStampSpec)],
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PdfStampOutcome, PdfEditError>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(10);

    let mut doc = Document::load_mem(input).map_err(|err| map_lopdf_open_error(&err))?;
    if doc.is_encrypted() {
        return Err(PdfEditError::Encrypted);
    }
    let pages = doc.get_pages();
    let total = pages.len();
    if stamps.is_empty() {
        on_progress(100);
        return Ok(PdfStampOutcome {
            bytes: input.to_vec(),
            page_count: total,
            stamped_count: 0,
        });
    }

    let stamp_total = stamps.len();
    for (idx, (placement, spec)) in stamps.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(PdfEditError::Cancelled);
        }
        let page_num = u32::try_from(placement.page_index)
            .ok()
            .and_then(|p| p.checked_add(1))
            .ok_or(PdfEditError::PageOutOfBounds {
                index: placement.page_index,
                total,
            })?;
        let page_id = pages
            .get(&page_num)
            .copied()
            .ok_or(PdfEditError::PageOutOfBounds {
                index: placement.page_index,
                total,
            })?;

        let page_box = inherited_page_box(&doc, page_id, b"CropBox")
            .or_else(|| inherited_page_box(&doc, page_id, b"MediaBox"))
            .unwrap_or([0.0, 0.0, 595.0, 842.0]);
        let rot = inherited_page_rotation(&doc, page_id);
        let mat = compute_stamp_cm_matrix(page_box, rot, *placement);

        let built = build_vector_stamp_form_xobject(&mut doc, spec)?;
        let res_name = attach_unique_xobject_resource(&mut doc, page_id, built.form_xobject_id)?;
        let inv_w = 1.0 / built.width_units.max(1.0);
        let inv_h = 1.0 / built.height_units.max(1.0);
        let ops = format!(
            "q\n{:.6} {:.6} {:.6} {:.6} {:.4} {:.4} cm\n/{res_name} Do\nQ\n",
            mat[0] * inv_w,
            mat[1] * inv_w,
            mat[2] * inv_h,
            mat[3] * inv_h,
            mat[4],
            mat[5],
        );
        append_isolated_stamp_stream(&mut doc, page_id, ops.as_bytes())?;

        let pct = 20 + ((idx + 1) * 60 / stamp_total) as u8;
        on_progress(pct.min(80));
    }

    // Never call doc.prune_objects() in lopdf 0.47 when modifying PDFs in place.
    let mut out_bytes = Vec::with_capacity(input.len() + 8192);
    doc.save_to(&mut out_bytes)
        .map_err(|err| PdfEditError::Io(err.to_string()))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(100);

    Ok(PdfStampOutcome {
        bytes: out_bytes,
        page_count: total,
        stamped_count: stamp_total,
    })
}

pub fn stamp_pdf_vector_file_with_progress<F>(
    file_path: &Path,
    stamps: &[(PdfStampPlacement, &VectorStampSpec)],
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PdfStampOutcome, PdfEditError>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(5);
    let input = fs::read(to_fs_path(file_path)).map_err(|err| PdfEditError::Io(err.to_string()))?;
    stamp_pdf_vector_bytes_with_progress(&input, stamps, cancel, on_progress)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use lopdf::{Dictionary, Document, Object, Stream};

    use super::{
        PdfStampImage, PdfStampPlacement, compute_stamp_cm_matrix, pdf_page_sizes_pt_from_bytes,
        stamp_pdf_bytes_with_progress,
    };
    use crate::pdf_edit::PdfEditError;

    fn build_single_page_pdf(rotate: Option<i64>) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_tree_id = doc.new_object_id();
        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            b"BT (Hello) Tj ET".to_vec(),
        )));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_tree_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 600.into(), 800.into()]),
        );
        page.set("Contents", Object::Reference(content_id));
        if let Some(deg) = rotate {
            page.set("Rotate", Object::Integer(deg));
        }
        let page_id = doc.add_object(Object::Dictionary(page));
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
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

    #[test]
    fn stamp_cm_matrix_handles_all_quarter_rotations() {
        let placement = PdfStampPlacement {
            page_index: 0,
            left_ratio: 0.1,
            top_ratio: 0.2,
            width_ratio: 0.25,
            height_ratio: 0.1,
        };
        let m0 = compute_stamp_cm_matrix([0.0, 0.0, 600.0, 800.0], 0, placement);
        assert!((m0[0] - 150.0).abs() < 1e-3);
        assert!((m0[3] - 80.0).abs() < 1e-3);
        assert!((m0[4] - 60.0).abs() < 1e-3);
        assert!((m0[5] - 560.0).abs() < 1e-3);

        let m90 = compute_stamp_cm_matrix([0.0, 0.0, 600.0, 800.0], 90, placement);
        assert!((m90[1] - 200.0).abs() < 1e-3);
        assert!((m90[2] + 60.0).abs() < 1e-3);

        let m180 = compute_stamp_cm_matrix([0.0, 0.0, 600.0, 800.0], 180, placement);
        assert!((m180[0] + 150.0).abs() < 1e-3);
        assert!((m180[3] + 80.0).abs() < 1e-3);

        let m270 = compute_stamp_cm_matrix([0.0, 0.0, 600.0, 800.0], 270, placement);
        assert!((m270[1] + 200.0).abs() < 1e-3);
        assert!((m270[2] - 60.0).abs() < 1e-3);
    }

    #[test]
    fn stamp_pdf_embeds_xobject_smask_and_appends_content() {
        let raw = build_single_page_pdf(None);
        let img = PdfStampImage::new(
            2,
            2,
            vec![
                0, 120, 220, 255, 0, 120, 220, 128, 0, 0, 0, 0, 255, 255, 255, 255,
            ],
        )
        .unwrap();
        let placement = PdfStampPlacement {
            page_index: 0,
            left_ratio: 0.5,
            top_ratio: 0.7,
            width_ratio: 0.3,
            height_ratio: 0.12,
        };
        let cancel = AtomicBool::new(false);
        let out =
            stamp_pdf_bytes_with_progress(&raw, &[(placement, &img)], &cancel, |_| {}).unwrap();
        assert_eq!(out.page_count, 1);
        assert_eq!(out.stamped_count, 1);

        let reloaded = Document::load_mem(&out.bytes).unwrap();
        let page_id = reloaded.get_pages()[&1];
        let page_dict = reloaded.get_object(page_id).unwrap().as_dict().unwrap();
        let res = page_dict.get(b"Resources").unwrap().as_dict().unwrap();
        let xobjs = res.get(b"XObject").unwrap().as_dict().unwrap();
        let xobj_ref = xobjs.get(b"KadrjSig0").unwrap().as_reference().unwrap();
        let xobj = reloaded.get_object(xobj_ref).unwrap().as_stream().unwrap();
        assert!(xobj.dict.get(b"SMask").is_ok());

        let oob = stamp_pdf_bytes_with_progress(
            &raw,
            &[(
                PdfStampPlacement {
                    page_index: 4,
                    ..placement
                },
                &img,
            )],
            &cancel,
            |_| {},
        );
        assert_eq!(
            oob,
            Err(PdfEditError::PageOutOfBounds { index: 4, total: 1 })
        );
    }

    #[test]
    fn sequential_stamps_keep_unique_names_and_isolate_graphics_state() {
        let raw = build_single_page_pdf(None);
        let img = PdfStampImage::new(1, 1, vec![10, 20, 30, 255]).unwrap();
        let placement = PdfStampPlacement {
            page_index: 0,
            left_ratio: 0.2,
            top_ratio: 0.3,
            width_ratio: 0.2,
            height_ratio: 0.1,
        };
        let cancel = AtomicBool::new(false);
        let first_out =
            stamp_pdf_bytes_with_progress(&raw, &[(placement, &img)], &cancel, |_| {}).unwrap();
        let second_out =
            stamp_pdf_bytes_with_progress(&first_out.bytes, &[(placement, &img)], &cancel, |_| {})
                .unwrap();

        let reloaded = Document::load_mem(&second_out.bytes).unwrap();
        let leaf_page_id = reloaded.get_pages()[&1];
        let page_dict = reloaded
            .get_object(leaf_page_id)
            .unwrap()
            .as_dict()
            .unwrap();
        let res = page_dict.get(b"Resources").unwrap().as_dict().unwrap();
        let xobjs = res.get(b"XObject").unwrap().as_dict().unwrap();
        let first_ref = xobjs.get(b"KadrjSig0").unwrap().as_reference().unwrap();
        let second_ref = xobjs.get(b"KadrjSig1").unwrap().as_reference().unwrap();
        assert_ne!(first_ref, second_ref);

        let contents = page_dict.get(b"Contents").unwrap().as_array().unwrap();
        assert!(contents.len() >= 5);
        let head_id = contents.first().unwrap().as_reference().unwrap();
        let tail_id = contents.last().unwrap().as_reference().unwrap();
        let head_stream = reloaded.get_object(head_id).unwrap().as_stream().unwrap();
        let tail_stream = reloaded.get_object(tail_id).unwrap().as_stream().unwrap();
        assert_eq!(head_stream.content, b"q\n");
        assert!(tail_stream.content.starts_with(b"\nQ\nq\n"));
    }

    #[test]
    fn stamping_preserves_inherited_parent_resources() {
        let mut doc = Document::with_version("1.5");
        let parent_pages_id = doc.new_object_id();
        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            b"BT /F1 12 Tf (Hi) Tj ET".to_vec(),
        )));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(parent_pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 600.into(), 800.into()]),
        );
        page.set("Contents", Object::Reference(content_id));
        let leaf_page_id = doc.add_object(Object::Dictionary(page));

        let mut font_dict = Dictionary::new();
        font_dict.set("F1", Object::Dictionary(Dictionary::new()));
        let mut parent_res = Dictionary::new();
        parent_res.set("Font", Object::Dictionary(font_dict));
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(vec![Object::Reference(leaf_page_id)]));
        pages.set("Count", Object::Integer(1));
        pages.set("Resources", Object::Dictionary(parent_res));
        doc.objects
            .insert(parent_pages_id, Object::Dictionary(pages));

        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(parent_pages_id));
        let cat_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(cat_id));
        let mut raw = Vec::new();
        doc.save_to(&mut raw).unwrap();

        let img = PdfStampImage::new(1, 1, vec![0, 0, 255, 255]).unwrap();
        let placement = PdfStampPlacement {
            page_index: 0,
            left_ratio: 0.1,
            top_ratio: 0.1,
            width_ratio: 0.2,
            height_ratio: 0.1,
        };
        let out = stamp_pdf_bytes_with_progress(
            &raw,
            &[(placement, &img)],
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        let reloaded = Document::load_mem(&out.bytes).unwrap();
        let page_id = reloaded.get_pages()[&1];
        let page_res = reloaded
            .get_object(page_id)
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"Resources")
            .unwrap()
            .as_dict()
            .unwrap();
        assert!(
            page_res
                .get(b"Font")
                .unwrap()
                .as_dict()
                .unwrap()
                .get(b"F1")
                .is_ok()
        );
        assert!(
            page_res
                .get(b"XObject")
                .unwrap()
                .as_dict()
                .unwrap()
                .get(b"KadrjSig0")
                .is_ok()
        );
    }

    #[test]
    fn pdf_page_sizes_respect_page_rotation() {
        let upright = build_single_page_pdf(None);
        assert_eq!(
            pdf_page_sizes_pt_from_bytes(&upright).unwrap(),
            vec![(600.0, 800.0)]
        );

        let rotated = build_single_page_pdf(Some(90));
        assert_eq!(
            pdf_page_sizes_pt_from_bytes(&rotated).unwrap(),
            vec![(800.0, 600.0)]
        );
    }
}
