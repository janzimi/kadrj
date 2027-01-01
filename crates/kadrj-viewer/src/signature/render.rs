//! Visual signature/stamp rasterizer (`SVG` via `resvg`, drawn strokes, image import with
//! white-background removal, and `PNG` persistence for `SignatureStore`).

use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::imageops::FilterType;
use image::{ImageFormat, RgbaImage};
use kadrj_platform::{StampFields, StampTemplate};
use kadrj_resizer::fs_ops::to_fs_path;
use kadrj_resizer::{
    PdfStampImage, VectorStampEntry, VectorStampSpec, VectorStampStyle, parse_hex_color_rgb,
};

use crate::decode::svg::render_svg_xml_rgba;
use crate::decode::{DecodeError, RgbaFrame, decode_image_path};

pub const SIGNATURE_COLOR_PRESETS: &[(&str, &str)] = &[
    ("#0078D4", "blue"),
    ("#1B3A70", "navy"),
    ("#111827", "black"),
    ("#B91C1C", "red"),
    ("#15803D", "green"),
    ("#6D28D9", "violet"),
];

const DEFAULT_STAMP_COLOR: &str = "#0078D4";
const MAX_IMPORT_SIGNATURE_SIDE: u32 = 1200;
const STAMP_FONT_FAMILY: &str =
    "'Times New Roman', 'Liberation Serif', 'DejaVu Serif', 'Noto Serif', serif";

static SIG_ID_COUNTER: AtomicUsize = AtomicUsize::new(0);

const ROSETTE_BADGE_PATHS: &[&str] = &[
    "M 12.65 3.61 C 14.63 3.38 17.02 4.28 18.68 2.91 A 2.37 2.37 0.0 0 1 22.30 3.67 Q 23.45 5.94 26.03 6.49 A 2.04 2.03 14.0 0 1 27.56 9.02 Q 26.82 11.70 28.27 14.00 A 2.32 2.31 61.1 0 1 27.31 17.33 Q 25.14 18.37 24.74 20.73 A 2.37 2.36 17.8 0 1 21.36 22.45 C 17.64 20.62 17.01 26.89 12.38 20.45 A 1.31 1.29 -11.7 0 0 11.56 19.92 Q 7.18 19.14 8.86 14.61 A 0.96 0.93 38.0 0 0 8.74 13.74 Q 7.61 12.15 7.55 10.27 A 1.00 0.99 74.8 0 1 8.05 9.39 Q 11.12 7.69 11.90 4.28 A 0.87 0.87 0.0 0 1 12.65 3.61 Z M 25.84 13.00 A 7.80 7.80 0.0 0 0 18.04 5.20 A 7.80 7.80 0.0 0 0 10.24 13.00 A 7.80 7.80 0.0 0 0 18.04 20.80 A 7.80 7.80 0.0 0 0 25.84 13.00 Z",
    "M 24.62 12.99 A 6.58 6.58 0.0 0 1 18.04 19.57 A 6.58 6.58 0.0 0 1 11.46 12.99 A 6.58 6.58 0.0 0 1 18.04 6.41 A 6.58 6.58 0.0 0 1 24.62 12.99 Z M 15.27 14.60 L 16.61 16.17 Q 17.03 16.66 17.48 16.20 L 22.51 11.21 Q 22.91 10.81 22.57 10.37 L 22.19 9.85 Q 21.80 9.33 21.33 9.79 L 17.54 13.59 Q 17.07 14.05 16.65 13.55 L 15.83 12.56 Q 15.55 12.22 15.11 12.33 C 14.18 12.58 13.76 14.01 14.76 14.28 Q 15.06 14.36 15.27 14.60 Z",
    "M 25.01 29.35 L 23.75 33.72 A 0.34 0.34 0.0 0 1 23.11 33.76 L 20.18 26.85 A 0.34 0.34 0.0 0 1 20.37 26.40 L 26.60 23.81 A 0.34 0.34 0.0 0 1 27.04 23.99 L 29.99 30.70 A 0.34 0.34 0.0 0 1 29.52 31.14 L 25.48 29.14 A 0.34 0.34 0.0 0 0 25.01 29.35 Z",
    "M 11.29 29.25 L 7.35 31.19 Q 6.63 31.55 6.96 30.82 L 10.01 24.19 A 0.47 0.47 0.0 0 1 10.71 24.01 Q 13.28 25.89 16.45 26.34 A 0.48 0.47 -73.9 0 1 16.81 27.00 L 13.88 33.61 Q 13.48 34.51 13.21 33.56 L 12.08 29.60 Q 11.89 28.95 11.29 29.25 Z",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StampLabels<'a> {
    pub owner: &'a str,
    pub position: &'a str,
    pub organization: &'a str,
    pub signed_date: &'a str,
    pub certificate: &'a str,
    pub issuer: &'a str,
    pub validity: &'a str,
}

impl StampLabels<'static> {
    pub const RU: Self = Self {
        owner: "Владелец",
        position: "Должность",
        organization: "Организация",
        signed_date: "Дата подписания",
        certificate: "Сертификат",
        issuer: "Кем выдан",
        validity: "Действителен",
    };

    pub const EN: Self = Self {
        owner: "Owner",
        position: "Title",
        organization: "Organization",
        signed_date: "Signing date",
        certificate: "Certificate",
        issuer: "Issuer",
        validity: "Valid",
    };
}

#[must_use]
pub fn generate_signature_id() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |dur| dur.as_secs());
    let seq = SIG_ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("sig_{secs}_{seq}")
}

#[must_use]
pub fn normalize_signature_color(raw: &str) -> String {
    let clean = raw.trim().trim_start_matches('#');
    if clean.len() == 6 && clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        format!("#{}", clean.to_ascii_uppercase())
    } else {
        DEFAULT_STAMP_COLOR.to_string()
    }
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

struct StampDetailRow {
    prefix: Option<String>,
    text: String,
}

#[derive(Clone, Copy)]
struct StampLayout {
    canvas_width: u32,
    canvas_height: u32,
    radius: u32,
    left_x: i32,
    avail_w: f32,
    header_y0: i32,
    header_step: i32,
    header_max_size: f32,
    header_min_size: f32,
    detail_y0: i32,
    row_step: i32,
    detail_max_size: f32,
    detail_min_size: f32,
}

#[derive(Clone, Copy)]
struct TemplateSpec {
    left_x: i32,
    right_margin: f32,
    min_text_w: f32,
    max_text_w: f32,
    base_header_size: f32,
    min_header_size: f32,
    base_detail_size: f32,
    min_detail_size: f32,
    min_canvas_h: i32,
    radius: u32,
    stroke_width: u32,
}

fn push_labeled_detail(out: &mut Vec<(Option<String>, String)>, label: &str, raw: &str) {
    let clean = raw.trim();
    if !clean.is_empty() {
        out.push((Some(format!("{label}:")), clean.to_string()));
    }
}

fn collect_detail_entries(
    fields: &StampFields,
    labels: StampLabels<'_>,
) -> Vec<(Option<String>, String)> {
    let mut entries = Vec::new();
    if fields.show_certificate {
        push_labeled_detail(&mut entries, labels.certificate, &fields.certificate);
    }
    if fields.show_owner {
        push_labeled_detail(&mut entries, labels.owner, &fields.owner);
    }
    if fields.show_position {
        push_labeled_detail(&mut entries, labels.position, &fields.position);
    }
    if fields.show_organization {
        push_labeled_detail(&mut entries, labels.organization, &fields.organization);
    }
    if fields.show_issuer {
        push_labeled_detail(&mut entries, labels.issuer, &fields.issuer);
    }
    if fields.show_validity {
        push_labeled_detail(&mut entries, labels.validity, &fields.validity);
    }
    push_labeled_detail(&mut entries, labels.signed_date, &fields.signed_date);
    if fields.show_note {
        let note = fields.note.trim();
        if !note.is_empty() {
            entries.push((None, note.to_string()));
        }
    }
    entries
}

fn collect_compact_entries(
    fields: &StampFields,
    labels: StampLabels<'_>,
) -> Vec<(Option<String>, String)> {
    let mut signer_parts = Vec::new();
    for (visible, raw) in [
        (fields.show_owner, &fields.owner),
        (fields.show_position, &fields.position),
    ] {
        let clean = raw.trim();
        if visible && !clean.is_empty() {
            signer_parts.push(clean.to_string());
        }
    }
    let signed_date = fields.signed_date.trim();
    if !signed_date.is_empty() {
        if signer_parts.is_empty() {
            signer_parts.push(format!("{}: {signed_date}", labels.signed_date));
        } else {
            signer_parts.push(signed_date.to_string());
        }
    }

    let mut meta_parts = Vec::new();
    for (visible, label, raw) in [
        (
            fields.show_certificate,
            labels.certificate,
            &fields.certificate,
        ),
        (fields.show_validity, labels.validity, &fields.validity),
        (fields.show_issuer, labels.issuer, &fields.issuer),
    ] {
        let clean = raw.trim();
        if visible && !clean.is_empty() {
            meta_parts.push(format!("{label}: {clean}"));
        }
    }
    for (visible, raw) in [
        (fields.show_organization, &fields.organization),
        (fields.show_note, &fields.note),
    ] {
        let clean = raw.trim();
        if visible && !clean.is_empty() {
            meta_parts.push(clean.to_string());
        }
    }

    let mut entries = Vec::new();
    if !signer_parts.is_empty() {
        entries.push((None, signer_parts.join(" · ")));
    }
    if !meta_parts.is_empty() {
        entries.push((None, meta_parts.join(" · ")));
    }
    entries
}

fn char_em_width(ch: char) -> f32 {
    match ch {
        ' ' | '.' | ',' | ':' | ';' | '!' | '|' | '\'' | '·' | '-' | '/' => 0.34,
        'i' | 'l' | 'I' | 'j' | 't' | 'f' | 'r' | '1' => 0.40,
        'Ж' | 'Ш' | 'Щ' | 'Ю' | 'Ы' | 'Ф' | 'М' | 'W' | 'M' | '№' => 0.88,
        c if c.is_uppercase() => 0.76,
        _ => 0.56,
    }
}

fn estimate_text_width(text: &str, font_size: f32, bold: bool) -> f32 {
    let scale = if bold { 1.06 } else { 1.0 };
    let em_units: f32 = text.chars().map(char_em_width).sum();
    em_units * font_size * scale
}

fn split_long_word_px(word: &str, max_width_px: f32, font_size: f32) -> Vec<String> {
    let limit = max_width_px.max(font_size * 4.0);
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut current_w = 0.0_f32;
    for ch in word.chars() {
        let ch_w = char_em_width(ch) * font_size;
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

fn wrap_single_detail_entry(
    prefix: Option<&str>,
    value: &str,
    max_width_px: f32,
    font_size: f32,
    rows: &mut Vec<StampDetailRow>,
) {
    let limit = max_width_px.max(font_size * 8.0);
    let space_w = char_em_width(' ') * font_size;
    let mut active_prefix = prefix.map(str::to_string);
    let mut current = String::new();
    let mut current_w = 0.0_f32;

    for word in value.split_whitespace() {
        let prefix_w = active_prefix
            .as_deref()
            .map_or(0.0, |p| estimate_text_width(p, font_size, true) + space_w);
        let avail_w = (limit - prefix_w).max(font_size * 6.0);
        let word_w = estimate_text_width(word, font_size, false);

        if word_w > avail_w {
            if !current.is_empty() {
                rows.push(StampDetailRow {
                    prefix: active_prefix.take(),
                    text: std::mem::take(&mut current),
                });
                current_w = 0.0;
            }
            if active_prefix.is_some() && word_w <= limit {
                rows.push(StampDetailRow {
                    prefix: active_prefix.take(),
                    text: String::new(),
                });
                current = word.to_string();
                current_w = word_w;
                continue;
            }
            let next_prefix_w = active_prefix
                .as_deref()
                .map_or(0.0, |p| estimate_text_width(p, font_size, true) + space_w);
            let chunk_limit = (limit - next_prefix_w).max(font_size * 6.0);
            let parts = split_long_word_px(word, chunk_limit, font_size);
            let last_idx = parts.len().saturating_sub(1);
            for (idx, part) in parts.into_iter().enumerate() {
                if idx < last_idx {
                    rows.push(StampDetailRow {
                        prefix: active_prefix.take(),
                        text: part,
                    });
                } else {
                    current_w = estimate_text_width(&part, font_size, false);
                    current = part;
                }
            }
            continue;
        }

        let sep_w = if current.is_empty() { 0.0 } else { space_w };
        if !current.is_empty() && current_w + sep_w + word_w > avail_w {
            rows.push(StampDetailRow {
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
        rows.push(StampDetailRow {
            prefix: active_prefix,
            text: current,
        });
    }
}

fn wrap_detail_entries_px(
    entries: &[(Option<String>, String)],
    max_width_px: f32,
    font_size: f32,
) -> Vec<StampDetailRow> {
    let mut rows = Vec::new();
    for (prefix, value) in entries {
        wrap_single_detail_entry(prefix.as_deref(), value, max_width_px, font_size, &mut rows);
    }
    rows
}

fn estimate_detail_row_width(row: &StampDetailRow, font_size: f32) -> f32 {
    let prefix_w = row.prefix.as_deref().map_or(0.0, |p| {
        estimate_text_width(p, font_size, true) + font_size * 0.34
    });
    prefix_w + estimate_text_width(&row.text, font_size, false)
}

fn fit_bold_font_size(text: &str, max_width_px: f32, max_size: f32, min_size: f32) -> f32 {
    let est = estimate_text_width(text, max_size, true);
    if est > max_width_px && est > 1.0 {
        (max_size * (max_width_px / est)).clamp(min_size, max_size)
    } else {
        max_size
    }
}

fn collect_header_lines(header: &str, max_lines: usize) -> Vec<&str> {
    header
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(max_lines)
        .collect()
}

fn append_detail_row(
    svg: &mut String,
    row: &StampDetailRow,
    baseline_y: i32,
    layout: StampLayout,
    color: &str,
) {
    let est = estimate_detail_row_width(row, layout.detail_max_size);
    let size = if est > layout.avail_w && est > 1.0 {
        (layout.detail_max_size * (layout.avail_w / est))
            .clamp(layout.detail_min_size, layout.detail_max_size)
    } else {
        layout.detail_max_size
    };
    let _ = write!(
        svg,
        "<text x=\"{}\" y=\"{baseline_y}\" font-family=\"{STAMP_FONT_FAMILY}\" font-size=\"{size:.1}\" fill=\"{color}\">",
        layout.left_x
    );
    if let Some(prefix) = &row.prefix {
        let escaped_prefix = xml_escape(prefix);
        let _ = write!(svg, "<tspan font-weight=\"700\">{escaped_prefix}</tspan>");
        if !row.text.is_empty() {
            let escaped_text = xml_escape(&row.text);
            let _ = write!(svg, " <tspan font-weight=\"400\">{escaped_text}</tspan>");
        }
    } else {
        let escaped_text = xml_escape(&row.text);
        let _ = write!(svg, "<tspan font-weight=\"400\">{escaped_text}</tspan>");
    }
    let _ = writeln!(svg, "</text>");
}

fn append_rosette_badge(svg: &mut String, canvas_height: u32, color: &str) {
    let badge_scale = ((canvas_height as f32 - 84.0) / 36.0).clamp(3.6, 5.0);
    let badge_left = 111.0 - 18.0 * badge_scale;
    let badge_top = (canvas_height as f32) * 0.5 - 18.0 * badge_scale;
    let _ = writeln!(
        svg,
        "<g transform=\"translate({badge_left:.1} {badge_top:.1}) scale({badge_scale:.2})\" fill=\"{color}\" fill-rule=\"evenodd\">"
    );
    for (idx, path_data) in ROSETTE_BADGE_PATHS.iter().enumerate() {
        let opacity = if idx == 0 { "0.92" } else { "1.0" };
        let _ = writeln!(svg, "<path fill-opacity=\"{opacity}\" d=\"{path_data}\"/>");
    }
    svg.push_str("</g>\n");
}

fn append_classic_body(
    svg: &mut String,
    header_lines: &[&str],
    rows: &[StampDetailRow],
    layout: StampLayout,
    color: &str,
    draw_rule: bool,
) {
    let center_x = layout.canvas_width / 2;
    let rule_right = layout.canvas_width.saturating_sub(layout.left_x as u32);
    for (idx, line) in header_lines.iter().enumerate() {
        let baseline_y = layout.header_y0 + (idx as i32) * layout.header_step;
        let size = fit_bold_font_size(
            line,
            layout.avail_w,
            layout.header_max_size,
            layout.header_min_size,
        );
        let escaped = xml_escape(line);
        let _ = writeln!(
            svg,
            "<text x=\"{center_x}\" y=\"{baseline_y}\" text-anchor=\"middle\" font-family=\"{STAMP_FONT_FAMILY}\" font-size=\"{size:.1}\" font-weight=\"700\" fill=\"{color}\">{escaped}</text>"
        );
    }
    if draw_rule && !header_lines.is_empty() && !rows.is_empty() {
        let rule_y = layout.detail_y0 - (layout.detail_max_size * 1.22).round() as i32;
        let _ = writeln!(
            svg,
            "<line x1=\"{}\" y1=\"{rule_y}\" x2=\"{rule_right}\" y2=\"{rule_y}\" stroke=\"{color}\" stroke-opacity=\"0.28\" stroke-width=\"2\"/>",
            layout.left_x
        );
    }
    for (idx, row) in rows.iter().enumerate() {
        let baseline_y = layout.detail_y0 + (idx as i32) * layout.row_step;
        append_detail_row(svg, row, baseline_y, layout, color);
    }
}

fn append_side_column_body(
    svg: &mut String,
    header_lines: &[&str],
    rows: &[StampDetailRow],
    layout: StampLayout,
    color: &str,
) {
    for (idx, line) in header_lines.iter().enumerate() {
        let baseline_y = layout.header_y0 + (idx as i32) * layout.header_step;
        let size = fit_bold_font_size(
            line,
            layout.avail_w,
            layout.header_max_size,
            layout.header_min_size,
        );
        let escaped = xml_escape(line);
        let _ = writeln!(
            svg,
            "<text x=\"{}\" y=\"{baseline_y}\" font-family=\"{STAMP_FONT_FAMILY}\" font-size=\"{size:.1}\" font-weight=\"700\" fill=\"{color}\">{escaped}</text>",
            layout.left_x
        );
    }
    for (idx, row) in rows.iter().enumerate() {
        let baseline_y = layout.detail_y0 + (idx as i32) * layout.row_step;
        append_detail_row(svg, row, baseline_y, layout, color);
    }
}

fn append_compact_body(
    svg: &mut String,
    headline: &str,
    rows: &[StampDetailRow],
    layout: StampLayout,
    color: &str,
) {
    let center_x = layout.canvas_width / 2;
    let rule_right = layout.canvas_width.saturating_sub(layout.left_x as u32);
    if !headline.is_empty() {
        let size = fit_bold_font_size(
            headline,
            layout.avail_w,
            layout.header_max_size,
            layout.header_min_size,
        );
        let escaped = xml_escape(headline);
        let _ = writeln!(
            svg,
            "<text x=\"{center_x}\" y=\"{}\" text-anchor=\"middle\" font-family=\"{STAMP_FONT_FAMILY}\" font-size=\"{size:.1}\" font-weight=\"700\" fill=\"{color}\">{escaped}</text>",
            layout.header_y0
        );
    }
    if !headline.is_empty() && !rows.is_empty() {
        let rule_y = layout.detail_y0 - (layout.detail_max_size * 1.20).round() as i32;
        let _ = writeln!(
            svg,
            "<line x1=\"{}\" y1=\"{rule_y}\" x2=\"{rule_right}\" y2=\"{rule_y}\" stroke=\"{color}\" stroke-opacity=\"0.32\" stroke-width=\"2\"/>",
            layout.left_x
        );
    }
    for (idx, row) in rows.iter().enumerate() {
        let baseline_y = layout.detail_y0 + (idx as i32) * layout.row_step;
        append_detail_row(svg, row, baseline_y, layout, color);
    }
}

const fn template_spec(template: StampTemplate) -> TemplateSpec {
    match template {
        StampTemplate::Classic => TemplateSpec {
            left_x: 44,
            right_margin: 44.0,
            min_text_w: 440.0,
            max_text_w: 840.0,
            base_header_size: 38.0,
            min_header_size: 20.0,
            base_detail_size: 30.0,
            min_detail_size: 16.0,
            min_canvas_h: 112,
            radius: 28,
            stroke_width: 6,
        },
        StampTemplate::Gost => TemplateSpec {
            left_x: 40,
            right_margin: 40.0,
            min_text_w: 460.0,
            max_text_w: 860.0,
            base_header_size: 34.0,
            min_header_size: 19.0,
            base_detail_size: 29.0,
            min_detail_size: 16.0,
            min_canvas_h: 120,
            radius: 0,
            stroke_width: 4,
        },
        StampTemplate::WithBadge => TemplateSpec {
            left_x: 228,
            right_margin: 42.0,
            min_text_w: 380.0,
            max_text_w: 740.0,
            base_header_size: 34.0,
            min_header_size: 18.0,
            base_detail_size: 28.0,
            min_detail_size: 16.0,
            min_canvas_h: 240,
            radius: 28,
            stroke_width: 6,
        },
        StampTemplate::Combined => TemplateSpec {
            left_x: 342,
            right_margin: 42.0,
            min_text_w: 360.0,
            max_text_w: 640.0,
            base_header_size: 32.0,
            min_header_size: 18.0,
            base_detail_size: 27.0,
            min_detail_size: 15.0,
            min_canvas_h: 240,
            radius: 28,
            stroke_width: 6,
        },
        StampTemplate::Compact => TemplateSpec {
            left_x: 38,
            right_margin: 38.0,
            min_text_w: 440.0,
            max_text_w: 900.0,
            base_header_size: 30.0,
            min_header_size: 17.0,
            base_detail_size: 26.0,
            min_detail_size: 15.0,
            min_canvas_h: 96,
            radius: 20,
            stroke_width: 6,
        },
    }
}

fn scaled_font_sizes(spec: TemplateSpec, font_scale: f32) -> (f32, f32) {
    let header_max = (spec.base_header_size * font_scale).clamp(spec.min_header_size, 58.0);
    let detail_max = (spec.base_detail_size * font_scale).clamp(spec.min_detail_size, 46.0);
    (header_max, detail_max)
}

fn compute_stamp_layout(
    template: StampTemplate,
    font_scale: f32,
    active_headers: &[&str],
    rows: &[StampDetailRow],
) -> StampLayout {
    let spec = template_spec(template);
    let (header_max_size, detail_max_size) = scaled_font_sizes(spec, font_scale);

    let mut widest_px = 0.0_f32;
    for line in active_headers {
        widest_px = widest_px.max(estimate_text_width(line, header_max_size, true));
    }
    for row in rows {
        widest_px = widest_px.max(estimate_detail_row_width(row, detail_max_size));
    }
    let avail_w = (widest_px + 24.0).clamp(spec.min_text_w, spec.max_text_w);
    let canvas_width = (spec.left_x as f32 + avail_w + spec.right_margin).round() as u32;

    let top_inset = if template == StampTemplate::Compact {
        36.0
    } else {
        42.0
    };
    let mut header_y0 = (top_inset + header_max_size * 0.92).round() as i32;
    let header_step = (header_max_size * 1.24).round() as i32;
    let row_step = (detail_max_size * 1.38).round() as i32;
    let has_rule = matches!(template, StampTemplate::Classic | StampTemplate::Compact)
        && !active_headers.is_empty()
        && !rows.is_empty();
    let mut detail_y0 = if active_headers.is_empty() {
        (40.0 + detail_max_size * 0.95).round() as i32
    } else {
        let last_header_y = header_y0 + ((active_headers.len() - 1) as i32) * header_step;
        let gap = if has_rule {
            detail_max_size * 2.0
        } else {
            detail_max_size * 1.65
        };
        last_header_y + gap.round() as i32
    };

    let natural_h = if rows.is_empty() {
        if active_headers.is_empty() {
            spec.min_canvas_h
        } else {
            let last_header_y = header_y0 + ((active_headers.len() - 1) as i32) * header_step;
            last_header_y + (header_max_size * 0.95).round() as i32 + 18
        }
    } else {
        let last_row_y = detail_y0 + ((rows.len() - 1) as i32) * row_step;
        last_row_y + (detail_max_size * 1.05).round() as i32 + 24
    };
    let canvas_height = natural_h.max(spec.min_canvas_h);
    if matches!(template, StampTemplate::WithBadge | StampTemplate::Combined)
        && natural_h < canvas_height
    {
        let vertical_shift = (canvas_height - natural_h) / 2;
        header_y0 += vertical_shift;
        detail_y0 += vertical_shift;
    }

    StampLayout {
        canvas_width,
        canvas_height: canvas_height as u32,
        radius: spec.radius,
        left_x: spec.left_x,
        avail_w,
        header_y0,
        header_step,
        header_max_size,
        header_min_size: spec.min_header_size,
        detail_y0,
        row_step,
        detail_max_size,
        detail_min_size: spec.min_detail_size,
    }
}

fn build_stamp_svg(
    fields: &StampFields,
    labels: StampLabels<'_>,
    has_facsimile: bool,
) -> (String, u32, u32) {
    let color = normalize_signature_color(&fields.color_hex);
    let font_scale = fields.clamped_font_scale();
    let spec = template_spec(fields.template);
    let entries = if fields.template == StampTemplate::Compact {
        collect_compact_entries(fields, labels)
    } else {
        collect_detail_entries(fields, labels)
    };
    let header_lines = collect_header_lines(&fields.header, 2);
    let compact_headline = collect_header_lines(&fields.header, 4).join(" ");
    let (_, detail_max_size) = scaled_font_sizes(spec, font_scale);
    let wrap_max_w = (spec.max_text_w - 24.0).max(spec.min_text_w - 24.0);
    let rows = wrap_detail_entries_px(&entries, wrap_max_w, detail_max_size);
    let compact_headers: Vec<&str> = if compact_headline.is_empty() {
        Vec::new()
    } else {
        vec![compact_headline.as_str()]
    };
    let active_headers: &[&str] = if fields.template == StampTemplate::Compact {
        &compact_headers
    } else {
        &header_lines
    };
    let layout = compute_stamp_layout(fields.template, font_scale, active_headers, &rows);
    let inner_width = layout.canvas_width - 28;
    let inner_height = layout.canvas_height - 28;
    let divider_bottom = layout.canvas_height.saturating_sub(42);

    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n\
         <rect x=\"14\" y=\"14\" width=\"{inner_width}\" height=\"{inner_height}\" rx=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{}\"/>\n",
        layout.canvas_width,
        layout.canvas_height,
        layout.canvas_width,
        layout.canvas_height,
        layout.radius,
        spec.stroke_width
    );
    match fields.template {
        StampTemplate::Classic => {
            append_classic_body(&mut svg, &header_lines, &rows, layout, &color, true);
        }
        StampTemplate::Gost => {
            append_classic_body(&mut svg, &header_lines, &rows, layout, &color, false);
        }
        StampTemplate::WithBadge => {
            append_rosette_badge(&mut svg, layout.canvas_height, &color);
            let _ = writeln!(
                svg,
                "<line x1=\"204\" y1=\"42\" x2=\"204\" y2=\"{divider_bottom}\" stroke=\"{color}\" stroke-opacity=\"0.3\" stroke-width=\"2\"/>"
            );
            append_side_column_body(&mut svg, &header_lines, &rows, layout, &color);
        }
        StampTemplate::Combined => {
            if !has_facsimile {
                let shift_y = (layout.canvas_height as f32) * 0.5 - 190.0;
                let _ = writeln!(
                    svg,
                    "<path transform=\"translate(0 {shift_y:.1})\" d=\"M52 246 C86 122 126 112 138 228 C152 178 188 164 208 214 C226 188 260 194 282 226\" fill=\"none\" stroke=\"{color}\" stroke-width=\"6\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
                );
            }
            let _ = writeln!(
                svg,
                "<line x1=\"318\" y1=\"42\" x2=\"318\" y2=\"{divider_bottom}\" stroke=\"{color}\" stroke-opacity=\"0.3\" stroke-width=\"2\"/>"
            );
            append_side_column_body(&mut svg, &header_lines, &rows, layout, &color);
        }
        StampTemplate::Compact => {
            append_compact_body(&mut svg, &compact_headline, &rows, layout, &color);
        }
    }
    svg.push_str("</svg>");
    (svg, layout.canvas_width, layout.canvas_height)
}

fn composite_rgba_fit(dst: &mut RgbaFrame, src: &RgbaFrame, target_box: [u32; 4]) {
    let [box_left, box_top, box_w, box_h] = target_box;
    if box_w == 0 || box_h == 0 || src.width == 0 || src.height == 0 {
        return;
    }
    let scale = (box_w as f32 / src.width as f32).min(box_h as f32 / src.height as f32);
    let fit_w = ((src.width as f32 * scale).round() as u32).clamp(1, box_w);
    let fit_h = ((src.height as f32 * scale).round() as u32).clamp(1, box_h);
    let Some(src_img) = RgbaImage::from_raw(src.width, src.height, src.pixels.as_ref().clone())
    else {
        return;
    };
    let resized = image::imageops::resize(&src_img, fit_w, fit_h, FilterType::Triangle);
    let offset_x = box_left + (box_w - fit_w) / 2;
    let offset_y = box_top + (box_h - fit_h) / 2;
    let mut pixels = dst.pixels.as_ref().clone();
    for row in 0..fit_h {
        let dst_row = offset_y + row;
        if dst_row >= dst.height {
            break;
        }
        for col in 0..fit_w {
            let dst_col = offset_x + col;
            if dst_col >= dst.width {
                break;
            }
            let sp = resized.get_pixel(col, row).0;
            let sa = f32::from(sp[3]) / 255.0;
            if sa <= 0.001 {
                continue;
            }
            let idx = ((dst_row as usize) * (dst.width as usize) + (dst_col as usize)) * 4;
            let da = f32::from(pixels[idx + 3]) / 255.0;
            let out_a = sa + da * (1.0 - sa);
            if out_a > 0.001 {
                for ch in 0..3 {
                    let blended = (f32::from(sp[ch]) * sa
                        + f32::from(pixels[idx + ch]) * da * (1.0 - sa))
                        / out_a;
                    pixels[idx + ch] = blended.round().clamp(0.0, 255.0) as u8;
                }
                pixels[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    if let Ok(updated) = RgbaFrame::new(dst.width, dst.height, pixels) {
        *dst = updated;
    }
}

pub fn render_stamp_rgba(
    fields: &StampFields,
    labels: StampLabels<'_>,
    facsimile: Option<&RgbaFrame>,
) -> Result<RgbaFrame, DecodeError> {
    let (svg, canvas_width, canvas_height) = build_stamp_svg(fields, labels, facsimile.is_some());
    let mut frame = render_svg_xml_rgba(&svg, 1200)?;
    if fields.template == StampTemplate::Combined
        && let Some(sig) = facsimile
    {
        let scale_horiz = frame.width as f32 / canvas_width.max(1) as f32;
        let scale_vert = frame.height as f32 / canvas_height.max(1) as f32;
        let slot_left = (36.0 * scale_horiz).round() as u32;
        let slot_top = (36.0 * scale_vert).round() as u32;
        let slot_width = (264.0 * scale_horiz).round().max(1.0) as u32;
        let slot_height = ((canvas_height.saturating_sub(72)) as f32 * scale_vert)
            .round()
            .max(1.0) as u32;
        composite_rgba_fit(
            &mut frame,
            sig,
            [slot_left, slot_top, slot_width, slot_height],
        );
    }
    Ok(frame)
}

#[must_use]
pub fn build_vector_stamp_spec(
    fields: &StampFields,
    labels: StampLabels<'_>,
    facsimile: Option<&RgbaFrame>,
) -> VectorStampSpec {
    let style = match fields.template {
        StampTemplate::Classic => VectorStampStyle::Classic,
        StampTemplate::Gost => VectorStampStyle::Gost,
        StampTemplate::WithBadge => VectorStampStyle::WithBadge,
        StampTemplate::Combined => VectorStampStyle::Combined,
        StampTemplate::Compact => VectorStampStyle::Compact,
    };
    let max_headers = if fields.template == StampTemplate::Compact {
        4
    } else {
        2
    };
    let header_lines = collect_header_lines(&fields.header, max_headers)
        .into_iter()
        .map(str::to_string)
        .collect();
    let raw_entries = if fields.template == StampTemplate::Compact {
        collect_compact_entries(fields, labels)
    } else {
        collect_detail_entries(fields, labels)
    };
    let entries = raw_entries
        .into_iter()
        .map(|(label, value)| VectorStampEntry { label, value })
        .collect();
    let fac_img = (fields.template == StampTemplate::Combined)
        .then_some(facsimile)
        .flatten()
        .and_then(|frame| {
            PdfStampImage::new(frame.width, frame.height, frame.to_pixels_vec()).ok()
        });
    VectorStampSpec {
        style,
        header_lines,
        entries,
        color_rgb: parse_hex_color_rgb(&fields.color_hex),
        font_scale: fields.clamped_font_scale(),
        facsimile: fac_img,
    }
}

pub fn render_drawn_strokes_rgba(
    strokes: &[Vec<(f32, f32)>],
    color_hex: &str,
    stroke_width: f32,
    canvas_aspect: f32,
) -> Result<RgbaFrame, DecodeError> {
    let base_w = 900.0_f32;
    let base_h = (base_w / canvas_aspect.clamp(0.5, 4.0)).round().max(180.0);
    let width_px = stroke_width.clamp(2.0, 28.0);
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for stroke in strokes {
        for &(nx, ny) in stroke {
            let px = nx.clamp(0.0, 1.0) * base_w;
            let py = ny.clamp(0.0, 1.0) * base_h;
            min_x = min_x.min(px);
            min_y = min_y.min(py);
            max_x = max_x.max(px);
            max_y = max_y.max(py);
        }
    }
    if !min_x.is_finite() {
        return Err(DecodeError::new("signature canvas has no strokes"));
    }
    let pad = width_px * 2.0 + 18.0;
    let view_x = (min_x - pad).max(0.0);
    let view_y = (min_y - pad).max(0.0);
    let view_w = ((max_x + pad).min(base_w) - view_x).max(width_px * 4.0);
    let view_h = ((max_y + pad).min(base_h) - view_y).max(width_px * 4.0);
    let color = normalize_signature_color(color_hex);

    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{view_w:.0}\" height=\"{view_h:.0}\" viewBox=\"{view_x:.1} {view_y:.1} {view_w:.1} {view_h:.1}\">\n"
    );
    for stroke in strokes {
        if stroke.is_empty() {
            continue;
        }
        if stroke.len() == 1 {
            let cx = stroke[0].0.clamp(0.0, 1.0) * base_w;
            let cy = stroke[0].1.clamp(0.0, 1.0) * base_h;
            let rad = width_px * 0.5;
            let _ = writeln!(
                svg,
                "<circle cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"{rad:.1}\" fill=\"{color}\"/>"
            );
            continue;
        }
        let first_x = stroke[0].0.clamp(0.0, 1.0) * base_w;
        let first_y = stroke[0].1.clamp(0.0, 1.0) * base_h;
        let _ = write!(svg, "<path d=\"M {first_x:.1} {first_y:.1}");
        for pair in stroke.windows(2) {
            let p0x = pair[0].0.clamp(0.0, 1.0) * base_w;
            let p0y = pair[0].1.clamp(0.0, 1.0) * base_h;
            let p1x = pair[1].0.clamp(0.0, 1.0) * base_w;
            let p1y = pair[1].1.clamp(0.0, 1.0) * base_h;
            let center_x = f32::midpoint(p0x, p1x);
            let center_y = f32::midpoint(p0y, p1y);
            let _ = write!(svg, " Q {p0x:.1} {p0y:.1} {center_x:.1} {center_y:.1}");
        }
        if let Some(&(lx, ly)) = stroke.last() {
            let end_x = lx.clamp(0.0, 1.0) * base_w;
            let end_y = ly.clamp(0.0, 1.0) * base_h;
            let _ = write!(svg, " L {end_x:.1} {end_y:.1}");
        }
        let _ = writeln!(
            svg,
            "\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{width_px:.1}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
        );
    }
    svg.push_str("</svg>");
    render_svg_xml_rgba(&svg, 1200)
}

#[must_use]
pub fn remove_white_background_rgba(frame: &RgbaFrame, threshold: u8) -> RgbaFrame {
    let mut out = frame.pixels.as_ref().clone();
    let soft_lo = threshold.saturating_sub(36);
    let span = f32::from(threshold.saturating_sub(soft_lo).max(1));
    for px in out.as_chunks_mut::<4>().0 {
        if px[3] == 0 {
            continue;
        }
        let r = px[0];
        let g = px[1];
        let b = px[2];
        let luma = ((u16::from(r) * 77 + u16::from(g) * 150 + u16::from(b) * 29) >> 8) as u8;
        let chroma = r.max(g).max(b) - r.min(g).min(b);
        if chroma >= 36 || luma <= soft_lo {
            continue;
        }
        if luma >= threshold {
            px[3] = 0;
        } else {
            let keep = 1.0 - (f32::from(luma - soft_lo) / span);
            px[3] = (f32::from(px[3]) * keep).round().clamp(0.0, 255.0) as u8;
        }
    }
    RgbaFrame::new(frame.width, frame.height, out).unwrap_or_else(|_| frame.clone())
}

#[must_use]
pub fn crop_transparent_margins(frame: &RgbaFrame, padding: u32) -> RgbaFrame {
    let width = frame.width as usize;
    let height = frame.height as usize;
    let mut crop_left = width;
    let mut crop_top = height;
    let mut crop_right = 0usize;
    let mut crop_bottom = 0usize;
    for row in 0..height {
        let row_offset = row * width * 4;
        for col in 0..width {
            if frame.pixels[row_offset + col * 4 + 3] > 8 {
                crop_left = crop_left.min(col);
                crop_top = crop_top.min(row);
                crop_right = crop_right.max(col + 1);
                crop_bottom = crop_bottom.max(row + 1);
            }
        }
    }
    if crop_right <= crop_left || crop_bottom <= crop_top {
        return frame.clone();
    }
    let pad = padding as usize;
    let x0 = crop_left.saturating_sub(pad);
    let y0 = crop_top.saturating_sub(pad);
    let x1 = (crop_right + pad).min(width);
    let y1 = (crop_bottom + pad).min(height);
    let new_w = x1 - x0;
    let new_h = y1 - y0;
    let mut pixels = Vec::with_capacity(new_w * new_h * 4);
    for row in y0..y1 {
        let start = (row * width + x0) * 4;
        pixels.extend_from_slice(&frame.pixels[start..start + new_w * 4]);
    }
    RgbaFrame::new(new_w as u32, new_h as u32, pixels).unwrap_or_else(|_| frame.clone())
}

pub fn prepare_image_signature_rgba(
    path: &Path,
    remove_white_bg: bool,
) -> Result<RgbaFrame, DecodeError> {
    let base = decode_image_path(path)?.primary_frame().clone();
    let cleaned = if remove_white_bg {
        remove_white_background_rgba(&base, 232)
    } else {
        base
    };
    let cropped = crop_transparent_margins(&cleaned, 10);
    if cropped.width <= MAX_IMPORT_SIGNATURE_SIDE && cropped.height <= MAX_IMPORT_SIGNATURE_SIDE {
        return Ok(cropped);
    }
    let scale = (MAX_IMPORT_SIGNATURE_SIDE as f32 / cropped.width as f32)
        .min(MAX_IMPORT_SIGNATURE_SIDE as f32 / cropped.height as f32);
    let out_w = ((cropped.width as f32 * scale).round() as u32).max(1);
    let out_h = ((cropped.height as f32 * scale).round() as u32).max(1);
    let img = RgbaImage::from_raw(
        cropped.width,
        cropped.height,
        cropped.pixels.as_ref().clone(),
    )
    .ok_or_else(|| DecodeError::new("invalid signature RGBA buffer"))?;
    let resized = image::imageops::resize(&img, out_w, out_h, FilterType::Triangle);
    RgbaFrame::new(out_w, out_h, resized.into_raw())
}

pub fn save_signature_png(path: &Path, frame: &RgbaFrame) -> Result<(), DecodeError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(to_fs_path(parent))
            .map_err(|err| DecodeError::new(format!("signature dir create failed: {err}")))?;
    }
    let img = RgbaImage::from_raw(frame.width, frame.height, frame.pixels.as_ref().clone())
        .ok_or_else(|| DecodeError::new("invalid RGBA frame for PNG save"))?;
    img.save_with_format(to_fs_path(path), ImageFormat::Png)
        .map_err(|err| DecodeError::new(format!("signature PNG write failed: {err}")))
}

pub fn load_signature_png(path: &Path) -> Result<RgbaFrame, DecodeError> {
    let bytes = fs::read(to_fs_path(path))
        .map_err(|err| DecodeError::new(format!("signature PNG read failed: {err}")))?;
    let decoded = image::load_from_memory(&bytes)
        .map_err(|err| DecodeError::new(format!("signature PNG decode failed: {err}")))?
        .into_rgba8();
    let (width, height) = decoded.dimensions();
    RgbaFrame::new(width, height, decoded.into_raw())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use kadrj_platform::{StampFields, StampTemplate};
    use kadrj_resizer::VectorStampStyle;

    use super::{
        StampLabels, build_stamp_svg, build_vector_stamp_spec, crop_transparent_margins,
        generate_signature_id, load_signature_png, normalize_signature_color,
        remove_white_background_rgba, render_drawn_strokes_rgba, render_stamp_rgba,
        save_signature_png, wrap_detail_entries_px,
    };
    use crate::decode::RgbaFrame;

    #[test]
    fn renders_all_four_stamp_templates_with_transparency() {
        for &template in StampTemplate::ALL {
            let fields = StampFields {
                header: "КОПИЯ ВЕРНА".to_string(),
                owner: "Иванов Иван Иванович".to_string(),
                position: "Руководитель".to_string(),
                organization: "Организация № 1".to_string(),
                signed_date: "01.02.2026".to_string(),
                color_hex: "#0078D4".to_string(),
                template,
                ..StampFields::default()
            };
            let frame = render_stamp_rgba(&fields, StampLabels::RU, None).unwrap();
            assert!(frame.width >= 500);
            assert!(frame.height >= 170);
            // Outer corner stays transparent, border/content has opaque pixels.
            assert_eq!(frame.pixels[3], 0);
            assert!(frame.pixels.as_chunks::<4>().0.iter().any(|px| px[3] > 200));
        }
    }

    #[test]
    fn long_fields_wrap_and_grow_stamp_height_with_centered_facsimile() {
        let short_fields = StampFields {
            header: "КОПИЯ ВЕРНА".to_string(),
            owner: "Иванов И.И.".to_string(),
            template: StampTemplate::Combined,
            ..StampFields::default()
        };
        let long_fields = StampFields {
            header: "ДОКУМЕНТ ПОДПИСАН\nПРОСТОЙ ПОДПИСЬЮ".to_string(),
            owner: "Иванов Иван Иванович".to_string(),
            position: "Заместитель руководителя по административной работе".to_string(),
            organization: "Муниципальное учреждение дополнительного образования № 1".to_string(),
            signed_date: "01.02.2026".to_string(),
            note: "Приказ о назначении ответственного лица № 104-А".to_string(),
            template: StampTemplate::Combined,
            ..StampFields::default()
        };
        let short_frame = render_stamp_rgba(&short_fields, StampLabels::RU, None).unwrap();
        let sig = RgbaFrame::new(4, 4, [20u8, 60, 180, 255].repeat(16)).unwrap();
        let tall_frame = render_stamp_rgba(&long_fields, StampLabels::RU, Some(&sig)).unwrap();
        assert!(tall_frame.height > short_frame.height);
        // Center of the left facsimile slot contains composited blue signature pixels.
        let probe_x = (168usize).min(tall_frame.width as usize - 1);
        let probe_y = (tall_frame.height as usize) / 2;
        let idx = (probe_y * tall_frame.width as usize + probe_x) * 4;
        assert!(tall_frame.pixels[idx + 3] > 200);
    }

    #[test]
    fn renders_drawn_strokes_and_persists_png_roundtrip() {
        let strokes = vec![vec![(0.1, 0.7), (0.3, 0.2), (0.6, 0.8), (0.9, 0.3)]];
        let frame = render_drawn_strokes_rgba(&strokes, "#1B3A70", 8.0, 2.5).unwrap();
        assert!(frame.width > 50);
        assert!(frame.height > 20);
        assert!(frame.pixels.as_chunks::<4>().0.iter().any(|px| px[3] > 200));

        let id = generate_signature_id();
        let path = std::env::temp_dir().join(format!("{id}.png"));
        save_signature_png(&path, &frame).unwrap();
        let reloaded = load_signature_png(&path).unwrap();
        assert_eq!(
            (reloaded.width, reloaded.height),
            (frame.width, frame.height)
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn white_background_removal_and_margin_crop_isolate_ink() {
        let mut pixels = vec![255u8; 6 * 6 * 4];
        let ink_idx = (3 * 6 + 2) * 4;
        pixels[ink_idx] = 10;
        pixels[ink_idx + 1] = 80;
        pixels[ink_idx + 2] = 200;
        pixels[ink_idx + 3] = 255;
        let raw = RgbaFrame::new(6, 6, pixels).unwrap();

        let cleaned = remove_white_background_rgba(&raw, 232);
        assert_eq!(cleaned.pixels[3], 0);
        assert_eq!(cleaned.pixels[ink_idx + 3], 255);

        let cropped = crop_transparent_margins(&cleaned, 1);
        assert_eq!((cropped.width, cropped.height), (3, 3));
        assert_eq!(normalize_signature_color("0078d4"), "#0078D4");
        assert_eq!(normalize_signature_color("bad"), "#0078D4");
    }

    #[test]
    fn header_only_compact_and_classic_stamps_trim_empty_bottom_space() {
        for template in [StampTemplate::Compact, StampTemplate::Classic] {
            let header_only = StampFields {
                header: "КОПИЯ ВЕРНА".to_string(),
                template,
                ..StampFields::default()
            };
            let with_details = StampFields {
                owner: "Иванов Иван Иванович".to_string(),
                signed_date: "01.02.2026 12:00:00".to_string(),
                ..header_only.clone()
            };
            let tight = render_stamp_rgba(&header_only, StampLabels::RU, None).unwrap();
            let full = render_stamp_rgba(&with_details, StampLabels::RU, None).unwrap();
            assert!(tight.height < full.height);
            assert!(tight.height * 3 < tight.width);
        }
    }

    #[test]
    fn compact_packs_rows_trims_right_void_and_scales_font_height() {
        let base = StampFields {
            header: "ДОКУМЕНТ ПОДПИСАН\nЭЛЕКТРОННОЙ ПОДПИСЬЮ".to_string(),
            owner: "Иванов Иван Васильевич".to_string(),
            position: "Директор".to_string(),
            signed_date: "31.12.2026 23:11:10".to_string(),
            template: StampTemplate::Compact,
            ..StampFields::default()
        };
        let compact = render_stamp_rgba(&base, StampLabels::RU, None).unwrap();
        let classic = render_stamp_rgba(
            &StampFields {
                template: StampTemplate::Classic,
                ..base.clone()
            },
            StampLabels::RU,
            None,
        )
        .unwrap();
        assert!(compact.height < classic.height);

        let small_font = render_stamp_rgba(
            &StampFields {
                template: StampTemplate::WithBadge,
                font_scale_pct: 80,
                ..base.clone()
            },
            StampLabels::RU,
            None,
        )
        .unwrap();
        let large_font = render_stamp_rgba(
            &StampFields {
                template: StampTemplate::WithBadge,
                font_scale_pct: 150,
                ..base
            },
            StampLabels::RU,
            None,
        )
        .unwrap();
        assert!(large_font.height > small_font.height);
    }

    #[test]
    fn gost_template_uses_square_frame_without_rule_and_respects_visibility_flags() {
        let gost_fields = StampFields {
            header: "ДОКУМЕНТ ПОДПИСАН\nЭЛЕКТРОННОЙ ПОДПИСЬЮ".to_string(),
            certificate: "1a111aaa000000000011".to_string(),
            owner: "Николаев Николай Николаевич".to_string(),
            position: "Директор".to_string(),
            organization: "Организация № 1".to_string(),
            validity: "с 01.12.2023 по 01.12.2024".to_string(),
            signed_date: "01.06.2024 15:00".to_string(),
            template: StampTemplate::Gost,
            show_position: false,
            show_organization: false,
            ..StampFields::default()
        };
        let (gost_svg, _, _) = build_stamp_svg(&gost_fields, StampLabels::RU, false);
        assert!(gost_svg.contains("rx=\"0\""));
        assert!(!gost_svg.contains("<line "));
        assert!(gost_svg.contains("Сертификат:"));
        assert!(gost_svg.contains("Владелец:"));
        assert!(gost_svg.contains("Действителен:"));
        assert!(!gost_svg.contains("Директор"));
        assert!(!gost_svg.contains("Организация № 1"));

        let all_visible = StampFields {
            show_position: true,
            show_organization: true,
            ..gost_fields.clone()
        };
        let filtered_frame = render_stamp_rgba(&gost_fields, StampLabels::RU, None).unwrap();
        let full_frame = render_stamp_rgba(&all_visible, StampLabels::RU, None).unwrap();
        assert!(filtered_frame.height < full_frame.height);
    }

    #[test]
    fn pixel_wrapping_avoids_early_line_breaks_at_large_font_scale() {
        let entries = vec![
            (
                Some("Дата подписания:".to_string()),
                "01.02.2026 12:00:00".to_string(),
            ),
            (
                Some("Сертификат:".to_string()),
                "1a111aaa000000000011".to_string(),
            ),
        ];
        let rows = wrap_detail_entries_px(&entries, 816.0, 36.0);
        assert_eq!(rows.len(), 2);

        let long_entries = vec![(
            Some("Организация:".to_string()),
            "Муниципальное бюджетное общеобразовательное учреждение Средняя общеобразовательная школа № 1".to_string(),
        )];
        let wrapped = wrap_detail_entries_px(&long_entries, 700.0, 34.0);
        assert!(wrapped.len() >= 2);
        assert!(wrapped[0].text.contains("бюджетное"));
        assert!(wrapped[1].text.contains("общеобразовательное"));
    }

    #[test]
    fn builds_vector_stamp_spec_respecting_template_visibility_and_facsimile() {
        let fields = StampFields {
            header: "ДОКУМЕНТ ПОДПИСАН\nЭЛЕКТРОННОЙ ПОДПИСЬЮ".to_string(),
            certificate: "01ab".to_string(),
            owner: "Иванов И.И.".to_string(),
            position: "Директор".to_string(),
            color_hex: "#1B3A70".to_string(),
            template: StampTemplate::Combined,
            show_position: false,
            font_scale_pct: 120,
            ..StampFields::default()
        };
        let fac = RgbaFrame::new(2, 2, [0, 80, 200, 255].repeat(4)).unwrap();
        let spec = build_vector_stamp_spec(&fields, StampLabels::RU, Some(&fac));
        assert_eq!(spec.style, VectorStampStyle::Combined);
        assert_eq!(spec.header_lines.len(), 2);
        assert_eq!(spec.entries.len(), 2);
        assert_eq!(spec.color_rgb, [0x1B, 0x3A, 0x70]);
        assert!((spec.font_scale - 1.2).abs() < 1e-4);
        assert!(spec.facsimile.is_some());
    }
}
