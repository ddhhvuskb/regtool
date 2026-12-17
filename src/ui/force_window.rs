//! Standalone force-uninstall tool: every installed app, searchable
//! and sortable, with traces and the same two-mode uninstall flow
//! as the trace window (shared dialog, shared safety guards).
use crate::app::tools_state::AppSort;
use crate::app::App;
use crate::core::uninstall::UninstallMode;
use egui::RichText;

fn format_size(kb: u64) -> String {
    if kb == 0 {
        "—".into()
    } else if kb >= 1024 * 1024 {
        format!("{:.1} GB", kb as f64 / (1024.0 * 1024.0))
    } else if kb >= 1024 {
        format!("{:.0} MB", kb as f64 / 1024.0)
    } else {
        format!("{kb} KB")
    }
}

pub fn force_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_force {
        return;
    }
    let mut open = true;
    egui::Window::new(app.i18n.t("force_title"))
        .open(&mut open)
        .default_width(880.0)
        .default_height(580.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(app.i18n.t("force_hint")).weak().small());
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut app.force.query)
                        .hint_text(app.i18n.t("force_search_hint"))
                        .desired_width(260.0),
                );
                ui.label(RichText::new(app.i18n.t("force_sort")).weak().small());
                ui.radio_value(
                    &mut app.force.sort,
                    AppSort::Name,
                    app.i18n.t("force_sort_name"),
                );
                ui.radio_value(
                    &mut app.force.sort,
                    AppSort::Size,
                    app.i18n.t("force_sort_size"),
                );
                ui.radio_value(
                    &mut app.force.sort,
                    AppSort::InstallDate,
                    app.i18n.t("force_sort_date"),
                );
                if app.force.loading {
                    ui.spinner();
                } else if ui.button(app.i18n.t("refresh")).clicked() {
                    app.refresh_force_apps();
                }
                ui.label(
                    RichText::new(format!(
                        "{} {}",
                        app.force.visible().len(),
                        app.i18n.t("force_apps")
                    ))
                    .weak()
                    .small(),
                );
            });
            ui.separator();
            ui.columns(2, |cols| {
                app_list(app, &mut cols[0]);
                app_detail(app, &mut cols[1]);
            });
        });
    app.show_force = open;
}

fn app_list(app: &mut App, ui: &mut egui::Ui) {
    let visible = app.force.visible();
    let mut picked: Option<usize> = None;
    egui::ScrollArea::vertical()
        .id_salt("force_apps")
        .max_height(430.0)
        .show_rows(ui, 34.0, visible.len(), |ui, range| {
            for &i in &visible[range] {
                let entry = &app.force.apps[i];
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 34.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let title = if entry.is_system_core {
                            RichText::new(&entry.display_name).color(super::theme::DANGER)
                        } else {
                            RichText::new(&entry.display_name)
                        };
                        if ui
                            .selectable_label(app.force.selected == Some(i), title)
                            .clicked()
                        {
                            picked = Some(i);
                        }
                        ui.label(
                            RichText::new(format!(
                                "{} · {} · {}",
                                entry.publisher,
                                format_size(entry.estimated_size_kb),
                                entry.install_date
                            ))
                            .weak()
                            .small(),
                        );
                    },
                );
            }
        });
    if let Some(i) = picked {
        app.select_force_app(i);
    }
}

fn app_detail(app: &mut App, ui: &mut egui::Ui) {
    let Some(index) = app.force.selected else {
        ui.label(RichText::new(app.i18n.t("force_pick")).weak());
        return;
    };
    let Some(entry) = app.force.apps.get(index).cloned() else {
        return;
    };
    ui.label(RichText::new(&entry.display_name).strong().size(16.0));
    if entry.is_system_core {
        ui.label(
            RichText::new(app.i18n.t("app_system_core"))
                .color(super::theme::DANGER)
                .strong(),
        );
    }
    for (key, value) in [
        ("app_publisher", entry.publisher.clone()),
        ("app_version", entry.version.clone()),
        ("app_install_date", entry.install_date.clone()),
        ("force_size", format_size(entry.estimated_size_kb)),
        ("app_install_location", entry.install_location.clone()),
        ("app_uninstall_command", entry.command().to_string()),
    ] {
        if !value.is_empty() && value != "—" {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(app.i18n.t(key)).weak().small());
                ui.label(RichText::new(&value).monospace().small());
            });
        }
    }
    ui.add_space(4.0);
    ui.label(RichText::new(app.i18n.t("app_traces")).strong().small());
    if app.force.traces.is_empty() {
        ui.label(RichText::new(app.i18n.t("app_no_traces")).weak().small());
    }
    let traces = app.force.traces.clone();
    egui::ScrollArea::vertical()
        .id_salt("force_traces")
        .max_height(150.0)
        .show(ui, |ui| {
            for trace in &traces {
                ui.horizontal_wrapped(|ui| {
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
    ui.add_space(6.0);
    if !app.svc.edit_mode {
        ui.label(
            RichText::new(app.i18n.t("uninstall_readonly"))
                .color(super::theme::DANGER)
                .small(),
        );
    }
    ui.add_enabled_ui(app.svc.edit_mode, |ui| {
        if ui
            .button(RichText::new(app.i18n.t("uninstall_restore")).color(super::theme::DANGER))
            .clicked()
        {
            app.open_uninstall_for(entry.clone(), UninstallMode::RestoreDefault);
        }
        if ui
            .button(RichText::new(app.i18n.t("uninstall_keep")).color(super::theme::DANGER))
            .clicked()
        {
            app.open_uninstall_for(entry.clone(), UninstallMode::KeepConfig);
        }
    });
    if ui.button(app.i18n.t("ai_copy_app")).clicked() {
        if let Some(text) = app.ai_context_selected_app() {
            ui.ctx().copy_text(text);
            app.set_status(app.i18n.t("ai_copied"));
        }
    }
    ui.label(
        RichText::new(app.i18n.t("uninstall_undo_note"))
            .weak()
            .small(),
    );
}
