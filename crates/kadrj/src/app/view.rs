//! Top-level UI composition and viewport rendering for [`KadrjApp`].

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Canvas, Row, Space, column, container, row, stack, text};
use iced::{Background, Border, Element, Length, Padding};
use kadrj_platform::{BackdropMode, BottomBarStyle, EdgeNavMode, EditPanelPosition};
use kadrj_ui::{ButtonTone, IconName, UiTheme, action_button, icon};
use kadrj_viewer::{AnnotationStroke, FitResult, OrientedRect};
use rust_i18n::t;

use crate::annotate_flow::{
    ImageAnnotateOverlayCanvas, view_floating_annotate_popover, view_global_annotate_popover,
};
use crate::bottom_bar::{view_bottom_bar, view_edit_ui_banner, view_fullscreen_capsule};
use crate::compress_panel::view_compress_panel;
use crate::delete_flow::view_delete_confirm_dialog;
use crate::edit_canvas::{EditOverlay, EditOverlayCanvas};
use crate::edit_flow::ActiveEditModeKind;
use crate::edit_panels::view_active_edit_panel;
use crate::notifications::view_in_app_toast;
use crate::overlays::{
    view_active_popover, view_boundary_nav_confirm_dialog, view_edge_nav_buttons,
    view_floating_toolbar, view_pdf_password_dialog, view_unsaved_annotations_dialog,
    view_unsaved_edits_dialog,
};
use crate::pdf_sign::{
    view_batch_sign_dialog, view_export_profile_dialog, view_import_profile_dialog,
    view_pdf_hovered_sig_pill, view_pdf_sign_creator_dialog, view_pdf_sign_panel,
    view_pfx_password_dialog, view_sig_inspect_dialog,
};
use crate::pdf_tools::view_pdf_search_bar;
use crate::progress::view_progress_overlay;
use crate::settings_view::{view_reset_all_confirm_dialog, view_settings_overlay};
use crate::sidebars::{view_left_filmstrip, view_properties_panel};
use crate::top_bar::{view_top_bar, view_window_resize_border};
use crate::viewer_canvas::{
    CanvasContent, PDF_VIEWPORT_PADDING, PdfDrawData, PdfOverlayCanvas, PdfOverlayData,
    ViewerCanvas,
};

use super::types::StaleVisual;
use super::{KadrjApp, Message};

struct ResolvedCanvas<'a> {
    content: CanvasContent<'a>,
    backdrop: BackdropMode,
    pdf_overlay: Option<PdfOverlayData<'a>>,
}

impl KadrjApp {
    fn view_osd_pill<'a>(ui: &UiTheme, osd_text: &str) -> Element<'a, Message> {
        let osd_surface = ui.palette.overlay_surface.to_iced();
        let osd_label = ui.palette.overlay_text.to_iced();
        let osd_border = ui.palette.overlay_border.to_iced();
        let pill = container(
            text(osd_text.to_string())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(osd_label),
        )
        .padding(Padding::from([4.0, 12.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(osd_surface)),
            border: Border {
                color: osd_border,
                width: 1.0,
                radius: 999.0.into(),
            },
            ..container::Style::default()
        });
        container(pill)
            .width(Length::Fill)
            .padding(Padding::from([12.0, 0.0]))
            .align_x(Horizontal::Center)
            .into()
    }

    fn fit_for_compress_preview(
        &self,
        fit: FitResult,
        preview_dims: Option<(u32, u32)>,
    ) -> FitResult {
        let (Some((pw, ph)), Some(orig)) = (preview_dims, &self.active_rgba) else {
            return fit;
        };
        if pw == 0 || ph == 0 || orig.width == 0 || orig.height == 0 {
            return fit;
        }
        let orig_aspect = f64::from(orig.width) / f64::from(orig.height);
        let next_aspect = f64::from(pw) / f64::from(ph);
        if (orig_aspect - next_aspect).abs() <= 0.015 {
            return fit;
        }
        let box_w = fit.display_width;
        let box_h = fit.display_height;
        let (dw, dh) = if next_aspect > box_w / box_h.max(1.0) {
            (box_w, box_w / next_aspect)
        } else {
            (box_h * next_aspect, box_h)
        };
        FitResult {
            display_width: dw.max(1.0),
            display_height: dh.max(1.0),
            ..fit
        }
    }

    fn resolve_stale_canvas_content<'a>(&'a self, stale: &'a StaleVisual) -> ResolvedCanvas<'a> {
        match stale {
            StaleVisual::Image {
                handle,
                fit: stale_fit,
                backdrop: stale_bg,
                ..
            } => ResolvedCanvas {
                content: CanvasContent::Image {
                    handle,
                    overlay: None,
                    fit: *stale_fit,
                    nearest_filter: false,
                },
                backdrop: *stale_bg,
                pdf_overlay: None,
            },
            StaleVisual::Pdf {
                layout,
                scroll,
                current_page,
                rendered_pages,
                thumb_pages,
                region_overlays,
                ..
            } => ResolvedCanvas {
                content: CanvasContent::Pdf(PdfDrawData {
                    layout,
                    scroll_x: scroll.0,
                    scroll_y: scroll.1,
                    scale_factor: self.pdf_render_scale(),
                    rendered_pages,
                    thumb_pages,
                    region_overlays,
                    rendered_sizes: &self.pdf_rendered_sizes,
                    preview_page: None,
                    text_layers: &self.pdf_tools.text_layers,
                    text_select_enabled: false,
                    text_select_strict_only: true,
                    sign_place_enabled: false,
                    placed_stamp: None,
                    inspected_sigs: &[],
                    sig_inspect_enabled: false,
                }),
                backdrop: BackdropMode::Auto,
                pdf_overlay: Some(PdfOverlayData {
                    layout,
                    scroll_x: scroll.0,
                    scroll_y: scroll.1,
                    scale_factor: self.pdf_render_scale(),
                    current_page: *current_page,
                    highlight_current_page: self.config.viewer.pdf_highlight_current_page,
                    current_page_color: self.config.viewer.pdf_current_page_color,
                    selection_color: self.config.viewer.pdf_selection_color,
                    reading_mode: self.config.viewer.pdf_reading_mode,
                    selection: None,
                    text_layers: &self.pdf_tools.text_layers,
                    search_matches: &[],
                    active_search_match: None,
                    placed_stamp: None,
                    hovered_sig: None,
                    annotations: None,
                }),
            },
        }
    }

    fn resolve_compress_preview_canvas(
        &self,
        fit: FitResult,
        nearest_filter: bool,
    ) -> Option<ResolvedCanvas<'_>> {
        let panel = self.compress.panel.as_ref()?;
        if panel.compare_original || self.active_handle.is_none() {
            return None;
        }
        let (handle, preview_fit) = if panel.is_tiff_pdf() {
            (panel.tiff_preview_handle.as_ref()?, fit)
        } else {
            (
                panel.preview_handle.as_ref()?,
                self.fit_for_compress_preview(fit, panel.preview_dims),
            )
        };
        Some(ResolvedCanvas {
            content: CanvasContent::Image {
                handle,
                overlay: None,
                fit: preview_fit,
                nearest_filter,
            },
            backdrop: self.config.viewer.backdrop,
            pdf_overlay: None,
        })
    }

    fn resolve_canvas_content(&self, fit: FitResult) -> ResolvedCanvas<'_> {
        let pdf_ready = self.pdf_layout.is_some()
            && (self.frame_state.stale_visual.is_none()
                || self.pdf_rendered.contains_key(&self.current_page));
        if pdf_ready && let Some(layout) = &self.pdf_layout {
            let preview_page = self
                .compress
                .pdf_panel
                .as_ref()
                .filter(|p| !p.compare_original)
                .and_then(|p| p.preview_page_index.zip(p.preview_handle.as_ref()));
            return ResolvedCanvas {
                content: CanvasContent::Pdf(PdfDrawData {
                    layout,
                    scroll_x: self.pdf_scroll_x,
                    scroll_y: self.pdf_scroll_y,
                    scale_factor: self.pdf_render_scale(),
                    rendered_pages: &self.pdf_rendered,
                    thumb_pages: &self.pdf_thumbs,
                    region_overlays: &self.pdf_regions,
                    rendered_sizes: &self.pdf_rendered_sizes,
                    preview_page,
                    text_layers: &self.pdf_tools.text_layers,
                    text_select_enabled: self.is_pdf_text_select_interactive()
                        && !self.is_annotate_active(),
                    text_select_strict_only: self.is_pdf_text_select_strict_only(),
                    sign_place_enabled: self.is_pdf_sign_open()
                        && self.pdf_sign.active_profile_id.is_some(),
                    placed_stamp: self
                        .pdf_sign
                        .open
                        .then(|| {
                            self.pdf_sign
                                .placed
                                .as_ref()
                                .map(|p| (p.page_index, p.rect))
                        })
                        .flatten(),
                    inspected_sigs: &self.pdf_sign.inspect.records,
                    sig_inspect_enabled: self.is_pdf_sig_inspect_interactive()
                        && !self.is_annotate_active(),
                }),
                backdrop: BackdropMode::Auto,
                pdf_overlay: Some(PdfOverlayData {
                    layout,
                    scroll_x: self.pdf_scroll_x,
                    scroll_y: self.pdf_scroll_y,
                    scale_factor: self.pdf_render_scale(),
                    current_page: self.current_page,
                    highlight_current_page: self.config.viewer.pdf_highlight_current_page,
                    current_page_color: self.config.viewer.pdf_current_page_color,
                    selection_color: self.config.viewer.pdf_selection_color,
                    reading_mode: self.config.viewer.pdf_reading_mode,
                    selection: self.pdf_tools.selection_range(),
                    text_layers: &self.pdf_tools.text_layers,
                    search_matches: &self.pdf_tools.search.matches,
                    active_search_match: self.pdf_tools.search.current_match,
                    placed_stamp: self.active_pdf_stamp_overlay(),
                    hovered_sig: self.active_hovered_sig_overlay(),
                    annotations: self.annotate.session.has_strokes().then(|| {
                        (
                            self.annotate.session.strokes(),
                            self.annotate.session.active_stroke(),
                        )
                    }),
                }),
            };
        }
        let nearest_filter = self
            .fitter
            .effective_scale(self.viewport_size, self.active_image_reserved_space())
            > 1.001;
        if let Some(preview) = self.resolve_compress_preview_canvas(fit, nearest_filter) {
            return preview;
        }
        if let Some(handle) = &self.active_handle {
            let display_handle = if self.tiff.active_is_tiff && !nearest_filter {
                self.tiff
                    .downscale_overlay
                    .as_ref()
                    .map_or(handle, |ov| &ov.handle)
            } else {
                handle
            };
            let overlay = self
                .svg_state
                .overlay
                .as_ref()
                .map(|ov| (&ov.handle, ov.region_uv));
            return ResolvedCanvas {
                content: CanvasContent::Image {
                    handle: display_handle,
                    overlay,
                    fit,
                    nearest_filter,
                },
                backdrop: self.config.viewer.backdrop,
                pdf_overlay: None,
            };
        }
        if let Some(stale) = &self.frame_state.stale_visual {
            return self.resolve_stale_canvas_content(stale);
        }
        ResolvedCanvas {
            content: CanvasContent::Empty,
            backdrop: self.config.viewer.backdrop,
            pdf_overlay: None,
        }
    }

    fn is_compare_original_active(&self) -> bool {
        self.compress
            .panel
            .as_ref()
            .is_some_and(|p| p.compare_original)
            || self
                .compress
                .pdf_panel
                .as_ref()
                .is_some_and(|p| p.compare_original)
    }

    fn view_edit_overlay_layer<'a>(
        ui: &UiTheme,
        fit: FitResult,
        overlay: EditOverlay,
    ) -> Element<'a, Message> {
        container(
            Canvas::new(EditOverlayCanvas {
                ui: *ui,
                fit,
                overlay,
            })
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .into()
    }

    fn view_pdf_overlay_layer<'a>(ui: &UiTheme, data: PdfOverlayData<'a>) -> Element<'a, Message> {
        container(
            Canvas::new(PdfOverlayCanvas { ui: *ui, data })
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .into()
    }

    fn view_image_annotate_overlay_layer<'a>(
        fit: FitResult,
        strokes: &'a [AnnotationStroke],
        active: Option<&'a AnnotationStroke>,
    ) -> Element<'a, Message> {
        container(
            Canvas::new(ImageAnnotateOverlayCanvas {
                fit,
                strokes,
                active,
            })
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .into()
    }

    fn resolve_viewport_edit_overlays(&self) -> (Option<EditOverlay>, Option<EditOverlay>) {
        if self.frame_state.stale_visual.is_some() {
            let keep_crop_scrim = self.is_editing_tool_active()
                || self.edit.pending_reopen_mode == Some(ActiveEditModeKind::CropHorizon);
            let visual = keep_crop_scrim.then_some(EditOverlay::Crop {
                rect: OrientedRect::new(0, 0, 1, 1),
                frame_size: (1, 1),
            });
            (None, visual)
        } else {
            let active = self.active_edit_overlay();
            (active, active)
        }
    }

    fn collect_viewport_hud_layers(&self, ui: &UiTheme) -> Vec<Element<'_, Message>> {
        let mut hud = Vec::new();
        if self.active_handle.is_none()
            && self.pdf_layout.is_none()
            && self.frame_state.stale_visual.is_none()
            && self.frame_state.pending_image.is_none()
            && !self.is_loading
            && self.pdf_auth.prompt.is_none()
        {
            hud.push(self.view_empty_state(ui));
        }

        if !self.is_editing_tool_active()
            && !self.is_compress_panel_open()
            && !self.is_pdf_sign_open()
        {
            if !self.is_annotate_active() {
                hud.extend(view_edge_nav_buttons(self, ui));
            }
            if let Some(floating) = view_floating_toolbar(self, ui) {
                hud.push(floating);
            }
            if let Some(ann_pop) = view_floating_annotate_popover(self, ui) {
                hud.push(ann_pop);
            }
        }
        if let Some(search_bar) = view_pdf_search_bar(self, ui) {
            hud.push(search_bar);
        }

        if let Some((osd_text, _)) = &self.feedback.osd_message {
            hud.push(Self::view_osd_pill(ui, osd_text));
        } else if self.is_compare_original_active() {
            hud.push(Self::view_osd_pill(ui, &t!("compress.compare_badge")));
        }

        if let Some(progress) = self.active_progress_overlay() {
            hud.push(view_progress_overlay(
                ui,
                self.config.ui_layout.panel_shadows,
                progress,
            ));
        }

        if self.drop_hovered {
            hud.push(Self::view_drop_overlay(ui));
        }
        hud
    }

    pub(crate) fn view_viewport(&self, ui: &UiTheme) -> Element<'_, Message> {
        let fit = self
            .fitter
            .compute(self.viewport_size, self.active_image_reserved_space());
        let resolved = self.resolve_canvas_content(fit);

        let pdf_can_pan = self.pdf_layout.as_ref().is_some_and(|layout| {
            let pad2 = PDF_VIEWPORT_PADDING * 2.0;
            layout.total_width + pad2 > self.viewport_size.width as f32
                || layout.total_height + pad2 > self.viewport_size.height as f32
        });
        let can_pan = if self.is_pdf_active() {
            pdf_can_pan
        } else {
            fit.can_pan
        };

        let (interactive_overlay, visual_overlay) = self.resolve_viewport_edit_overlays();
        let edit_overlay_layer = match (&resolved.content, visual_overlay) {
            (CanvasContent::Image { fit: img_fit, .. }, Some(overlay)) => Some((*img_fit, overlay)),
            _ => None,
        };
        let image_annotate_fit = if self.annotate.session.has_strokes()
            && self.frame_state.stale_visual.is_none()
            && let CanvasContent::Image { fit: img_fit, .. } = &resolved.content
        {
            Some(*img_fit)
        } else {
            None
        };

        let canvas_view: Element<'_, Message> = container(
            Canvas::new(ViewerCanvas {
                ui: *ui,
                backdrop: resolved.backdrop,
                content: resolved.content,
                edit_overlay: interactive_overlay,
                annotate_tool: self.active_annotate_tool(),
                can_pan,
                space_held: self.space_held,
                track_pointer_activity: self.fullscreen,
                track_edge_hover: self.config.viewer.edge_nav_mode == EdgeNavMode::Hover
                    && !self.is_editing_tool_active()
                    && !self.is_compress_panel_open()
                    && !self.is_pdf_sign_open()
                    && !self.is_annotate_active(),
                on_event: Message::Canvas,
            })
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .into();

        let mut layers = stack![canvas_view];

        if let Some(pdf_overlay) = resolved.pdf_overlay
            && pdf_overlay.has_visible_content()
        {
            layers = layers.push(Self::view_pdf_overlay_layer(ui, pdf_overlay));
        }
        if let Some(sig_pill) = view_pdf_hovered_sig_pill(self, ui) {
            layers = layers.push(sig_pill);
        }

        if let Some(img_fit) = image_annotate_fit {
            layers = layers.push(Self::view_image_annotate_overlay_layer(
                img_fit,
                self.annotate.session.strokes(),
                self.annotate.session.active_stroke(),
            ));
        }

        if let Some((img_fit, overlay)) = edit_overlay_layer {
            layers = layers.push(Self::view_edit_overlay_layer(ui, img_fit, overlay));
        }

        if let Some(scrollbar) = self.view_doc_scrollbar(ui) {
            layers = layers.push(scrollbar);
        }

        for layer in self.collect_viewport_hud_layers(ui) {
            layers = layers.push(layer);
        }

        layers.into()
    }

    fn view_drop_overlay<'a>(ui: &UiTheme) -> Element<'a, Message> {
        let accent = ui.palette.accent.to_iced();
        let scrim = ui.palette.shadow_color.to_iced_alpha(0.6);
        let drop_radius = ui.tokens.radius.lg;
        let overlay = container(
            column![
                icon(IconName::FolderOpen, 36.0, accent),
                text(t!("empty.drop_hint").into_owned())
                    .size(ui.tokens.text.section)
                    .font(ui.tokens.fonts.semibold)
                    .color(ui.palette.overlay_text.to_iced()),
            ]
            .spacing(ui.tokens.spacing.sm)
            .align_x(Horizontal::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(scrim)),
            border: Border {
                color: accent,
                width: 2.0,
                radius: drop_radius.into(),
            },
            ..container::Style::default()
        });
        container(overlay)
            .padding(14.0)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn view_empty_state(&self, ui: &UiTheme) -> Element<'_, Message> {
        let content = if let Some(err) = &self.load_error {
            let actions: Element<'_, Message> = if self.pdf_auth.password_needed {
                row![
                    action_button(
                        ui,
                        t!("empty.open_btn"),
                        Some(IconName::FolderOpen),
                        ButtonTone::Secondary,
                        Some(Message::OpenFileDialog),
                    ),
                    action_button(
                        ui,
                        t!("pdf.password_retry_btn"),
                        Some(IconName::Check),
                        ButtonTone::Primary,
                        Some(Message::ReopenPdfPasswordPrompt),
                    ),
                ]
                .spacing(ui.tokens.spacing.sm)
                .into()
            } else {
                action_button(
                    ui,
                    t!("empty.open_btn"),
                    Some(IconName::FolderOpen),
                    ButtonTone::Primary,
                    Some(Message::OpenFileDialog),
                )
            };
            column![
                icon(IconName::Warning, 36.0, ui.palette.danger.to_iced()),
                text(err.clone())
                    .size(ui.tokens.text.body)
                    .color(ui.palette.text_primary.to_iced()),
                actions,
            ]
            .spacing(ui.tokens.spacing.md)
            .align_x(Horizontal::Center)
        } else {
            column![
                icon(IconName::Image, 44.0, ui.palette.text_muted.to_iced()),
                text(t!("empty.title").into_owned())
                    .size(ui.tokens.text.section)
                    .font(ui.tokens.fonts.semibold)
                    .color(ui.palette.text_primary.to_iced()),
                text(t!("empty.hint").into_owned())
                    .size(ui.tokens.text.caption)
                    .color(ui.palette.text_muted.to_iced()),
                Space::new().height(Length::Fixed(ui.tokens.spacing.xs)),
                action_button(
                    ui,
                    t!("empty.open_btn"),
                    Some(IconName::FolderOpen),
                    ButtonTone::Primary,
                    Some(Message::OpenFileDialog),
                ),
            ]
            .spacing(ui.tokens.spacing.xs)
            .align_x(Horizontal::Center)
        };

        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center)
            .into()
    }

    fn view_active_side_tool_panel(
        &self,
        ui: &UiTheme,
        overlay: bool,
    ) -> Option<Element<'_, Message>> {
        if let Some(panel) = view_active_edit_panel(self, ui, overlay) {
            return Some(panel);
        }
        if let Some(panel) = view_pdf_sign_panel(self, ui, overlay) {
            return Some(panel);
        }
        view_compress_panel(self, ui, overlay)
    }

    fn view_fullscreen_shell(&self, ui: &UiTheme) -> Element<'_, Message> {
        let viewport = self.view_viewport(ui);
        if let Some(edit_panel) = self.view_active_side_tool_panel(ui, false) {
            return match self.config.ui_layout.edit_panel_position {
                EditPanelPosition::Right => row![viewport, edit_panel]
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
                EditPanelPosition::Top => column![edit_panel, viewport]
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
                EditPanelPosition::Bottom => column![viewport, edit_panel]
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
            };
        }
        let mut fs_layers = stack![viewport];
        if self.fullscreen_bar_visible {
            fs_layers = fs_layers.push(view_fullscreen_capsule(self, ui));
        }
        fs_layers.into()
    }

    fn view_windowed_shell(&self, ui: &UiTheme) -> Element<'_, Message> {
        let editing = self.is_editing_tool_active()
            || self.is_compress_panel_open()
            || self.is_pdf_sign_open();
        let edit_pos = self.config.ui_layout.edit_panel_position;
        let side_overlay = self.window_size.width < 900.0;
        let show_right_edit = editing && edit_pos == EditPanelPosition::Right;
        let show_props = self.config.ui_layout.show_properties_panel && !show_right_edit;

        let mut body_row = Row::new().width(Length::Fill).height(Length::Fill);
        if self.filmstrip_visible {
            body_row = body_row.push(view_left_filmstrip(self, ui));
        }
        body_row = body_row.push(self.view_viewport(ui));
        if show_right_edit
            && !side_overlay
            && let Some(panel) = self.view_active_side_tool_panel(ui, false)
        {
            body_row = body_row.push(panel);
        } else if show_props && !side_overlay {
            body_row = body_row.push(view_properties_panel(self, ui, false));
        }

        let right_drawer = if show_right_edit && side_overlay {
            self.view_active_side_tool_panel(ui, true)
        } else if show_props && side_overlay {
            Some(view_properties_panel(self, ui, true))
        } else {
            None
        };
        let mut body_layers = stack![body_row];
        if let Some(drawer) = right_drawer {
            let right_overlay = container(drawer)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Horizontal::Right);
            body_layers = body_layers.push(right_overlay);
        }
        let body_area: Element<'_, Message> = body_layers.into();

        let mut root_col = column![view_top_bar(self, ui)]
            .width(Length::Fill)
            .height(Length::Fill);
        if editing
            && edit_pos == EditPanelPosition::Top
            && let Some(panel) = self.view_active_side_tool_panel(ui, false)
        {
            root_col = root_col.push(panel);
        }
        root_col = root_col.push(body_area);

        if editing
            && edit_pos == EditPanelPosition::Bottom
            && let Some(panel) = self.view_active_side_tool_panel(ui, false)
        {
            root_col = root_col.push(panel);
        }

        if !editing && self.edit_ui_mode {
            root_col = root_col.push(view_edit_ui_banner(ui));
        }

        let use_capsule = self.config.ui_layout.bottom_bar_style == BottomBarStyle::Capsule
            && !self.edit_ui_mode
            && !(editing && edit_pos == EditPanelPosition::Bottom);
        if use_capsule {
            let capsule_overlay = container(view_bottom_bar(self, ui))
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: 14.0,
                    left: 0.0,
                })
                .align_y(Vertical::Bottom);
            stack![root_col, capsule_overlay].into()
        } else {
            root_col.push(view_bottom_bar(self, ui)).into()
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let ui = self.ui_theme();

        let main_shell: Element<'_, Message> = if self.fullscreen {
            self.view_fullscreen_shell(&ui)
        } else {
            self.view_windowed_shell(&ui)
        };

        let mut layers = stack![main_shell];

        if let Some(ann_pop) = view_global_annotate_popover(self, &ui) {
            layers = layers.push(ann_pop);
        }
        if let Some(kind) = self.active_popover {
            layers = layers.push(view_active_popover(self, &ui, kind));
        }
        if self.settings_open {
            layers = layers.push(view_settings_overlay(self, &ui));
        }
        if self.settings_reset_confirm {
            layers = layers.push(view_reset_all_confirm_dialog(&ui));
        }
        if let Some(pending) = &self.pending_boundary_nav {
            layers = layers.push(view_boundary_nav_confirm_dialog(pending, &ui));
        }
        if let Some(pending) = &self.pending_delete_confirm {
            layers = layers.push(view_delete_confirm_dialog(pending, &ui));
        }
        if let Some(prompt) = &self.pdf_auth.prompt {
            layers = layers.push(view_pdf_password_dialog(prompt, &ui));
        }
        if let Some(creator) = &self.pdf_sign.creator {
            layers = layers.push(view_pdf_sign_creator_dialog(
                creator,
                &ui,
                self.window_size,
                self.pdf_sign.is_busy(),
            ));
        }
        if self.pdf_sign.batch.open {
            layers = layers.push(view_batch_sign_dialog(self, &ui));
        }
        if self.pdf_sign.export_dialog.is_some() {
            layers = layers.push(view_export_profile_dialog(self, &ui));
        }
        if self.pdf_sign.import_dialog.is_some() {
            layers = layers.push(view_import_profile_dialog(self, &ui));
        }
        if let Some(prompt) = &self.pdf_sign.pfx_prompt {
            layers = layers.push(view_pfx_password_dialog(prompt, &ui));
        }
        if self.pdf_sign.inspect.active_modal.is_some() {
            layers = layers.push(view_sig_inspect_dialog(self, &ui));
        }
        if self.annotate.pending_unsaved.is_some() {
            layers = layers.push(view_unsaved_annotations_dialog(self, &ui));
        }
        if self.edit.pending_unsaved.is_some() {
            layers = layers.push(view_unsaved_edits_dialog(self, &ui));
        }
        if let Some(toast) = &self.feedback.toast {
            layers = layers.push(view_in_app_toast(
                &ui,
                &self.config.notifications,
                self.fullscreen,
                self.settings_open,
                toast,
            ));
        }
        if let Some(resize_frame) = view_window_resize_border(self) {
            layers = layers.push(resize_frame);
        }

        layers.into()
    }
}
