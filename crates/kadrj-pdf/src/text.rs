//! PDF page text layer extraction, hit-testing, selection ranges, and text search.

use pdfium_render::prelude::{PdfDocument, PdfPage, PdfPageIndex, PdfPageRenderRotation};

use crate::runtime::PdfError;

const STRICT_HIT_PAD: f32 = 0.004;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfPageRotation {
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PdfTextRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl PdfTextRect {
    #[must_use]
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[must_use]
    pub fn width(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    #[must_use]
    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    #[must_use]
    pub fn contains_padded(self, norm_x: f32, norm_y: f32, pad: f32) -> bool {
        norm_x >= self.left - pad
            && norm_x <= self.right + pad
            && norm_y >= self.top - pad
            && norm_y <= self.bottom + pad
    }

    #[must_use]
    pub fn distance_sq(self, norm_x: f32, norm_y: f32) -> f32 {
        let dx = if norm_x < self.left {
            self.left - norm_x
        } else if norm_x > self.right {
            norm_x - self.right
        } else {
            0.0
        };
        let dy = if norm_y < self.top {
            self.top - norm_y
        } else if norm_y > self.bottom {
            norm_y - self.bottom
        } else {
            0.0
        };
        dx * dx + dy * dy * 4.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfTextChar {
    pub ch: char,
    pub bounds: PdfTextRect,
    pub has_box: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PdfSearchMatch {
    pub page_index: usize,
    pub start_char: usize,
    pub end_char: usize,
    pub rects: Vec<PdfTextRect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PdfPageTextLayer {
    pub page_index: usize,
    pub chars: Vec<PdfTextChar>,
}

#[must_use]
pub fn pdf_box_to_normalized_uv(
    char_box: [f32; 4],
    page_box: [f32; 4],
    rotation: PdfPageRotation,
) -> Option<PdfTextRect> {
    let box_width = page_box[2] - page_box[0];
    let box_height = page_box[3] - page_box[1];
    if !box_width.is_finite() || !box_height.is_finite() || box_width <= 1e-4 || box_height <= 1e-4
    {
        return None;
    }
    let raw_left = (char_box[0] - page_box[0]) / box_width;
    let raw_right = (char_box[2] - page_box[0]) / box_width;
    let raw_top = (page_box[3] - char_box[3]) / box_height;
    let raw_bottom = (page_box[3] - char_box[1]) / box_height;
    let min_u = raw_left.min(raw_right);
    let max_u = raw_left.max(raw_right);
    let min_v = raw_top.min(raw_bottom);
    let max_v = raw_top.max(raw_bottom);
    let (rot_l, rot_t, rot_r, rot_b) = match rotation {
        PdfPageRotation::Deg0 => (min_u, min_v, max_u, max_v),
        PdfPageRotation::Deg90 => (1.0 - max_v, min_u, 1.0 - min_v, max_u),
        PdfPageRotation::Deg180 => (1.0 - max_u, 1.0 - max_v, 1.0 - min_u, 1.0 - min_v),
        PdfPageRotation::Deg270 => (min_v, 1.0 - max_u, max_v, 1.0 - min_u),
    };
    let left = rot_l.clamp(0.0, 1.0);
    let top = rot_t.clamp(0.0, 1.0);
    let right = rot_r.clamp(left, 1.0);
    let bottom = rot_b.clamp(top, 1.0);
    if right - left < 1e-5 && bottom - top < 1e-5 {
        return None;
    }
    Some(PdfTextRect::new(left, top, right, bottom))
}

#[must_use]
pub fn merge_char_rects(rects: &[PdfTextRect]) -> Vec<PdfTextRect> {
    let mut merged: Vec<PdfTextRect> = Vec::new();
    for &rect in rects {
        if rect.width() < 1e-5 || rect.height() < 1e-5 {
            continue;
        }
        if let Some(last) = merged.last_mut() {
            let overlap_y = last.bottom.min(rect.bottom) - last.top.max(rect.top);
            let min_h = last.height().min(rect.height()).max(1e-5);
            let max_h = last.height().max(rect.height()).max(1e-5);
            let same_line = overlap_y >= min_h * 0.45;
            let gap_x = rect.left - last.right;
            if same_line && gap_x <= max_h * 1.8 && rect.left >= last.left - max_h * 0.25 {
                last.left = last.left.min(rect.left);
                last.top = last.top.min(rect.top);
                last.right = last.right.max(rect.right);
                last.bottom = last.bottom.max(rect.bottom);
                continue;
            }
        }
        merged.push(rect);
    }
    merged
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn normalize_search_query(raw: &str, case_sensitive: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch == '\r' || ch == '\n' || ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            if case_sensitive {
                out.push(ch);
            } else {
                for lower in ch.to_lowercase() {
                    out.push(lower);
                }
            }
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

impl PdfPageTextLayer {
    #[must_use]
    pub fn has_text(&self) -> bool {
        self.chars
            .iter()
            .any(|item| item.has_box && !item.ch.is_whitespace() && !item.ch.is_control())
    }

    #[must_use]
    pub fn hit_test_strict(&self, norm_x: f32, norm_y: f32) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (idx, item) in self.chars.iter().enumerate() {
            if !item.has_box || item.ch.is_control() {
                continue;
            }
            if item.bounds.contains_padded(norm_x, norm_y, STRICT_HIT_PAD) {
                let dist = item.bounds.distance_sq(norm_x, norm_y);
                if best.is_none_or(|(_, best_d)| dist < best_d) {
                    best = Some((idx, dist));
                }
            }
        }
        best.map(|(idx, _)| idx)
    }

    #[must_use]
    pub fn hit_test_nearest(&self, norm_x: f32, norm_y: f32) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (idx, item) in self.chars.iter().enumerate() {
            if !item.has_box || item.ch.is_control() {
                continue;
            }
            let dist = item.bounds.distance_sq(norm_x, norm_y);
            if best.is_none_or(|(_, best_d)| dist < best_d) {
                best = Some((idx, dist));
            }
        }
        best.map(|(idx, _)| idx)
    }

    #[must_use]
    pub fn word_range_at(&self, index: usize) -> Option<(usize, usize)> {
        let anchor = self.chars.get(index)?;
        if !is_word_char(anchor.ch) {
            return Some((index, index));
        }
        let mut start = index;
        while start > 0 && is_word_char(self.chars[start - 1].ch) {
            start -= 1;
        }
        let mut end = index;
        while end + 1 < self.chars.len() && is_word_char(self.chars[end + 1].ch) {
            end += 1;
        }
        Some((start, end))
    }

    #[must_use]
    pub fn line_range_at(&self, index: usize) -> Option<(usize, usize)> {
        let anchor = self.chars.get(index)?;
        let anchor_box = anchor.bounds;
        let same_visual_line = |item: &PdfTextChar| -> bool {
            if item.ch == '\r' || item.ch == '\n' {
                return false;
            }
            if !item.has_box {
                return true;
            }
            let overlap =
                anchor_box.bottom.min(item.bounds.bottom) - anchor_box.top.max(item.bounds.top);
            let min_h = anchor_box.height().min(item.bounds.height()).max(1e-5);
            overlap >= min_h * 0.35
        };
        let mut start = index;
        while start > 0 && same_visual_line(&self.chars[start - 1]) {
            start -= 1;
        }
        let mut end = index;
        while end + 1 < self.chars.len() && same_visual_line(&self.chars[end + 1]) {
            end += 1;
        }
        Some((start, end))
    }

    #[must_use]
    pub fn extract_text(&self, start: usize, end: usize) -> String {
        if self.chars.is_empty() {
            return String::new();
        }
        let lo = start.min(end).min(self.chars.len() - 1);
        let hi = start.max(end).min(self.chars.len() - 1);
        let mut out = String::with_capacity(hi - lo + 1);
        let mut idx = lo;
        while idx <= hi {
            let ch = self.chars[idx].ch;
            if ch == '\r' {
                if idx < hi && self.chars[idx + 1].ch == '\n' {
                    idx += 1;
                }
                out.push('\n');
            } else if ch != '\0' {
                out.push(ch);
            }
            idx += 1;
        }
        out
    }

    #[must_use]
    pub fn rects_for_range(&self, start: usize, end: usize) -> Vec<PdfTextRect> {
        if self.chars.is_empty() {
            return Vec::new();
        }
        let lo = start.min(end).min(self.chars.len() - 1);
        let hi = start.max(end).min(self.chars.len() - 1);
        let raw: Vec<PdfTextRect> = self.chars[lo..=hi]
            .iter()
            .filter(|item| item.has_box)
            .map(|item| item.bounds)
            .collect();
        merge_char_rects(&raw)
    }

    #[must_use]
    pub fn search(&self, query: &str, case_sensitive: bool) -> Vec<PdfSearchMatch> {
        let needle = normalize_search_query(query, case_sensitive);
        if needle.is_empty() || self.chars.is_empty() {
            return Vec::new();
        }
        let mut haystack = String::with_capacity(self.chars.len());
        let mut byte_map: Vec<(usize, usize)> = Vec::with_capacity(self.chars.len());
        let mut prev_space = true;
        for (idx, item) in self.chars.iter().enumerate() {
            if item.ch == '\r' || item.ch == '\n' || item.ch.is_whitespace() {
                if !prev_space {
                    byte_map.push((haystack.len(), idx));
                    haystack.push(' ');
                    prev_space = true;
                }
            } else if !item.ch.is_control() {
                if case_sensitive {
                    byte_map.push((haystack.len(), idx));
                    haystack.push(item.ch);
                } else {
                    for lower in item.ch.to_lowercase() {
                        byte_map.push((haystack.len(), idx));
                        haystack.push(lower);
                    }
                }
                prev_space = false;
            }
        }
        let mut matches = Vec::new();
        for (start_byte, matched) in haystack.match_indices(&needle) {
            let Ok(first_pos) = byte_map.binary_search_by_key(&start_byte, |&(pos, _)| pos) else {
                continue;
            };
            let end_byte = start_byte + matched.len();
            let last_pos = byte_map
                .partition_point(|&(pos, _)| pos < end_byte)
                .saturating_sub(1);
            if last_pos < first_pos {
                continue;
            }
            let start_char = byte_map[first_pos].1;
            let end_char = byte_map[last_pos].1;
            let rects = self.rects_for_range(start_char, end_char);
            if !rects.is_empty() {
                matches.push(PdfSearchMatch {
                    page_index: self.page_index,
                    start_char,
                    end_char,
                    rects,
                });
            }
        }
        matches
    }
}

fn map_page_rotation(page: &PdfPage<'_>) -> PdfPageRotation {
    match page.rotation().unwrap_or(PdfPageRenderRotation::None) {
        PdfPageRenderRotation::None => PdfPageRotation::Deg0,
        PdfPageRenderRotation::Degrees90 => PdfPageRotation::Deg90,
        PdfPageRenderRotation::Degrees180 => PdfPageRotation::Deg180,
        PdfPageRenderRotation::Degrees270 => PdfPageRotation::Deg270,
    }
}

fn page_visible_box(page: &PdfPage<'_>, rotation: PdfPageRotation) -> [f32; 4] {
    let media = page.boundaries().media().ok().map(|b| b.bounds);
    let crop = page.boundaries().crop().ok().map(|b| b.bounds);
    let rect = match (media, crop) {
        (Some(media_box), Some(crop_box)) => {
            let left = media_box.left().value.max(crop_box.left().value);
            let bottom = media_box.bottom().value.max(crop_box.bottom().value);
            let right = media_box.right().value.min(crop_box.right().value);
            let top = media_box.top().value.min(crop_box.top().value);
            if right > left + 1.0 && top > bottom + 1.0 {
                return [left, bottom, right, top];
            }
            Some(media_box)
        }
        (Some(media_box), None) => Some(media_box),
        (None, Some(crop_box)) => Some(crop_box),
        (None, None) => None,
    };
    if let Some(bounds) = rect {
        return [
            bounds.left().value,
            bounds.bottom().value,
            bounds.right().value,
            bounds.top().value,
        ];
    }
    let vis_w = page.width().value.max(1.0);
    let vis_h = page.height().value.max(1.0);
    match rotation {
        PdfPageRotation::Deg90 | PdfPageRotation::Deg270 => [0.0, 0.0, vis_h, vis_w],
        PdfPageRotation::Deg0 | PdfPageRotation::Deg180 => [0.0, 0.0, vis_w, vis_h],
    }
}

pub fn extract_page_text_layer(
    document: &PdfDocument<'_>,
    page_index: usize,
) -> Result<PdfPageTextLayer, PdfError> {
    let total = usize::from(document.pages().len());
    let index_u16 = PdfPageIndex::try_from(page_index).map_err(|_| PdfError::PageOutOfBounds {
        index: page_index,
        total,
    })?;
    let page = document
        .pages()
        .get(index_u16)
        .map_err(|_| PdfError::PageOutOfBounds {
            index: page_index,
            total,
        })?;
    let rotation = map_page_rotation(&page);
    let page_box = page_visible_box(&page, rotation);
    let Ok(page_text) = page.text() else {
        return Ok(PdfPageTextLayer {
            page_index,
            chars: Vec::new(),
        });
    };
    let raw_chars = page_text.chars();
    let mut chars = Vec::with_capacity(raw_chars.len());
    for item in raw_chars.iter() {
        let Some(ch) = item.unicode_char() else {
            continue;
        };
        let raw_rect = item
            .tight_bounds()
            .ok()
            .filter(|r| {
                (r.right().value - r.left().value).abs() > 1e-4
                    && (r.top().value - r.bottom().value).abs() > 1e-4
            })
            .or_else(|| item.loose_bounds().ok());
        let norm = raw_rect.and_then(|rect| {
            pdf_box_to_normalized_uv(
                [
                    rect.left().value,
                    rect.bottom().value,
                    rect.right().value,
                    rect.top().value,
                ],
                page_box,
                rotation,
            )
        });
        chars.push(PdfTextChar {
            ch,
            bounds: norm.unwrap_or_default(),
            has_box: norm.is_some(),
        });
    }
    Ok(PdfPageTextLayer { page_index, chars })
}

#[cfg(test)]
mod tests {
    use super::{
        PdfPageRotation, PdfPageTextLayer, PdfTextChar, PdfTextRect, merge_char_rects,
        pdf_box_to_normalized_uv,
    };

    fn sample_layer(text: &str) -> PdfPageTextLayer {
        let mut chars = Vec::new();
        let mut col = 0usize;
        let mut row = 0usize;
        for ch in text.chars() {
            if ch == '\n' {
                chars.push(PdfTextChar {
                    ch,
                    bounds: PdfTextRect::default(),
                    has_box: false,
                });
                col = 0;
                row += 1;
                continue;
            }
            let left = 0.1 + (col as f32) * 0.03;
            let top = 0.1 + (row as f32) * 0.08;
            chars.push(PdfTextChar {
                ch,
                bounds: PdfTextRect::new(left, top, left + 0.028, top + 0.04),
                has_box: true,
            });
            col += 1;
        }
        PdfPageTextLayer {
            page_index: 0,
            chars,
        }
    }

    #[test]
    fn pdf_box_rotation_maps_top_left_corner_consistently() {
        let page = [0.0, 0.0, 100.0, 200.0];
        let box_tl = [10.0, 160.0, 30.0, 180.0];
        let upright = pdf_box_to_normalized_uv(box_tl, page, PdfPageRotation::Deg0).unwrap();
        assert!((upright.left - 0.1).abs() < 1e-4);
        assert!((upright.top - 0.1).abs() < 1e-4);

        let clockwise = pdf_box_to_normalized_uv(box_tl, page, PdfPageRotation::Deg90).unwrap();
        assert!((clockwise.left - 0.8).abs() < 1e-4);
        assert!((clockwise.top - 0.1).abs() < 1e-4);

        let upside_down = pdf_box_to_normalized_uv(box_tl, page, PdfPageRotation::Deg180).unwrap();
        assert!((upside_down.left - 0.7).abs() < 1e-4);
        assert!((upside_down.top - 0.8).abs() < 1e-4);

        let left_turn = pdf_box_to_normalized_uv(box_tl, page, PdfPageRotation::Deg270).unwrap();
        assert!((left_turn.left - 0.1).abs() < 1e-4);
        assert!((left_turn.top - 0.7).abs() < 1e-4);
    }

    #[test]
    fn search_selection_and_rect_merging_handle_cyrillic_and_line_breaks() {
        let layer = sample_layer("Привет\nМир мир");
        assert!(layer.has_text());
        assert_eq!(layer.word_range_at(1), Some((0, 5)));
        assert_eq!(layer.extract_text(0, 5), "Привет");
        assert_eq!(layer.line_range_at(8), Some((7, 13)));

        let insensitive_hits = layer.search("мир", false);
        assert_eq!(insensitive_hits.len(), 2);
        let exact_case_hits = layer.search("Мир", true);
        assert_eq!(exact_case_hits.len(), 1);
        let across_nl = layer.search("Привет мир", false);
        assert_eq!(across_nl.len(), 1);
        assert_eq!(across_nl[0].rects.len(), 2);

        let merged = merge_char_rects(&[
            PdfTextRect::new(0.1, 0.2, 0.12, 0.24),
            PdfTextRect::new(0.125, 0.2, 0.15, 0.24),
        ]);
        assert_eq!(merged.len(), 1);
        assert!((merged[0].right - 0.15).abs() < 1e-5);
    }
}
