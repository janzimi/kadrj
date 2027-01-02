//! Virtual PDF canvas drawing, coordinate projection (`CropBox`/pixel-grid snapping),
//! text/signature hit-testing, and `PdfOverlayCanvas` rendering.

use std::collections::HashMap;
use std::sync::Arc;

use iced::widget::canvas::{self, Frame, Geometry, Image as CanvasImage, Path as CanvasPath};
use iced::widget::image::{FilterMethod, Handle as ImageHandle};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, mouse};
use kadrj_pdf::{PdfDocumentLayout, PdfLayoutPage, PdfPageTextLayer, PdfSearchMatch};
use kadrj_platform::PdfReadingMode;
use kadrj_platform::viewer_config::PdfHighlightColor;
use kadrj_resizer::PdfSignatureRecord;
use kadrj_ui::UiTheme;
use kadrj_viewer::{AnnotationStroke, NormalizedStampRect};

use crate::annotate_flow::draw_annotation_strokes_for_page;
use crate::pdf_sign::{
    PdfHoveredSigOverlay, PdfPlacedStampOverlay, draw_pdf_hovered_sig, draw_pdf_placed_stamp,
};

pub const PDF_VIEWPORT_PADDING: f32 = 20.0;

pub struct PdfDrawData<'a> {
    pub layout: &'a PdfDocumentLayout,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub scale_factor: f32,
    pub rendered_pages: &'a HashMap<usize, ImageHandle>,
    pub thumb_pages: &'a HashMap<usize, ImageHandle>,
    pub region_overlays: &'a HashMap<usize, (ImageHandle, [f32; 4])>,
    pub rendered_sizes: &'a HashMap<usize, (u32, u32)>,
    pub preview_page: Option<(usize, &'a ImageHandle)>,
    pub text_layers: &'a HashMap<usize, Arc<PdfPageTextLayer>>,
    pub text_select_enabled: bool,
    pub text_select_strict_only: bool,
    pub sign_place_enabled: bool,
    pub placed_stamp: Option<(usize, NormalizedStampRect)>,
    pub inspected_sigs: &'a [PdfSignatureRecord],
    pub sig_inspect_enabled: bool,
}

pub struct PdfOverlayData<'a> {
    pub layout: &'a PdfDocumentLayout,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub scale_factor: f32,
    pub current_page: usize,
    pub highlight_current_page: bool,
    pub current_page_color: PdfHighlightColor,
    pub selection_color: PdfHighlightColor,
    pub reading_mode: PdfReadingMode,
    pub selection: Option<(usize, usize, usize)>,
    pub text_layers: &'a HashMap<usize, Arc<PdfPageTextLayer>>,
    pub search_matches: &'a [PdfSearchMatch],
    pub active_search_match: Option<usize>,
    pub placed_stamp: Option<PdfPlacedStampOverlay<'a>>,
    pub hovered_sig: Option<PdfHoveredSigOverlay<'a>>,
    pub annotations: Option<(&'a [AnnotationStroke], Option<&'a AnnotationStroke>)>,
}

impl PdfOverlayData<'_> {
    #[must_use]
    pub fn has_visible_content(&self) -> bool {
        let total_pages: usize = self.layout.rows.iter().map(|r| r.pages.len()).sum();
        (self.highlight_current_page && total_pages > 1)
            || self.selection.is_some()
            || !self.search_matches.is_empty()
            || self.placed_stamp.is_some()
            || self.hovered_sig.is_some()
            || self.annotations.is_some()
    }
}

pub struct PdfOverlayCanvas<'a> {
    pub ui: UiTheme,
    pub data: PdfOverlayData<'a>,
}

#[must_use]
pub fn pdf_layout_origin(
    layout: &PdfDocumentLayout,
    bounds: Size,
    scroll: (f32, f32),
) -> (f32, f32) {
    let pad2 = PDF_VIEWPORT_PADDING * 2.0;
    let origin_x = if layout.total_width + pad2 <= bounds.width {
        (bounds.width - layout.total_width) * 0.5
    } else {
        PDF_VIEWPORT_PADDING - scroll.0
    };
    let origin_y = if layout.total_height + pad2 <= bounds.height {
        (bounds.height - layout.total_height) * 0.5
    } else {
        PDF_VIEWPORT_PADDING - scroll.1
    };
    (origin_x, origin_y)
}

#[must_use]
pub(crate) fn snap_pdf_page_rect(
    bounds_pos: Point,
    origin: (f32, f32),
    page: &PdfLayoutPage,
    scale: f32,
) -> (Rectangle, u32, u32) {
    let s = if scale.is_finite() && scale > 0.25 {
        scale
    } else {
        1.0
    };
    let phys_left = ((bounds_pos.x + origin.0 + page.left) * s).round();
    let phys_top = ((bounds_pos.y + origin.1 + page.top) * s).round();
    let phys_w = (page.width * s).round().max(1.0);
    let phys_h = (page.height * s).round().max(1.0);
    let rect = Rectangle::new(
        Point::new(phys_left / s - bounds_pos.x, phys_top / s - bounds_pos.y),
        Size::new(phys_w / s, phys_h / s),
    );
    (rect, phys_w as u32, phys_h as u32)
}

fn pdf_selection_fill(ui: &UiTheme, mode: PdfReadingMode, preset: PdfHighlightColor) -> Color {
    let alpha = if mode == PdfReadingMode::Night {
        0.38
    } else {
        0.30
    };
    match preset {
        PdfHighlightColor::Auto => match mode {
            PdfReadingMode::Paper => ui.palette.accent.to_iced_alpha(0.32),
            PdfReadingMode::Sepia => Color::from_rgba(0.18, 0.45, 0.72, 0.30),
            PdfReadingMode::Night => ui.palette.accent.to_iced_alpha(0.38),
        },
        PdfHighlightColor::Subtle => {
            let subtle_alpha = if mode == PdfReadingMode::Night {
                0.30
            } else {
                0.22
            };
            Color::from_rgba(0.52, 0.56, 0.62, subtle_alpha)
        }
        PdfHighlightColor::Sky => Color::from_rgba(0.38, 0.64, 0.90, alpha),
        PdfHighlightColor::Mint => Color::from_rgba(0.36, 0.72, 0.58, alpha),
        PdfHighlightColor::Sand => Color::from_rgba(0.84, 0.70, 0.36, alpha),
        PdfHighlightColor::Peach => Color::from_rgba(0.88, 0.54, 0.44, alpha),
        PdfHighlightColor::Lavender => Color::from_rgba(0.64, 0.54, 0.86, alpha),
    }
}

fn pdf_current_page_outline_color(ui: &UiTheme, preset: PdfHighlightColor) -> Color {
    match preset {
        PdfHighlightColor::Auto => ui.palette.accent.to_iced(),
        PdfHighlightColor::Subtle => ui.palette.border_strong.to_iced_alpha(0.55),
        PdfHighlightColor::Sky => Color::from_rgba(0.45, 0.68, 0.92, 0.85),
        PdfHighlightColor::Mint => Color::from_rgba(0.42, 0.76, 0.62, 0.85),
        PdfHighlightColor::Sand => Color::from_rgba(0.84, 0.72, 0.42, 0.85),
        PdfHighlightColor::Peach => Color::from_rgba(0.90, 0.58, 0.48, 0.85),
        PdfHighlightColor::Lavender => Color::from_rgba(0.68, 0.58, 0.88, 0.85),
    }
}

fn pdf_search_colors(mode: PdfReadingMode) -> (Color, Color, Color) {
    match mode {
        PdfReadingMode::Paper => (
            Color::from_rgba(0.95, 0.78, 0.15, 0.34),
            Color::from_rgba(0.95, 0.48, 0.10, 0.54),
            Color::from_rgba(0.84, 0.34, 0.04, 0.90),
        ),
        PdfReadingMode::Sepia => (
            Color::from_rgba(0.88, 0.66, 0.12, 0.34),
            Color::from_rgba(0.86, 0.38, 0.08, 0.52),
            Color::from_rgba(0.72, 0.28, 0.04, 0.90),
        ),
        PdfReadingMode::Night => (
            Color::from_rgba(0.95, 0.78, 0.22, 0.30),
            Color::from_rgba(0.98, 0.55, 0.15, 0.56),
            Color::from_rgba(1.0, 0.68, 0.28, 0.92),
        ),
    }
}

pub(crate) fn pdf_page_screen_rect(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    page_index: usize,
) -> Option<Rectangle> {
    let (origin_x, origin_y) =
        pdf_layout_origin(pdf.layout, bounds.size(), (pdf.scroll_x, pdf.scroll_y));
    for row in &pdf.layout.rows {
        for page in &row.pages {
            if page.page_index == page_index {
                let (rect, _, _) = snap_pdf_page_rect(
                    bounds.position(),
                    (origin_x, origin_y),
                    page,
                    pdf.scale_factor,
                );
                return Some(rect);
            }
        }
    }
    None
}

pub(crate) fn pdf_page_uv_at(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    local: Point,
) -> Option<(usize, f32, f32)> {
    let size = bounds.size();
    let (origin_x, origin_y) = pdf_layout_origin(pdf.layout, size, (pdf.scroll_x, pdf.scroll_y));
    for row in &pdf.layout.rows {
        let row_y = origin_y + row.top;
        if row_y + row.height < -40.0 || row_y > size.height + 40.0 {
            continue;
        }
        for page in &row.pages {
            let (rect, _, _) = snap_pdf_page_rect(
                bounds.position(),
                (origin_x, origin_y),
                page,
                pdf.scale_factor,
            );
            if local.x >= rect.x
                && local.x <= rect.x + rect.width
                && local.y >= rect.y
                && local.y <= rect.y + rect.height
            {
                let norm_x = ((local.x - rect.x) / rect.width.max(1.0)).clamp(0.0, 1.0);
                let norm_y = ((local.y - rect.y) / rect.height.max(1.0)).clamp(0.0, 1.0);
                return Some((page.page_index, norm_x, norm_y));
            }
        }
    }
    None
}

pub(crate) fn pdf_page_uv_for(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    page_index: usize,
    local: Point,
) -> Option<(f32, f32)> {
    let rect = pdf_page_screen_rect(pdf, bounds, page_index)?;
    let norm_x = ((local.x - rect.x) / rect.width.max(1.0)).clamp(0.0, 1.0);
    let norm_y = ((local.y - rect.y) / rect.height.max(1.0)).clamp(0.0, 1.0);
    Some((norm_x, norm_y))
}

pub(super) fn pdf_hit_text_char(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    local: Point,
    strict_only: bool,
) -> Option<(usize, usize)> {
    if !pdf.text_select_enabled {
        return None;
    }
    let (page_index, norm_x, norm_y) = pdf_page_uv_at(pdf, bounds, local)?;
    let layer = pdf.text_layers.get(&page_index)?;
    if !layer.has_text() {
        return None;
    }
    let char_idx = if strict_only {
        layer.hit_test_strict(norm_x, norm_y)?
    } else {
        layer
            .hit_test_strict(norm_x, norm_y)
            .or_else(|| layer.hit_test_nearest(norm_x, norm_y))?
    };
    Some((page_index, char_idx))
}

pub(super) fn hit_test_inspected_sig(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    local: Point,
) -> Option<usize> {
    if !pdf.sig_inspect_enabled || pdf.inspected_sigs.is_empty() {
        return None;
    }
    let (page_index, norm_x, norm_y) = pdf_page_uv_at(pdf, bounds, local)?;
    pdf.inspected_sigs
        .iter()
        .enumerate()
        .rev()
        .find_map(|(idx, sig)| {
            if sig.page_index != page_index {
                return None;
            }
            let [left, top, width, height] = sig.rect?;
            let inside =
                norm_x >= left && norm_x <= left + width && norm_y >= top && norm_y <= top + height;
            inside.then_some(idx)
        })
}

fn draw_pdf_search_highlights(
    frame: &mut Frame,
    pdf: &PdfOverlayData<'_>,
    page_index: usize,
    page_rect: Rectangle,
) {
    if pdf.search_matches.is_empty() {
        return;
    }
    let (match_fill, active_fill, active_border) = pdf_search_colors(pdf.reading_mode);
    for (idx, hit) in pdf.search_matches.iter().enumerate() {
        if hit.page_index != page_index {
            continue;
        }
        let is_active = pdf.active_search_match == Some(idx);
        let fill = if is_active { active_fill } else { match_fill };
        for item in &hit.rects {
            let rect_left = page_rect.x + item.left * page_rect.width;
            let rect_top = page_rect.y + item.top * page_rect.height;
            let rect_w = (item.width() * page_rect.width).max(1.0);
            let rect_h = (item.height() * page_rect.height).max(1.0);
            let pos = Point::new(rect_left, rect_top);
            let size = Size::new(rect_w, rect_h);
            frame.fill_rectangle(pos, size, fill);
            if is_active {
                let outline = CanvasPath::rectangle(pos, size);
                frame.stroke(
                    &outline,
                    canvas::Stroke::default()
                        .with_color(active_border)
                        .with_width(1.25),
                );
            }
        }
    }
}

fn draw_pdf_text_selection(
    frame: &mut Frame,
    ui: &UiTheme,
    pdf: &PdfOverlayData<'_>,
    page_index: usize,
    page_rect: Rectangle,
) {
    let Some((sel_page, start_idx, end_idx)) = pdf.selection else {
        return;
    };
    if sel_page != page_index {
        return;
    }
    let Some(layer) = pdf.text_layers.get(&page_index) else {
        return;
    };
    let fill = pdf_selection_fill(ui, pdf.reading_mode, pdf.selection_color);
    for item in layer.rects_for_range(start_idx, end_idx) {
        let rect_left = page_rect.x + item.left * page_rect.width;
        let rect_top = page_rect.y + item.top * page_rect.height;
        let rect_w = (item.width() * page_rect.width).max(1.0);
        let rect_h = (item.height() * page_rect.height).max(1.0);
        frame.fill_rectangle(
            Point::new(rect_left, rect_top),
            Size::new(rect_w, rect_h),
            fill,
        );
    }
}

pub(super) fn draw_pdf_content(
    frame: &mut Frame,
    bounds: Rectangle,
    ui: &UiTheme,
    pdf: &PdfDrawData<'_>,
) {
    let size = bounds.size();
    let (origin_x, origin_y) = pdf_layout_origin(pdf.layout, size, (pdf.scroll_x, pdf.scroll_y));
    let scale = if pdf.scale_factor.is_finite() && pdf.scale_factor > 0.25 {
        pdf.scale_factor
    } else {
        1.0
    };

    let shadow_color = Color::from_rgba(0.0, 0.0, 0.0, 0.28);
    let placeholder_bg = ui.palette.surface_sunken.to_iced();

    for row in &pdf.layout.rows {
        let row_y = origin_y + row.top;
        if row_y + row.height < -40.0 || row_y > size.height + 40.0 {
            continue;
        }
        for page in &row.pages {
            let (rect, phys_w, phys_h) =
                snap_pdf_page_rect(bounds.position(), (origin_x, origin_y), page, scale);

            frame.fill_rectangle(
                Point::new(rect.x + 2.0, rect.y + 4.0),
                rect.size(),
                shadow_color,
            );

            let preview_override = pdf
                .preview_page
                .filter(|(idx, _)| *idx == page.page_index)
                .map(|(_, handle)| handle);

            if let Some(handle) = preview_override
                .or_else(|| pdf.rendered_pages.get(&page.page_index))
                .or_else(|| pdf.thumb_pages.get(&page.page_index))
            {
                let is_exact_1to1 = preview_override.is_none()
                    && pdf.rendered_pages.contains_key(&page.page_index)
                    && pdf.rendered_sizes.get(&page.page_index) == Some(&(phys_w, phys_h));
                let filter = if is_exact_1to1 {
                    FilterMethod::Nearest
                } else {
                    FilterMethod::Linear
                };
                frame.draw_image(rect, CanvasImage::new(handle.clone()).filter_method(filter));
            } else {
                frame.fill_rectangle(rect.position(), rect.size(), placeholder_bg);
            }

            if preview_override.is_none()
                && let Some((ov_handle, [uv_left, uv_top, uv_right, uv_bottom])) =
                    pdf.region_overlays.get(&page.page_index)
            {
                let phys_left = ((bounds.x + rect.x + uv_left * rect.width) * scale).round();
                let phys_top = ((bounds.y + rect.y + uv_top * rect.height) * scale).round();
                let phys_right = ((bounds.x + rect.x + uv_right * rect.width) * scale).round();
                let phys_bottom = ((bounds.y + rect.y + uv_bottom * rect.height) * scale).round();
                let ov_x = phys_left / scale - bounds.x;
                let ov_y = phys_top / scale - bounds.y;
                let ov_w = ((phys_right - phys_left).max(1.0)) / scale;
                let ov_h = ((phys_bottom - phys_top).max(1.0)) / scale;
                let ov_rect = Rectangle::new(Point::new(ov_x, ov_y), Size::new(ov_w, ov_h));
                frame.draw_image(ov_rect, CanvasImage::new(ov_handle.clone()));
            }
        }
    }
}

fn draw_pdf_overlay(frame: &mut Frame, bounds: Rectangle, ui: &UiTheme, pdf: &PdfOverlayData<'_>) {
    let size = bounds.size();
    let (origin_x, origin_y) = pdf_layout_origin(pdf.layout, size, (pdf.scroll_x, pdf.scroll_y));
    let page_outline = pdf_current_page_outline_color(ui, pdf.current_page_color);
    let total_layout_pages: usize = pdf.layout.rows.iter().map(|r| r.pages.len()).sum();

    for row in &pdf.layout.rows {
        let row_y = origin_y + row.top;
        if row_y + row.height < -40.0 || row_y > size.height + 40.0 {
            continue;
        }
        for page in &row.pages {
            let (rect, _, _) = snap_pdf_page_rect(
                bounds.position(),
                (origin_x, origin_y),
                page,
                pdf.scale_factor,
            );

            draw_pdf_search_highlights(frame, pdf, page.page_index, rect);
            draw_pdf_text_selection(frame, ui, pdf, page.page_index, rect);
            if let Some(stamp) = pdf.placed_stamp {
                draw_pdf_placed_stamp(frame, ui, stamp, page.page_index, rect);
            }
            if let Some(hovered) = pdf.hovered_sig {
                draw_pdf_hovered_sig(frame, ui, hovered, page.page_index, rect);
            }
            if let Some((strokes, active)) = pdf.annotations {
                frame.with_clip(rect, |clipped| {
                    draw_annotation_strokes_for_page(
                        clipped,
                        rect,
                        page.page_index,
                        strokes,
                        active,
                    );
                });
            }

            if pdf.highlight_current_page
                && page.page_index == pdf.current_page
                && total_layout_pages > 1
            {
                let outline = CanvasPath::rectangle(
                    Point::new(rect.x - 2.0, rect.y - 2.0),
                    Size::new(rect.width + 4.0, rect.height + 4.0),
                );
                frame.stroke(
                    &outline,
                    canvas::Stroke::default()
                        .with_color(page_outline)
                        .with_width(2.0),
                );
            }
        }
    }
}

impl<Message> canvas::Program<Message> for PdfOverlayCanvas<'_> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        draw_pdf_overlay(&mut frame, bounds, &self.ui, &self.data);
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use iced::Point;
    use kadrj_pdf::PdfLayoutPage;

    use super::snap_pdf_page_rect;

    #[test]
    fn snap_pdf_page_rect_aligns_to_physical_pixel_grid() {
        let page = PdfLayoutPage {
            page_index: 0,
            left: 10.3,
            top: 20.7,
            width: 794.0,
            height: 1123.0,
        };
        for scale in [1.0_f32, 1.25, 1.5] {
            let bounds_pos = Point::new(41.0, 33.0);
            let (rect, phys_w, phys_h) = snap_pdf_page_rect(bounds_pos, (13.2, -5.4), &page, scale);
            let abs_left = (bounds_pos.x + rect.x) * scale;
            let abs_top = (bounds_pos.y + rect.y) * scale;
            assert!((abs_left - abs_left.round()).abs() < 1e-3);
            assert!((abs_top - abs_top.round()).abs() < 1e-3);
            assert!(((rect.width * scale) - phys_w as f32).abs() < 1e-3);
            assert!(((rect.height * scale) - phys_h as f32).abs() < 1e-3);
        }
    }
}
