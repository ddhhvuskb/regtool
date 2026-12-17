//! .reg import dialog: pick/drop a file, preview, then apply as one
//! undoable unit through core::service.
use crate::app::{App, ConfirmAction};
use egui::RichText;

pub fn import_dialog(app: &mut App, ctx: &egui::Context) {
    let Some(mut dialog) = app.import_dialog.take() else {
        return;
    };
    let mut keep_open = true;
    let mut apply_clicked = false;
    egui::Window::new(app.i18n.t("import"))
        .collapsible(false)
        .default_width(520.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(app.i18n.t("import_file_hint")).weak().small());
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut dialog.file_path)
                        .hint_text(app.i18n.t("import_path_hint"))
                        .desired_width(360.0),
                );
                if ui.button(app.i18n.t("import_preview")).clicked() {
                    load_import(app, &mut dialog);
                }
            });
            if let Some(err) = &dialog.error {
                ui.label(RichText::new(err).color(super::theme::DANGER).small());
            }
            if let Some(preview) = &dialog.preview {
                ui.separator();
                ui.label(format!(
                    "{} {} · {} {} · {} {} · {} {}",
                    preview.keys_to_set,
                    app.i18n.t("import_keys_set"),
                    preview.values_to_set,
                    app.i18n.t("import_values_set"),
                    preview.values_to_delete,
                    app.i18n.t("import_values_delete"),
                    preview.keys_to_delete,
                    app.i18n.t("import_keys_delete"),
                ));
                if !preview.dangerous_paths.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "⚠ {}: {}",
                            app.i18n.t("import_dangerous"),
                            preview.dangerous_paths.join(", ")
                        ))
                        .color(super::theme::DANGER)
                        .small(),
                    );
                }
                if !preview.unknown_roots.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "{}: {}",
                            app.i18n.t("import_unknown"),
                            preview.unknown_roots.join(", ")
                        ))
                        .color(super::theme::DANGER)
                        .small(),
                    );
                }
            }
            ui.horizontal(|ui| {
                let can_apply =
                    dialog.preview.as_ref().is_some_and(|p| !p.is_empty()) && app.svc.edit_mode;
                if ui
                    .add_enabled(can_apply, egui::Button::new(app.i18n.t("import_apply")))
                    .clicked()
                {
                    apply_clicked = true;
                    keep_open = false;
                }
                if !app.svc.edit_mode {
                    ui.label(RichText::new(app.i18n.t("readonly_hint")).weak().small());
                }
                if ui.button(app.i18n.t("cancel")).clicked() {
                    keep_open = false;
                }
            });
        });
    if apply_clicked {
        app.import_dialog = Some(dialog);
        apply_import(app, false);
    } else if keep_open {
        app.import_dialog = Some(dialog);
    }
}

/// Load + preview a .reg file into the import dialog (also used for
/// drag-and-drop onto the window).
pub fn load_import_file(app: &mut App, path: &str) {
    let mut dialog = crate::app::ImportDialog {
        file_path: path.to_string(),
        entries: None,
        preview: None,
        error: None,
    };
    load_import(app, &mut dialog);
    app.import_dialog = Some(dialog);
}

/// A .reg export is text; anything past this is not one, and reading
/// it whole on the UI thread would freeze the window.
const MAX_IMPORT_BYTES: u64 = 64 * 1024 * 1024;

fn load_import(app: &mut App, dialog: &mut crate::app::ImportDialog) {
    let path = dialog.file_path.trim().trim_matches('"');
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_IMPORT_BYTES) {
        dialog.error = Some(format!(
            "{}: > {} MB",
            app.i18n.t("err_file_read"),
            MAX_IMPORT_BYTES / (1024 * 1024)
        ));
        return;
    }
    match std::fs::read(path) {
        Ok(bytes) => {
            let text = crate::core::regfile::decode_reg_bytes(&bytes);
            match app.svc.preview_import(&text) {
                Ok((entries, preview)) => {
                    dialog.entries = Some(entries);
                    dialog.preview = Some(preview);
                    dialog.error = None;
                }
                Err(e) => dialog.error = Some(e),
            }
        }
        Err(e) => dialog.error = Some(format!("{}: {e}", app.i18n.t("err_file_read"))),
    }
}

pub fn apply_import(app: &mut App, confirmed: bool) {
    let Some(dialog) = app.import_dialog.take() else {
        return;
    };
    let Some(entries) = dialog.entries else {
        app.import_dialog = Some(dialog);
        return;
    };
    match app.svc.apply_import(&entries, confirmed) {
        Ok(n) => {
            app.set_status(format!("{} ({n})", app.i18n.t("imported")));
            app.invalidate_cache();
        }
        Err(e) if e == "err_dangerous" && !confirmed => {
            // Put the dialog back and ask for dangerous confirmation.
            app.import_dialog = Some(crate::app::ImportDialog {
                file_path: dialog.file_path,
                entries: Some(entries),
                preview: dialog.preview,
                error: None,
            });
            app.confirm = Some(ConfirmAction::Import);
        }
        Err(e) => {
            app.set_error(&e);
            app.import_dialog = Some(crate::app::ImportDialog {
                file_path: dialog.file_path,
                entries: Some(entries),
                preview: dialog.preview,
                error: None,
            });
        }
    }
}
