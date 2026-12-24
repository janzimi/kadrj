//! Image editing controller for `KadrjApp`: undo/redo history, instant persisted
//! rotations when clean, atomic `Ctrl+S` / `Ctrl+Shift+S`, and watcher echo guard.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iced::widget::image::Handle as ImageHandle;
use iced::{Point, Task};
use kadrj_platform::{EditPanelPosition, normalize_file_state_key};
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    CropHandle, CropPreset, CropSession, CropUnits, DecodedMedia, EditHistory, EditOp,
    FolderWatcher, HorizonSession, ReservedSpace, ResizePreset, ResizePresetAxis, ResizeSession,
    ResizeUnits, RgbaFrame, SaveAsReason, SaveError, SaveFormat, SaveImageOptions, SaveOutcome,
    SavePolicy, TargetPage, apply_edit_ops_rgba, overwrite_policy, read_properties,
    save_rgba_frame, suggest_save_as_filename,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message, PendingImageZoom};
use crate::edit_canvas::EditOverlay;
use crate::thumb_worker::{MAX_FILE_THUMB_SIDE, downscale_rgba};

const SELF_SAVE_WATCHER_GRACE: Duration = Duration::from_secs(2);
const HORIZON_PREVIEW_MAX_PIXELS: u64 = 360_000;

#[derive(Debug, Clone)]
pub(crate) enum PendingUnsavedAction {
    OpenTarget {
        path: PathBuf,
        rescan_folder: bool,
    },
    SelectCatalog {
        index: usize,
        target_page: TargetPage,
    },
    PasteClipboard,
    CloseWindow,
}

#[derive(Debug, Clone)]
pub(crate) enum ActiveEditTool {
    Crop(CropSession),
    Horizon {
        session: HorizonSession,
        orig_size: (u32, u32),
        preview_proxy: RgbaFrame,
        preview_dirty: bool,
        line: Option<(Point, Point)>,
    },
    Resize(ResizeSession),
}

#[derive(Debug, Clone, Copy)]
enum ReopenToolSpec {
    Crop(CropUnits),
    Horizon {
        auto_crop: bool,
    },
    Resize {
        units: ResizeUnits,
        preset_axis: ResizePresetAxis,
        lock_aspect: bool,
        no_upscale: bool,
    },
}

#[derive(Debug, Default)]
pub(crate) struct EditState {
    pub(crate) history: EditHistory,
    pub(crate) saving: bool,
    pub(crate) last_self_saved: Option<(PathBuf, Instant)>,
    pub(crate) pending_unsaved: Option<PendingUnsavedAction>,
    pub(crate) after_save_action: Option<PendingUnsavedAction>,
    pub(crate) active_tool: Option<ActiveEditTool>,
    pub(crate) width_text: String,
    pub(crate) height_text: String,
}

#[derive(Debug, Clone)]
pub struct EditSaveResult {
    pub generation: u64,
    pub in_place: bool,
    pub auto_persist: bool,
    pub outcome: Result<SaveOutcome, SaveError>,
    pub thumb: Option<RgbaFrame>,
}

const fn save_as_reason_key(reason: SaveAsReason) -> &'static str {
    match reason {
        SaveAsReason::VectorSvg => "edit.protect_svg",
        SaveAsReason::CameraRaw => "edit.protect_raw",
        SaveAsReason::Animated => "edit.protect_animated",
        SaveAsReason::MultiPageContainer => "edit.protect_multipage",
        SaveAsReason::Document | SaveAsReason::UnsupportedFormat => "edit.protect_format",
    }
}

fn edit_op_osd(op: EditOp) -> String {
    match op {
        EditOp::RotateCw => "+90°".to_string(),
        EditOp::RotateCcw => "−90°".to_string(),
        EditOp::Rotate180 => "180°".to_string(),
        EditOp::FlipHorizontal => "↔".to_string(),
        EditOp::FlipVertical => "↕".to_string(),
        EditOp::Crop(rect) => format!("{} × {}", rect.width, rect.height),
        EditOp::Horizon { degrees, .. } => format!("{degrees:+.1}°"),
        EditOp::Resize { width, height } => format!("{width} × {height}"),
    }
}

fn make_horizon_proxy(frame: &RgbaFrame) -> RgbaFrame {
    let pixels = u64::from(frame.width) * u64::from(frame.height);
    if pixels <= HORIZON_PREVIEW_MAX_PIXELS {
        return frame.clone();
    }
    let ratio = (HORIZON_PREVIEW_MAX_PIXELS as f64 / pixels as f64).sqrt();
    let max_side = (f64::from(frame.width.max(frame.height)) * ratio)
        .floor()
        .max(64.0) as u32;
    downscale_rgba(frame, max_side)
}

fn format_crop_dim(session: &CropSession, is_width: bool) -> String {
    match session.units() {
        CropUnits::Pixels => {
            if is_width {
                session.rect().width.to_string()
            } else {
                session.rect().height.to_string()
            }
        }
        CropUnits::Millimeters => {
            let (mm_w, mm_h) = session.dimensions_mm();
            format!("{:.1}", if is_width { mm_w } else { mm_h })
        }
    }
}

fn format_resize_dim(session: &ResizeSession, is_width: bool) -> String {
    let (val_w, val_h) = session.display_values();
    let val = if is_width { val_w } else { val_h };
    match session.units() {
        ResizeUnits::Pixels => (val.round() as u32).to_string(),
        ResizeUnits::Millimeters | ResizeUnits::Percent => format!("{val:.1}"),
    }
}

impl KadrjApp {
    pub(crate) fn reset_edit_state(&mut self) {
        self.edit.history.clear();
        self.edit.saving = false;
        self.edit.pending_unsaved = None;
        self.edit.after_save_action = None;
        self.edit.active_tool = None;
    }

    pub(crate) fn is_editing_tool_active(&self) -> bool {
        self.edit.active_tool.is_some()
    }

    pub(crate) fn has_pending_tool_changes(&self) -> bool {
        match self.edit.active_tool.as_ref() {
            Some(ActiveEditTool::Crop(session)) => !session.is_full_frame(),
            Some(ActiveEditTool::Horizon { session, .. }) => !session.is_identity(),
            Some(ActiveEditTool::Resize(session)) => !session.is_unchanged(),
            None => false,
        }
    }

    fn fit_for_edit_tool(&mut self) {
        self.fitter
            .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
        self.fitter.set_fit_window();
        self.schedule_svg_rerender();
    }

    fn active_reopen_spec(&self) -> Option<ReopenToolSpec> {
        match self.edit.active_tool.as_ref()? {
            ActiveEditTool::Crop(session) => Some(ReopenToolSpec::Crop(session.units())),
            ActiveEditTool::Horizon { session, .. } => Some(ReopenToolSpec::Horizon {
                auto_crop: session.auto_crop(),
            }),
            ActiveEditTool::Resize(session) => Some(ReopenToolSpec::Resize {
                units: session.units(),
                preset_axis: session.preset_axis(),
                lock_aspect: session.lock_aspect(),
                no_upscale: session.no_upscale(),
            }),
        }
    }

    fn reopen_sidebar_tool(&mut self, spec: ReopenToolSpec) {
        let Some(frame) = self.current_committed_rgba() else {
            return;
        };
        match spec {
            ReopenToolSpec::Crop(units) => {
                let mut session = CropSession::new(frame.width, frame.height);
                session.set_units(units);
                self.edit.active_tool = Some(ActiveEditTool::Crop(session));
                self.sync_crop_input_texts();
            }
            ReopenToolSpec::Horizon { auto_crop } => {
                let mut session = HorizonSession::new();
                session.set_auto_crop(auto_crop);
                let orig_size = (frame.width, frame.height);
                let preview_proxy = make_horizon_proxy(&frame);
                self.edit.active_tool = Some(ActiveEditTool::Horizon {
                    session,
                    orig_size,
                    preview_proxy,
                    preview_dirty: false,
                    line: None,
                });
            }
            ReopenToolSpec::Resize {
                units,
                preset_axis,
                lock_aspect,
                no_upscale,
            } => {
                let mut session = ResizeSession::new(frame.width, frame.height);
                session.set_units(units);
                session.set_preset_axis(preset_axis);
                session.set_lock_aspect(lock_aspect);
                session.set_no_upscale(no_upscale);
                self.edit.active_tool = Some(ActiveEditTool::Resize(session));
                self.sync_resize_input_texts();
            }
        }
        self.fit_for_edit_tool();
    }

    pub(crate) fn active_edit_overlay(&self) -> Option<EditOverlay> {
        match self.edit.active_tool.as_ref()? {
            ActiveEditTool::Crop(session) => Some(EditOverlay::Crop {
                rect: session.rect(),
                frame_size: session.frame_size(),
            }),
            ActiveEditTool::Horizon { line, .. } => Some(EditOverlay::Horizon { line: *line }),
            ActiveEditTool::Resize(_) => None,
        }
    }

    fn sync_crop_input_texts(&mut self) {
        let Some(ActiveEditTool::Crop(session)) = self.edit.active_tool.as_ref() else {
            return;
        };
        self.edit.width_text = format_crop_dim(session, true);
        self.edit.height_text = format_crop_dim(session, false);
    }

    fn sync_resize_input_texts(&mut self) {
        let Some(ActiveEditTool::Resize(session)) = self.edit.active_tool.as_ref() else {
            return;
        };
        self.edit.width_text = format_resize_dim(session, true);
        self.edit.height_text = format_resize_dim(session, false);
    }

    pub(crate) fn open_crop_tool(&mut self) -> Task<Message> {
        if self.is_pdf_active() {
            return Task::none();
        }
        let restore_full = matches!(
            self.edit.active_tool,
            Some(ActiveEditTool::Horizon {
                preview_dirty: true,
                ..
            })
        );
        let Some(frame) = self.current_committed_rgba() else {
            return Task::none();
        };
        self.edit.active_tool = Some(ActiveEditTool::Crop(CropSession::new(
            frame.width,
            frame.height,
        )));
        self.sync_crop_input_texts();
        self.fit_for_edit_tool();
        if restore_full {
            let zoom = PendingImageZoom::FitEdit {
                allow_upscale: self.image_fit_allows_upscale(),
            };
            return self
                .render_history_and_commit_with_zoom(zoom)
                .map_or_else(Task::none, |(_, task)| task);
        }
        Task::none()
    }

    pub(crate) fn open_horizon_tool(&mut self) -> Task<Message> {
        if self.is_pdf_active() {
            return Task::none();
        }
        if matches!(self.edit.active_tool, Some(ActiveEditTool::Horizon { .. })) {
            return Task::none();
        }
        let Some(frame) = self.current_committed_rgba() else {
            return Task::none();
        };
        let orig_size = (frame.width, frame.height);
        let preview_proxy = make_horizon_proxy(&frame);
        self.edit.active_tool = Some(ActiveEditTool::Horizon {
            session: HorizonSession::new(),
            orig_size,
            preview_proxy,
            preview_dirty: false,
            line: None,
        });
        self.fit_for_edit_tool();
        Task::none()
    }

    pub(crate) fn open_resize_tool(&mut self) -> Task<Message> {
        if self.is_pdf_active() {
            return Task::none();
        }
        let restore_full = matches!(
            self.edit.active_tool,
            Some(ActiveEditTool::Horizon {
                preview_dirty: true,
                ..
            })
        );
        let Some(frame) = self.current_committed_rgba() else {
            return Task::none();
        };
        self.edit.active_tool = Some(ActiveEditTool::Resize(ResizeSession::new(
            frame.width,
            frame.height,
        )));
        self.sync_resize_input_texts();
        self.fit_for_edit_tool();
        if restore_full {
            let zoom = PendingImageZoom::FitEdit {
                allow_upscale: self.image_fit_allows_upscale(),
            };
            return self
                .render_history_and_commit_with_zoom(zoom)
                .map_or_else(Task::none, |(_, task)| task);
        }
        Task::none()
    }

    pub(crate) fn cancel_edit_tool(&mut self) -> Task<Message> {
        let restore_full = matches!(
            self.edit.active_tool.take(),
            Some(ActiveEditTool::Horizon {
                preview_dirty: true,
                ..
            })
        );
        self.fitter
            .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
        self.fitter
            .clamp_pan(self.viewport_size, ReservedSpace::default());
        if restore_full {
            return self
                .render_history_and_commit()
                .map_or_else(Task::none, |(_, task)| task);
        }
        Task::none()
    }

    pub(crate) fn apply_active_edit_tool(&mut self) -> Task<Message> {
        let keep_sidebar = self.config.ui_layout.edit_panel_position == EditPanelPosition::Right;
        let reopen_spec = keep_sidebar.then(|| self.active_reopen_spec()).flatten();
        let Some(tool) = self.edit.active_tool.take() else {
            return Task::none();
        };
        let task = match tool {
            ActiveEditTool::Crop(session) => {
                self.fitter
                    .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
                if session.is_full_frame() {
                    if keep_sidebar {
                        self.edit.active_tool = Some(ActiveEditTool::Crop(session));
                    } else {
                        self.fitter
                            .clamp_pan(self.viewport_size, ReservedSpace::default());
                    }
                    return Task::none();
                }
                self.apply_edit_op(EditOp::Crop(session.rect().to_crop_rect()))
            }
            ActiveEditTool::Horizon {
                session,
                orig_size,
                preview_proxy,
                preview_dirty,
                ..
            } => {
                self.fitter
                    .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
                if session.is_identity() {
                    if keep_sidebar {
                        self.edit.active_tool = Some(ActiveEditTool::Horizon {
                            session,
                            orig_size,
                            preview_proxy,
                            preview_dirty: false,
                            line: None,
                        });
                    }
                    if preview_dirty {
                        return self
                            .render_history_and_commit()
                            .map_or_else(Task::none, |(_, task)| task);
                    }
                    return Task::none();
                }
                self.apply_edit_op(EditOp::Horizon {
                    degrees: session.degrees(),
                    auto_crop: session.auto_crop(),
                })
            }
            ActiveEditTool::Resize(session) => {
                if session.is_unchanged() {
                    if keep_sidebar {
                        self.edit.active_tool = Some(ActiveEditTool::Resize(session));
                    }
                    return Task::none();
                }
                let (width, height) = session.effective_dimensions();
                self.apply_edit_op(EditOp::Resize { width, height })
            }
        };
        if let Some(spec) = reopen_spec {
            self.reopen_sidebar_tool(spec);
        }
        task
    }

    fn update_horizon_preview(&mut self) -> Task<Message> {
        let Some(ActiveEditTool::Horizon {
            session,
            orig_size,
            preview_proxy,
            preview_dirty,
            ..
        }) = self.edit.active_tool.as_mut()
        else {
            return Task::none();
        };
        let downscaled = *orig_size != (preview_proxy.width, preview_proxy.height);
        *preview_dirty = true;
        let displayed = if session.is_identity() {
            preview_proxy.clone()
        } else {
            apply_edit_ops_rgba(
                preview_proxy,
                &[EditOp::Horizon {
                    degrees: session.degrees(),
                    auto_crop: session.auto_crop(),
                }],
            )
        };
        let Some(base) = self.current_base_rgba() else {
            return Task::none();
        };
        let allow_upscale = downscaled || self.image_fit_allows_upscale();
        self.schedule_frame_commit(
            base,
            displayed,
            PendingImageZoom::FitEdit { allow_upscale },
            false,
            false,
        )
    }

    pub(crate) fn handle_horizon_degrees(&mut self, degrees: f32) -> Task<Message> {
        if let Some(ActiveEditTool::Horizon { session, line, .. }) = self.edit.active_tool.as_mut()
        {
            session.set_degrees(degrees);
            *line = None;
            return self.update_horizon_preview();
        }
        Task::none()
    }

    pub(crate) fn handle_horizon_step(&mut self, steps: i32) -> Task<Message> {
        if let Some(ActiveEditTool::Horizon { session, line, .. }) = self.edit.active_tool.as_mut()
        {
            session.step(steps);
            *line = None;
            return self.update_horizon_preview();
        }
        Task::none()
    }

    pub(crate) fn handle_horizon_auto_crop(&mut self) -> Task<Message> {
        if let Some(ActiveEditTool::Horizon { session, .. }) = self.edit.active_tool.as_mut() {
            session.set_auto_crop(!session.auto_crop());
            return self.update_horizon_preview();
        }
        Task::none()
    }

    pub(crate) fn handle_horizon_line_update(&mut self, start: Point, end: Point) {
        if let Some(ActiveEditTool::Horizon { line, .. }) = self.edit.active_tool.as_mut() {
            *line = Some((start, end));
        }
    }

    pub(crate) fn handle_horizon_line_commit(&mut self, start: Point, end: Point) -> Task<Message> {
        let applied = if let Some(ActiveEditTool::Horizon { session, line, .. }) =
            self.edit.active_tool.as_mut()
        {
            *line = None;
            session.apply_line((start.x, start.y), (end.x, end.y))
        } else {
            false
        };
        if applied {
            return self.update_horizon_preview();
        }
        Task::none()
    }

    pub(crate) fn handle_crop_drag_start(&mut self, handle: CropHandle) {
        if let Some(ActiveEditTool::Crop(session)) = self.edit.active_tool.as_mut() {
            session.begin_drag(handle);
        }
    }

    pub(crate) fn handle_crop_drag_update(&mut self, dx: i32, dy: i32) {
        if let Some(ActiveEditTool::Crop(session)) = self.edit.active_tool.as_mut() {
            session.update_drag((dx, dy));
            self.sync_crop_input_texts();
        }
    }

    pub(crate) fn handle_crop_drag_end(&mut self) {
        if let Some(ActiveEditTool::Crop(session)) = self.edit.active_tool.as_mut() {
            session.end_drag();
            self.sync_crop_input_texts();
        }
    }

    pub(crate) fn handle_crop_preset(&mut self, preset: CropPreset) {
        if let Some(ActiveEditTool::Crop(session)) = self.edit.active_tool.as_mut() {
            session.set_preset(preset);
            self.sync_crop_input_texts();
        }
    }

    pub(crate) fn handle_crop_units(&mut self, units: CropUnits) {
        if let Some(ActiveEditTool::Crop(session)) = self.edit.active_tool.as_mut() {
            session.set_units(units);
            self.sync_crop_input_texts();
        }
    }

    pub(crate) fn handle_crop_width_input(&mut self, raw: &str) {
        self.edit.width_text = raw.chars().take(8).collect();
        let trimmed = self.edit.width_text.trim();
        let Some(ActiveEditTool::Crop(session)) = self.edit.active_tool.as_mut() else {
            return;
        };
        let applied = match session.units() {
            CropUnits::Pixels => {
                trimmed
                    .parse::<u32>()
                    .ok()
                    .filter(|&v| v >= 1)
                    .is_some_and(|val| {
                        session.set_width_px(val);
                        true
                    })
            }
            CropUnits::Millimeters => trimmed
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|&v| v > 0.0)
                .is_some_and(|val| {
                    session.set_width_mm(val);
                    true
                }),
        };
        if applied
            && session
                .preset()
                .aspect_ratio(session.frame_size())
                .is_some()
        {
            self.edit.height_text = format_crop_dim(session, false);
        }
    }

    pub(crate) fn handle_crop_height_input(&mut self, raw: &str) {
        self.edit.height_text = raw.chars().take(8).collect();
        let trimmed = self.edit.height_text.trim();
        let Some(ActiveEditTool::Crop(session)) = self.edit.active_tool.as_mut() else {
            return;
        };
        let applied = match session.units() {
            CropUnits::Pixels => {
                trimmed
                    .parse::<u32>()
                    .ok()
                    .filter(|&v| v >= 1)
                    .is_some_and(|val| {
                        session.set_height_px(val);
                        true
                    })
            }
            CropUnits::Millimeters => trimmed
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|&v| v > 0.0)
                .is_some_and(|val| {
                    session.set_height_mm(val);
                    true
                }),
        };
        if applied
            && session
                .preset()
                .aspect_ratio(session.frame_size())
                .is_some()
        {
            self.edit.width_text = format_crop_dim(session, true);
        }
    }

    pub(crate) fn handle_resize_preset(&mut self, preset: ResizePreset) {
        if let Some(ActiveEditTool::Resize(session)) = self.edit.active_tool.as_mut()
            && session.is_preset_available(preset)
        {
            session.apply_preset(preset);
            self.sync_resize_input_texts();
        }
    }

    pub(crate) fn handle_resize_preset_axis(&mut self, axis: ResizePresetAxis) {
        if let Some(ActiveEditTool::Resize(session)) = self.edit.active_tool.as_mut() {
            session.set_preset_axis(axis);
        }
    }

    pub(crate) fn handle_resize_units(&mut self, units: ResizeUnits) {
        if let Some(ActiveEditTool::Resize(session)) = self.edit.active_tool.as_mut() {
            session.set_units(units);
            self.sync_resize_input_texts();
        }
    }

    pub(crate) fn handle_resize_lock_aspect(&mut self) {
        if let Some(ActiveEditTool::Resize(session)) = self.edit.active_tool.as_mut() {
            session.set_lock_aspect(!session.lock_aspect());
            self.sync_resize_input_texts();
        }
    }

    pub(crate) fn handle_resize_no_upscale(&mut self) {
        if let Some(ActiveEditTool::Resize(session)) = self.edit.active_tool.as_mut() {
            session.set_no_upscale(!session.no_upscale());
            self.sync_resize_input_texts();
        }
    }

    pub(crate) fn handle_resize_width_input(&mut self, raw: &str) {
        self.edit.width_text = raw.chars().take(8).collect();
        let normalized = self.edit.width_text.trim().replace(',', ".");
        let Some(ActiveEditTool::Resize(session)) = self.edit.active_tool.as_mut() else {
            return;
        };
        let Ok(val) = normalized.parse::<f64>() else {
            return;
        };
        if val <= 0.0 {
            return;
        }
        match session.units() {
            ResizeUnits::Pixels => session.set_width_px(val.round() as u32),
            ResizeUnits::Millimeters => session.set_width_mm(val),
            ResizeUnits::Percent => session.set_width_percent(val),
        }
        if session.lock_aspect() {
            self.edit.height_text = format_resize_dim(session, false);
        }
    }

    pub(crate) fn handle_resize_height_input(&mut self, raw: &str) {
        self.edit.height_text = raw.chars().take(8).collect();
        let normalized = self.edit.height_text.trim().replace(',', ".");
        let Some(ActiveEditTool::Resize(session)) = self.edit.active_tool.as_mut() else {
            return;
        };
        let Ok(val) = normalized.parse::<f64>() else {
            return;
        };
        if val <= 0.0 {
            return;
        }
        match session.units() {
            ResizeUnits::Pixels => session.set_height_px(val.round() as u32),
            ResizeUnits::Millimeters => session.set_height_mm(val),
            ResizeUnits::Percent => session.set_height_percent(val),
        }
        if session.lock_aspect() {
            self.edit.width_text = format_resize_dim(session, true);
        }
    }

    pub(crate) fn handle_reset_active_tool(&mut self) -> Task<Message> {
        match self.edit.active_tool.as_mut() {
            Some(ActiveEditTool::Crop(session)) => {
                session.reset();
                self.sync_crop_input_texts();
                Task::none()
            }
            Some(ActiveEditTool::Horizon {
                session,
                line,
                preview_dirty,
                ..
            }) => {
                session.reset();
                *line = None;
                let was_dirty = *preview_dirty;
                *preview_dirty = false;
                if was_dirty {
                    let zoom = PendingImageZoom::FitEdit {
                        allow_upscale: self.image_fit_allows_upscale(),
                    };
                    return self
                        .render_history_and_commit_with_zoom(zoom)
                        .map_or_else(Task::none, |(_, task)| task);
                }
                Task::none()
            }
            Some(ActiveEditTool::Resize(session)) => {
                session.reset();
                self.sync_resize_input_texts();
                Task::none()
            }
            None => Task::none(),
        }
    }

    pub(crate) fn is_image_unedited(&self) -> bool {
        self.edit.history.cursor() == 0
    }

    pub(crate) fn has_unsaved_edits(&self) -> bool {
        !self.is_pdf_active() && self.edit.history.is_dirty()
    }

    pub(crate) fn is_recent_self_save(&self, path: &Path) -> bool {
        self.edit
            .last_self_saved
            .as_ref()
            .is_some_and(|(saved, at)| {
                at.elapsed() < SELF_SAVE_WATCHER_GRACE
                    && normalize_file_state_key(saved) == normalize_file_state_key(path)
            })
    }

    fn current_base_rgba(&self) -> Option<RgbaFrame> {
        self.frame_state
            .pending_source()
            .cloned()
            .or_else(|| self.source_rgba.clone())
    }

    fn current_displayed_rgba(&self) -> Option<RgbaFrame> {
        self.frame_state
            .pending_displayed()
            .cloned()
            .or_else(|| self.active_rgba.clone())
    }

    pub(crate) fn current_committed_rgba(&self) -> Option<RgbaFrame> {
        if matches!(
            self.edit.active_tool,
            Some(ActiveEditTool::Horizon {
                preview_dirty: true,
                ..
            })
        ) {
            let base = self.current_base_rgba()?;
            let ops = self.edit.history.active_ops();
            return Some(apply_edit_ops_rgba(&base, &ops));
        }
        self.current_displayed_rgba()
    }

    fn active_overwrite_policy(&self) -> Option<SavePolicy> {
        let path = self.active_path.as_deref()?;
        let is_animated = self
            .active_media
            .as_deref()
            .is_some_and(|media| matches!(media, DecodedMedia::Animated(_)));
        Some(overwrite_policy(path, is_animated, self.total_pages()))
    }

    fn can_overwrite_in_place(&self) -> bool {
        matches!(
            self.active_overwrite_policy(),
            Some(SavePolicy::Overwrite(_))
        )
    }

    fn render_history_and_commit(&mut self) -> Option<(RgbaFrame, Task<Message>)> {
        self.render_history_and_commit_with_zoom(PendingImageZoom::KeepIfSameDims)
    }

    fn render_history_and_commit_with_zoom(
        &mut self,
        zoom: PendingImageZoom,
    ) -> Option<(RgbaFrame, Task<Message>)> {
        let base = self.current_base_rgba()?;
        let ops = self.edit.history.active_ops();
        let displayed = apply_edit_ops_rgba(&base, &ops);
        self.svg_state.clear();
        let is_svg = self
            .active_media
            .as_deref()
            .is_some_and(|media| matches!(media, DecodedMedia::VectorSvg(_)));
        let rerender_svg = is_svg && ops.is_empty();
        let commit_task =
            self.schedule_frame_commit(base, displayed.clone(), zoom, false, rerender_svg);
        Some((displayed, commit_task))
    }

    fn spawn_save_task(
        &mut self,
        frame: RgbaFrame,
        target: PathBuf,
        in_place: bool,
        auto_persist: bool,
    ) -> Task<Message> {
        let generation = self.media_generation;
        let options = SaveImageOptions {
            backup_original_to_trash: self.config.viewer.backup_original_to_trash,
            quality_override: None,
        };
        let pause_guard = in_place
            .then(|| self.watcher.as_ref().map(FolderWatcher::pause))
            .flatten();
        if in_place {
            self.edit.last_self_saved = Some((target.clone(), Instant::now()));
        }
        self.edit.saving = true;
        Task::perform(
            async move {
                let outcome = save_rgba_frame(&frame, &target, options);
                let thumb = outcome
                    .is_ok()
                    .then(|| downscale_rgba(&frame, MAX_FILE_THUMB_SIDE));
                drop(pause_guard);
                EditSaveResult {
                    generation,
                    in_place,
                    auto_persist,
                    outcome,
                    thumb,
                }
            },
            Message::EditSaveCompleted,
        )
    }

    pub(crate) fn apply_edit_op(&mut self, op: EditOp) -> Task<Message> {
        if self.is_pdf_active() {
            self.show_toast(
                ToastTone::Info,
                t!("msg.future_feature"),
                Some("v0.6".to_string()),
            );
            return Task::none();
        }
        if self.current_base_rgba().is_none() {
            return Task::none();
        }
        self.edit.active_tool = None;
        let auto_persist = op.is_quarter_rotation()
            && !self.edit.history.is_dirty()
            && self.can_overwrite_in_place();
        self.edit.history.push(op, auto_persist);
        let Some((displayed, commit_task)) = self.render_history_and_commit() else {
            return Task::none();
        };
        self.show_osd(edit_op_osd(op));
        if auto_persist && let Some(path) = self.active_path.clone() {
            let save_task = self.spawn_save_task(displayed, path, true, true);
            return Task::batch([commit_task, save_task]);
        }
        commit_task
    }

    pub(crate) fn handle_undo(&mut self) -> Task<Message> {
        if self.has_pending_tool_changes() {
            self.show_osd(t!("edit.undone"));
            return self.handle_reset_active_tool();
        }
        let keep_sidebar = self.config.ui_layout.edit_panel_position == EditPanelPosition::Right;
        let reopen_spec = keep_sidebar.then(|| self.active_reopen_spec()).flatten();
        let Some(undone) = self.edit.history.undo() else {
            return Task::none();
        };
        self.edit.active_tool = None;
        let auto_revert =
            self.edit.history.is_undo_of_auto_persisted(undone) && self.can_overwrite_in_place();
        let Some((displayed, commit_task)) = self.render_history_and_commit() else {
            return Task::none();
        };
        if let Some(spec) = reopen_spec {
            self.reopen_sidebar_tool(spec);
        }
        self.show_osd(t!("edit.undone"));
        if auto_revert && let Some(path) = self.active_path.clone() {
            let save_task = self.spawn_save_task(displayed, path, true, true);
            return Task::batch([commit_task, save_task]);
        }
        commit_task
    }

    pub(crate) fn handle_redo(&mut self) -> Task<Message> {
        let keep_sidebar = self.config.ui_layout.edit_panel_position == EditPanelPosition::Right;
        let reopen_spec = keep_sidebar.then(|| self.active_reopen_spec()).flatten();
        let Some(redone) = self.edit.history.redo() else {
            return Task::none();
        };
        self.edit.active_tool = None;
        let auto_reapply =
            self.edit.history.is_redo_of_auto_persisted(redone) && self.can_overwrite_in_place();
        let Some((displayed, commit_task)) = self.render_history_and_commit() else {
            return Task::none();
        };
        if let Some(spec) = reopen_spec {
            self.reopen_sidebar_tool(spec);
        }
        self.show_osd(t!("edit.redone"));
        if auto_reapply && let Some(path) = self.active_path.clone() {
            let save_task = self.spawn_save_task(displayed, path, true, true);
            return Task::batch([commit_task, save_task]);
        }
        commit_task
    }

    pub(crate) fn handle_save_overwrite(&mut self) -> Task<Message> {
        if self.is_pdf_active() || self.edit.saving {
            return Task::none();
        }
        let apply_task = if self.has_pending_tool_changes() {
            self.apply_active_edit_tool()
        } else {
            Task::none()
        };
        let Some(frame) = self.current_committed_rgba() else {
            return apply_task;
        };
        let Some(path) = self.active_path.clone() else {
            return Task::batch([apply_task, self.handle_save_as_dialog()]);
        };
        if !self.has_unsaved_edits() {
            return apply_task;
        }
        let save_task = match self.active_overwrite_policy() {
            Some(SavePolicy::Overwrite(_)) => self.spawn_save_task(frame, path, true, false),
            Some(SavePolicy::RequireSaveAs(reason)) => {
                self.show_toast(ToastTone::Info, t!(save_as_reason_key(reason)), None);
                self.handle_save_as_dialog()
            }
            None => self.handle_save_as_dialog(),
        };
        Task::batch([apply_task, save_task])
    }

    pub(crate) fn handle_save_as_dialog(&mut self) -> Task<Message> {
        if self.is_pdf_active() || self.edit.saving {
            return Task::none();
        }
        let apply_task = if self.has_pending_tool_changes() {
            self.apply_active_edit_tool()
        } else {
            Task::none()
        };
        if self.current_committed_rgba().is_none() {
            return apply_task;
        }
        let start_dir = self
            .active_path
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| self.catalog.dir())
            .map(Path::to_path_buf);
        let suggested = suggest_save_as_filename(self.active_path.as_deref());
        let dialog_task = Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_file_name(suggested)
                    .add_filter("PNG", &["png"])
                    .add_filter("JPEG", &["jpg", "jpeg"])
                    .add_filter("WebP", &["webp"])
                    .add_filter("AVIF", &["avif"])
                    .add_filter("BMP", &["bmp"])
                    .add_filter("TIFF", &["tif", "tiff"])
                    .add_filter("QOI", &["qoi"]);
                if let Some(dir) = start_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog
                    .save_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            Message::SaveAsDialogPicked,
        );
        Task::batch([apply_task, dialog_task])
    }

    pub(crate) fn handle_save_as_picked(&mut self, picked: Option<PathBuf>) -> Task<Message> {
        let Some(mut target) = picked else {
            self.edit.after_save_action = None;
            return Task::none();
        };
        if SaveFormat::from_path(&target).is_none() && target.extension().is_none() {
            target.set_extension("png");
        }
        let Some(frame) = self.current_committed_rgba() else {
            return Task::none();
        };
        let in_place = self
            .active_path
            .as_deref()
            .is_some_and(|cur| normalize_file_state_key(cur) == normalize_file_state_key(&target));
        self.spawn_save_task(frame, target, in_place, false)
    }

    pub(crate) fn handle_save_completed(&mut self, result: EditSaveResult) -> Task<Message> {
        self.edit.saving = false;
        match result.outcome {
            Ok(outcome) => {
                self.preloader.invalidate_path(&outcome.path);
                if result.in_place {
                    self.edit.last_self_saved = Some((outcome.path.clone(), Instant::now()));
                }
                if let Some(thumb) = result.thumb {
                    self.file_thumbs.insert(
                        outcome.path.clone(),
                        ImageHandle::from_rgba(thumb.width, thumb.height, thumb.pixels),
                    );
                }
                if result.generation == self.media_generation {
                    self.edit.history.mark_saved();
                    if let Some(pending) = self.edit.after_save_action.take() {
                        return self.execute_pending_unsaved(pending);
                    }
                    if !result.auto_persist {
                        let name = outcome
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned());
                        self.show_toast(ToastTone::Success, t!("edit.saved"), name);
                    }
                    if result.in_place {
                        let props_path = outcome.path;
                        let generation = result.generation;
                        return Task::perform(
                            async move { read_properties(&props_path).ok() },
                            move |props| Message::PropertiesLoaded { generation, props },
                        );
                    }
                }
                Task::none()
            }
            Err(err) => {
                self.edit.after_save_action = None;
                self.show_toast(
                    ToastTone::Danger,
                    t!("edit.save_failed"),
                    Some(err.to_string()),
                );
                Task::none()
            }
        }
    }

    pub(crate) fn request_close_window(&mut self) -> Task<Message> {
        if self.has_unsaved_edits() {
            self.edit.pending_unsaved = Some(PendingUnsavedAction::CloseWindow);
            return Task::none();
        }
        self.shutdown_and_exit()
    }

    pub(crate) fn confirm_unsaved_save(&mut self) -> Task<Message> {
        let Some(action) = self.edit.pending_unsaved.take() else {
            return Task::none();
        };
        self.edit.after_save_action = Some(action);
        self.handle_save_overwrite()
    }

    pub(crate) fn confirm_unsaved_discard(&mut self) -> Task<Message> {
        let Some(action) = self.edit.pending_unsaved.take() else {
            return Task::none();
        };
        self.edit.after_save_action = None;
        self.edit.history.clear();
        self.execute_pending_unsaved(action)
    }

    pub(crate) fn cancel_unsaved_prompt(&mut self) {
        self.edit.pending_unsaved = None;
        self.edit.after_save_action = None;
        self.sync_page_input();
    }

    fn execute_pending_unsaved(&mut self, action: PendingUnsavedAction) -> Task<Message> {
        match action {
            PendingUnsavedAction::OpenTarget {
                path,
                rescan_folder,
            } => self.open_target_path(path, rescan_folder),
            PendingUnsavedAction::SelectCatalog { index, target_page } => {
                self.open_catalog_entry_at(index, target_page)
            }
            PendingUnsavedAction::PasteClipboard => self.paste_clipboard_image(),
            PendingUnsavedAction::CloseWindow => self.shutdown_and_exit(),
        }
    }
}
