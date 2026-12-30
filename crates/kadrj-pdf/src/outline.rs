//! PDF document outline (bookmarks) extraction with depth and cycle guards.

use pdfium_render::prelude::{PdfBookmark, PdfDocument};

pub const MAX_OUTLINE_ITEMS: usize = 4096;
pub const MAX_OUTLINE_DEPTH: u8 = 16;
const MAX_OUTLINE_STEPS: usize = 16_384;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfOutlineItem {
    pub title: String,
    pub page_index: Option<usize>,
    pub depth: u8,
}

#[must_use]
pub fn sanitize_outline_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_whitespace() || ch.is_control() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

#[must_use]
pub fn has_navigable_outline(items: &[PdfOutlineItem]) -> bool {
    items.iter().any(|item| item.page_index.is_some())
}

fn resolve_bookmark_page(bookmark: &PdfBookmark<'_>, page_count: usize) -> Option<usize> {
    let page_idx = if let Some(dest) = bookmark.destination() {
        dest.page_index().ok()?
    } else {
        let action = bookmark.action()?;
        let local = action.as_local_destination_action()?;
        let dest = local.destination().ok()?;
        dest.page_index().ok()?
    };
    let idx = usize::from(page_idx);
    (idx < page_count).then_some(idx)
}

fn walk_siblings(
    first: Option<PdfBookmark<'_>>,
    depth: u8,
    page_count: usize,
    steps: &mut usize,
    out: &mut Vec<PdfOutlineItem>,
) {
    let mut current = first;
    while let Some(bookmark) = current {
        if out.len() >= MAX_OUTLINE_ITEMS || *steps >= MAX_OUTLINE_STEPS {
            break;
        }
        *steps += 1;

        let title = bookmark
            .title()
            .map_or_else(String::new, |raw| sanitize_outline_title(&raw));
        let page_index = resolve_bookmark_page(&bookmark, page_count);
        let next_depth = if title.is_empty() {
            depth
        } else {
            out.push(PdfOutlineItem {
                title,
                page_index,
                depth,
            });
            depth.saturating_add(1)
        };

        if next_depth <= MAX_OUTLINE_DEPTH {
            walk_siblings(bookmark.first_child(), next_depth, page_count, steps, out);
        }
        current = bookmark.next_sibling();
    }
}

#[must_use]
pub fn collect_document_outline(document: &PdfDocument<'_>) -> Vec<PdfOutlineItem> {
    let page_count = usize::from(document.pages().len());
    if page_count == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut steps = 0usize;
    walk_siblings(
        document.bookmarks().root(),
        0,
        page_count,
        &mut steps,
        &mut out,
    );
    out
}

#[cfg(test)]
mod tests {
    use super::{PdfOutlineItem, has_navigable_outline, sanitize_outline_title};

    #[test]
    fn sanitize_outline_title_collapses_whitespace_and_control_chars() {
        assert_eq!(
            sanitize_outline_title("  Chapter 1\r\n\tIntro  "),
            "Chapter 1 Intro"
        );
        assert_eq!(sanitize_outline_title(" \r\n\t "), "");
        assert_eq!(sanitize_outline_title("Глава 2 — Итоги"), "Глава 2 — Итоги");
    }

    #[test]
    fn has_navigable_outline_requires_at_least_one_target_page() {
        assert!(!has_navigable_outline(&[]));
        let heading_only = vec![PdfOutlineItem {
            title: "Part I".to_string(),
            page_index: None,
            depth: 0,
        }];
        assert!(!has_navigable_outline(&heading_only));
        let with_target = vec![
            heading_only[0].clone(),
            PdfOutlineItem {
                title: "Chapter 1".to_string(),
                page_index: Some(0),
                depth: 1,
            },
        ];
        assert!(has_navigable_outline(&with_target));
    }
}
