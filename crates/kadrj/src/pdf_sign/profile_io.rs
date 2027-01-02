//! Portable `.kadrj-sig.json` profile/library export & selective import dialogs and handlers.

use std::path::{Path, PathBuf};

use iced::alignment::Vertical;
use iced::widget::{Column, Row, Space, button, column, container, row, scrollable, text};
use iced::{Background, Border, Color, Element, Length, Padding, Task};
use kadrj_platform::{NotificationCategory, SignatureBundleEntryInfo, SignatureStore};
use kadrj_resizer::fs_ops::save_bytes_atomic;
use kadrj_ui::{
    ButtonTone, IconName, ModalDialogSpec, SegmentedOption, ToastTone, UiTheme, action_button,
    hairline_h, icon, modal_dialog_custom, segmented_control, toggle_switch,
};
use kadrj_viewer::{generate_signature_id, load_signature_png};
use rust_i18n::t;

use super::PdfSignMessage;
use super::flow::PfxPasswordAction;
use crate::app::{KadrjApp, Message};
use crate::notifications::ToastNotice;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportScope {
    SingleProfile,
    FullLibrary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportContent {
    FullBundle,
    PartialNoPfx,
    RawPfxOnly,
    PublicCerOnly,
}

#[derive(Debug, Clone)]
pub enum ProfileIoMessage {
    CloseExport,
    SetExportScope(ExportScope),
    SetExportContent(ExportContent),
    ConfirmExport,
    ExportDestPicked(u64, Option<PathBuf>),
    ImportFilePicked(u64, Option<PathBuf>),
    CloseImport,
    ToggleImportEntry(usize),
    ToggleImportPfx,
    ConfirmImport,
}

#[derive(Debug, Clone)]
pub(crate) struct ExportProfileDialogState {
    pub(crate) profile_id: String,
    pub(crate) profile_name: String,
    pub(crate) has_pfx: bool,
    pub(crate) scope: ExportScope,
    pub(crate) content: ExportContent,
}

#[derive(Debug, Clone)]
pub(crate) struct ImportProfileDialogState {
    pub(crate) src_path: PathBuf,
    pub(crate) entries: Vec<SignatureBundleEntryInfo>,
    pub(crate) selected: Vec<bool>,
    pub(crate) include_pfx: bool,
}

fn wrap_io(msg: ProfileIoMessage) -> Message {
    Message::PdfSign(PdfSignMessage::ProfileIo(msg))
}

pub(super) fn sanitize_export_stem(profile_name: &str, fallback: &str) -> String {
    let cleaned: String = profile_name
        .trim()
        .chars()
        .map(|ch| {
            if matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let stem = cleaned.trim_matches([' ', '.']);
    if stem.is_empty() {
        fallback.to_string()
    } else {
        stem.to_string()
    }
}

fn view_export_options_body<'a>(
    ui: &UiTheme,
    dlg: &'a ExportProfileDialogState,
    total_profiles: usize,
) -> Element<'a, Message> {
    let scope_opts = [
        SegmentedOption::new(ExportScope::SingleProfile, t!("sign.export_scope_current")),
        SegmentedOption::new(
            ExportScope::FullLibrary,
            format!("{} ({total_profiles})", t!("sign.export_scope_all")),
        ),
    ];
    let mut content_opts = vec![
        SegmentedOption::new(ExportContent::FullBundle, t!("sign.export_content_full")),
        SegmentedOption::new(
            ExportContent::PartialNoPfx,
            t!("sign.export_content_partial"),
        ),
    ];
    if dlg.scope == ExportScope::SingleProfile && dlg.has_pfx {
        content_opts.push(SegmentedOption::new(
            ExportContent::RawPfxOnly,
            t!("sign.export_content_pfx"),
        ));
        content_opts.push(SegmentedOption::new(
            ExportContent::PublicCerOnly,
            t!("sign.export_content_cer"),
        ));
    }
    let hint_key = match dlg.content {
        ExportContent::FullBundle => "sign.export_hint_full",
        ExportContent::PartialNoPfx => "sign.export_hint_partial",
        ExportContent::RawPfxOnly => "sign.export_hint_pfx",
        ExportContent::PublicCerOnly => "sign.export_hint_cer",
    };
    let mut body = Column::new().spacing(10);
    if dlg.scope == ExportScope::SingleProfile {
        body = body.push(
            text(format!(
                "{}: {}",
                t!("sign.batch_active_profile"),
                dlg.profile_name
            ))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.semibold)
            .color(ui.palette.text_primary.to_iced()),
        );
    }
    if total_profiles > 1 {
        body = body.push(
            column![
                text(t!("sign.export_scope_label").into_owned())
                    .size(ui.tokens.text.micro)
                    .color(ui.palette.text_muted.to_iced()),
                segmented_control(ui, &scope_opts, &dlg.scope, |scope| {
                    wrap_io(ProfileIoMessage::SetExportScope(scope))
                }),
            ]
            .spacing(5),
        );
    }
    body.push(
        column![
            text(t!("sign.export_content_label").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
            segmented_control(ui, &content_opts, &dlg.content, |content| {
                wrap_io(ProfileIoMessage::SetExportContent(content))
            }),
        ]
        .spacing(5),
    )
    .push(
        text(t!(hint_key).into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
    )
    .into()
}

#[must_use]
pub(crate) fn view_export_profile_dialog<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let Some(dlg) = app.pdf_sign.export_dialog.as_ref() else {
        return Space::new().into();
    };
    let busy = app.pdf_sign.is_busy();
    let total_profiles = app.pdf_sign.store.profiles().len();
    let footer = row![
        action_button(
            ui,
            t!("edit.cancel"),
            None,
            ButtonTone::Secondary,
            Some(wrap_io(ProfileIoMessage::CloseExport)),
        ),
        action_button(
            ui,
            t!("sign.export_confirm_btn"),
            Some(IconName::Save),
            ButtonTone::Primary,
            (!busy).then(|| wrap_io(ProfileIoMessage::ConfirmExport)),
        ),
    ]
    .spacing(8)
    .align_y(Vertical::Center);

    let modal_width = ui
        .tokens
        .scaled(580.0)
        .min((app.window_size.width - 32.0).max(320.0));
    modal_dialog_custom(
        ui,
        ModalDialogSpec {
            title: t!("sign.export_dialog_title").into_owned(),
            title_icon: Some(IconName::Save),
            header_actions: None,
            body: view_export_options_body(ui, dlg, total_profiles),
            footer: Some(footer.into()),
            on_close: Some((
                wrap_io(ProfileIoMessage::CloseExport),
                t!("btn.close").into_owned(),
            )),
            max_width: Some(modal_width),
            max_height: None,
        },
    )
}

fn view_import_entry_row<'a>(
    ui: &UiTheme,
    entry: &'a SignatureBundleEntryInfo,
    checked: bool,
    idx: usize,
) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.14);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let idle_border = ui.palette.border.to_iced();
    let fg = if checked {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_primary.to_iced()
    };
    let radius = ui.tokens.radius.sm;
    let mut line = Row::new().spacing(8).align_y(Vertical::Center);
    line = line.push(icon(
        IconName::Check,
        ui.tokens.scaled(13.0),
        if checked {
            ui.palette.accent_fg.to_iced()
        } else {
            Color::TRANSPARENT
        },
    ));
    line = line.push(
        text(&entry.name)
            .size(ui.tokens.text.caption)
            .font(if checked {
                ui.tokens.fonts.semibold
            } else {
                ui.tokens.fonts.regular
            })
            .color(fg)
            .width(Length::Fill),
    );
    if entry.has_pfx {
        line = line.push(
            text(t!("sign.badge_ep").into_owned())
                .size(ui.tokens.text.micro)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.accent_fg.to_iced()),
        );
    }
    button(line)
        .width(Length::Fill)
        .padding(Padding::from([6.0, 8.0]))
        .on_press(wrap_io(ProfileIoMessage::ToggleImportEntry(idx)))
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(if checked {
                    accent_soft
                } else if hovered {
                    hover_bg
                } else {
                    Color::TRANSPARENT
                })),
                border: Border {
                    color: if checked { accent_border } else { idle_border },
                    width: 1.0,
                    radius: radius.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

#[must_use]
pub(crate) fn view_import_profile_dialog<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let Some(dlg) = app.pdf_sign.import_dialog.as_ref() else {
        return Space::new().into();
    };
    let selected_count = dlg.selected.iter().filter(|&&v| v).count();
    let any_pfx = dlg.entries.iter().any(|entry| entry.has_pfx);

    let mut list = Column::new().spacing(5);
    for (idx, entry) in dlg.entries.iter().enumerate() {
        let checked = dlg.selected.get(idx).copied().unwrap_or(false);
        list = list.push(view_import_entry_row(ui, entry, checked, idx));
    }
    let list_el: Element<'a, Message> = if dlg.entries.len() > 6 {
        scrollable(container(list).width(Length::Fill).padding(Padding {
            top: 0.0,
            right: 12.0,
            bottom: 2.0,
            left: 0.0,
        }))
        .width(Length::Fill)
        .height(Length::Fixed(ui.tokens.scaled(236.0)))
        .into()
    } else {
        list.into()
    };

    let mut body = column![
        text(t!("sign.import_select_hint").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
        list_el,
    ]
    .spacing(10);
    if any_pfx {
        body = body.push(hairline_h(ui)).push(
            row![
                text(t!("sign.import_include_pfx").into_owned())
                    .size(ui.tokens.text.caption)
                    .color(ui.palette.text_primary.to_iced()),
                Space::new().width(Length::Fill),
                toggle_switch(
                    ui,
                    dlg.include_pfx,
                    Some(wrap_io(ProfileIoMessage::ToggleImportPfx)),
                ),
            ]
            .align_y(Vertical::Center),
        );
    }

    let confirm_label = if selected_count > 1 {
        format!("{} ({selected_count})", t!("sign.import_confirm_btn"))
    } else {
        t!("sign.import_confirm_btn").into_owned()
    };
    let footer = row![
        action_button(
            ui,
            t!("edit.cancel"),
            None,
            ButtonTone::Secondary,
            Some(wrap_io(ProfileIoMessage::CloseImport)),
        ),
        action_button(
            ui,
            confirm_label,
            Some(IconName::Check),
            ButtonTone::Primary,
            (selected_count > 0).then(|| wrap_io(ProfileIoMessage::ConfirmImport)),
        ),
    ]
    .spacing(8)
    .align_y(Vertical::Center);

    let modal_width = ui
        .tokens
        .scaled(480.0)
        .min((app.window_size.width - 32.0).max(320.0));
    modal_dialog_custom(
        ui,
        ModalDialogSpec {
            title: t!("sign.import_dialog_title").into_owned(),
            title_icon: Some(IconName::FolderOpen),
            header_actions: None,
            body: body.into(),
            footer: Some(footer.into()),
            on_close: Some((
                wrap_io(ProfileIoMessage::CloseImport),
                t!("btn.close").into_owned(),
            )),
            max_width: Some(modal_width),
            max_height: None,
        },
    )
}

impl KadrjApp {
    pub(super) fn open_export_profile_dialog(&mut self, profile_id: &str) {
        if self.pdf_sign.is_busy() {
            return;
        }
        let Some(profile) = self.pdf_sign.store.get(profile_id) else {
            return;
        };
        self.pdf_sign.pending_delete_id = None;
        self.pdf_sign.export_dialog = Some(ExportProfileDialogState {
            profile_id: profile.id.clone(),
            profile_name: profile.name.clone(),
            has_pfx: profile.pfx_path.is_some(),
            scope: ExportScope::SingleProfile,
            content: ExportContent::FullBundle,
        });
    }

    fn start_export_save_dialog(&mut self) -> Task<Message> {
        if self.pdf_sign.is_busy() {
            return Task::none();
        }
        let Some(dlg) = self.pdf_sign.export_dialog.as_ref() else {
            return Task::none();
        };
        let generation = self.media_generation;
        self.pdf_sign.dialog_generation = Some(generation);
        let (filter_name, exts, suggested) = match dlg.content {
            ExportContent::RawPfxOnly => {
                let stem = sanitize_export_stem(&dlg.profile_name, "certificate");
                ("PKCS#12 (*.pfx)", &["pfx"][..], format!("{stem}.pfx"))
            }
            ExportContent::PublicCerOnly => {
                let stem = sanitize_export_stem(&dlg.profile_name, "certificate");
                (
                    "X.509 Certificate (*.cer)",
                    &["cer"][..],
                    format!("{stem}.cer"),
                )
            }
            ExportContent::FullBundle | ExportContent::PartialNoPfx => {
                if dlg.scope == ExportScope::FullLibrary {
                    (
                        "KadrJ Signature",
                        &["json"][..],
                        "kadrj-signatures.kadrj-sig.json".to_string(),
                    )
                } else {
                    let stem = sanitize_export_stem(&dlg.profile_name, "signature");
                    (
                        "KadrJ Signature",
                        &["json"][..],
                        format!("{stem}.kadrj-sig.json"),
                    )
                }
            }
        };
        Task::perform(
            async move {
                rfd::AsyncFileDialog::new()
                    .add_filter(filter_name, exts)
                    .set_file_name(suggested)
                    .save_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            move |picked| wrap_io(ProfileIoMessage::ExportDestPicked(generation, picked)),
        )
    }

    pub(super) fn write_exported_cer_file(&mut self, dest_path: &Path, cert_der: &[u8]) {
        match save_bytes_atomic(cert_der, dest_path) {
            Ok(()) => {
                let file_name = dest_path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Success,
                        t!("sign.cer_exported_toast"),
                    )
                    .with_body(file_name),
                );
            }
            Err(err) => {
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Alerts,
                        ToastTone::Danger,
                        t!("edit.save_failed"),
                    )
                    .with_body(err.to_string()),
                );
            }
        }
    }

    fn handle_export_dest_picked(
        &mut self,
        generation: u64,
        picked: Option<PathBuf>,
    ) -> Task<Message> {
        if self.pdf_sign.dialog_generation == Some(generation) {
            self.pdf_sign.dialog_generation = None;
        }
        let Some(dest_path) = picked else {
            return Task::none();
        };
        let Some(dlg) = self.pdf_sign.export_dialog.take() else {
            return Task::none();
        };
        if dlg.scope == ExportScope::SingleProfile && dlg.content == ExportContent::PublicCerOnly {
            let Some(profile) = self.pdf_sign.store.get(&dlg.profile_id).cloned() else {
                return Task::none();
            };
            return match self
                .resolve_pfx_for_profile(&profile, PfxPasswordAction::ExportCer(dest_path.clone()))
            {
                Ok(Some(identity)) => {
                    self.write_exported_cer_file(&dest_path, &identity.cert_der);
                    Task::none()
                }
                Ok(None) => Task::none(),
                Err(task) => task,
            };
        }
        let include_pfx = dlg.content == ExportContent::FullBundle;
        let result: std::io::Result<String> = match (dlg.scope, dlg.content) {
            (ExportScope::SingleProfile, ExportContent::RawPfxOnly) => self
                .pdf_sign
                .store
                .export_profile_pfx(&dlg.profile_id, &dest_path)
                .map(|()| String::new()),
            (ExportScope::SingleProfile, _) => self
                .pdf_sign
                .store
                .export_profile_bundle_with_options(&dlg.profile_id, &dest_path, include_pfx)
                .map(|()| {
                    if include_pfx && dlg.has_pfx {
                        t!("sign.profile_with_pfx_note").into_owned()
                    } else {
                        String::new()
                    }
                }),
            (ExportScope::FullLibrary, _) => self
                .pdf_sign
                .store
                .export_library_bundle(&dest_path, include_pfx)
                .map(|count| format!("{count}")),
        };
        match result {
            Ok(extra) => {
                let file_name = dest_path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let body = if extra.is_empty() {
                    file_name
                } else {
                    format!("{file_name} · {extra}")
                };
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Success,
                        t!("sign.profile_exported_toast"),
                    )
                    .with_body(body),
                );
            }
            Err(err) => {
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Alerts,
                        ToastTone::Danger,
                        t!("edit.save_failed"),
                    )
                    .with_body(err.to_string()),
                );
            }
        }
        Task::none()
    }

    pub(super) fn start_import_signature_profile(&mut self) -> Task<Message> {
        if self.pdf_sign.is_busy() {
            return Task::none();
        }
        let generation = self.media_generation;
        self.pdf_sign.dialog_generation = Some(generation);
        Task::perform(
            async move {
                rfd::AsyncFileDialog::new()
                    .add_filter("KadrJ Signature", &["json"])
                    .pick_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            move |picked| wrap_io(ProfileIoMessage::ImportFilePicked(generation, picked)),
        )
    }

    fn handle_import_file_picked(&mut self, generation: u64, picked: Option<PathBuf>) {
        if self.pdf_sign.dialog_generation == Some(generation) {
            self.pdf_sign.dialog_generation = None;
        }
        let Some(src_path) = picked else {
            return;
        };
        match SignatureStore::inspect_bundle(&src_path) {
            Ok(entries) => {
                let selected = vec![true; entries.len()];
                let include_pfx = entries.iter().any(|entry| entry.has_pfx);
                self.pdf_sign.import_dialog = Some(ImportProfileDialogState {
                    src_path,
                    entries,
                    selected,
                    include_pfx,
                });
            }
            Err(err) => {
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Warning,
                        t!("sign.import_profile_failed"),
                    )
                    .with_body(err.to_string()),
                );
            }
        }
    }

    fn handle_import_bundle_confirm(&mut self) {
        let Some(dlg) = self.pdf_sign.import_dialog.take() else {
            return;
        };
        let selected_indices: Vec<usize> = dlg
            .selected
            .iter()
            .enumerate()
            .filter_map(|(idx, &on)| on.then_some(idx))
            .collect();
        if selected_indices.is_empty() {
            return;
        }
        let imported = match self.pdf_sign.store.import_bundle_selected(
            &dlg.src_path,
            &selected_indices,
            dlg.include_pfx,
            generate_signature_id,
        ) {
            Ok(list) => list,
            Err(err) => {
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Warning,
                        t!("sign.import_profile_failed"),
                    )
                    .with_body(err.to_string()),
                );
                return;
            }
        };
        let mut first_id: Option<String> = None;
        let mut loaded_count = 0usize;
        let mut first_decode_err: Option<String> = None;
        for profile in imported {
            let img_path = self.pdf_sign.store.profile_image_path(&profile);
            let frame = match load_signature_png(&img_path) {
                Ok(frame) => frame,
                Err(err) => {
                    if first_decode_err.is_none() {
                        first_decode_err = Some(err.to_string());
                    }
                    let _ = self.pdf_sign.store.remove(&profile.id);
                    continue;
                }
            };
            if let Some(fac_path) = self.pdf_sign.store.profile_facsimile_path(&profile)
                && let Ok(fac_frame) = load_signature_png(&fac_path)
            {
                self.pdf_sign
                    .facsimiles
                    .insert(profile.id.clone(), fac_frame);
            }
            self.pdf_sign.cache_profile_frame(&profile.id, frame);
            if first_id.is_none() {
                first_id = Some(profile.id.clone());
            }
            loaded_count += 1;
        }
        if let Some(id) = first_id {
            self.pdf_sign.active_profile_id = Some(id.clone());
            self.config.signatures.last_profile_id = Some(id.clone());
            self.persist();
            self.place_signature_for_profile(&id, self.current_page);
            self.notify_toast(ToastNotice::new(
                NotificationCategory::Editing,
                ToastTone::Success,
                format!("{}: {loaded_count}", t!("sign.profile_imported_toast")),
            ));
        } else {
            let mut notice = ToastNotice::new(
                NotificationCategory::Editing,
                ToastTone::Warning,
                t!("sign.import_profile_failed"),
            );
            if let Some(err) = first_decode_err {
                notice = notice.with_body(err);
            }
            self.notify_toast(notice);
        }
    }

    pub(super) fn handle_profile_io_message(&mut self, msg: ProfileIoMessage) -> Task<Message> {
        match msg {
            ProfileIoMessage::CloseExport => {
                self.pdf_sign.export_dialog = None;
                Task::none()
            }
            ProfileIoMessage::SetExportScope(scope) => {
                if let Some(dlg) = self.pdf_sign.export_dialog.as_mut() {
                    dlg.scope = scope;
                    if scope == ExportScope::FullLibrary
                        && matches!(
                            dlg.content,
                            ExportContent::RawPfxOnly | ExportContent::PublicCerOnly
                        )
                    {
                        dlg.content = ExportContent::FullBundle;
                    }
                }
                Task::none()
            }
            ProfileIoMessage::SetExportContent(content) => {
                if let Some(dlg) = self.pdf_sign.export_dialog.as_mut() {
                    dlg.content = content;
                }
                Task::none()
            }
            ProfileIoMessage::ConfirmExport => self.start_export_save_dialog(),
            ProfileIoMessage::ExportDestPicked(gen_id, picked) => {
                self.handle_export_dest_picked(gen_id, picked)
            }
            ProfileIoMessage::ImportFilePicked(gen_id, picked) => {
                self.handle_import_file_picked(gen_id, picked);
                Task::none()
            }
            ProfileIoMessage::CloseImport => {
                self.pdf_sign.import_dialog = None;
                Task::none()
            }
            ProfileIoMessage::ToggleImportEntry(idx) => {
                if let Some(dlg) = self.pdf_sign.import_dialog.as_mut()
                    && let Some(slot) = dlg.selected.get_mut(idx)
                {
                    *slot = !*slot;
                }
                Task::none()
            }
            ProfileIoMessage::ToggleImportPfx => {
                if let Some(dlg) = self.pdf_sign.import_dialog.as_mut() {
                    dlg.include_pfx = !dlg.include_pfx;
                }
                Task::none()
            }
            ProfileIoMessage::ConfirmImport => {
                self.handle_import_bundle_confirm();
                Task::none()
            }
        }
    }
}
