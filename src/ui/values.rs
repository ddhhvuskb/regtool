//! Central panel: search results, or the current key's value grid with
//! row selection, context menus and new key/value creation.
use crate::app::{App, ConfirmAction, EditDialog, PendingWrite, RenameDialog};
use crate::core::model::{RegPath, ValueData};
use egui::RichText;

pub const NEW_VALUE_KINDS: [&str; 6] = [
    "REG_SZ",
    "REG_EXPAND_SZ",
    "REG_MULTI_SZ",
    "REG_DWORD",
    "REG_QWORD",
    "REG_BINARY",
];

pub fn default_for_kind(kind: usize) -> ValueData {
    match kind {
        1 => ValueData::ExpandSz(String::new()),
        2 => ValueData::MultiSz(Vec::new()),
        3 => ValueData::Dword(0),
        4 => ValueData::Qword(0),
        5 => ValueData::Binary(Vec::new()),
        _ => ValueData::Sz(String::new()),
    }
}

pub fn draw(app: &mut App, ctx: &egui::Context) {
    egui::CentralPanel::default().show(ctx, |ui| {
        if !app.query.trim().is_empty() {
            search_results(app, ui);
        } else {
            value_grid(app, ui, ctx);
        }
    });
}

fn search_results(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        if app.search.running {
            ui.spinner();
            ui.label(format!(
                "{} {} {}",
                app.i18n.t("searching"),
                app.search.hits.len(),
                app.i18n.t("search_results")
            ));
            if ui.button(app.i18n.t("search_cancel")).clicked() {
                app.search.cancel();
            }
        } else {
            let mut text = format!("{} {}", app.search.hits.len(), app.i18n.t("search_results"));
            if let Some(stats) = &app.search.stats {
                text += &format!(
                    " · {} {} {}",
                    app.i18n.t("search_visited"),
                    stats.visited,
                    app.i18n.t("subkeys")
                );
                if stats.limit_reached {
                    text += &format!(" · {}", app.i18n.t("search_limit"));
                }
                if stats.cancelled {
                    text += &format!(" · {}", app.i18n.t("search_cancelled"));
                }
            }
            ui.label(RichText::new(text).strong());
        }
    });
    ui.separator();
    if app.search.hits.is_empty() && !app.search.running {
        ui.vertical_centered(|ui| {
            ui.add_space(60.0);
            ui.label(RichText::new(app.i18n.t("no_results")).weak().heading());
        });
        return;
    }
    let hits = app.search.hits.clone();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, 22.0, hits.len(), |ui, range| {
            for hit in &hits[range] {
                let text = format!("{}  —  {}", hit.path, hit.preview);
                if ui
                    .selectable_label(false, RichText::new(text).monospace().small())
                    .clicked()
                {
                    let target = RegPath(hit.path.clone());
                    app.query.clear();
                    app.search.clear();
                    app.navigate(target);
                    app.selected_value = hit.value_name.clone();
                }
            }
        });
}

fn value_grid(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let current = app.current.clone();
    let values = app.svc.backend.list_values(&current);
    let subkey_count = app.children(&current).map(|c| c.len()).unwrap_or(0);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(&current.0)
                .monospace()
                .strong()
                .color(if ui.visuals().dark_mode {
                    super::theme::ACCENT_DARK
                } else {
                    super::theme::ACCENT
                }),
        );
        if current.is_dangerous() {
            ui.label(
                RichText::new(format!("⚠ {}", app.i18n.t("dangerous")))
                    .color(super::theme::DANGER)
                    .strong(),
            );
        }
    });
    ui.separator();

    match values {
        Err(_) => {
            ui.vertical_centered(|ui| {
                ui.add_space(60.0);
                ui.label(RichText::new(app.i18n.t("access_denied")).weak().heading());
                if !crate::core::elevate::is_admin()
                    && ui.button(app.i18n.t("run_as_admin")).clicked()
                {
                    elevate(app, ctx);
                }
            });
        }
        Ok(values) => {
            ui.label(
                RichText::new(format!(
                    "{} {} · {} {}",
                    subkey_count,
                    app.i18n.t("subkeys"),
                    values.len(),
                    app.i18n.t("values")
                ))
                .weak()
                .small(),
            );
            if values.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(40.0);
                    ui.label(RichText::new(app.i18n.t("no_values")).weak());
                });
            } else {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Grid::new("values")
                            .striped(true)
                            .num_columns(3)
                            .min_col_width(140.0)
                            .show(ui, |ui| {
                                ui.strong(app.i18n.t("name"));
                                ui.strong(app.i18n.t("type"));
                                ui.strong(app.i18n.t("data"));
                                ui.end_row();
                                for v in &values {
                                    value_row(app, ui, ctx, &current, v);
                                }
                            });
                    });
            }
        }
    }

    ui.separator();
    create_row(app, ui);
}

fn value_row(
    app: &mut App,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    current: &RegPath,
    v: &crate::core::model::RegValue,
) {
    let selected = app.selected_value.as_deref() == Some(v.name.as_str());
    let name_text = if v.name.is_empty() {
        app.i18n.t("default_value")
    } else {
        v.name.clone()
    };
    let resp = ui.selectable_label(selected, &name_text);
    if resp.clicked() {
        app.selected_value = Some(v.name.clone());
    }
    if resp.double_clicked() && app.svc.edit_mode {
        app.edit_dialog = Some(EditDialog {
            path: current.clone(),
            name: v.name.clone(),
            text: v.data.editable_text(),
            original: v.data.clone(),
            error: None,
        });
    }
    resp.context_menu(|ui| value_menu(app, ui, ctx, current, v));
    let type_resp = ui.selectable_label(selected, RichText::new(v.data.type_name()).small());
    if type_resp.clicked() {
        app.selected_value = Some(v.name.clone());
    }
    type_resp.context_menu(|ui| value_menu(app, ui, ctx, current, v));
    let data_resp = ui.selectable_label(
        selected,
        RichText::new(v.data.display()).monospace().small(),
    );
    if data_resp.clicked() {
        app.selected_value = Some(v.name.clone());
    }
    data_resp.context_menu(|ui| value_menu(app, ui, ctx, current, v));
    ui.end_row();
}

fn value_menu(
    app: &mut App,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    current: &RegPath,
    v: &crate::core::model::RegValue,
) {
    if ui
        .add_enabled(app.svc.edit_mode, egui::Button::new(app.i18n.t("edit")))
        .clicked()
    {
        app.edit_dialog = Some(EditDialog {
            path: current.clone(),
            name: v.name.clone(),
            text: v.data.editable_text(),
            original: v.data.clone(),
            error: None,
        });
        ui.close_menu();
    }
    if ui
        .add_enabled(
            app.svc.edit_mode && !v.name.is_empty(),
            egui::Button::new(app.i18n.t("rename")),
        )
        .clicked()
    {
        app.rename_dialog = Some(RenameDialog {
            value_in: Some(current.clone()),
            target: current.clone(),
            from: v.name.clone(),
            to: v.name.clone(),
            error: None,
        });
        ui.close_menu();
    }
    ui.separator();
    if ui.button(app.i18n.t("copy_name")).clicked() {
        ctx.copy_text(v.name.clone());
        app.set_status(app.i18n.t("copied"));
        ui.close_menu();
    }
    if ui.button(app.i18n.t("copy_data")).clicked() {
        ctx.copy_text(v.data.display());
        app.set_status(app.i18n.t("copied"));
        ui.close_menu();
    }
    if ui.button(app.i18n.t("copy_path")).clicked() {
        ctx.copy_text(format!("{}\\{}", current.0, v.name));
        app.set_status(app.i18n.t("copied"));
        ui.close_menu();
    }
    ui.separator();
    if ui
        .add_enabled(
            app.svc.edit_mode,
            egui::Button::new(RichText::new(app.i18n.t("delete")).color(super::theme::DANGER)),
        )
        .clicked()
    {
        request_delete_value(app, current.clone(), v.name.clone());
        ui.close_menu();
    }
}

pub fn request_delete_value(app: &mut App, path: RegPath, name: String) {
    if app.settings.confirm_delete {
        app.confirm = Some(ConfirmAction::DeleteValue { path, name });
    } else {
        app.execute_pending(PendingWrite::DeleteValue { path, name }, false);
    }
}

fn create_row(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.add_enabled_ui(app.svc.edit_mode, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.new_name)
                    .hint_text(app.i18n.t("name_hint"))
                    .desired_width(200.0),
            );
            if ui.button(app.i18n.t("new_key")).clicked() {
                let name = app.new_name.trim().to_string();
                if !name.is_empty() {
                    let target = app.current.join(&name);
                    app.execute_pending(PendingWrite::CreateKey { path: target }, false);
                    app.new_name.clear();
                }
            }
            egui::ComboBox::from_id_salt("new_value_kind")
                .selected_text(NEW_VALUE_KINDS[app.new_value_kind])
                .show_ui(ui, |ui| {
                    for (i, kind) in NEW_VALUE_KINDS.iter().enumerate() {
                        ui.selectable_value(&mut app.new_value_kind, i, *kind);
                    }
                });
            if ui.button(app.i18n.t("new_value")).clicked() {
                let name = app.new_name.trim().to_string();
                let data = default_for_kind(app.new_value_kind);
                let path = app.current.clone();
                app.execute_pending(PendingWrite::SetValue { path, name, data }, false);
                app.new_name.clear();
            }
        });
        if !app.svc.edit_mode {
            ui.label(RichText::new(app.i18n.t("readonly_hint")).weak().small());
        }
    });
}

pub fn export_current(app: &mut App) {
    let path = app.current.clone();
    export_path(app, &path);
}

pub fn export_path(app: &mut App, path: &RegPath) {
    let text = app.svc.export_reg(path);
    let leaf: String = path
        .name()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    let dir = documents_dir();
    let file = dir.join(format!("regtool-{leaf}.reg"));
    match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&file, text)) {
        Ok(()) => app.set_status(format!("{} {}", app.i18n.t("exported"), file.display())),
        Err(e) => app.set_error(&format!("err_file_write: {e}")),
    }
}

fn documents_dir() -> std::path::PathBuf {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        return std::path::PathBuf::from(profile).join("Documents");
    }
    std::env::temp_dir()
}

pub fn elevate(app: &mut App, ctx: &egui::Context) {
    match crate::core::elevate::relaunch_as_admin() {
        Ok(true) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        Ok(false) => app.set_status(app.i18n.t("admin_hint")),
        Err(e) => app.set_error(&e),
    }
}
