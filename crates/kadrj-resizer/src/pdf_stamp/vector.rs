//! Vector PDF stamp `Form XObject` builder for GOST R 7.0.97-2025 and visual stamp templates
//! using real `LiberationSerif` glyph metrics, `TrueType` subsetting, and `ToUnicode` maps.

use std::f32::consts::TAU;
use std::fmt::Write as _;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use super::font_subset::SubsetFontCollector;
use super::{PdfStampImage, add_rgba_xobject, zlib_compress};
use crate::pdf_edit::PdfEditError;

const DEFAULT_COLOR_RGB: [u8; 3] = [0x00, 0x78, 0xD4];
const BEZIER_CIRCLE_K: f32 = 0.552_284_8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VectorStampStyle {
    #[default]
    Classic,
    Gost,
    WithBadge,
    Combined,
    Compact,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VectorStampEntry {
    pub label: Option<String>,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VectorStampSpec {
    pub style: VectorStampStyle,
    pub header_lines: Vec<String>,
    pub entries: Vec<VectorStampEntry>,
    pub color_rgb: [u8; 3],
    pub font_scale: f32,
    pub facsimile: Option<PdfStampImage>,
}

impl Default for VectorStampSpec {
    fn default() -> Self {
        Self {
            style: VectorStampStyle::Gost,
            header_lines: vec![
                "ДОКУМЕНТ ПОДПИСАН".to_string(),
                "ЭЛЕКТРОННОЙ ПОДПИСЬЮ".to_string(),
            ],
            entries: Vec::new(),
            color_rgb: DEFAULT_COLOR_RGB,
            font_scale: 1.0,
            facsimile: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BuiltVectorStamp {
    pub form_xobject_id: ObjectId,
    pub width_units: f32,
    pub height_units: f32,
}

#[must_use]
pub fn parse_hex_color_rgb(raw: &str) -> [u8; 3] {
    let clean = raw.trim().trim_start_matches('#');
    if clean.len() == 6
        && let (Ok(red), Ok(green), Ok(blue)) = (
            u8::from_str_radix(&clean[0..2], 16),
            u8::from_str_radix(&clean[2..4], 16),
            u8::from_str_radix(&clean[4..6], 16),
        )
    {
        return [red, green, blue];
    }
    DEFAULT_COLOR_RGB
}

#[derive(Clone, Copy)]
struct TemplateMetrics {
    left_x: f32,
    right_margin: f32,
    min_text_w: f32,
    max_text_w: f32,
    base_header_size: f32,
    min_header_size: f32,
    base_detail_size: f32,
    min_detail_size: f32,
    min_canvas_h: f32,
    radius: f32,
    stroke_width: f32,
}

const fn template_metrics(style: VectorStampStyle) -> TemplateMetrics {
    match style {
        VectorStampStyle::Classic => TemplateMetrics {
            left_x: 44.0,
            right_margin: 44.0,
            min_text_w: 440.0,
            max_text_w: 840.0,
            base_header_size: 38.0,
            min_header_size: 20.0,
            base_detail_size: 30.0,
            min_detail_size: 16.0,
            min_canvas_h: 112.0,
            radius: 28.0,
            stroke_width: 6.0,
        },
        VectorStampStyle::Gost => TemplateMetrics {
            left_x: 40.0,
            right_margin: 40.0,
            min_text_w: 460.0,
            max_text_w: 860.0,
            base_header_size: 34.0,
            min_header_size: 19.0,
            base_detail_size: 29.0,
            min_detail_size: 16.0,
            min_canvas_h: 120.0,
            radius: 0.0,
            stroke_width: 4.0,
        },
        VectorStampStyle::WithBadge => TemplateMetrics {
            left_x: 228.0,
            right_margin: 42.0,
            min_text_w: 380.0,
            max_text_w: 740.0,
            base_header_size: 34.0,
            min_header_size: 18.0,
            base_detail_size: 28.0,
            min_detail_size: 16.0,
            min_canvas_h: 240.0,
            radius: 28.0,
            stroke_width: 6.0,
        },
        VectorStampStyle::Combined => TemplateMetrics {
            left_x: 342.0,
            right_margin: 42.0,
            min_text_w: 360.0,
            max_text_w: 640.0,
            base_header_size: 32.0,
            min_header_size: 18.0,
            base_detail_size: 27.0,
            min_detail_size: 15.0,
            min_canvas_h: 240.0,
            radius: 28.0,
            stroke_width: 6.0,
        },
        VectorStampStyle::Compact => TemplateMetrics {
            left_x: 38.0,
            right_margin: 38.0,
            min_text_w: 440.0,
            max_text_w: 900.0,
            base_header_size: 30.0,
            min_header_size: 17.0,
            base_detail_size: 26.0,
            min_detail_size: 15.0,
            min_canvas_h: 96.0,
            radius: 20.0,
            stroke_width: 6.0,
        },
    }
}

struct WrappedRow {
    prefix: Option<String>,
    text: String,
}

struct VectorLayout {
    canvas_width: f32,
    canvas_height: f32,
    radius: f32,
    stroke_width: f32,
    left_x: f32,
    avail_w: f32,
    header_y0: f32,
    header_step: f32,
    header_max_size: f32,
    header_min_size: f32,
    detail_y0: f32,
    row_step: f32,
    detail_max_size: f32,
    detail_min_size: f32,
}

fn split_long_token(
    word: &str,
    max_width: f32,
    font_size: f32,
    reg_font: &SubsetFontCollector<'_>,
) -> Vec<String> {
    let limit = max_width.max(font_size * 4.0);
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut current_w = 0.0_f32;
    for ch in word.chars() {
        let ch_w = reg_font.char_width(ch, font_size);
        if !current.is_empty() && current_w + ch_w > limit {
            parts.push(std::mem::take(&mut current));
            current_w = 0.0;
        }
        current.push(ch);
        current_w += ch_w;
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

fn wrap_single_entry(
    entry: &VectorStampEntry,
    max_width: f32,
    font_size: f32,
    reg_font: &SubsetFontCollector<'_>,
    bold_font: &SubsetFontCollector<'_>,
    rows: &mut Vec<WrappedRow>,
) {
    let limit = max_width.max(font_size * 8.0);
    let space_w = reg_font.char_width(' ', font_size);
    let mut active_prefix = entry
        .label
        .as_deref()
        .map(str::trim)
        .filter(|lbl| !lbl.is_empty())
        .map(str::to_string);
    let mut current = String::new();
    let mut current_w = 0.0_f32;

    for word in entry.value.split_whitespace() {
        let prefix_w = active_prefix
            .as_deref()
            .map_or(0.0, |p| bold_font.measure_text(p, font_size) + space_w);
        let avail_w = (limit - prefix_w).max(font_size * 6.0);
        let word_w = reg_font.measure_text(word, font_size);

        if word_w > avail_w {
            if !current.is_empty() {
                rows.push(WrappedRow {
                    prefix: active_prefix.take(),
                    text: std::mem::take(&mut current),
                });
                current_w = 0.0;
            }
            if active_prefix.is_some() && word_w <= limit {
                rows.push(WrappedRow {
                    prefix: active_prefix.take(),
                    text: String::new(),
                });
                current = word.to_string();
                current_w = word_w;
                continue;
            }
            let next_prefix_w = active_prefix
                .as_deref()
                .map_or(0.0, |p| bold_font.measure_text(p, font_size) + space_w);
            let chunk_limit = (limit - next_prefix_w).max(font_size * 6.0);
            let parts = split_long_token(word, chunk_limit, font_size, reg_font);
            let last_idx = parts.len().saturating_sub(1);
            for (idx, part) in parts.into_iter().enumerate() {
                if idx < last_idx {
                    rows.push(WrappedRow {
                        prefix: active_prefix.take(),
                        text: part,
                    });
                } else {
                    current_w = reg_font.measure_text(&part, font_size);
                    current = part;
                }
            }
            continue;
        }

        let sep_w = if current.is_empty() { 0.0 } else { space_w };
        if !current.is_empty() && current_w + sep_w + word_w > avail_w {
            rows.push(WrappedRow {
                prefix: active_prefix.take(),
                text: std::mem::take(&mut current),
            });
            current_w = 0.0;
        }
        if !current.is_empty() {
            current.push(' ');
            current_w += space_w;
        }
        current.push_str(word);
        current_w += word_w;
    }

    if !current.is_empty() || active_prefix.is_some() {
        rows.push(WrappedRow {
            prefix: active_prefix,
            text: current,
        });
    }
}

fn measure_row_width(
    row: &WrappedRow,
    font_size: f32,
    reg_font: &SubsetFontCollector<'_>,
    bold_font: &SubsetFontCollector<'_>,
) -> f32 {
    let prefix_w = row.prefix.as_deref().map_or(0.0, |prefix| {
        bold_font.measure_text(prefix, font_size) + reg_font.char_width(' ', font_size)
    });
    prefix_w + reg_font.measure_text(&row.text, font_size)
}

fn compute_vector_layout(
    style: VectorStampStyle,
    font_scale: f32,
    headers: &[String],
    rows: &[WrappedRow],
    reg_font: &SubsetFontCollector<'_>,
    bold_font: &SubsetFontCollector<'_>,
) -> VectorLayout {
    let metrics = template_metrics(style);
    let scale = font_scale.clamp(0.8, 1.5);
    let header_max_size = (metrics.base_header_size * scale).clamp(metrics.min_header_size, 58.0);
    let detail_max_size = (metrics.base_detail_size * scale).clamp(metrics.min_detail_size, 46.0);

    let mut widest = 0.0_f32;
    for line in headers {
        widest = widest.max(bold_font.measure_text(line, header_max_size));
    }
    for row in rows {
        widest = widest.max(measure_row_width(row, detail_max_size, reg_font, bold_font));
    }
    let avail_w = (widest + 24.0).clamp(metrics.min_text_w, metrics.max_text_w);
    let canvas_width = (metrics.left_x + avail_w + metrics.right_margin).round();

    let top_inset = if style == VectorStampStyle::Compact {
        36.0
    } else {
        42.0
    };
    let mut header_y0 = (top_inset + header_max_size * 0.92).round();
    let header_step = (header_max_size * 1.24).round();
    let row_step = (detail_max_size * 1.38).round();
    let has_rule = matches!(style, VectorStampStyle::Classic | VectorStampStyle::Compact)
        && !headers.is_empty()
        && !rows.is_empty();
    let mut detail_y0 = if headers.is_empty() {
        (40.0 + detail_max_size * 0.95).round()
    } else {
        let last_header_y = header_y0 + (headers.len().saturating_sub(1) as f32) * header_step;
        let gap = if has_rule {
            detail_max_size * 2.0
        } else {
            detail_max_size * 1.65
        };
        (last_header_y + gap).round()
    };

    let natural_h = if rows.is_empty() {
        if headers.is_empty() {
            metrics.min_canvas_h
        } else {
            let last_header_y = header_y0 + (headers.len().saturating_sub(1) as f32) * header_step;
            (last_header_y + header_max_size * 0.95 + 18.0).round()
        }
    } else {
        let last_row_y = detail_y0 + (rows.len().saturating_sub(1) as f32) * row_step;
        (last_row_y + detail_max_size * 1.05 + 24.0).round()
    };
    let canvas_height = natural_h.max(metrics.min_canvas_h);
    if matches!(
        style,
        VectorStampStyle::WithBadge | VectorStampStyle::Combined
    ) && natural_h < canvas_height
    {
        let shift = ((canvas_height - natural_h) * 0.5).round();
        header_y0 += shift;
        detail_y0 += shift;
    }

    VectorLayout {
        canvas_width,
        canvas_height,
        radius: metrics.radius,
        stroke_width: metrics.stroke_width,
        left_x: metrics.left_x,
        avail_w,
        header_y0,
        header_step,
        header_max_size,
        header_min_size: metrics.min_header_size,
        detail_y0,
        row_step,
        detail_max_size,
        detail_min_size: metrics.min_detail_size,
    }
}

fn append_border_rect(ops: &mut String, layout: &VectorLayout) {
    let inset = 14.0_f32;
    let inner_w = (layout.canvas_width - 28.0).max(4.0);
    let inner_h = (layout.canvas_height - 28.0).max(4.0);
    let _ = writeln!(ops, "{:.2} w", layout.stroke_width);
    if layout.radius <= 0.5 {
        let _ = writeln!(ops, "{inset:.2} {inset:.2} {inner_w:.2} {inner_h:.2} re S");
        return;
    }
    let rad = layout.radius.min(inner_w * 0.5).min(inner_h * 0.5);
    let ctrl = rad * BEZIER_CIRCLE_K;
    let left = inset;
    let bottom = inset;
    let right = inset + inner_w;
    let top = inset + inner_h;
    let _ = writeln!(
        ops,
        "{:.2} {:.2} m\n\
         {:.2} {:.2} l\n\
         {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n\
         {:.2} {:.2} l\n\
         {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n\
         {:.2} {:.2} l\n\
         {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n\
         {:.2} {:.2} l\n\
         {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n\
         h S",
        left + rad,
        bottom,
        right - rad,
        bottom,
        right - rad + ctrl,
        bottom,
        right,
        bottom + rad - ctrl,
        right,
        bottom + rad,
        right,
        top - rad,
        right,
        top - rad + ctrl,
        right - rad + ctrl,
        top,
        right - rad,
        top,
        left + rad,
        top,
        left + rad - ctrl,
        top,
        left,
        top - rad + ctrl,
        left,
        top - rad,
        left,
        bottom + rad,
        left,
        bottom + rad - ctrl,
        left + rad - ctrl,
        bottom,
        left + rad,
        bottom,
    );
}

fn append_circle_path(ops: &mut String, center_x: f32, center_y: f32, rad: f32) {
    let ctrl = rad * BEZIER_CIRCLE_K;
    let _ = writeln!(
        ops,
        "{:.2} {:.2} m\n\
         {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n\
         {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n\
         {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n\
         {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n\
         h",
        center_x + rad,
        center_y,
        center_x + rad,
        center_y + ctrl,
        center_x + ctrl,
        center_y + rad,
        center_x,
        center_y + rad,
        center_x - ctrl,
        center_y + rad,
        center_x - rad,
        center_y + ctrl,
        center_x - rad,
        center_y,
        center_x - rad,
        center_y - ctrl,
        center_x - ctrl,
        center_y - rad,
        center_x,
        center_y - rad,
        center_x + ctrl,
        center_y - rad,
        center_x + rad,
        center_y - ctrl,
        center_x + rad,
        center_y,
    );
}

fn append_vector_rosette(ops: &mut String, canvas_height: f32) {
    let center_x = 111.0_f32;
    let center_y = canvas_height * 0.54;
    let outer_r = ((canvas_height - 96.0) * 0.34).clamp(44.0, 62.0);
    let inner_r = outer_r * 0.80;
    let teeth = 24usize;

    // Two bottom ribbons behind the seal.
    let ribbon_top = center_y - outer_r * 0.55;
    let ribbon_bot = (center_y - outer_r * 1.42).max(26.0);
    let _ = writeln!(
        ops,
        "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h f",
        center_x - outer_r * 0.52,
        ribbon_top,
        center_x - outer_r * 0.78,
        ribbon_bot,
        center_x - outer_r * 0.44,
        ribbon_bot + outer_r * 0.16,
        center_x - outer_r * 0.16,
        ribbon_bot,
        center_x - outer_r * 0.08,
        ribbon_top,
    );
    let _ = writeln!(
        ops,
        "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h f",
        center_x + outer_r * 0.08,
        ribbon_top,
        center_x + outer_r * 0.16,
        ribbon_bot,
        center_x + outer_r * 0.44,
        ribbon_bot + outer_r * 0.16,
        center_x + outer_r * 0.78,
        ribbon_bot,
        center_x + outer_r * 0.52,
        ribbon_top,
    );

    // Scalloped outer ring with hollow center (even-odd fill).
    for step in 0..teeth {
        let angle = (step as f32) * TAU / (teeth as f32);
        let radius = if step.is_multiple_of(2) {
            outer_r
        } else {
            outer_r * 0.88
        };
        let pt_x = center_x + radius * angle.cos();
        let pt_y = center_y + radius * angle.sin();
        if step == 0 {
            let _ = writeln!(ops, "{pt_x:.2} {pt_y:.2} m");
        } else {
            let _ = writeln!(ops, "{pt_x:.2} {pt_y:.2} l");
        }
    }
    ops.push_str("h\n");
    append_circle_path(ops, center_x, center_y, inner_r);
    ops.push_str("f*\n");

    // Inner ring and crisp vector checkmark.
    let _ = writeln!(ops, "{:.2} w 1 J 1 j", (outer_r * 0.06).clamp(2.5, 4.0));
    append_circle_path(ops, center_x, center_y, inner_r * 0.84);
    ops.push_str("S\n");
    let _ = writeln!(
        ops,
        "{:.2} w 1 J 1 j {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S",
        (outer_r * 0.14).clamp(5.0, 8.5),
        center_x - outer_r * 0.30,
        center_y - outer_r * 0.02,
        center_x - outer_r * 0.08,
        center_y - outer_r * 0.24,
        center_x + outer_r * 0.34,
        center_y + outer_r * 0.24,
    );
}

fn append_combined_left_slot(
    ops: &mut String,
    canvas_height: f32,
    facsimile_dims: Option<(u32, u32)>,
) {
    if let Some((img_w, img_h)) = facsimile_dims {
        let box_w = 264.0_f32;
        let box_h = (canvas_height - 72.0).max(24.0);
        let scale = (box_w / img_w.max(1) as f32).min(box_h / img_h.max(1) as f32);
        let draw_w = (img_w as f32 * scale).max(1.0);
        let draw_h = (img_h as f32 * scale).max(1.0);
        let offset_x = 36.0 + (box_w - draw_w) * 0.5;
        let offset_y = 36.0 + (box_h - draw_h) * 0.5;
        let _ = writeln!(
            ops,
            "q\n{draw_w:.2} 0 0 {draw_h:.2} {offset_x:.2} {offset_y:.2} cm\n/SigFac Do\nQ"
        );
        return;
    }
    let mid_y = canvas_height * 0.5;
    let to_pdf_y = |svg_y: f32| mid_y - (svg_y - 190.0);
    let _ = writeln!(
        ops,
        "6.00 w 1 J 1 j\n\
         52.00 {:.2} m\n\
         86.00 {:.2} 126.00 {:.2} 138.00 {:.2} c\n\
         152.00 {:.2} 188.00 {:.2} 208.00 {:.2} c\n\
         226.00 {:.2} 260.00 {:.2} 282.00 {:.2} c\n\
         S",
        to_pdf_y(246.0),
        to_pdf_y(122.0),
        to_pdf_y(112.0),
        to_pdf_y(228.0),
        to_pdf_y(178.0),
        to_pdf_y(164.0),
        to_pdf_y(214.0),
        to_pdf_y(188.0),
        to_pdf_y(194.0),
        to_pdf_y(226.0),
    );
}

fn append_subtle_line(ops: &mut String, start_x: f32, start_y: f32, end_x: f32, end_y: f32) {
    let _ = writeln!(
        ops,
        "q /GS30 gs 2.00 w {start_x:.2} {start_y:.2} m {end_x:.2} {end_y:.2} l S Q"
    );
}

fn append_header_lines(
    ops: &mut String,
    headers: &[String],
    centered: bool,
    layout: &VectorLayout,
    bold_font: &mut SubsetFontCollector<'_>,
) {
    for (idx, line) in headers.iter().enumerate() {
        let est = bold_font.measure_text(line, layout.header_max_size);
        let size = if est > layout.avail_w && est > 1.0 {
            (layout.header_max_size * (layout.avail_w / est))
                .clamp(layout.header_min_size, layout.header_max_size)
        } else {
            layout.header_max_size
        };
        let width = bold_font.measure_text(line, size);
        let pos_x = if centered {
            ((layout.canvas_width - width) * 0.5).max(layout.left_x)
        } else {
            layout.left_x
        };
        let baseline_y =
            layout.canvas_height - (layout.header_y0 + (idx as f32) * layout.header_step);
        let hex = bold_font.encode_hex(line);
        let _ = writeln!(
            ops,
            "BT /FBold {size:.2} Tf 1 0 0 1 {pos_x:.2} {baseline_y:.2} Tm <{hex}> Tj ET"
        );
    }
}

fn append_detail_rows(
    ops: &mut String,
    rows: &[WrappedRow],
    layout: &VectorLayout,
    reg_font: &mut SubsetFontCollector<'_>,
    bold_font: &mut SubsetFontCollector<'_>,
) {
    for (idx, row) in rows.iter().enumerate() {
        let est = measure_row_width(row, layout.detail_max_size, reg_font, bold_font);
        let size = if est > layout.avail_w && est > 1.0 {
            (layout.detail_max_size * (layout.avail_w / est))
                .clamp(layout.detail_min_size, layout.detail_max_size)
        } else {
            layout.detail_max_size
        };
        let baseline_y = layout.canvas_height - (layout.detail_y0 + (idx as f32) * layout.row_step);
        let mut cursor_x = layout.left_x;
        if let Some(prefix) = &row.prefix {
            let hex = bold_font.encode_hex(prefix);
            let _ = writeln!(
                ops,
                "BT /FBold {size:.2} Tf 1 0 0 1 {cursor_x:.2} {baseline_y:.2} Tm <{hex}> Tj ET"
            );
            cursor_x += bold_font.measure_text(prefix, size) + reg_font.char_width(' ', size);
        }
        if !row.text.is_empty() {
            let hex = reg_font.encode_hex(&row.text);
            let _ = writeln!(
                ops,
                "BT /FReg {size:.2} Tf 1 0 0 1 {cursor_x:.2} {baseline_y:.2} Tm <{hex}> Tj ET"
            );
        }
    }
}

fn normalize_header_lines(spec: &VectorStampSpec) -> Vec<String> {
    if spec.style == VectorStampStyle::Compact {
        let joined = spec
            .header_lines
            .iter()
            .map(|line| line.trim())
            .filter(|line| !line.is_empty())
            .take(4)
            .collect::<Vec<_>>()
            .join(" ");
        if joined.is_empty() {
            Vec::new()
        } else {
            vec![joined]
        }
    } else {
        spec.header_lines
            .iter()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .take(2)
            .collect()
    }
}

fn build_form_resources(
    doc: &mut Document,
    reg_font: SubsetFontCollector<'_>,
    bold_font: SubsetFontCollector<'_>,
    needs_gs30: bool,
    facsimile_id: Option<ObjectId>,
) -> Result<Dictionary, PdfEditError> {
    let mut font_dict = Dictionary::new();
    if let Some(reg_id) = reg_font.embed(doc)? {
        font_dict.set("FReg", Object::Reference(reg_id));
    }
    if let Some(bold_id) = bold_font.embed(doc)? {
        font_dict.set("FBold", Object::Reference(bold_id));
    }
    let mut resources = Dictionary::new();
    if !font_dict.is_empty() {
        resources.set("Font", Object::Dictionary(font_dict));
    }
    if needs_gs30 {
        let mut gs_entry = Dictionary::new();
        gs_entry.set("Type", Object::Name(b"ExtGState".to_vec()));
        gs_entry.set("CA", Object::Real(0.30));
        gs_entry.set("ca", Object::Real(0.30));
        let mut gs_dict = Dictionary::new();
        gs_dict.set("GS30", Object::Dictionary(gs_entry));
        resources.set("ExtGState", Object::Dictionary(gs_dict));
    }
    if let Some(fac_id) = facsimile_id {
        let mut xobj_dict = Dictionary::new();
        xobj_dict.set("SigFac", Object::Reference(fac_id));
        resources.set("XObject", Object::Dictionary(xobj_dict));
    }
    Ok(resources)
}

fn finalize_form_xobject(
    doc: &mut Document,
    ops: &str,
    layout: &VectorLayout,
    resources: Dictionary,
) -> Result<BuiltVectorStamp, PdfEditError> {
    let stream_zlib = zlib_compress(ops.as_bytes())?;
    let mut form_dict = Dictionary::new();
    form_dict.set("Type", Object::Name(b"XObject".to_vec()));
    form_dict.set("Subtype", Object::Name(b"Form".to_vec()));
    form_dict.set("FormType", Object::Integer(1));
    form_dict.set(
        "BBox",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(layout.canvas_width),
            Object::Real(layout.canvas_height),
        ]),
    );
    form_dict.set("Resources", Object::Dictionary(resources));
    form_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    let form_xobject_id = doc.add_object(Object::Stream(Stream::new(form_dict, stream_zlib)));
    Ok(BuiltVectorStamp {
        form_xobject_id,
        width_units: layout.canvas_width,
        height_units: layout.canvas_height,
    })
}

pub fn build_vector_stamp_form_xobject(
    doc: &mut Document,
    spec: &VectorStampSpec,
) -> Result<BuiltVectorStamp, PdfEditError> {
    let mut reg_font = SubsetFontCollector::regular()?;
    let mut bold_font = SubsetFontCollector::bold()?;

    let headers = normalize_header_lines(spec);

    let metrics = template_metrics(spec.style);
    let font_scale = spec.font_scale.clamp(0.8, 1.5);
    let detail_max_size =
        (metrics.base_detail_size * font_scale).clamp(metrics.min_detail_size, 46.0);
    let wrap_max_w = (metrics.max_text_w - 24.0).max(metrics.min_text_w - 24.0);
    let mut rows = Vec::new();
    for entry in &spec.entries {
        wrap_single_entry(
            entry,
            wrap_max_w,
            detail_max_size,
            &reg_font,
            &bold_font,
            &mut rows,
        );
    }

    let layout = compute_vector_layout(
        spec.style, font_scale, &headers, &rows, &reg_font, &bold_font,
    );
    let [red_u8, green_u8, blue_u8] = spec.color_rgb;
    let red = f32::from(red_u8) / 255.0;
    let green = f32::from(green_u8) / 255.0;
    let blue = f32::from(blue_u8) / 255.0;

    let mut ops = String::with_capacity(2048);
    let _ = writeln!(
        ops,
        "q\n{red:.4} {green:.4} {blue:.4} RG\n{red:.4} {green:.4} {blue:.4} rg"
    );
    append_border_rect(&mut ops, &layout);

    let mut needs_gs30 = false;
    let mut facsimile_id = None;
    match spec.style {
        VectorStampStyle::Classic | VectorStampStyle::Compact => {
            append_header_lines(&mut ops, &headers, true, &layout, &mut bold_font);
            if !headers.is_empty() && !rows.is_empty() {
                let rule_y =
                    layout.canvas_height - (layout.detail_y0 - layout.detail_max_size * 1.22);
                let rule_right = layout.canvas_width - layout.left_x;
                append_subtle_line(&mut ops, layout.left_x, rule_y, rule_right, rule_y);
                needs_gs30 = true;
            }
            append_detail_rows(&mut ops, &rows, &layout, &mut reg_font, &mut bold_font);
        }
        VectorStampStyle::Gost => {
            append_header_lines(&mut ops, &headers, true, &layout, &mut bold_font);
            append_detail_rows(&mut ops, &rows, &layout, &mut reg_font, &mut bold_font);
        }
        VectorStampStyle::WithBadge => {
            append_vector_rosette(&mut ops, layout.canvas_height);
            append_subtle_line(&mut ops, 204.0, 42.0, 204.0, layout.canvas_height - 42.0);
            needs_gs30 = true;
            append_header_lines(&mut ops, &headers, false, &layout, &mut bold_font);
            append_detail_rows(&mut ops, &rows, &layout, &mut reg_font, &mut bold_font);
        }
        VectorStampStyle::Combined => {
            let fac_dims = if let Some(img) = &spec.facsimile {
                facsimile_id = Some(add_rgba_xobject(doc, img)?);
                Some((img.width, img.height))
            } else {
                None
            };
            append_combined_left_slot(&mut ops, layout.canvas_height, fac_dims);
            append_subtle_line(&mut ops, 318.0, 42.0, 318.0, layout.canvas_height - 42.0);
            needs_gs30 = true;
            append_header_lines(&mut ops, &headers, false, &layout, &mut bold_font);
            append_detail_rows(&mut ops, &rows, &layout, &mut reg_font, &mut bold_font);
        }
    }
    ops.push_str("Q\n");

    let resources = build_form_resources(doc, reg_font, bold_font, needs_gs30, facsimile_id)?;
    finalize_form_xobject(doc, &ops, &layout, resources)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use lopdf::{Dictionary, Document, Object, Stream};

    use super::{
        VectorStampEntry, VectorStampSpec, VectorStampStyle, build_vector_stamp_form_xobject,
        parse_hex_color_rgb,
    };
    use crate::pdf_stamp::{
        PdfStampImage, PdfStampPlacement, stamp_pdf_vector_bytes_with_progress,
    };

    fn sample_gost_spec(style: VectorStampStyle) -> VectorStampSpec {
        VectorStampSpec {
            style,
            header_lines: vec![
                "ДОКУМЕНТ ПОДПИСАН".to_string(),
                "ЭЛЕКТРОННОЙ ПОДПИСЬЮ".to_string(),
            ],
            entries: vec![
                VectorStampEntry {
                    label: Some("Сертификат:".to_string()),
                    value: "01a2b3c4d5e6f708192a3b4c5d6e7f80".to_string(),
                },
                VectorStampEntry {
                    label: Some("Владелец:".to_string()),
                    value: "Иванов Иван Иванович".to_string(),
                },
                VectorStampEntry {
                    label: Some("Действителен:".to_string()),
                    value: "с 01.01.2026 до 01.01.2029".to_string(),
                },
                VectorStampEntry {
                    label: Some("Дата подписания:".to_string()),
                    value: "01.06.2026 15:30:00".to_string(),
                },
            ],
            color_rgb: parse_hex_color_rgb("#1B3A70"),
            font_scale: 1.0,
            facsimile: (style == VectorStampStyle::Combined)
                .then(|| PdfStampImage::new(2, 2, [20, 60, 180, 255].repeat(4)).unwrap()),
        }
    }

    fn minimal_pdf(rotate: Option<i64>) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_tree_id = doc.new_object_id();
        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            b"BT (Original text) Tj ET".to_vec(),
        )));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_tree_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 595.into(), 842.into()]),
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
        let mut cat = Dictionary::new();
        cat.set("Type", Object::Name(b"Catalog".to_vec()));
        cat.set("Pages", Object::Reference(pages_tree_id));
        let cat_id = doc.add_object(Object::Dictionary(cat));
        doc.trailer.set("Root", Object::Reference(cat_id));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn builds_compact_subsetted_vector_forms_for_all_styles_with_cyrillic_tounicode() {
        for style in [
            VectorStampStyle::Classic,
            VectorStampStyle::Gost,
            VectorStampStyle::WithBadge,
            VectorStampStyle::Combined,
            VectorStampStyle::Compact,
        ] {
            let mut doc = Document::with_version("1.5");
            let spec = sample_gost_spec(style);
            let built = build_vector_stamp_form_xobject(&mut doc, &spec).unwrap();
            assert!(built.width_units >= 450.0);
            assert!(built.height_units >= 96.0);

            let form = doc
                .get_object(built.form_xobject_id)
                .unwrap()
                .as_stream()
                .unwrap();
            assert_eq!(
                form.dict.get(b"Subtype").unwrap().as_name().unwrap(),
                b"Form"
            );
            let res = form.dict.get(b"Resources").unwrap().as_dict().unwrap();
            let fonts = res.get(b"Font").unwrap().as_dict().unwrap();
            let bold_ref = fonts.get(b"FBold").unwrap().as_reference().unwrap();
            let bold_dict = doc.get_object(bold_ref).unwrap().as_dict().unwrap();
            assert_eq!(
                bold_dict.get(b"Subtype").unwrap().as_name().unwrap(),
                b"Type0"
            );

            // Verify ToUnicode contains Cyrillic capital 'Д' (U+0414) from header.
            let tounicode_ref = bold_dict.get(b"ToUnicode").unwrap().as_reference().unwrap();
            let mut cmap_stream = doc
                .get_object(tounicode_ref)
                .unwrap()
                .as_stream()
                .unwrap()
                .clone();
            cmap_stream.decompress().unwrap();
            let cmap_text = String::from_utf8(cmap_stream.content).unwrap();
            assert!(cmap_text.contains("<0414>"));

            // Verify TrueType font subset is dramatically smaller than the 370 KB source TTF.
            let desc_arr = bold_dict
                .get(b"DescendantFonts")
                .unwrap()
                .as_array()
                .unwrap();
            let cid_ref = desc_arr[0].as_reference().unwrap();
            let cid_dict = doc.get_object(cid_ref).unwrap().as_dict().unwrap();
            let fd_ref = cid_dict
                .get(b"FontDescriptor")
                .unwrap()
                .as_reference()
                .unwrap();
            let fd_dict = doc.get_object(fd_ref).unwrap().as_dict().unwrap();
            let ff2_ref = fd_dict.get(b"FontFile2").unwrap().as_reference().unwrap();
            let ff2_stream = doc.get_object(ff2_ref).unwrap().as_stream().unwrap();
            assert!(ff2_stream.content.len() < 35_000);
        }
    }

    #[test]
    fn vector_stamp_embeds_on_rotated_page_preserving_original_text_stream() {
        let raw = minimal_pdf(Some(90));
        let spec = sample_gost_spec(VectorStampStyle::Gost);
        let placement = PdfStampPlacement {
            page_index: 0,
            left_ratio: 0.55,
            top_ratio: 0.72,
            width_ratio: 0.35,
            height_ratio: 0.14,
        };
        let cancel = AtomicBool::new(false);
        let out =
            stamp_pdf_vector_bytes_with_progress(&raw, &[(placement, &spec)], &cancel, |_| {})
                .unwrap();
        assert_eq!(out.stamped_count, 1);

        let reloaded = Document::load_mem(&out.bytes).unwrap();
        let page_id = reloaded.get_pages()[&1];
        let content_bytes = reloaded.get_page_content(page_id);
        let content_text = String::from_utf8_lossy(&content_bytes);
        assert!(content_text.contains("(Original text) Tj"));
        assert!(content_text.contains("/KadrjSig0 Do"));
    }

    #[test]
    fn distinct_vector_stamps_get_distinct_subset_font_tags() {
        let extract_reg_base_font = |owner: &str| -> String {
            let mut doc = Document::with_version("1.5");
            let mut spec = sample_gost_spec(VectorStampStyle::Gost);
            spec.entries[1].value = owner.to_string();
            let built = build_vector_stamp_form_xobject(&mut doc, &spec).unwrap();
            let form = doc
                .get_object(built.form_xobject_id)
                .unwrap()
                .as_stream()
                .unwrap();
            let res = form.dict.get(b"Resources").unwrap().as_dict().unwrap();
            let fonts = res.get(b"Font").unwrap().as_dict().unwrap();
            let reg_ref = fonts.get(b"FReg").unwrap().as_reference().unwrap();
            let reg_dict = doc.get_object(reg_ref).unwrap().as_dict().unwrap();
            let base = reg_dict.get(b"BaseFont").unwrap().as_name().unwrap();
            String::from_utf8(base.to_vec()).unwrap()
        };
        let first = extract_reg_base_font("Иванов Иван Иванович");
        let second = extract_reg_base_font("Петрова Мария Сергеевна");
        assert_ne!(first, second);
        for name in [&first, &second] {
            let (tag, suffix) = name.split_once('+').unwrap();
            assert_eq!(tag.len(), 6);
            assert!(tag.bytes().all(|b| b.is_ascii_uppercase()));
            assert_eq!(suffix, "LiberationSerif-Regular");
        }
    }
}
