//! Snapshot window: capture the current subtree, pick a saved
//! snapshot, compare it against the live registry, export the
//! diff report. Capture/compare run in app::features_state on a
//! background thread; this file only draws.
use crate::app::features_state::DiffRow;
use crate::app::App;
use crate::core::model::RegPath;
use crate::core::snapshot::ChangeKind;
use egui::RichText;

fn kind_color(kind: ChangeKind) -> egui::Color32 {
    match kind {
        ChangeKind::Added => egui::Color32::from_rgb(0x2e, 0x7d, 0x32),
        ChangeKind::Removed => super::theme::DANGER,
        ChangeKind::Modified => egui::Color32::from_rgb(0xb2, 0x6a, 0x00),
    }
}

pub fn snapshot_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_snapshot {
        return;
    }
    let mut open = true;
    egui::Window::new(app.i18n.t("snapshot_title"))
        .open(&mut open)
        .default_width(860.0)
        .default_height(580.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(app.i18n.t("snapshot_hint")).weak().small());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(app.i18n.t("snapshot_root")).weak().small());
                ui.label(RichText::new(&app.current.0).monospace().small());
            });
            ui.horizontal(|ui| {
                if app.snapshot.busy {
                    ui.spinner();
                    ui.label(
                        RichText::new(format!(
                            "{} {}",
                            app.i18n.t("snapshot_working"),
                            app.snapshot.progress
                        ))
                        .weak()
                        .small(),
                    );
                    if ui.button(app.i18n.t("cancel")).clicked() {
                        app.cancel_snapshot();
                    }
                } else {
                    if ui.button(app.i18n.t("snapshot_take")).clicked() {
                        app.take_snapshot();
                    }
                    if ui.button(app.i18n.t("refresh")).clicked() {
                        app.refresh_snapshot_files();
                    }
                    let can_compare = app.snapshot.selected.is_some();
                    if ui
                        .add_enabled(
                            can_compare,
                            egui::Button::new(app.i18n.t("snapshot_compare")),
                        )
                        .clicked()
                    {
                        app.compare_snapshot();
                    }
                    let can_export = app.snapshot.diff.is_some();
                    if ui
                        .add_enabled(can_export, egui::Button::new(app.i18n.t("snapshot_export")))
                        .clicked()
                    {
                        app.export_diff_report();
                    }
                }
            });
            ui.separator();
            ui.columns(2, |cols| {
                file_column(app, &mut cols[0]);
                diff_column(app, &mut cols[1]);
            });
        });
    app.show_snapshot = open;
}

fn file_column(app: &mut App, ui: &mut egui::Ui) {
    ui.label(RichText::new(app.i18n.t("snapshot_saved_list")).strong());
    if app.snapshot.files.is_empty() {
        ui.label(RichText::new(app.i18n.t("snapshot_none")).weak().small());
        return;
    }
    let mut picked: Option<usize> = None;
    egui::ScrollArea::vertical()
        .id_salt("snapshot_files")
        .max_height(400.0)
        .show_rows(ui, 20.0, app.snapshot.files.len(), |ui, range| {
            for i in range {
                let name = app.snapshot.files[i]
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                if ui
                    .selectable_label(
                        app.snapshot.selected == Some(i),
                        RichText::new(name).monospace().small(),
                    )
                    .clicked()
                {
                    picked = Some(i);
                }
            }
        });
    if let Some(i) = picked {
        app.snapshot.selected = Some(i);
    }
}

fn diff_column(app: &mut App, ui: &mut egui::Ui) {
    ui.label(RichText::new(app.i18n.t("snapshot_diff")).strong());
    let Some(diff) = &app.snapshot.diff else {
        ui.label(RichText::new(app.i18n.t("snapshot_no_diff")).weak().small());
        return;
    };
    ui.label(
        RichText::new(format!(
            "{} {} · {} {} · {} {}",
            app.i18n.t("diff_added_keys"),
            diff.added_keys.len(),
            app.i18n.t("diff_removed_keys"),
            diff.removed_keys.len(),
            app.i18n.t("diff_value_changes"),
            diff.value_changes.len(),
        ))
        .weak()
        .small(),
    );
    if let (Some(old), Some(new)) = (&app.snapshot.compared_old, &app.snapshot.compared_new) {
        ui.label(
            RichText::new(format!(
                "{} {} → {}",
                app.i18n.t("snapshot_root"),
                old.created_at,
                new.created_at
            ))
            .weak()
            .small(),
        );
        if old.truncated || new.truncated {
            ui.label(
                RichText::new(app.i18n.t("snapshot_truncated"))
                    .color(super::theme::DANGER)
                    .small(),
            );
        }
    }
    if diff.is_empty() {
        ui.label(RichText::new(app.i18n.t("diff_no_changes")).strong());
        return;
    }
    let mut clicked: Option<String> = None;
    let row_height = 46.0;
    egui::ScrollArea::vertical()
        .id_salt("snapshot_diff_rows")
        .max_height(360.0)
        .show_rows(ui, row_height, app.snapshot.rows.len(), |ui, range| {
            for row in &app.snapshot.rows[range] {
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), row_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let (kind, headline, detail) = match row {
                            DiffRow::AddedKey(path) => {
                                (ChangeKind::Added, path.clone(), String::new())
                            }
                            DiffRow::RemovedKey(path) => {
                                (ChangeKind::Removed, path.clone(), String::new())
                            }
                            DiffRow::Value {
                                path,
                                name,
                                kind,
                                old,
                                new,
                            } => {
                                let display_name = if name.is_empty() {
                                    "(Default)"
                                } else {
                                    name.as_str()
                                };
                                (
                                    *kind,
                                    format!("{path} \\ {display_name}"),
                                    format!("{old} → {new}"),
                                )
                            }
                        };
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(app.i18n.t(kind.i18n_key()))
                                    .color(kind_color(kind))
                                    .strong()
                                    .small(),
                            );
                            if ui
                                .add(
                                    egui::Label::new(RichText::new(&headline).monospace().small())
                                        .truncate()
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_text(&headline)
                                .clicked()
                            {
                                clicked = Some(row.path().to_string());
                            }
                        });
                        if !detail.is_empty() {
                            ui.add(
                                egui::Label::new(RichText::new(&detail).monospace().small().weak())
                                    .truncate(),
                            );
                        }
                    },
                );
            }
        });
    if let Some(path) = clicked {
        if let Some(p) = RegPath::parse(&path) {
            if app.svc.backend.key_exists(&p) {
                app.navigate(p);
            } else if let Some(parent) = p.parent() {
                // Removed key: land on its parent instead of nowhere.
                if app.svc.backend.key_exists(&parent) {
                    app.navigate(parent);
                }
            }
        }
    }
}
