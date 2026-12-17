//! Force-uninstall dialog: mode A/B, per-item leftover checkboxes,
//! second confirmation, live progress, verbatim step report.
use crate::app::App;
use crate::core::uninstall::UninstallMode;
use egui::RichText;

pub fn uninstall_dialog(app: &mut App, ctx: &egui::Context) {
    if app.poll_uninstall() {
        ctx.request_repaint();
    }
    let Some(mut dialog) = app.uninstall_dialog.take() else {
        return;
    };
    let mut keep_open = true;
    let mut start = false;
    egui::Window::new(RichText::new(app.i18n.t("uninstall_title")).color(super::theme::DANGER))
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(
                RichText::new(format!(
                    "{} {}",
                    dialog.app.display_name, dialog.app.version
                ))
                .strong(),
            );
            if dialog.app.is_system_core {
                ui.label(
                    RichText::new(app.i18n.t("app_system_core"))
                        .color(super::theme::DANGER)
                        .strong(),
                );
            }
            ui.radio_value(
                &mut dialog.mode,
                UninstallMode::RestoreDefault,
                app.i18n.t("uninstall_mode_restore"),
            );
            ui.radio_value(
                &mut dialog.mode,
                UninstallMode::KeepConfig,
                app.i18n.t("uninstall_mode_keep"),
            );
            if dialog.mode == UninstallMode::RestoreDefault {
                if dialog.restore_count == 0 {
                    ui.label(
                        RichText::new(app.i18n.t("uninstall_no_restore_record"))
                            .color(super::theme::DANGER)
                            .small(),
                    );
                } else {
                    ui.label(
                        RichText::new(format!(
                            "{} {}",
                            dialog.restore_count,
                            app.i18n.t("uninstall_restore_count")
                        ))
                        .small(),
                    );
                }
            }
            ui.separator();
            ui.label(app.i18n.t("uninstall_check_items"));
            egui::ScrollArea::vertical()
                .max_height(200.0)
                .show(ui, |ui| {
                    for (trace, checked) in &mut dialog.items {
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(checked, "");
                            ui.label(
                                RichText::new(app.i18n.t(trace.kind.i18n_key()))
                                    .weak()
                                    .small(),
                            );
                            let text = RichText::new(trace.label()).monospace().small();
                            ui.label(if trace.is_dangerous() {
                                text.color(super::theme::DANGER)
                            } else {
                                text
                            });
                        });
                    }
                });
            ui.label(
                RichText::new(format!(
                    "{}: {}",
                    app.i18n.t("app_uninstall_command"),
                    crate::core::uninstall::silent_command(&dialog.app)
                ))
                .monospace()
                .small()
                .weak(),
            );
            if let Some(err) = &dialog.error {
                ui.label(RichText::new(err).color(super::theme::DANGER));
            }
            if dialog.running {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(app.i18n.t("uninstall_running"));
                });
            }
            if let Some(report) = &dialog.report {
                report_view(app, ui, report);
            }
            ui.separator();
            ui.checkbox(&mut dialog.confirmed, app.i18n.t("uninstall_confirm_check"));
            ui.horizontal(|ui| {
                let can_run = dialog.confirmed
                    && !dialog.running
                    && dialog.report.is_none()
                    && app.svc.edit_mode;
                if ui
                    .add_enabled(
                        can_run,
                        egui::Button::new(
                            RichText::new(app.i18n.t("uninstall_run")).color(super::theme::DANGER),
                        ),
                    )
                    .clicked()
                {
                    start = true;
                }
                if ui.button(app.i18n.t("close")).clicked() && !dialog.running {
                    keep_open = false;
                }
            });
        });
    if keep_open {
        app.uninstall_dialog = Some(dialog);
    }
    if start {
        app.start_uninstall();
    }
}

fn report_view(app: &App, ui: &mut egui::Ui, report: &crate::core::uninstall::UninstallReport) {
    ui.label(RichText::new(app.i18n.t("uninstall_done")).strong());
    ui.label(
        RichText::new(format!(
            "{}: {}",
            app.i18n.t("uninstall_command_ran"),
            report.command
        ))
        .monospace()
        .small(),
    );
    match (&report.exit_code, &report.command_error) {
        (Some(code), _) => {
            ui.label(format!("{}: {code}", app.i18n.t("uninstall_exit_code")));
        }
        (None, Some(err)) => {
            ui.label(RichText::new(app.i18n.error(err)).color(super::theme::DANGER));
        }
        (None, None) => {}
    }
    for (key, items) in [
        ("uninstall_backups", &report.backups),
        ("uninstall_removed", &report.removed),
        ("uninstall_remove_failed", &report.remove_failed),
        ("uninstall_restored", &report.restored),
    ] {
        if !items.is_empty() {
            ui.label(RichText::new(app.i18n.t(key)).strong().small());
            for item in items {
                ui.label(RichText::new(item).monospace().small());
            }
        }
    }
    if report.restore_note_no_record {
        ui.label(
            RichText::new(app.i18n.t("uninstall_no_restore_record"))
                .small()
                .weak(),
        );
    }
    ui.label(
        RichText::new(app.i18n.t("uninstall_undo_note"))
            .weak()
            .small(),
    );
}
