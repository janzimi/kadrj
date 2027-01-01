//! Visual PDF signature workflow, adaptive signing panel, profile creator modal, and canvas overlay.

mod batch;
mod creator;
mod flow;
mod inspect_view;
mod overlay;
mod panel;
mod profile_io;

pub(crate) use self::batch::view_batch_sign_dialog;
pub(crate) use self::creator::view_pdf_sign_creator_dialog;
pub use self::flow::PdfSignMessage;
pub(crate) use self::flow::PdfSignState;
pub(crate) use self::inspect_view::{
    PdfHoveredSigOverlay, draw_pdf_hovered_sig, view_pdf_hovered_sig_pill, view_sig_inspect_dialog,
};
pub(crate) use self::overlay::{
    PdfPlacedStampOverlay, PdfStampDrag, StampPressOutcome, draw_pdf_placed_stamp,
    hover_stamp_cursor, stamp_drag_move_event, stamp_handle_cursor, try_start_stamp_interaction,
};
pub(crate) use self::panel::{view_pdf_sign_panel, view_pfx_password_dialog};
pub(crate) use self::profile_io::{view_export_profile_dialog, view_import_profile_dialog};
