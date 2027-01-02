//! Vector PDF freehand & highlighter annotation embedding via `lopdf` content streams
//! and `/ExtGState` stroke opacity, preserving inherited `/Resources` without `prune_objects()`.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::fs_ops::to_fs_path;
use crate::pdf_edit::{PdfEditError, inherited_page_rotation, map_lopdf_open_error, resolve_obj};
use crate::pdf_stamp::{
    append_isolated_stamp_stream, inherited_page_box, inherited_resources_dict,
};

#[derive(Debug, Clone, PartialEq)]
pub struct PdfAnnotationStroke {
    pub page_index: usize,
    pub color_rgb: [u8; 3],
    pub alpha: f32,
    pub width_ratio: f32,
    pub points: Vec<(f32, f32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfAnnotateOutcome {
    pub bytes: Vec<u8>,
    pub page_count: usize,
    pub annotated_pages: usize,
    pub stroke_count: usize,
}

#[must_use]
pub fn map_page_uv_to_pdf_pt(
    page_box: [f32; 4],
    rotation_deg: i64,
    norm_x: f32,
    norm_y: f32,
) -> (f32, f32) {
    let [box_left, box_bottom, box_right, box_top] = page_box;
    let box_width = (box_right - box_left).max(1.0);
    let box_height = (box_top - box_bottom).max(1.0);
    let clamped_x = norm_x.clamp(0.0, 1.0);
    let clamped_y = norm_y.clamp(0.0, 1.0);
    match rotation_deg.rem_euclid(360) {
        90 => (
            box_left + clamped_y * box_width,
            box_bottom + clamped_x * box_height,
        ),
        180 => (
            box_right - clamped_x * box_width,
            box_bottom + clamped_y * box_height,
        ),
        270 => (
            box_right - clamped_y * box_width,
            box_top - clamped_x * box_height,
        ),
        _ => (
            box_left + clamped_x * box_width,
            box_top - clamped_y * box_height,
        ),
    }
}

fn attach_unique_extgstate(
    doc: &mut Document,
    page_id: ObjectId,
    alpha: f32,
) -> Result<String, PdfEditError> {
    let mut gs_entry = Dictionary::new();
    gs_entry.set("Type", Object::Name(b"ExtGState".to_vec()));
    gs_entry.set("CA", Object::Real(alpha));
    gs_entry.set("ca", Object::Real(alpha));
    gs_entry.set("BM", Object::Name(b"Normal".to_vec()));
    let gs_obj_id = doc.add_object(Object::Dictionary(gs_entry));

    let mut res_dict = inherited_resources_dict(doc, page_id);
    let mut gs_dict = res_dict
        .get(b"ExtGState")
        .ok()
        .and_then(|raw| resolve_obj(doc, raw))
        .and_then(|obj| obj.as_dict().ok())
        .cloned()
        .unwrap_or_default();
    let mut seq = 0u32;
    let res_name = loop {
        let candidate = format!("KadrjAnnGs{seq}");
        if gs_dict.get(candidate.as_bytes()).is_err() {
            break candidate;
        }
        seq = seq.saturating_add(1);
    };
    gs_dict.set(res_name.as_bytes(), Object::Reference(gs_obj_id));
    res_dict.set("ExtGState", Object::Dictionary(gs_dict));

    let page_dict = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|err| PdfEditError::InvalidDocument(err.to_string()))?;
    page_dict.set("Resources", Object::Dictionary(res_dict));
    Ok(res_name)
}

fn append_stroke_ops(
    ops: &mut String,
    stroke: &PdfAnnotationStroke,
    page_box: [f32; 4],
    rotation_deg: i64,
    gs_name: Option<&str>,
) {
    if stroke.points.is_empty() {
        return;
    }
    let min_side = (page_box[2] - page_box[0])
        .min(page_box[3] - page_box[1])
        .max(1.0);
    let line_width = (stroke.width_ratio * min_side).max(0.5);
    let red = f32::from(stroke.color_rgb[0]) / 255.0;
    let green = f32::from(stroke.color_rgb[1]) / 255.0;
    let blue = f32::from(stroke.color_rgb[2]) / 255.0;

    ops.push_str("q\n");
    if let Some(name) = gs_name {
        let _ = writeln!(ops, "/{name} gs");
    }
    let _ = writeln!(
        ops,
        "1 J 1 j {line_width:.3} w {red:.4} {green:.4} {blue:.4} RG"
    );

    let first = map_page_uv_to_pdf_pt(
        page_box,
        rotation_deg,
        stroke.points[0].0,
        stroke.points[0].1,
    );
    let _ = writeln!(ops, "{:.3} {:.3} m", first.0, first.1);
    if stroke.points.len() == 1 {
        let _ = writeln!(ops, "{:.3} {:.3} l", first.0, first.1);
    } else {
        for &(norm_x, norm_y) in &stroke.points[1..] {
            let pt = map_page_uv_to_pdf_pt(page_box, rotation_deg, norm_x, norm_y);
            let _ = writeln!(ops, "{:.3} {:.3} l", pt.0, pt.1);
        }
    }
    ops.push_str("S\nQ\n");
}

pub fn annotate_pdf_bytes_with_progress<F>(
    input: &[u8],
    strokes: &[PdfAnnotationStroke],
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PdfAnnotateOutcome, PdfEditError>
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

    let mut by_page: BTreeMap<usize, Vec<&PdfAnnotationStroke>> = BTreeMap::new();
    for stroke in strokes {
        if !stroke.points.is_empty() {
            by_page.entry(stroke.page_index).or_default().push(stroke);
        }
    }
    if by_page.is_empty() {
        on_progress(100);
        return Ok(PdfAnnotateOutcome {
            bytes: input.to_vec(),
            page_count: total,
            annotated_pages: 0,
            stroke_count: 0,
        });
    }

    let target_pages = by_page.len();
    let mut written_strokes = 0usize;
    for (idx, (page_index, page_strokes)) in by_page.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(PdfEditError::Cancelled);
        }
        let page_num = u32::try_from(page_index)
            .ok()
            .and_then(|num| num.checked_add(1))
            .ok_or(PdfEditError::PageOutOfBounds {
                index: page_index,
                total,
            })?;
        let page_id = pages
            .get(&page_num)
            .copied()
            .ok_or(PdfEditError::PageOutOfBounds {
                index: page_index,
                total,
            })?;

        let page_box = inherited_page_box(&doc, page_id, b"CropBox")
            .or_else(|| inherited_page_box(&doc, page_id, b"MediaBox"))
            .unwrap_or([0.0, 0.0, 595.0, 842.0]);
        let rot = inherited_page_rotation(&doc, page_id);

        let mut alpha_states: HashMap<u16, String> = HashMap::new();
        let mut ops = String::new();
        for stroke in page_strokes {
            let alpha = stroke.alpha.clamp(0.05, 1.0);
            let gs_name = if alpha < 0.999 {
                let alpha_key = (alpha * 1000.0).round() as u16;
                if let Some(existing) = alpha_states.get(&alpha_key) {
                    Some(existing.clone())
                } else {
                    let name = attach_unique_extgstate(&mut doc, page_id, alpha)?;
                    alpha_states.insert(alpha_key, name.clone());
                    Some(name)
                }
            } else {
                None
            };
            append_stroke_ops(&mut ops, stroke, page_box, rot, gs_name.as_deref());
            written_strokes += 1;
        }
        append_isolated_stamp_stream(&mut doc, page_id, ops.as_bytes())?;

        let pct = 20 + ((idx + 1) * 60 / target_pages) as u8;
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

    Ok(PdfAnnotateOutcome {
        bytes: out_bytes,
        page_count: total,
        annotated_pages: target_pages,
        stroke_count: written_strokes,
    })
}

pub fn annotate_pdf_file_with_progress<F>(
    file_path: &Path,
    strokes: &[PdfAnnotationStroke],
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PdfAnnotateOutcome, PdfEditError>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(5);
    let input = fs::read(to_fs_path(file_path)).map_err(|err| PdfEditError::Io(err.to_string()))?;
    annotate_pdf_bytes_with_progress(&input, strokes, cancel, on_progress)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use lopdf::{Dictionary, Document, Object, Stream};

    use super::{PdfAnnotationStroke, annotate_pdf_bytes_with_progress, map_page_uv_to_pdf_pt};
    use crate::pdf_edit::PdfEditError;

    fn build_two_page_pdf_with_inherited_font() -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_tree_id = doc.new_object_id();

        let mut make_page = |rotate: Option<i64>| {
            let content_id = doc.add_object(Object::Stream(Stream::new(
                Dictionary::new(),
                b"BT /F1 12 Tf (Hi) Tj ET".to_vec(),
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
            doc.add_object(Object::Dictionary(page))
        };
        let first_id = make_page(None);
        let second_id = make_page(Some(90));

        let mut font_dict = Dictionary::new();
        font_dict.set("F1", Object::Dictionary(Dictionary::new()));
        let mut parent_res = Dictionary::new();
        parent_res.set("Font", Object::Dictionary(font_dict));
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set(
            "Kids",
            Object::Array(vec![
                Object::Reference(first_id),
                Object::Reference(second_id),
            ]),
        );
        pages.set("Count", Object::Integer(2));
        pages.set("Resources", Object::Dictionary(parent_res));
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
    fn map_page_uv_handles_cropbox_and_all_quarter_rotations() {
        let crop = [10.0, 20.0, 610.0, 820.0];
        let upright = map_page_uv_to_pdf_pt(crop, 0, 0.25, 0.5);
        assert!((upright.0 - 160.0).abs() < 1e-3);
        assert!((upright.1 - 420.0).abs() < 1e-3);

        let clockwise = map_page_uv_to_pdf_pt(crop, 90, 0.25, 0.5);
        assert!((clockwise.0 - 310.0).abs() < 1e-3);
        assert!((clockwise.1 - 220.0).abs() < 1e-3);

        let rot180 = map_page_uv_to_pdf_pt(crop, 180, 0.25, 0.5);
        assert!((rot180.0 - 460.0).abs() < 1e-3);
        assert!((rot180.1 - 420.0).abs() < 1e-3);

        let left_turn = map_page_uv_to_pdf_pt(crop, 270, 0.25, 0.5);
        assert!((left_turn.0 - 310.0).abs() < 1e-3);
        assert!((left_turn.1 - 620.0).abs() < 1e-3);
    }

    #[test]
    fn annotate_pdf_embeds_vector_strokes_and_preserves_resources() {
        let raw = build_two_page_pdf_with_inherited_font();
        let strokes = vec![
            PdfAnnotationStroke {
                page_index: 0,
                color_rgb: [0xF5, 0x9E, 0x0B],
                alpha: 0.38,
                width_ratio: 0.024,
                points: vec![(0.1, 0.2), (0.8, 0.2)],
            },
            PdfAnnotationStroke {
                page_index: 0,
                color_rgb: [0xE1, 0x1D, 0x48],
                alpha: 1.0,
                width_ratio: 0.005,
                points: vec![(0.5, 0.5)],
            },
            PdfAnnotationStroke {
                page_index: 1,
                color_rgb: [0x25, 0x63, 0xEB],
                alpha: 1.0,
                width_ratio: 0.008,
                points: vec![(0.2, 0.3), (0.7, 0.7)],
            },
        ];
        let cancel = AtomicBool::new(false);
        let outcome = annotate_pdf_bytes_with_progress(&raw, &strokes, &cancel, |_| {}).unwrap();
        assert_eq!(outcome.page_count, 2);
        assert_eq!(outcome.annotated_pages, 2);
        assert_eq!(outcome.stroke_count, 3);

        let reloaded = Document::load_mem(&outcome.bytes).unwrap();
        let first_id = reloaded.get_pages()[&1];
        let first_dict = reloaded.get_object(first_id).unwrap().as_dict().unwrap();
        let res = first_dict.get(b"Resources").unwrap().as_dict().unwrap();
        assert!(
            res.get(b"Font")
                .unwrap()
                .as_dict()
                .unwrap()
                .get(b"F1")
                .is_ok()
        );
        let gs_ref = res
            .get(b"ExtGState")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"KadrjAnnGs0")
            .unwrap()
            .as_reference()
            .unwrap();
        let gs_dict = reloaded.get_object(gs_ref).unwrap().as_dict().unwrap();
        assert_eq!(gs_dict.get(b"CA").unwrap().as_float().unwrap(), 0.38);

        let contents = first_dict.get(b"Contents").unwrap().as_array().unwrap();
        assert_eq!(contents.len(), 3);

        let second_id = reloaded.get_pages()[&2];
        let second_dict = reloaded.get_object(second_id).unwrap().as_dict().unwrap();
        assert!(second_dict.get(b"Resources").is_err());

        let oob = annotate_pdf_bytes_with_progress(
            &raw,
            &[PdfAnnotationStroke {
                page_index: 5,
                ..strokes[0].clone()
            }],
            &cancel,
            |_| {},
        );
        assert_eq!(
            oob,
            Err(PdfEditError::PageOutOfBounds { index: 5, total: 2 })
        );

        let pre_cancel = AtomicBool::new(true);
        assert_eq!(
            annotate_pdf_bytes_with_progress(&raw, &strokes, &pre_cancel, |_| {}),
            Err(PdfEditError::Cancelled)
        );
    }
}
