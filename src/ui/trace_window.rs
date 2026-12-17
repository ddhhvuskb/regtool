//! Change-trace window: timeline of changes (newest first) climbing
//! to the linked app card, plus the force-uninstall entry points.
//! Confidence and evidence are always shown — inference is labelled.
use crate::app::App;
use crate::core::apps::Confidence;
use crate::core::journal::format_timestamp;
use crate::core::model::RegPath;
use crate::core::uninstall::UninstallMode;
use egui::RichText;

pub fn trace_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_trace {
        return;
    }
    let mut open = true;
    egui::Window::new(app.i18n.t("trace_title"))
        .open(&mut open)
        .default_width(860.0)
        .default_height(560.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(app.i18n.t("trace_hint")).weak().small());
            ui.horizontal(|ui| {
                if ui
                    .radio_value(
                        &mut app.trace.scan_all,
                        false,
                        app.i18n.t("trace_scan_current"),
                    )
                    .changed()
                    || ui
                        .radio_value(&mut app.trace.scan_all, true, app.i18n.t("trace_scan_all"))
                        .changed()
                {
                    app.refresh_trace();
                }
                if app.trace.scanning {
                    ui.spinner();
                    ui.label(
                        RichText::new(format!(
                            "{} {}",
                            app.i18n.t("trace_scanning"),
                            app.trace.scan_progress
                        ))
                        .weak()
                        .small(),
                    );
                    if ui.button(app.i18n.t("cancel")).clicked() {
                        app.cancel_trace();
                    }
                } else if ui.button(app.i18n.t("trace_rescan")).clicked() {
                    app.refresh_trace();
                }
                if let Some(tl) = &app.trace.timeline {
                    ui.label(
                        RichText::new(format!(
                            "{} {} {}",
                            tl.scanned,
                            app.i18n.t("trace_scanned"),
                            if tl.cancelled {
                                app.i18n.t("trace_cancelled")
                            } else if tl.truncated {
                                app.i18n.t("trace_truncated")
                            } else {
                                String::new()
                            }
                        ))
                        .weak()
                        .small(),
                    );
                }
            });
            ui.separator();
            ui.columns(2, |cols| {
                timeline_column(app, &mut cols[0]);
                app_column(app, &mut cols[1]);
            });
        });
    app.show_trace = open;
}

fn confidence_color(c: Confidence) -> egui::Color32 {
    match c {
        Confidence::Certain => egui::Color32::from_rgb(0x2e, 0x7d, 0x32),
        Confidence::Likely => egui::Color32::from_rgb(0xb2, 0x6a, 0x00),
        Confidence::Possible => egui::Color32::from_rgb(0x8a, 0x6d, 0x00),
        Confidence::Unknown => egui::Color32::GRAY,
    }
}

fn timeline_column(app: &mut App, ui: &mut egui::Ui) {
    ui.label(RichText::new(app.i18n.t("trace_timeline")).strong());
    let Some(timeline) = &app.trace.timeline else {
        return;
    };
    if timeline.events.is_empty() {
        ui.label(RichText::new(app.i18n.t("trace_no_events")).weak());
        return;
    }
    // Virtualized rows: only visible events are laid out, however
    // many the scan retained. Clicks are collected, then applied
    // after the borrow of the timeline ends.
    let mut clicked: Option<(String, Option<usize>)> = None;
    let row_height = 46.0;
    egui::ScrollArea::vertical()
        .id_salt("trace_timeline")
        .max_height(430.0)
        .show_rows(ui, row_height, timeline.events.len(), |ui, range| {
            for event in &timeline.events[range] {
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), row_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format_timestamp(event.epoch))
                                    .monospace()
                                    .small()
                                    .weak(),
                            );
                            ui.label(
                                RichText::new(app.i18n.t(event.confidence.i18n_key()))
                                    .color(confidence_color(event.confidence))
                                    .strong()
                                    .small(),
                            );
                            if event.from_journal {
                                ui.label(
                                    RichText::new(app.i18n.t("trace_from_journal"))
                                        .small()
                                        .weak(),
                                );
                            }
                            if let Some(linked) =
                                event.app_index.and_then(|i| app.trace.apps.get(i))
                            {
                                ui.label(
                                    RichText::new(format!("↳ {}", linked.display_name))
                                        .small()
                                        .weak(),
                                );
                            }
                        });
                        let label = if event.summary.is_empty() {
                            event.path.clone()
                        } else {
                            format!("{} — {}", event.path, event.summary)
                        };
                        if ui
                            .add(
                                egui::Label::new(RichText::new(label).monospace().small())
                                    .truncate()
                                    .sense(egui::Sense::click()),
                            )
                            .on_hover_text(format!(
                                "{}\n{}",
                                event.path,
                                app.i18n.t(event.evidence.i18n_key())
                            ))
                            .clicked()
                        {
                            clicked = Some((event.path.clone(), event.app_index));
                        }
                    },
                );
            }
        });
    if let Some((path, app_index)) = clicked {
        // Climb: locate the key, surface the linked app.
        if let Some(p) = RegPath::parse(&path) {
            if app.svc.backend.key_exists(&p) {
                app.navigate(p);
            }
        }
        if let Some(i) = app_index {
            app.select_app(i);
        }
    }
}

fn app_column(app: &mut App, ui: &mut egui::Ui) {
    ui.label(RichText::new(app.i18n.t("app_card")).strong());
    // App picker: every installed app, so the user can also start
    // from the app side instead of from a change.
    let mut picked: Option<usize> = None;
    egui::ScrollArea::vertical()
        .id_salt("trace_apps")
        .max_height(150.0)
        .show_rows(ui, 20.0, app.trace.apps.len(), |ui, range| {
            for i in range {
                let name = &app.trace.apps[i].display_name;
                if ui
                    .selectable_label(app.trace.selected_app == Some(i), name)
                    .clicked()
                {
                    picked = Some(i);
                }
            }
        });
    if let Some(i) = picked {
        app.select_app(i);
    }
    ui.separator();
    let Some(index) = app.trace.selected_app else {
        return;
    };
    let Some(linked) = app.trace.apps.get(index).cloned() else {
        return;
    };
    if linked.is_system_core {
        ui.label(
            RichText::new(app.i18n.t("app_system_core"))
                .color(super::theme::DANGER)
                .strong(),
        );
    }
    for (key, value) in [
        ("app_publisher", &linked.publisher),
        ("app_version", &linked.version),
        ("app_install_date", &linked.install_date),
        ("app_install_location", &linked.install_location),
        ("app_uninstall_command", &linked.command().to_string()),
    ] {
        if !value.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(app.i18n.t(key)).weak().small());
                ui.label(RichText::new(value).monospace().small());
            });
        }
    }
    ui.add_space(4.0);
    ui.label(RichText::new(app.i18n.t("app_traces")).strong().small());
    if app.trace.traces.is_empty() {
        ui.label(RichText::new(app.i18n.t("app_no_traces")).weak().small());
    }
    let traces = app.trace.traces.clone();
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
            app.open_uninstall(UninstallMode::RestoreDefault);
        }
        if ui
            .button(RichText::new(app.i18n.t("uninstall_keep")).color(super::theme::DANGER))
            .clicked()
        {
            app.open_uninstall(UninstallMode::KeepConfig);
        }
    });
    ui.label(
        RichText::new(app.i18n.t("uninstall_undo_note"))
            .weak()
            .small(),
    );
}
