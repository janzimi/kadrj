//! Virtual page layout for all 4 PDF viewing modes (`Single`, `Continuous`, `Spread`,
//! `ContinuousSpread`) with visible-window culling and scroll-to-active-page tracking.

use kadrj_platform::PdfViewMode;

use crate::document::PdfPageMetric;

pub const DEFAULT_PAGE_GAP: f32 = 20.0;
pub const DEFAULT_SPREAD_GAP: f32 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfLayoutPage {
    pub page_index: usize,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PdfLayoutRow {
    pub row_index: usize,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub pages: Vec<PdfLayoutPage>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PdfDocumentLayout {
    pub mode: PdfViewMode,
    pub total_width: f32,
    pub total_height: f32,
    pub rows: Vec<PdfLayoutRow>,
}

#[must_use]
pub fn spread_groups(page_count: usize, cover_separate: bool) -> Vec<Vec<usize>> {
    if page_count == 0 {
        return Vec::new();
    }
    let mut groups = Vec::with_capacity(page_count.div_ceil(2) + usize::from(cover_separate));
    let mut idx = 0usize;
    if cover_separate {
        groups.push(vec![0]);
        idx = 1;
    }
    while idx < page_count {
        if idx + 1 < page_count {
            groups.push(vec![idx, idx + 1]);
        } else {
            groups.push(vec![idx]);
        }
        idx += 2;
    }
    groups
}

#[must_use]
pub fn spread_step_target(
    page_count: usize,
    current_page: usize,
    delta: isize,
    cover_separate: bool,
) -> Option<usize> {
    if page_count == 0 || delta == 0 {
        return None;
    }
    let groups = spread_groups(page_count, cover_separate);
    let clamped = current_page.min(page_count - 1);
    let cur_group = groups
        .iter()
        .position(|group| group.contains(&clamped))
        .unwrap_or(0);

    let next_group = isize::try_from(cur_group).ok()?.checked_add(delta)?;
    if next_group < 0 || next_group >= isize::try_from(groups.len()).ok()? {
        return None;
    }
    let target_idx = usize::try_from(next_group).ok()?;
    groups.get(target_idx)?.first().copied()
}

fn build_row_groups(
    page_count: usize,
    mode: PdfViewMode,
    current_page: usize,
    cover_separate: bool,
) -> Vec<Vec<usize>> {
    if page_count == 0 {
        return Vec::new();
    }
    let clamped = current_page.min(page_count - 1);
    match mode {
        PdfViewMode::Single => vec![vec![clamped]],
        PdfViewMode::Continuous => (0..page_count).map(|idx| vec![idx]).collect(),
        PdfViewMode::Spread => {
            let groups = spread_groups(page_count, cover_separate);
            let active = groups
                .into_iter()
                .find(|group| group.contains(&clamped))
                .unwrap_or_else(|| vec![clamped]);
            vec![active]
        }
        PdfViewMode::ContinuousSpread => spread_groups(page_count, cover_separate),
    }
}

struct SizedPage {
    page_index: usize,
    width: f32,
    height: f32,
}

struct SizedRow {
    width: f32,
    height: f32,
    pages: Vec<SizedPage>,
}

#[must_use]
pub fn build_layout(
    pages: &[PdfPageMetric],
    mode: PdfViewMode,
    current_page: usize,
    zoom: f32,
    cover_separate: bool,
    page_gap: f32,
    spread_gap: f32,
) -> PdfDocumentLayout {
    let groups = build_row_groups(pages.len(), mode, current_page, cover_separate);
    let gap_v = page_gap.max(0.0);
    let gap_h = spread_gap.max(0.0);

    let mut raw_rows = Vec::with_capacity(groups.len());
    let mut max_row_width = 0.0_f32;

    for group in groups {
        let mut row_w = 0.0_f32;
        let mut row_h = 0.0_f32;
        let mut sized = Vec::with_capacity(group.len());

        for (pos, page_idx) in group.into_iter().enumerate() {
            let Some(&metric) = pages.get(page_idx) else {
                continue;
            };
            let (width, height) = metric.logical_size_at_zoom(zoom);
            if pos > 0 {
                row_w += gap_h;
            }
            row_w += width;
            row_h = row_h.max(height);
            sized.push(SizedPage {
                page_index: page_idx,
                width,
                height,
            });
        }

        max_row_width = max_row_width.max(row_w);
        raw_rows.push(SizedRow {
            width: row_w,
            height: row_h,
            pages: sized,
        });
    }

    let mut rows = Vec::with_capacity(raw_rows.len());
    let mut cursor_top = 0.0_f32;

    for (row_index, raw_row) in raw_rows.into_iter().enumerate() {
        if row_index > 0 {
            cursor_top += gap_v;
        }
        let mut cursor_left = (max_row_width - raw_row.width) * 0.5;
        let mut row_pages = Vec::with_capacity(raw_row.pages.len());

        for (pos, page) in raw_row.pages.into_iter().enumerate() {
            if pos > 0 {
                cursor_left += gap_h;
            }
            let page_top = cursor_top + (raw_row.height - page.height) * 0.5;
            row_pages.push(PdfLayoutPage {
                page_index: page.page_index,
                left: cursor_left,
                top: page_top,
                width: page.width,
                height: page.height,
            });
            cursor_left += page.width;
        }

        rows.push(PdfLayoutRow {
            row_index,
            top: cursor_top,
            width: raw_row.width,
            height: raw_row.height,
            pages: row_pages,
        });
        cursor_top += raw_row.height;
    }

    PdfDocumentLayout {
        mode,
        total_width: max_row_width,
        total_height: cursor_top,
        rows,
    }
}

impl PdfDocumentLayout {
    #[must_use]
    pub fn visible_pages(
        &self,
        scroll_top: f32,
        viewport_height: f32,
        overscan_px: f32,
    ) -> Vec<usize> {
        let min_top = scroll_top - overscan_px.max(0.0);
        let max_bottom = scroll_top + viewport_height.max(1.0) + overscan_px.max(0.0);

        let mut visible = Vec::new();
        for row in &self.rows {
            let row_bottom = row.top + row.height;
            if row_bottom >= min_top && row.top <= max_bottom {
                for page in &row.pages {
                    visible.push(page.page_index);
                }
            }
        }
        visible
    }

    #[must_use]
    pub fn active_page_at_scroll(&self, scroll_top: f32, viewport_height: f32) -> Option<usize> {
        let probe_y = scroll_top + viewport_height.max(1.0) * 0.35;
        for row in &self.rows {
            if row.top <= probe_y && row.top + row.height >= probe_y {
                return row.pages.first().map(|page| page.page_index);
            }
        }
        self.rows
            .iter()
            .min_by(|a, b| {
                let da = ((a.top + a.height * 0.5) - probe_y).abs();
                let db = ((b.top + b.height * 0.5) - probe_y).abs();
                da.total_cmp(&db)
            })
            .and_then(|row| row.pages.first().map(|page| page.page_index))
    }

    #[must_use]
    pub fn scroll_top_for_page(&self, page_index: usize) -> Option<f32> {
        self.rows
            .iter()
            .find(|row| row.pages.iter().any(|page| page.page_index == page_index))
            .map(|row| row.top)
    }
}

#[cfg(test)]
mod tests {
    use kadrj_platform::PdfViewMode;

    use crate::document::PdfPageMetric;

    use super::{
        DEFAULT_PAGE_GAP, DEFAULT_SPREAD_GAP, build_layout, spread_groups, spread_step_target,
    };

    fn sample_pages(count: usize) -> Vec<PdfPageMetric> {
        (0..count)
            .map(|idx| PdfPageMetric::sanitized(idx, 600.0, 800.0))
            .collect()
    }

    #[test]
    fn spread_groups_and_step_target_handle_separate_cover() {
        assert_eq!(
            spread_groups(5, true),
            vec![vec![0], vec![1, 2], vec![3, 4]]
        );
        assert_eq!(
            spread_groups(5, false),
            vec![vec![0, 1], vec![2, 3], vec![4]]
        );

        assert_eq!(spread_step_target(5, 0, 1, true), Some(1));
        assert_eq!(spread_step_target(5, 1, 1, true), Some(3));
        assert_eq!(spread_step_target(5, 3, 1, true), None);
        assert_eq!(spread_step_target(5, 2, -1, true), Some(0));
    }

    #[test]
    fn continuous_layout_culls_visible_pages_and_tracks_active_page() {
        let pages = sample_pages(5);
        let layout = build_layout(
            &pages,
            PdfViewMode::Continuous,
            0,
            1.0,
            true,
            DEFAULT_PAGE_GAP,
            DEFAULT_SPREAD_GAP,
        );
        assert_eq!(layout.rows.len(), 5);
        assert!(layout.total_height > 5000.0);

        let page2_top = layout.scroll_top_for_page(2).unwrap();
        assert_eq!(layout.active_page_at_scroll(page2_top, 700.0), Some(2));

        let visible = layout.visible_pages(page2_top, 700.0, 50.0);
        assert!(visible.contains(&2));
        assert!(!visible.contains(&0));
        assert!(!visible.contains(&4));
    }

    #[test]
    fn spread_layout_centers_single_cover_and_pairs_inner_pages() {
        let pages = sample_pages(4);
        let layout = build_layout(
            &pages,
            PdfViewMode::ContinuousSpread,
            0,
            0.5,
            true,
            DEFAULT_PAGE_GAP,
            DEFAULT_SPREAD_GAP,
        );
        assert_eq!(layout.rows.len(), 3);
        assert_eq!(layout.rows[0].pages.len(), 1);
        assert_eq!(layout.rows[1].pages.len(), 2);
        assert!(layout.rows[0].pages[0].left > 0.0);
        assert!(layout.rows[1].pages[0].left.abs() < 1e-4);
    }
}
