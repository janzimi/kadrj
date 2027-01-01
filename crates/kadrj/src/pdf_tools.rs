//! PDF text-layer cache, text selection, and document search controller for `KadrjApp`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Id, button, container, opaque, operation, row, text, text_input};
use iced::{Background, Border, Color, Element, Length, Padding, Size, Task};
use kadrj_pdf::{PdfPageTextLayer, PdfSearchMatch};
use kadrj_platform::{NotificationCategory, PdfTextSelectMode, copy_text};
use kadrj_ui::{IconName, ToastTone, TooltipPosition, UiTheme, icon, ui_tooltip};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::notifications::ToastNotice;
use crate::overlays::{PanelShadowKind, ui_panel_shadow};
use crate::viewer_canvas::{PDF_VIEWPORT_PADDING, pdf_layout_origin};

const MAX_TEXT_CACHE_PAGE_DISTANCE: usize = 20;

#[must_use]
pub(crate) fn pdf_search_input_id() -> Id {
    Id::new("kadrj_pdf_search_input")
}

#[derive(Debug, Default)]
pub(crate) struct PdfSearchState {
    pub(crate) open: bool,
    pub(crate) query: String,
    pub(crate) case_sensitive: bool,
    pub(crate) searching: bool,
    pub(crate) active_seq: u64,
    pub(crate) matches: Vec<PdfSearchMatch>,
    pub(crate) current_match: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PdfTextSelection {
    pub(crate) page_index: usize,
    pub(crate) anchor_char: usize,
    pub(crate) focus_char: usize,
}

impl PdfTextSelection {
    #[must_use]
    pub(crate) const fn ordered_range(self) -> (usize, usize) {
        if self.anchor_char <= self.focus_char {
            (self.anchor_char, self.focus_char)
        } else {
            (self.focus_char, self.anchor_char)
        }
    }
}

#[derive(Default)]
pub(crate) struct PdfToolsState {
    pub(crate) text_layers: HashMap<usize, Arc<PdfPageTextLayer>>,
    last_text_request: Vec<usize>,
    pub(crate) text_tool_active: bool,
    pending_no_layer_notice: bool,
    selection_anchor: Option<(usize, usize)>,
    pub(crate) selection: Option<PdfTextSelection>,
    pub(crate) search: PdfSearchState,
}

impl PdfToolsState {
    pub(crate) fn clear_all(&mut self) {
        self.text_layers.clear();
        self.last_text_request.clear();
        self.text_tool_active = false;
        self.pending_no_layer_notice = false;
        self.selection_anchor = None;
        self.selection = None;
        self.search = PdfSearchState::default();
    }

    pub(crate) fn reset_text_request(&mut self) {
        self.last_text_request.clear();
    }

    pub(crate) fn invalidate_page(&mut self, page_index: usize) {
        self.text_layers.remove(&page_index);
        self.last_text_request.clear();
        if self
            .selection
            .is_some_and(|sel| sel.page_index == page_index)
        {
            self.selection = None;
        }
        if self
            .selection_anchor
            .is_some_and(|(page, _)| page == page_index)
        {
            self.selection_anchor = None;
        }
    }

    pub(crate) fn clear_selection(&mut self) {
        self.selection = None;
        self.selection_anchor = None;
    }

    #[must_use]
    pub(crate) fn selection_range(&self) -> Option<(usize, usize, usize)> {
        let sel = self.selection?;
        let (start, end) = sel.ordered_range();
        Some((sel.page_index, start, end))
    }

    #[must_use]
    pub(crate) fn selected_text(&self) -> Option<String> {
        let sel = self.selection?;
        let layer = self.text_layers.get(&sel.page_index)?;
        let (start, end) = sel.ordered_range();
        let extracted = layer.extract_text(start, end);
        (!extracted.is_empty()).then_some(extracted)
    }

    pub(crate) fn store_layer(&mut self, page_index: usize, layer: Arc<PdfPageTextLayer>) {
        self.text_layers.insert(page_index, layer);
        self.last_text_request.retain(|&idx| idx != page_index);
    }

    pub(crate) fn retain_pages(&mut self, keep: &HashSet<usize>, current_page: usize) {
        self.text_layers.retain(|idx, _| {
            keep.contains(idx) || idx.abs_diff(current_page) <= MAX_TEXT_CACHE_PAGE_DISTANCE
        });
    }

    pub(crate) fn collect_missing_pages(
        &mut self,
        visible: &[usize],
        mut try_cached: impl FnMut(usize) -> Option<Arc<PdfPageTextLayer>>,
    ) -> Option<Vec<usize>> {
        let mut missing = Vec::new();
        for &page_index in visible {
            if self.text_layers.contains_key(&page_index) {
                continue;
            }
            if let Some(cached) = try_cached(page_index) {
                self.text_layers.insert(page_index, cached);
            } else if !missing.contains(&page_index) {
                missing.push(page_index);
            }
        }
        if missing.is_empty() {
            self.last_text_request.clear();
            return None;
        }
        if missing == self.last_text_request {
            return None;
        }
        self.last_text_request.clone_from(&missing);
        Some(missing)
    }
}

impl KadrjApp {
    pub(crate) fn should_prefetch_pdf_text(&self) -> bool {
        self.config.viewer.pdf_text_select_mode == PdfTextSelectMode::AutoOnHover
            || self.pdf_tools.text_tool_active
    }

    pub(crate) fn is_pdf_text_select_interactive(&self) -> bool {
        if self.is_compress_panel_open()
            || self.is_pdf_sign_open()
            || self.frame_state.stale_visual.is_some()
        {
            return false;
        }
        match self.config.viewer.pdf_text_select_mode {
            PdfTextSelectMode::AutoOnHover => !self.fullscreen || self.pdf_tools.text_tool_active,
            PdfTextSelectMode::ToggleTool => self.pdf_tools.text_tool_active,
        }
    }

    pub(crate) fn is_pdf_text_select_strict_only(&self) -> bool {
        !self.pdf_tools.text_tool_active
    }

    pub(crate) fn has_pdf_text_selection(&self) -> bool {
        self.pdf_tools.selected_text().is_some()
    }

    pub(crate) fn sync_pdf_visible_text_layers(&mut self) {
        if !self.should_prefetch_pdf_text() {
            return;
        }
        let Some(layout) = &self.pdf_layout else {
            return;
        };
        let rotating_page = self.rotate.pdf_preview.as_ref().map(|p| p.page_index);
        let visible: Vec<usize> = layout
            .visible_pages(self.pdf_scroll_y, self.viewport_size.height as f32, 0.0)
            .into_iter()
            .filter(|&idx| Some(idx) != rotating_page)
            .collect();
        let cache = &self.pdf_cache;
        if let Some(missing) = self
            .pdf_tools
            .collect_missing_pages(&visible, |idx| cache.get_cached_text(idx))
        {
            self.pdf_cache
                .request_text_pages(self.pdf_generation, &missing);
        }
    }

    pub(crate) fn handle_pdf_text_ready(
        &mut self,
        page_index: usize,
        layer: Arc<PdfPageTextLayer>,
    ) {
        if self
            .rotate
            .pdf_preview
            .as_ref()
            .is_some_and(|preview| preview.page_index == page_index)
        {
            return;
        }
        let no_text = !layer.has_text();
        self.pdf_tools.store_layer(page_index, layer);
        if self.pdf_tools.pending_no_layer_notice && page_index == self.current_page {
            self.pdf_tools.pending_no_layer_notice = false;
            if no_text {
                self.pdf_tools.text_tool_active = false;
                self.pdf_tools.clear_selection();
                self.notify_toast(ToastNotice::new(
                    NotificationCategory::Interface,
                    ToastTone::Info,
                    t!("pdf.text_no_layer"),
                ));
            }
        }
    }

    pub(crate) fn toggle_pdf_text_select_tool(&mut self) {
        if !self.is_pdf_active() {
            return;
        }
        if self.pdf_tools.text_tool_active {
            self.pdf_tools.text_tool_active = false;
            self.pdf_tools.pending_no_layer_notice = false;
            self.pdf_tools.clear_selection();
            self.show_osd(t!("pdf.text_select_off"));
            return;
        }
        if let Some(layer) = self.pdf_tools.text_layers.get(&self.current_page)
            && !layer.has_text()
        {
            self.notify_toast(ToastNotice::new(
                NotificationCategory::Interface,
                ToastTone::Info,
                t!("pdf.text_no_layer"),
            ));
            return;
        }
        self.pdf_tools.text_tool_active = true;
        self.pdf_tools.pending_no_layer_notice =
            !self.pdf_tools.text_layers.contains_key(&self.current_page);
        self.show_osd(t!("pdf.text_select_on"));
        self.sync_pdf_visible_text_layers();
    }

    pub(crate) fn handle_pdf_text_select_start(
        &mut self,
        page_index: usize,
        char_index: usize,
        clicks: u8,
    ) {
        let Some(layer) = self.pdf_tools.text_layers.get(&page_index) else {
            self.pdf_tools.clear_selection();
            return;
        };
        match clicks {
            2 => {
                self.pdf_tools.selection_anchor = None;
                self.pdf_tools.selection =
                    layer
                        .word_range_at(char_index)
                        .map(|(start, end)| PdfTextSelection {
                            page_index,
                            anchor_char: start,
                            focus_char: end,
                        });
            }
            3 => {
                self.pdf_tools.selection_anchor = None;
                self.pdf_tools.selection =
                    layer
                        .line_range_at(char_index)
                        .map(|(start, end)| PdfTextSelection {
                            page_index,
                            anchor_char: start,
                            focus_char: end,
                        });
            }
            _ => {
                self.pdf_tools.selection_anchor = Some((page_index, char_index));
                self.pdf_tools.selection = None;
            }
        }
    }

    pub(crate) fn handle_pdf_text_select_update(&mut self, page_index: usize, char_index: usize) {
        if let Some((anchor_page, anchor_char)) = self.pdf_tools.selection_anchor
            && anchor_page == page_index
        {
            self.pdf_tools.selection = Some(PdfTextSelection {
                page_index,
                anchor_char,
                focus_char: char_index,
            });
        }
    }

    pub(crate) fn handle_pdf_text_select_end(&mut self) {
        self.pdf_tools.selection_anchor = None;
    }

    pub(crate) fn copy_selected_pdf_text(&mut self) {
        let Some(selected) = self.pdf_tools.selected_text() else {
            return;
        };
        if copy_text(&selected).is_ok() {
            self.notify_toast(ToastNotice::new(
                NotificationCategory::Clipboard,
                ToastTone::Success,
                t!("msg.copied_text"),
            ));
        }
    }

    pub(crate) fn try_update_pdf_search_message(
        &mut self,
        slot: &mut Option<Message>,
    ) -> Option<Task<Message>> {
        let task = match slot.take()? {
            Message::PdfSearchQueryChanged(query) => {
                self.handle_pdf_search_query_changed(query);
                Task::none()
            }
            Message::PdfSearchSubmit => {
                let delta = if self.held_modifiers.shift { -1 } else { 1 };
                self.step_pdf_search_match(delta)
            }
            Message::PdfSearchNext => self.step_pdf_search_match(1),
            Message::PdfSearchPrev => self.step_pdf_search_match(-1),
            Message::PdfSearchToggleCase => {
                self.handle_pdf_search_toggle_case();
                Task::none()
            }
            Message::PdfSearchClose => {
                self.close_pdf_search();
                Task::none()
            }
            other => {
                *slot = Some(other);
                return None;
            }
        };
        Some(task)
    }

    pub(crate) fn open_pdf_search(&mut self) -> Task<Message> {
        if !self.is_pdf_active() {
            return Task::none();
        }
        self.close_all_menus_and_popovers();
        self.pdf_tools.search.open = true;
        if !self.pdf_tools.search.query.trim().is_empty()
            && self.pdf_tools.search.matches.is_empty()
            && !self.pdf_tools.search.searching
        {
            self.start_pdf_search();
        }
        operation::focus(pdf_search_input_id())
    }

    pub(crate) fn close_pdf_search(&mut self) {
        self.pdf_tools.search.open = false;
        self.pdf_tools.search.searching = false;
        self.pdf_tools.search.matches.clear();
        self.pdf_tools.search.current_match = None;
        self.pdf_cache.cancel_search();
    }

    pub(crate) fn toggle_pdf_search(&mut self) -> Task<Message> {
        if self.pdf_tools.search.open {
            self.close_pdf_search();
            Task::none()
        } else {
            self.open_pdf_search()
        }
    }

    fn start_pdf_search(&mut self) {
        let query = self.pdf_tools.search.query.clone();
        if query.trim().is_empty() {
            self.pdf_tools.search.searching = false;
            self.pdf_tools.search.matches.clear();
            self.pdf_tools.search.current_match = None;
            self.pdf_cache.cancel_search();
            return;
        }
        if let Some(seq) = self.pdf_cache.request_search(
            self.pdf_generation,
            query,
            self.pdf_tools.search.case_sensitive,
        ) {
            self.pdf_tools.search.active_seq = seq;
            self.pdf_tools.search.searching = true;
        }
    }

    pub(crate) fn handle_pdf_search_query_changed(&mut self, query: String) {
        self.pdf_tools.search.query = query;
        self.start_pdf_search();
    }

    pub(crate) fn handle_pdf_search_toggle_case(&mut self) {
        self.pdf_tools.search.case_sensitive = !self.pdf_tools.search.case_sensitive;
        self.start_pdf_search();
    }

    pub(crate) fn handle_pdf_search_finished(
        &mut self,
        seq: u64,
        matches: Vec<PdfSearchMatch>,
    ) -> Task<Message> {
        if !self.pdf_tools.search.open || self.pdf_tools.search.active_seq != seq {
            return Task::none();
        }
        self.pdf_tools.search.searching = false;
        self.pdf_tools.search.matches = matches;
        if self.pdf_tools.search.matches.is_empty() {
            self.pdf_tools.search.current_match = None;
            return Task::none();
        }
        let first_idx = self
            .pdf_tools
            .search
            .matches
            .iter()
            .position(|item| item.page_index >= self.current_page)
            .unwrap_or(0);
        self.navigate_to_pdf_search_match(first_idx)
    }

    pub(crate) fn step_pdf_search_match(&mut self, delta: isize) -> Task<Message> {
        let total = self.pdf_tools.search.matches.len();
        if total == 0 || delta == 0 {
            return Task::none();
        }
        let cur = self.pdf_tools.search.current_match.unwrap_or(0);
        let next = if delta > 0 {
            (cur + 1) % total
        } else if cur == 0 {
            total - 1
        } else {
            cur - 1
        };
        self.navigate_to_pdf_search_match(next)
    }

    fn navigate_to_pdf_search_match(&mut self, match_idx: usize) -> Task<Message> {
        let Some(hit) = self.pdf_tools.search.matches.get(match_idx) else {
            return Task::none();
        };
        let page_index = hit.page_index;
        let target_rect = hit.rects.first().copied();
        self.pdf_tools.search.current_match = Some(match_idx);
        let mut tasks = vec![self.select_page(page_index)];
        if let (Some(rect), Some(layout)) = (target_rect, &self.pdf_layout)
            && let Some(page) = layout
                .rows
                .iter()
                .flat_map(|row| row.pages.iter())
                .find(|p| p.page_index == page_index)
        {
            let vp_w = self.viewport_size.width as f32;
            let vp_h = self.viewport_size.height as f32;
            let (ox, oy) = pdf_layout_origin(
                layout,
                Size::new(vp_w, vp_h),
                (self.pdf_scroll_x, self.pdf_scroll_y),
            );
            let doc_x = page.left + f32::midpoint(rect.left, rect.right) * page.width;
            let doc_y = page.top + f32::midpoint(rect.top, rect.bottom) * page.height;
            let hit_x = ox + doc_x;
            let hit_y = oy + doc_y;
            let out_y = hit_y < 56.0 || hit_y > vp_h - 56.0;
            let out_x = hit_x < 40.0 || hit_x > vp_w - 40.0;
            if out_y {
                self.pdf_scroll_y = PDF_VIEWPORT_PADDING + doc_y - vp_h * 0.35;
            }
            if out_x {
                self.pdf_scroll_x = PDF_VIEWPORT_PADDING + doc_x - vp_w * 0.5;
            }
            if out_y || out_x {
                self.clamp_pdf_scroll();
                tasks.push(self.sync_pdf_visible_pages(false));
                self.schedule_pdf_region_debounce();
            }
        }
        Task::batch(tasks)
    }
}

fn search_bar_icon_btn<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let hover_bg = ui.palette.surface_hover.to_iced();
    let fg = if on_press.is_some() {
        ui.palette.text_secondary.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    let side = ui.tokens.scaled(24.0);
    let radius = ui.tokens.radius.sm;
    button(
        container(icon(icon_name, ui.tokens.scaled(13.0), fg))
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press_maybe(on_press)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                hover_bg
            } else {
                Color::TRANSPARENT
            })),
            text_color: fg,
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn search_case_btn<'a>(ui: &UiTheme, active: bool) -> Element<'a, Message> {
    let accent_fg = ui.palette.accent_fg.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.18);
    let accent_border = ui.palette.accent_border.to_iced();
    let hover_bg = ui.palette.surface_hover.to_iced();
    let fg = if active {
        accent_fg
    } else {
        ui.palette.text_secondary.to_iced()
    };
    let radius = ui.tokens.radius.sm;
    button(
        container(
            text("Aa")
                .size(ui.tokens.text.micro)
                .font(ui.tokens.fonts.semibold)
                .color(fg),
        )
        .width(Length::Fixed(ui.tokens.scaled(26.0)))
        .height(Length::Fixed(ui.tokens.scaled(24.0)))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(Message::PdfSearchToggleCase)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if active {
                accent_soft
            } else if hovered {
                hover_bg
            } else {
                Color::TRANSPARENT
            })),
            text_color: fg,
            border: Border {
                color: if active {
                    accent_border
                } else {
                    Color::TRANSPARENT
                },
                width: if active { 1.0 } else { 0.0 },
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn search_input_box<'a>(ui: &UiTheme, query: &str) -> Element<'a, Message> {
    let text_primary = ui.palette.text_primary.to_iced();
    let text_muted = ui.palette.text_muted.to_iced();
    let accent_sel = ui.palette.accent.to_iced_alpha(0.35);
    let input_bg = ui.palette.surface_sunken.to_iced();
    let input_border = ui.palette.border.to_iced();
    let input_radius = ui.tokens.radius.sm;
    let placeholder = t!("pdf.search_placeholder").into_owned();

    let field = text_input(&placeholder, query)
        .id(pdf_search_input_id())
        .on_input(Message::PdfSearchQueryChanged)
        .on_submit(Message::PdfSearchSubmit)
        .size(ui.tokens.text.caption)
        .font(ui.tokens.fonts.regular)
        .width(Length::Fixed(ui.tokens.scaled(164.0)))
        .padding(Padding::from([3.0, 2.0]))
        .style(move |theme, status| {
            let mut style = text_input::default(theme, status);
            style.background = Background::Color(Color::TRANSPARENT);
            style.border = Border::default();
            style.value = text_primary;
            style.placeholder = text_muted;
            style.selection = accent_sel;
            style
        });
    container(field)
        .padding(Padding::from([2.0, 7.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(input_bg)),
            border: Border {
                color: input_border,
                width: 1.0,
                radius: input_radius.into(),
            },
            ..container::Style::default()
        })
        .into()
}

#[must_use]
pub(crate) fn view_pdf_search_bar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
) -> Option<Element<'a, Message>> {
    if !app.is_pdf_active() || !app.pdf_tools.search.open {
        return None;
    }
    let search = &app.pdf_tools.search;
    let card_bg = ui.palette.surface_raised.to_iced();
    let card_border = ui.palette.border_strong.to_iced();
    let shadow = ui_panel_shadow(
        ui,
        app.config.ui_layout.panel_shadows,
        PanelShadowKind::Capsule,
    );
    let status_text = if search.searching {
        t!("pdf.search_searching").into_owned()
    } else if search.query.trim().is_empty() {
        String::new()
    } else if search.matches.is_empty() {
        t!("pdf.search_no_results").into_owned()
    } else {
        format!(
            "{} / {}",
            search.current_match.map_or(1, |idx| idx + 1),
            search.matches.len()
        )
    };
    let has_matches = !search.matches.is_empty();
    let content = row![
        search_input_box(ui, &search.query),
        text(status_text)
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_secondary.to_iced()),
        ui_tooltip(
            ui,
            search_case_btn(ui, search.case_sensitive),
            t!("pdf.search_case"),
            TooltipPosition::Bottom,
        ),
        ui_tooltip(
            ui,
            search_bar_icon_btn(
                ui,
                IconName::ChevronLeft,
                has_matches.then_some(Message::PdfSearchPrev),
            ),
            t!("pdf.search_prev"),
            TooltipPosition::Bottom,
        ),
        ui_tooltip(
            ui,
            search_bar_icon_btn(
                ui,
                IconName::ChevronRight,
                has_matches.then_some(Message::PdfSearchNext),
            ),
            t!("pdf.search_next"),
            TooltipPosition::Bottom,
        ),
        ui_tooltip(
            ui,
            search_bar_icon_btn(ui, IconName::Close, Some(Message::PdfSearchClose)),
            t!("btn.close"),
            TooltipPosition::Bottom,
        ),
    ]
    .spacing(4)
    .align_y(Vertical::Center);

    let card = container(content)
        .padding(Padding::from([5.0, 8.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(card_bg)),
            border: Border {
                color: card_border,
                width: 1.0,
                radius: 10.0.into(),
            },
            shadow,
            ..container::Style::default()
        });

    Some(
        container(opaque(card))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                top: 12.0,
                right: 12.0,
                bottom: 0.0,
                left: 0.0,
            })
            .align_x(Horizontal::Right)
            .align_y(Vertical::Top)
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Arc;

    use kadrj_pdf::{PdfPageTextLayer, PdfTextChar, PdfTextRect};

    use super::{PdfTextSelection, PdfToolsState};

    fn dummy_layer(page_index: usize) -> Arc<PdfPageTextLayer> {
        Arc::new(PdfPageTextLayer {
            page_index,
            chars: vec![PdfTextChar {
                ch: 'A',
                bounds: PdfTextRect::new(0.1, 0.1, 0.2, 0.2),
                has_box: true,
            }],
        })
    }

    #[test]
    fn collect_missing_pages_deduplicates_and_uses_cache() {
        let mut state = PdfToolsState::default();
        assert_eq!(
            state.collect_missing_pages(&[0, 1], |_| None),
            Some(vec![0, 1])
        );
        assert_eq!(state.collect_missing_pages(&[0, 1], |_| None), None);

        state.store_layer(0, dummy_layer(0));
        assert_eq!(state.collect_missing_pages(&[0, 1], |_| None), None);
        assert_eq!(
            state.collect_missing_pages(&[0, 1, 2], |_| None),
            Some(vec![1, 2])
        );

        let hit = state.collect_missing_pages(&[0, 1], |idx| (idx == 1).then(|| dummy_layer(1)));
        assert_eq!(hit, None);
        assert!(state.text_layers.contains_key(&1));
    }

    #[test]
    fn invalidate_page_and_retain_prune_stale_layers() {
        let mut state = PdfToolsState::default();
        state.store_layer(0, dummy_layer(0));
        state.store_layer(2, dummy_layer(2));
        state.store_layer(35, dummy_layer(35));

        state.invalidate_page(0);
        assert!(!state.text_layers.contains_key(&0));
        assert_eq!(state.collect_missing_pages(&[0], |_| None), Some(vec![0]));

        let keep = HashSet::from([2]);
        state.retain_pages(&keep, 2);
        assert!(state.text_layers.contains_key(&2));
        assert!(!state.text_layers.contains_key(&35));

        state.clear_all();
        assert!(state.text_layers.is_empty());
    }

    #[test]
    fn selection_extracts_reversed_ranges_and_invalidates_with_page() {
        let mut state = PdfToolsState::default();
        state.store_layer(
            1,
            Arc::new(PdfPageTextLayer {
                page_index: 1,
                chars: ['K', 'a', 'd', 'r']
                    .into_iter()
                    .enumerate()
                    .map(|(idx, ch)| {
                        let left = 0.1 + idx as f32 * 0.1;
                        PdfTextChar {
                            ch,
                            bounds: PdfTextRect::new(left, 0.1, left + 0.08, 0.2),
                            has_box: true,
                        }
                    })
                    .collect(),
            }),
        );
        state.selection = Some(PdfTextSelection {
            page_index: 1,
            anchor_char: 3,
            focus_char: 1,
        });
        assert_eq!(state.selection_range(), Some((1, 1, 3)));
        assert_eq!(state.selected_text().as_deref(), Some("adr"));
        state.invalidate_page(1);
        assert_eq!(state.selected_text(), None);
    }
}
