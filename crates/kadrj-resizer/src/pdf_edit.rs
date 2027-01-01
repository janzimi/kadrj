//! Lossless single-page PDF rotation via `lopdf` `/Rotate` without `doc.prune_objects()`.

use std::error::Error;
use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use lopdf::{Document, Object, ObjectId};

use crate::fs_ops::to_fs_path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfEditError {
    Io(String),
    Encrypted,
    InvalidDocument(String),
    PageOutOfBounds { index: usize, total: usize },
    Cancelled,
}

impl fmt::Display for PdfEditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(reason) => write!(formatter, "PDF I/O failed: {reason}"),
            Self::Encrypted => formatter.write_str("PDF document is password-protected"),
            Self::InvalidDocument(reason) => write!(formatter, "invalid PDF document: {reason}"),
            Self::PageOutOfBounds { index, total } => {
                write!(formatter, "PDF page index {index} out of bounds ({total})")
            }
            Self::Cancelled => formatter.write_str("PDF edit cancelled"),
        }
    }
}

impl Error for PdfEditError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfRotateOutcome {
    pub bytes: Vec<u8>,
    pub page_index: usize,
    pub rotation_deg: u16,
    pub page_count: usize,
}

#[must_use]
pub fn compose_pdf_rotation(current_deg: i64, quarter_turns_cw: u8) -> u16 {
    let base = current_deg.rem_euclid(360);
    let delta = i64::from(quarter_turns_cw % 4) * 90;
    (base + delta).rem_euclid(360) as u16
}

pub(crate) fn map_lopdf_open_error(err: &lopdf::Error) -> PdfEditError {
    let lower = err.to_string().to_ascii_lowercase();
    if lower.contains("decrypt") || lower.contains("encrypt") || lower.contains("password") {
        PdfEditError::Encrypted
    } else {
        PdfEditError::InvalidDocument(err.to_string())
    }
}

pub(crate) fn resolve_obj<'a>(doc: &'a Document, mut obj: &'a Object) -> Option<&'a Object> {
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

pub(crate) fn inherited_page_rotation(doc: &Document, page_id: ObjectId) -> i64 {
    let mut current_id = Some(page_id);
    for _ in 0..16 {
        let Some(id) = current_id else {
            break;
        };
        let Ok(dict) = doc.get_object(id).and_then(Object::as_dict) else {
            break;
        };
        if let Ok(rot_obj) = dict.get(b"Rotate")
            && let Some(deg) = resolve_obj(doc, rot_obj).and_then(|obj| obj.as_i64().ok())
        {
            return deg;
        }
        current_id = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
    0
}

pub fn rotate_pdf_page_bytes_with_progress<F>(
    input: &[u8],
    page_index: usize,
    quarter_turns_cw: u8,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PdfRotateOutcome, PdfEditError>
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
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(40);

    let pages = doc.get_pages();
    let total = pages.len();
    let page_num = u32::try_from(page_index)
        .ok()
        .and_then(|idx| idx.checked_add(1))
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

    let current_deg = inherited_page_rotation(&doc, page_id);
    let turns = quarter_turns_cw % 4;
    let new_deg = compose_pdf_rotation(current_deg, turns);
    if turns == 0 {
        on_progress(100);
        return Ok(PdfRotateOutcome {
            bytes: input.to_vec(),
            page_index,
            rotation_deg: new_deg,
            page_count: total,
        });
    }

    let page_dict = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|err| PdfEditError::InvalidDocument(err.to_string()))?;
    page_dict.set("Rotate", Object::Integer(i64::from(new_deg)));
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(70);

    // Never call doc.prune_objects() in lopdf 0.47 when modifying PDFs in place.
    let mut out_bytes = Vec::with_capacity(input.len() + 64);
    doc.save_to(&mut out_bytes)
        .map_err(|err| PdfEditError::Io(err.to_string()))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(100);

    Ok(PdfRotateOutcome {
        bytes: out_bytes,
        page_index,
        rotation_deg: new_deg,
        page_count: total,
    })
}

pub fn rotate_pdf_page_file_with_progress<F>(
    file_path: &Path,
    page_index: usize,
    quarter_turns_cw: u8,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PdfRotateOutcome, PdfEditError>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    on_progress(5);
    let input = fs::read(to_fs_path(file_path)).map_err(|err| PdfEditError::Io(err.to_string()))?;
    rotate_pdf_page_bytes_with_progress(&input, page_index, quarter_turns_cw, cancel, on_progress)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use lopdf::{Dictionary, Document, Object, Stream};

    use super::{
        PdfEditError, compose_pdf_rotation, inherited_page_rotation,
        rotate_pdf_page_bytes_with_progress,
    };

    fn build_two_page_pdf(parent_rotate: Option<i64>, encrypted: bool) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_tree_id = doc.new_object_id();
        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            b"BT (Test) Tj ET".to_vec(),
        )));

        let mut first_page = Dictionary::new();
        first_page.set("Type", Object::Name(b"Page".to_vec()));
        first_page.set("Parent", Object::Reference(pages_tree_id));
        first_page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 595.into(), 842.into()]),
        );
        first_page.set("Contents", Object::Reference(content_id));
        let first_page_id = doc.add_object(Object::Dictionary(first_page));

        let mut second_page = Dictionary::new();
        second_page.set("Type", Object::Name(b"Page".to_vec()));
        second_page.set("Parent", Object::Reference(pages_tree_id));
        second_page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 595.into(), 842.into()]),
        );
        second_page.set("Contents", Object::Reference(content_id));
        let second_page_id = doc.add_object(Object::Dictionary(second_page));

        let mut pages_tree = Dictionary::new();
        pages_tree.set("Type", Object::Name(b"Pages".to_vec()));
        pages_tree.set(
            "Kids",
            Object::Array(vec![
                Object::Reference(first_page_id),
                Object::Reference(second_page_id),
            ]),
        );
        pages_tree.set("Count", Object::Integer(2));
        if let Some(deg) = parent_rotate {
            pages_tree.set("Rotate", Object::Integer(deg));
        }
        doc.objects
            .insert(pages_tree_id, Object::Dictionary(pages_tree));

        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_tree_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));
        if encrypted {
            let mut enc = Dictionary::new();
            enc.set("Filter", Object::Name(b"Standard".to_vec()));
            let enc_id = doc.add_object(Object::Dictionary(enc));
            doc.trailer.set("Encrypt", Object::Reference(enc_id));
        }

        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn compose_pdf_rotation_normalizes_positive_and_negative_angles() {
        assert_eq!(compose_pdf_rotation(0, 1), 90);
        assert_eq!(compose_pdf_rotation(270, 1), 0);
        assert_eq!(compose_pdf_rotation(0, 3), 270);
        assert_eq!(compose_pdf_rotation(-90, 1), 0);
        assert_eq!(compose_pdf_rotation(450, 2), 270);
        assert_eq!(compose_pdf_rotation(180, 4), 180);
    }

    #[test]
    fn rotate_pdf_page_updates_only_target_page_respecting_inherited_rotation() {
        let raw = build_two_page_pdf(Some(90), false);
        let cancel = AtomicBool::new(false);
        let mut progress_steps = Vec::new();

        let rotated = rotate_pdf_page_bytes_with_progress(&raw, 1, 1, &cancel, |pct| {
            progress_steps.push(pct);
        })
        .unwrap();
        assert_eq!(rotated.page_index, 1);
        assert_eq!(rotated.rotation_deg, 180);
        assert_eq!(rotated.page_count, 2);
        assert_eq!(progress_steps.last().copied(), Some(100));
        assert!(progress_steps.windows(2).all(|w| w[0] <= w[1]));

        let reloaded = Document::load_mem(&rotated.bytes).unwrap();
        let pages = reloaded.get_pages();
        assert_eq!(inherited_page_rotation(&reloaded, pages[&1]), 90);
        assert_eq!(inherited_page_rotation(&reloaded, pages[&2]), 180);

        let reverted =
            rotate_pdf_page_bytes_with_progress(&rotated.bytes, 1, 3, &cancel, |_| {}).unwrap();
        assert_eq!(reverted.rotation_deg, 90);
    }

    #[test]
    fn rotate_pdf_page_rejects_out_of_bounds_encrypted_and_cancelled() {
        let raw = build_two_page_pdf(None, false);
        let active = AtomicBool::new(false);
        let oob = rotate_pdf_page_bytes_with_progress(&raw, 5, 1, &active, |_| {});
        assert_eq!(
            oob,
            Err(PdfEditError::PageOutOfBounds { index: 5, total: 2 })
        );

        let cancelled = AtomicBool::new(true);
        let aborted = rotate_pdf_page_bytes_with_progress(&raw, 0, 1, &cancelled, |_| {});
        assert_eq!(aborted, Err(PdfEditError::Cancelled));

        let encrypted = build_two_page_pdf(None, true);
        let blocked = rotate_pdf_page_bytes_with_progress(&encrypted, 0, 1, &active, |_| {});
        assert_eq!(blocked, Err(PdfEditError::Encrypted));
    }
}
