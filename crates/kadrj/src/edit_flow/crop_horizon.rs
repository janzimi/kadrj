//! Interactive Crop & Horizon editing tool state, live horizon proxy preview, and input handlers.

use std::time::{Duration, Instant};

use iced::{Point, Task};
use kadrj_viewer::{
    CropHandle, CropPreset, CropSession, CropUnits, EditOp, HorizonSession, ReservedSpace,
    RgbaFrame, TargetPage, apply_edit_ops_rgba,
};

use crate::app::{KadrjApp, Message, PendingImageZoom};
use crate::edit_canvas::EditOverlay;
use crate::rotate_flow::AfterRotateFlush;

use super::{PendingUnsavedAction, sanitize_numeric_input};

const HORIZON_PREVIEW_MAX_PIXELS: u64 = 520_000;
const HORIZON_PREVIEW_MAX_SIDE: u32 = 1100;
const APPLY_BLINK_HALF_CYCLE_MS: u64 = 300;
const APPLY_BLINK_DURATION_MS: u64 = APPLY_BLINK_HALF_CYCLE_MS * 6;

#[derive(Debug, Clone)]
pub(crate) struct CropHorizonTool {
    pub(crate) crop: CropSession,
    pub(crate) horizon: HorizonSession,
    pub(crate) orig_size: (u32, u32),
    preview_proxy: Option<RgbaFrame>,
    pub(crate) preview_dirty: bool,
    pub(crate) line_mode: bool,
    pub(crate) line: Option<(Point, Point)>,
    pub(crate) apply_blink_since: Option<Instant>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CropHorizonReopenSpec {
    units: CropUnits,
    auto_crop: bool,
}

fn format_tool_apply_osd(horizon_deg: Option<f32>, crop_dims: Option<(u32, u32)>) -> String {
    match (horizon_deg, crop_dims) {
        (Some(deg), Some((w, h))) => format!("{deg:+.1}° · {w} × {h}"),
        (Some(deg), None) => format!("{deg:+.1}°"),
        (None, Some((w, h))) => format!("{w} × {h}"),
        (None, None) => String::new(),
    }
}

fn update_tool_apply_blink(tool: &mut CropHorizonTool) {
    let pending = !tool.crop.is_full_frame() || !tool.horizon.is_identity();
    if pending {
        if tool.apply_blink_since.is_none() {
            tool.apply_blink_since = Some(Instant::now());
        }
    } else {
        tool.apply_blink_since = None;
    }
}

fn downscale_horizon_proxy(frame: &RgbaFrame, max_side: u32) -> RgbaFrame {
    let limit = max_side.max(1);
    if frame.width <= limit && frame.height <= limit {
        return frame.clone();
    }
    let (dst_w, dst_h) = if frame.width >= frame.height {
        let h =
            ((u64::from(frame.height) * u64::from(limit)) / u64::from(frame.width.max(1))).max(1);
        (limit, h as u32)
    } else {
        let w =
            ((u64::from(frame.width) * u64::from(limit)) / u64::from(frame.height.max(1))).max(1);
        (w as u32, limit)
    };
    apply_edit_ops_rgba(
        frame,
        &[EditOp::Resize {
            width: dst_w,
            height: dst_h,
        }],
    )
}

fn make_horizon_proxy(frame: &RgbaFrame) -> RgbaFrame {
    let pixels = u64::from(frame.width) * u64::from(frame.height);
    let max_side = frame.width.max(frame.height);
    if pixels <= HORIZON_PREVIEW_MAX_PIXELS && max_side <= HORIZON_PREVIEW_MAX_SIDE {
        return frame.clone();
    }
    let area_side = if pixels > HORIZON_PREVIEW_MAX_PIXELS {
        let ratio = (HORIZON_PREVIEW_MAX_PIXELS as f64 / pixels as f64).sqrt();
        (f64::from(max_side) * ratio).floor().max(64.0) as u32
    } else {
        max_side
    };
    let target_side = area_side.clamp(1, HORIZON_PREVIEW_MAX_SIDE);
    downscale_horizon_proxy(frame, target_side)
}

fn bounded_horizon_preview_input(proxy: &RgbaFrame, session: HorizonSession) -> RgbaFrame {
    let (out_w, out_h) = session.output_dimensions((proxy.width, proxy.height));
    let out_pixels = u64::from(out_w) * u64::from(out_h);
    if out_pixels <= HORIZON_PREVIEW_MAX_PIXELS {
        return proxy.clone();
    }
    let ratio = (HORIZON_PREVIEW_MAX_PIXELS as f64 / out_pixels as f64).sqrt();
    let target_side = (f64::from(proxy.width.max(proxy.height)) * ratio)
        .floor()
        .max(64.0) as u32;
    downscale_horizon_proxy(proxy, target_side)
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

impl KadrjApp {
    pub(crate) fn is_apply_blink_active(&self) -> bool {
        if self.system_prefs.reduced_motion {
            return false;
        }
        self.edit.active_tool.as_ref().is_some_and(|tool| {
            tool.apply_blink_since.is_some_and(|since| {
                since.elapsed() < Duration::from_millis(APPLY_BLINK_DURATION_MS)
            })
        })
    }

    pub(crate) fn is_apply_blink_bright(&self) -> bool {
        if self.system_prefs.reduced_motion {
            return false;
        }
        self.edit.active_tool.as_ref().is_some_and(|tool| {
            tool.apply_blink_since.is_some_and(|since| {
                let ms = since.elapsed().as_millis() as u64;
                ms < APPLY_BLINK_DURATION_MS && (ms / APPLY_BLINK_HALF_CYCLE_MS).is_multiple_of(2)
            })
        })
    }

    pub(crate) fn has_pending_tool_changes(&self) -> bool {
        self.edit
            .active_tool
            .as_ref()
            .is_some_and(|tool| !tool.crop.is_full_frame() || !tool.horizon.is_identity())
    }

    pub(crate) fn fit_for_edit_tool(&mut self) {
        self.fitter
            .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
        self.fitter.set_fit_window();
        self.schedule_svg_rerender();
    }

    pub(super) fn active_reopen_spec(&self) -> Option<CropHorizonReopenSpec> {
        let tool = self.edit.active_tool.as_ref()?;
        Some(CropHorizonReopenSpec {
            units: tool.crop.units(),
            auto_crop: tool.horizon.auto_crop(),
        })
    }

    pub(super) fn reopen_crop_horizon_tool(&mut self, spec: CropHorizonReopenSpec) {
        let Some(frame) = self.current_committed_rgba() else {
            return;
        };
        let mut crop = CropSession::new(frame.width, frame.height);
        crop.set_units(spec.units);
        let mut horizon = HorizonSession::new();
        horizon.set_auto_crop(spec.auto_crop);
        let orig_size = (frame.width, frame.height);
        self.edit.active_tool = Some(CropHorizonTool {
            crop,
            horizon,
            orig_size,
            preview_proxy: None,
            preview_dirty: false,
            line_mode: false,
            line: None,
            apply_blink_since: None,
        });
        self.sync_crop_input_texts();
        self.fit_for_edit_tool();
    }

    pub(crate) fn active_edit_overlay(&self) -> Option<EditOverlay> {
        let tool = self.edit.active_tool.as_ref()?;
        if tool.line_mode {
            Some(EditOverlay::Horizon { line: tool.line })
        } else {
            Some(EditOverlay::Crop {
                rect: tool.crop.rect(),
                frame_size: tool.crop.frame_size(),
            })
        }
    }

    fn sync_crop_input_texts(&mut self) {
        let Some(tool) = self.edit.active_tool.as_ref() else {
            return;
        };
        self.edit.width_text = format_crop_dim(&tool.crop, true);
        self.edit.height_text = format_crop_dim(&tool.crop, false);
    }

    pub(crate) fn open_crop_horizon_tool(&mut self) -> Task<Message> {
        if self.is_pdf_active() || self.is_non_rotate_save_busy() {
            return Task::none();
        }
        if let Some(task) = self.flush_rotation_before(AfterRotateFlush::OpenCropHorizon) {
            return task;
        }
        if self.has_pending_compress_changes() {
            self.edit.pending_unsaved = Some(PendingUnsavedAction::OpenCropHorizon);
            return Task::none();
        }
        self.compress.close_panel();
        if self.edit.active_tool.is_some() {
            return Task::none();
        }
        let Some(frame) = self.current_committed_rgba() else {
            return Task::none();
        };
        let orig_size = (frame.width, frame.height);
        self.edit.active_tool = Some(CropHorizonTool {
            crop: CropSession::new(frame.width, frame.height),
            horizon: HorizonSession::new(),
            orig_size,
            preview_proxy: None,
            preview_dirty: false,
            line_mode: false,
            line: None,
            apply_blink_since: None,
        });
        self.sync_crop_input_texts();
        self.fit_for_edit_tool();
        self.maybe_auto_open_sidebar_for_edit()
    }

    pub(crate) fn discard_active_edit_tool_for_switch(&mut self) -> Task<Message> {
        let restore_full = self
            .edit
            .active_tool
            .take()
            .is_some_and(|tool| tool.preview_dirty);
        if restore_full {
            return self
                .render_history_and_commit()
                .map_or_else(Task::none, |(_, task)| task);
        }
        Task::none()
    }

    pub(crate) fn request_exit_edit_mode(&mut self) -> Task<Message> {
        if self.is_save_busy() {
            return Task::none();
        }
        if self.has_uncommitted_changes() {
            self.edit.pending_unsaved = Some(PendingUnsavedAction::ExitEditMode);
            return Task::none();
        }
        self.force_exit_edit_mode(false)
    }

    pub(super) fn force_exit_edit_mode(&mut self, discard_edits: bool) -> Task<Message> {
        let was_dirty = self.has_unsaved_edits();
        let was_preview_dirty = self.is_horizon_preview_dirty();
        self.edit.active_tool = None;
        self.compress.close_panel();
        self.pdf_sign.close_panel();
        self.edit.pending_reopen_mode = None;
        self.maybe_restore_sidebar_after_edit();
        self.fitter
            .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
        self.fitter
            .clamp_pan(self.viewport_size, ReservedSpace::default());
        if discard_edits && was_dirty {
            self.edit.history.clear();
            if let Some(path) = self.active_path.clone() {
                return self.begin_load_file(path, TargetPage::Exact(self.current_page));
            }
            return self
                .render_history_and_commit()
                .map_or_else(Task::none, |(_, task)| task);
        }
        if was_preview_dirty {
            return self
                .render_history_and_commit()
                .map_or_else(Task::none, |(_, task)| task);
        }
        Task::none()
    }

    pub(crate) fn apply_active_edit_tool(&mut self) -> Task<Message> {
        self.apply_active_edit_tool_inner(true)
    }

    pub(crate) fn commit_active_edit_tool_without_reopen(&mut self) -> Task<Message> {
        self.apply_active_edit_tool_inner(false)
    }

    fn apply_active_edit_tool_inner(&mut self, allow_reopen: bool) -> Task<Message> {
        if self.is_save_busy() {
            return Task::none();
        }
        let reopen_spec = allow_reopen.then(|| self.active_reopen_spec()).flatten();
        let Some(tool) = self.edit.active_tool.take() else {
            return Task::none();
        };
        let has_horizon = !tool.horizon.is_identity();
        let has_crop = !tool.crop.is_full_frame();
        self.fitter
            .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
        if !has_horizon && !has_crop {
            if allow_reopen {
                self.edit.active_tool = Some(CropHorizonTool {
                    preview_dirty: false,
                    line: None,
                    apply_blink_since: None,
                    ..tool
                });
            } else {
                self.fitter
                    .clamp_pan(self.viewport_size, ReservedSpace::default());
            }
            if tool.preview_dirty {
                return self
                    .render_history_and_commit()
                    .map_or_else(Task::none, |(_, task)| task);
            }
            return Task::none();
        }
        if has_horizon {
            self.edit.history.push(
                EditOp::Horizon {
                    degrees: tool.horizon.degrees(),
                    auto_crop: tool.horizon.auto_crop(),
                },
                false,
            );
        }
        if has_crop {
            self.edit
                .history
                .push(EditOp::Crop(tool.crop.rect().to_crop_rect()), false);
        }
        let Some((_, commit_task)) = self.render_history_and_commit() else {
            return Task::none();
        };
        let osd = format_tool_apply_osd(
            has_horizon.then_some(tool.horizon.degrees()),
            has_crop.then(|| (tool.crop.rect().width, tool.crop.rect().height)),
        );
        if !osd.is_empty() {
            self.show_osd(osd);
        }
        if let Some(spec) = reopen_spec {
            self.reopen_crop_horizon_tool(spec);
        }
        commit_task
    }

    fn sync_after_horizon_change(&mut self) -> Task<Message> {
        let needs_proxy = self
            .edit
            .active_tool
            .as_ref()
            .is_some_and(|tool| !tool.horizon.is_identity() && tool.preview_proxy.is_none());
        let lazy_proxy = if needs_proxy {
            self.current_committed_rgba()
                .map(|frame| make_horizon_proxy(&frame))
        } else {
            None
        };
        let Some(tool) = self.edit.active_tool.as_mut() else {
            return Task::none();
        };
        if let Some(proxy) = lazy_proxy {
            tool.preview_proxy = Some(proxy);
        }
        let rotated_size = tool.horizon.output_dimensions(tool.orig_size);
        tool.crop.resize_frame(rotated_size);
        update_tool_apply_blink(tool);
        let is_identity = tool.horizon.is_identity();
        let was_dirty = tool.preview_dirty;
        if is_identity {
            tool.preview_dirty = false;
            self.sync_crop_input_texts();
            if was_dirty {
                let zoom = PendingImageZoom::FitEdit {
                    allow_upscale: self.image_fit_allows_upscale(),
                };
                return self
                    .render_history_and_commit_with_zoom(zoom)
                    .map_or_else(Task::none, |(_, task)| task);
            }
            return Task::none();
        }
        let Some(proxy) = tool.preview_proxy.as_ref() else {
            return Task::none();
        };
        let preview_input = bounded_horizon_preview_input(proxy, tool.horizon);
        let downscaled = tool.orig_size != (preview_input.width, preview_input.height);
        let degrees = tool.horizon.degrees();
        let auto_crop = tool.horizon.auto_crop();
        tool.preview_dirty = true;
        self.sync_crop_input_texts();
        let displayed =
            apply_edit_ops_rgba(&preview_input, &[EditOp::Horizon { degrees, auto_crop }]);
        self.svg_state.clear();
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
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.horizon.set_degrees(degrees);
            tool.line = None;
            return self.sync_after_horizon_change();
        }
        Task::none()
    }

    pub(crate) fn handle_horizon_step(&mut self, steps: i32) -> Task<Message> {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.horizon.step(steps);
            tool.line = None;
            return self.sync_after_horizon_change();
        }
        Task::none()
    }

    pub(crate) fn handle_horizon_auto_crop(&mut self) -> Task<Message> {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.horizon.set_auto_crop(!tool.horizon.auto_crop());
            return self.sync_after_horizon_change();
        }
        Task::none()
    }

    pub(crate) fn handle_toggle_horizon_line_mode(&mut self) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.line_mode = !tool.line_mode;
            tool.line = None;
        }
    }

    pub(crate) fn handle_horizon_line_update(&mut self, start: Point, end: Point) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.line = Some((start, end));
        }
    }

    pub(crate) fn handle_horizon_line_commit(&mut self, start: Point, end: Point) -> Task<Message> {
        let applied = if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.line = None;
            let ok = tool.horizon.apply_line((start.x, start.y), (end.x, end.y));
            if ok {
                tool.line_mode = false;
            }
            ok
        } else {
            false
        };
        if applied {
            return self.sync_after_horizon_change();
        }
        Task::none()
    }

    pub(crate) fn handle_crop_drag_start(&mut self, handle: CropHandle) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.crop.begin_drag(handle);
        }
    }

    pub(crate) fn handle_crop_drag_update(&mut self, dx: i32, dy: i32) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.crop.update_drag((dx, dy));
            self.sync_crop_input_texts();
        }
    }

    pub(crate) fn handle_crop_drag_end(&mut self) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.crop.end_drag();
            update_tool_apply_blink(tool);
            self.sync_crop_input_texts();
        }
    }

    pub(crate) fn handle_crop_preset(&mut self, preset: CropPreset) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.crop.set_preset(preset);
            update_tool_apply_blink(tool);
            self.sync_crop_input_texts();
        }
    }

    pub(crate) fn handle_crop_units(&mut self, units: CropUnits) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.crop.set_units(units);
            self.sync_crop_input_texts();
        }
    }

    pub(crate) fn handle_crop_width_input(&mut self, raw: &str) {
        let Some(tool) = self.edit.active_tool.as_ref() else {
            return;
        };
        let units = tool.crop.units();
        self.edit.width_text = match units {
            CropUnits::Pixels => sanitize_numeric_input(raw, false, 6),
            CropUnits::Millimeters => sanitize_numeric_input(raw, true, 8),
        };
        let Some(tool) = self.edit.active_tool.as_mut() else {
            return;
        };
        let session = &mut tool.crop;
        let applied = match units {
            CropUnits::Pixels => self
                .edit
                .width_text
                .parse::<u32>()
                .ok()
                .filter(|&v| v >= 1)
                .is_some_and(|val| {
                    session.set_width_px(val);
                    true
                }),
            CropUnits::Millimeters => self
                .edit
                .width_text
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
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
        update_tool_apply_blink(tool);
    }

    pub(crate) fn handle_crop_height_input(&mut self, raw: &str) {
        let Some(tool) = self.edit.active_tool.as_ref() else {
            return;
        };
        let units = tool.crop.units();
        self.edit.height_text = match units {
            CropUnits::Pixels => sanitize_numeric_input(raw, false, 6),
            CropUnits::Millimeters => sanitize_numeric_input(raw, true, 8),
        };
        let Some(tool) = self.edit.active_tool.as_mut() else {
            return;
        };
        let session = &mut tool.crop;
        let applied = match units {
            CropUnits::Pixels => self
                .edit
                .height_text
                .parse::<u32>()
                .ok()
                .filter(|&v| v >= 1)
                .is_some_and(|val| {
                    session.set_height_px(val);
                    true
                }),
            CropUnits::Millimeters => self
                .edit
                .height_text
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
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
        update_tool_apply_blink(tool);
    }

    pub(crate) fn handle_reset_active_tool(&mut self) -> Task<Message> {
        let Some(tool) = self.edit.active_tool.as_mut() else {
            return Task::none();
        };
        let units = tool.crop.units();
        let mut fresh_crop = CropSession::new(tool.orig_size.0, tool.orig_size.1);
        fresh_crop.set_units(units);
        tool.crop = fresh_crop;
        tool.horizon.reset();
        tool.line_mode = false;
        tool.line = None;
        tool.apply_blink_since = None;
        let was_dirty = tool.preview_dirty;
        tool.preview_dirty = false;
        self.sync_crop_input_texts();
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

    pub(crate) fn is_horizon_preview_dirty(&self) -> bool {
        self.edit
            .active_tool
            .as_ref()
            .is_some_and(|tool| tool.preview_dirty)
    }

    pub(crate) fn is_horizon_preview_downscaled(&self) -> bool {
        self.edit.active_tool.as_ref().is_some_and(|tool| {
            tool.preview_dirty
                && tool
                    .preview_proxy
                    .as_ref()
                    .is_some_and(|proxy| tool.orig_size != (proxy.width, proxy.height))
        })
    }
}

#[cfg(test)]
mod tests {
    use kadrj_viewer::{HorizonSession, RgbaFrame};

    use super::{
        HORIZON_PREVIEW_MAX_PIXELS, HORIZON_PREVIEW_MAX_SIDE, bounded_horizon_preview_input,
        make_horizon_proxy,
    };

    #[test]
    fn horizon_proxy_bounds_narrow_panoramas_and_expanded_45deg_output() {
        let panorama = RgbaFrame::new(10_000, 200, vec![0u8; 10_000 * 200 * 4]).unwrap();
        let pano_proxy = make_horizon_proxy(&panorama);
        assert!(pano_proxy.width <= HORIZON_PREVIEW_MAX_SIDE);
        assert!(
            u64::from(pano_proxy.width) * u64::from(pano_proxy.height)
                <= HORIZON_PREVIEW_MAX_PIXELS
        );

        let mut session = HorizonSession::new();
        session.set_degrees(45.0);
        session.set_auto_crop(false);
        let pano_in = bounded_horizon_preview_input(&pano_proxy, session);
        let (pw, ph) = session.output_dimensions((pano_in.width, pano_in.height));
        assert!(u64::from(pw) * u64::from(ph) <= HORIZON_PREVIEW_MAX_PIXELS);

        let square = RgbaFrame::new(2000, 2000, vec![0u8; 2000 * 2000 * 4]).unwrap();
        let sq_proxy = make_horizon_proxy(&square);
        let sq_in = bounded_horizon_preview_input(&sq_proxy, session);
        let (sw, sh) = session.output_dimensions((sq_in.width, sq_in.height));
        assert!(u64::from(sw) * u64::from(sh) <= HORIZON_PREVIEW_MAX_PIXELS);

        let tiny = RgbaFrame::new(1, 1, vec![255, 0, 0, 255]).unwrap();
        let tiny_proxy = make_horizon_proxy(&tiny);
        assert_eq!((tiny_proxy.width, tiny_proxy.height), (1, 1));
    }
}
