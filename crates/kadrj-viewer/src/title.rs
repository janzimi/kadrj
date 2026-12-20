//! Hybrid window title and header tech-info template formatter with token checkboxes.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TitleToken {
    Filename,
    Counter,
    Index,
    Total,
    Resolution,
    Aspect,
    Size,
    Zoom,
    Page,
    Folder,
    Format,
}

impl TitleToken {
    pub const ALL: &[Self] = &[
        Self::Filename,
        Self::Counter,
        Self::Index,
        Self::Total,
        Self::Resolution,
        Self::Aspect,
        Self::Size,
        Self::Zoom,
        Self::Page,
        Self::Folder,
        Self::Format,
    ];

    #[must_use]
    pub const fn placeholder(self) -> &'static str {
        match self {
            Self::Filename => "{filename}",
            Self::Counter => "{counter}",
            Self::Index => "{index}",
            Self::Total => "{total}",
            Self::Resolution => "{resolution}",
            Self::Aspect => "{aspect}",
            Self::Size => "{size}",
            Self::Zoom => "{zoom}",
            Self::Page => "{page}",
            Self::Folder => "{folder}",
            Self::Format => "{format}",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeUnits {
    pub bytes: &'static str,
    pub kib: &'static str,
    pub mib: &'static str,
    pub gib: &'static str,
}

impl SizeUnits {
    pub const EN: Self = Self {
        bytes: "B",
        kib: "KB",
        mib: "MB",
        gib: "GB",
    };

    pub const RU: Self = Self {
        bytes: "Б",
        kib: "КБ",
        mib: "МБ",
        gib: "ГБ",
    };
}

#[derive(Debug, Clone, Default)]
pub struct TitleContext {
    pub filename: String,
    pub index: Option<usize>,
    pub total: Option<usize>,
    pub dimensions: Option<(u32, u32)>,
    pub size_bytes: Option<u64>,
    pub zoom_percent: Option<u32>,
    pub page: Option<(usize, usize)>,
    pub folder_name: Option<String>,
    pub format_label: Option<String>,
}

const fn gcd_u32(mut first: u32, mut second: u32) -> u32 {
    while second != 0 {
        let rem = first % second;
        first = second;
        second = rem;
    }
    first
}

#[must_use]
pub fn format_aspect_ratio(width: u32, height: u32) -> String {
    if width == 0 || height == 0 {
        return String::new();
    }
    let divisor = gcd_u32(width, height).max(1);
    let rw = width / divisor;
    let rh = height / divisor;
    if rw <= 32 && rh <= 32 {
        format!("{rw}:{rh}")
    } else if width >= height {
        format!("{:.2}:1", f64::from(width) / f64::from(height))
    } else {
        format!("1:{:.2}", f64::from(height) / f64::from(width))
    }
}

#[must_use]
pub fn format_file_size(bytes: u64, units: SizeUnits) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

    if bytes < 1024 {
        format!("{bytes} {}", units.bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.0} {}", bytes as f64 / KIB, units.kib)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} {}", bytes as f64 / MIB, units.mib)
    } else {
        format!("{:.2} {}", bytes as f64 / GIB, units.gib)
    }
}

fn resolve_token(token: TitleToken, ctx: &TitleContext, units: SizeUnits) -> String {
    match token {
        TitleToken::Filename => ctx.filename.clone(),
        TitleToken::Counter => match (ctx.index, ctx.total) {
            (Some(idx), Some(total)) if total > 0 => format!("{} / {total}", idx + 1),
            _ => String::new(),
        },
        TitleToken::Index => ctx
            .index
            .map_or_else(String::new, |idx| (idx + 1).to_string()),
        TitleToken::Total => ctx
            .total
            .filter(|total| *total > 0)
            .map_or_else(String::new, |total| total.to_string()),
        TitleToken::Resolution => ctx
            .dimensions
            .filter(|(w, h)| *w > 0 && *h > 0)
            .map_or_else(String::new, |(w, h)| format!("{w} × {h}")),
        TitleToken::Aspect => ctx
            .dimensions
            .map_or_else(String::new, |(w, h)| format_aspect_ratio(w, h)),
        TitleToken::Size => ctx
            .size_bytes
            .map_or_else(String::new, |bytes| format_file_size(bytes, units)),
        TitleToken::Zoom => ctx
            .zoom_percent
            .map_or_else(String::new, |pct| format!("{pct}%")),
        TitleToken::Page => match ctx.page {
            Some((page, total)) if total > 1 => format!("{} / {total}", page + 1),
            _ => String::new(),
        },
        TitleToken::Folder => ctx.folder_name.clone().unwrap_or_default(),
        TitleToken::Format => ctx.format_label.clone().unwrap_or_default(),
    }
}

fn is_separator_token(part: &str) -> bool {
    matches!(part, "·" | "|" | "-" | "—" | "–")
}

fn cleanup_separators(raw: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for piece in raw.split_whitespace() {
        if is_separator_token(piece) {
            if parts.last().is_none_or(|prev| is_separator_token(prev)) {
                continue;
            }
            parts.push(piece);
        } else {
            parts.push(piece);
        }
    }
    while parts.last().is_some_and(|last| is_separator_token(last)) {
        parts.pop();
    }
    parts.join(" ")
}

#[must_use]
pub fn format_title(template: &str, ctx: &TitleContext, units: SizeUnits) -> String {
    let mut out = template.to_string();
    for &token in TitleToken::ALL {
        let placeholder = token.placeholder();
        if out.contains(placeholder) {
            let value = resolve_token(token, ctx, units);
            out = out.replace(placeholder, &value);
        }
    }
    cleanup_separators(&out)
}

#[must_use]
pub fn has_token(template: &str, token: TitleToken) -> bool {
    template.contains(token.placeholder())
}

#[must_use]
pub fn toggle_token(template: &str, token: TitleToken, enabled: bool) -> String {
    let placeholder = token.placeholder();
    if enabled {
        if template.contains(placeholder) {
            return cleanup_separators(template);
        }
        let cleaned = cleanup_separators(template);
        if cleaned.is_empty() {
            placeholder.to_string()
        } else {
            format!("{cleaned} · {placeholder}")
        }
    } else {
        let removed = template.replace(placeholder, "");
        cleanup_separators(&removed)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SizeUnits, TitleContext, TitleToken, format_aspect_ratio, format_file_size, format_title,
        has_token, toggle_token,
    };

    #[test]
    fn format_title_substitutes_tokens_and_cleans_dangling_separators() {
        let ctx = TitleContext {
            filename: "ozero_zakat.jpg".to_string(),
            index: Some(2),
            total: Some(15),
            dimensions: Some((3840, 2160)),
            size_bytes: Some(1_572_864),
            zoom_percent: Some(67),
            page: Some((0, 1)),
            folder_name: Some("Trip".to_string()),
            format_label: Some("JPG".to_string()),
        };

        let header = format_title(
            "{resolution} · {page} · {size} · {zoom}",
            &ctx,
            SizeUnits::RU,
        );
        assert_eq!(header, "3840 × 2160 · 1.5 МБ · 67%");

        let full = format_title(
            "{filename} — {counter} · {aspect} · {format}",
            &ctx,
            SizeUnits::EN,
        );
        assert_eq!(full, "ozero_zakat.jpg — 3 / 15 · 16:9 · JPG");
    }

    #[test]
    fn toggle_token_adds_and_removes_placeholders_cleanly() {
        let base = "{resolution} · {size}";
        assert!(has_token(base, TitleToken::Resolution));
        assert!(!has_token(base, TitleToken::Zoom));

        let added = toggle_token(base, TitleToken::Zoom, true);
        assert_eq!(added, "{resolution} · {size} · {zoom}");

        let removed = toggle_token(&added, TitleToken::Size, false);
        assert_eq!(removed, "{resolution} · {zoom}");
    }

    #[test]
    fn format_aspect_ratio_and_file_size_cover_common_cases() {
        assert_eq!(format_aspect_ratio(1920, 1080), "16:9");
        assert_eq!(format_aspect_ratio(1024, 1024), "1:1");
        assert_eq!(format_aspect_ratio(1366, 768), "1.78:1");

        assert_eq!(format_file_size(512, SizeUnits::EN), "512 B");
        assert_eq!(format_file_size(204_800, SizeUnits::EN), "200 KB");
        assert_eq!(format_file_size(2_621_440, SizeUnits::RU), "2.5 МБ");
    }
}
