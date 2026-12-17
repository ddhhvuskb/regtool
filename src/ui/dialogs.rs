//! Modal dialogs: edit value, rename, confirm, journal, settings, import.
use crate::app::{App, ConfirmAction, PendingWrite};
use crate::core::model::ValueData;
use crate::core::validate;
use egui::RichText;

pub fn draw(app: &mut App, ctx: &egui::Context) {
    edit_dialog(app, ctx);
    rename_dialog(app, ctx);
    confirm_dialog(app, ctx);
    super::windows::journal_window(app, ctx);
    super::windows::settings_window(app, ctx);
    super::import_dialog::import_dialog(app, ctx);
}

fn edit_dialog(app: &mut App, ctx: &egui::Context) {
    let Some(mut dialog) = app.edit_dialog.take() else {
        return;
    };
    let mut keep_open = true;
    let title = format!(
        "{} {}",
        app.i18n.t("edit"),
        if dialog.name.is_empty() {
            app.i18n.t("default_value")
        } else {
            dialog.name.clone()
        }
    );
    egui::Window::new(title)
        .collapsible(false)
        .resizable(true)
        .default_width(480.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(dialog.original.type_name()).weak().small());
            let multiline = matches!(
                dialog.original,
                ValueData::MultiSz(_) | ValueData::Binary(_) | ValueData::Sz(_)
            );
            let edit = if multiline {
                egui::TextEdit::multiline(&mut dialog.text)
                    .desired_width(440.0)
                    .desired_rows(6)
                    .font(egui::TextStyle::Monospace)
            } else {
                egui::TextEdit::singleline(&mut dialog.text)
                    .desired_width(440.0)
                    .font(egui::TextStyle::Monospace)
            };
            ui.add(edit);
            let hint_key = match dialog.original {
                ValueData::Dword(_) => Some("edit_hint_dword"),
                ValueData::Qword(_) => Some("edit_hint_qword"),
                ValueData::Binary(_) => Some("edit_hint_binary"),
                ValueData::MultiSz(_) => Some("edit_hint_multi"),
                _ => None,
            };
            if let Some(key) = hint_key {
                ui.label(RichText::new(app.i18n.t(key)).weak().small());
            }
            // Live validation so mistakes are visible before saving.
            let parsed = validate::parse_like(&dialog.original, &dialog.text);
            if let Err(key) = &parsed {
                ui.label(
                    RichText::new(app.i18n.t(key))
                        .color(super::theme::DANGER)
                        .small(),
                );
            }
            if let Some(err) = &dialog.error {
                ui.label(RichText::new(err).color(super::theme::DANGER).small());
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(parsed.is_ok(), egui::Button::new(app.i18n.t("ok")))
                    .clicked()
                {
                    if let Ok(data) = parsed {
                        let write = PendingWrite::SetValue {
                            path: dialog.path.clone(),
                            name: dialog.name.clone(),
                            data,
                        };
                        app.execute_pending(write, false);
                        keep_open = false;
                    }
                }
                if ui.button(app.i18n.t("cancel")).clicked() {
                    keep_open = false;
                }
            });
        });
    if keep_open {
        app.edit_dialog = Some(dialog);
    }
}

fn rename_dialog(app: &mut App, ctx: &egui::Context) {
    let Some(mut dialog) = app.rename_dialog.take() else {
        return;
    };
    let mut keep_open = true;
    egui::Window::new(app.i18n.t("rename"))
        .collapsible(false)
        .show(ctx, |ui| {
            ui.label(RichText::new(&dialog.from).monospace().weak().small());
            ui.add(
                egui::TextEdit::singleline(&mut dialog.to)
                    .desired_width(320.0)
                    .font(egui::TextStyle::Monospace),
            );
            if let Some(err) = &dialog.error {
                ui.label(RichText::new(err).color(super::theme::DANGER).small());
            }
            ui.horizontal(|ui| {
                let valid = !dialog.to.trim().is_empty() && dialog.to.trim() != dialog.from;
                if ui
                    .add_enabled(valid, egui::Button::new(app.i18n.t("ok")))
                    .clicked()
                {
                    let write = match &dialog.value_in {
                        Some(path) => PendingWrite::RenameValue {
                            path: path.clone(),
                            from: dialog.from.clone(),
                            to: dialog.to.trim().to_string(),
                        },
                        None => PendingWrite::RenameKey {
                            from: dialog.target.clone(),
                            to_name: dialog.to.trim().to_string(),
                        },
                    };
                    app.execute_pending(write, false);
                    keep_open = false;
                }
                if ui.button(app.i18n.t("cancel")).clicked() {
                    keep_open = false;
                }
            });
        });
    if keep_open {
        app.rename_dialog = Some(dialog);
    }
}

fn confirm_dialog(app: &mut App, ctx: &egui::Context) {
    let Some(action) = app.confirm.clone() else {
        return;
    };
    let (title, body) = match &action {
        ConfirmAction::DeleteValue { path, name } => (
            app.i18n.t("delete"),
            format!("{path} \\ {name}\n{}", app.i18n.t("confirm_delete")),
        ),
        ConfirmAction::DeleteKey { path } => (
            app.i18n.t("delete_key"),
            format!("{path}\n{}", app.i18n.t("confirm_delete")),
        ),
        ConfirmAction::DangerousWrite(_) => {
            (app.i18n.t("dangerous"), app.i18n.t("dangerous_confirm"))
        }
        ConfirmAction::Import => (app.i18n.t("import"), app.i18n.t("dangerous_confirm")),
    };
    egui::Window::new(RichText::new(title).color(super::theme::DANGER))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(body);
            ui.horizontal(|ui| {
                if ui
                    .button(RichText::new(app.i18n.t("ok")).color(super::theme::DANGER))
                    .clicked()
                {
                    app.confirm = None;
                    match action {
                        ConfirmAction::DeleteValue { path, name } => {
                            app.execute_pending(PendingWrite::DeleteValue { path, name }, false)
                        }
                        ConfirmAction::DeleteKey { path } => {
                            app.execute_pending(PendingWrite::DeleteKey { path }, false)
                        }
                        ConfirmAction::DangerousWrite(write) => app.execute_pending(*write, true),
                        ConfirmAction::Import => super::import_dialog::apply_import(app, true),
                    }
                }
                if ui.button(app.i18n.t("cancel")).clicked() {
                    app.confirm = None;
                }
            });
        });
}
