//! Left panel: lazy registry tree (cached children), favorites, recent.
use crate::app::{App, ConfirmAction, PendingWrite, RenameDialog};
use crate::core::model::{RegPath, ROOTS};
use egui::RichText;

pub fn draw(app: &mut App, ctx: &egui::Context) {
    egui::SidePanel::left("tree")
        .resizable(true)
        .default_width(320.0)
        .min_width(220.0)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(6.0);
                for root in ROOTS {
                    tree_node(app, ui, ctx, &RegPath::root(root), 0);
                }
                ui.add_space(8.0);
                ui.separator();
                favorites(app, ui);
                ui.add_space(8.0);
                ui.separator();
                recent(app, ui);
            });
        });
}

fn tree_node(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, path: &RegPath, depth: usize) {
    let expanded = app.expanded.contains(&path.0);
    let selected = app.current == *path;
    ui.horizontal(|ui| {
        ui.add_space(depth as f32 * 14.0);
        let arrow = if expanded { "▾" } else { "▸" };
        if ui.small_button(arrow).clicked() {
            toggle(app, path);
        }
        let label = if path.is_root() {
            RichText::new(path.name()).strong()
        } else {
            RichText::new(path.name())
        };
        let resp = ui.selectable_label(selected, label);
        if resp.clicked() {
            app.navigate(path.clone());
        }
        if resp.double_clicked() {
            toggle(app, path);
        }
        resp.context_menu(|ui| key_menu(app, ui, ctx, path));
    });
    if expanded {
        match app.children(path) {
            Ok(children) => {
                if children.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space((depth + 1) as f32 * 14.0 + 20.0);
                        ui.label(RichText::new(app.i18n.t("no_subkeys")).weak().small());
                    });
                }
                for child in children {
                    tree_node(app, ui, ctx, &path.join(&child), depth + 1);
                }
            }
            Err(_) => {
                ui.horizontal(|ui| {
                    ui.add_space((depth + 1) as f32 * 14.0 + 20.0);
                    ui.label(
                        RichText::new(app.i18n.t("access_denied"))
                            .weak()
                            .small()
                            .color(super::theme::DANGER),
                    );
                });
            }
        }
    }
}

fn toggle(app: &mut App, path: &RegPath) {
    if app.expanded.contains(&path.0) {
        app.expanded.remove(&path.0);
    } else {
        app.expanded.insert(path.0.clone());
    }
}

/// Right-click menu for a tree key. Also reused for the current key.
pub fn key_menu(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, path: &RegPath) {
    if ui.button(app.i18n.t("open")).clicked() {
        app.navigate(path.clone());
        ui.close_menu();
    }
    if ui.button(app.i18n.t("copy_path")).clicked() {
        ctx.copy_text(path.0.clone());
        app.set_status(app.i18n.t("copied"));
        ui.close_menu();
    }
    let is_fav = app.settings.is_favorite(&path.0);
    if ui
        .button(if is_fav {
            app.i18n.t("remove_favorite")
        } else {
            app.i18n.t("add_favorite")
        })
        .clicked()
    {
        if is_fav {
            app.settings.remove_favorite(&path.0);
        } else {
            app.settings.add_favorite(&path.0);
        }
        ui.close_menu();
    }
    if ui.button(app.i18n.t("export_key")).clicked() {
        super::values::export_path(app, path);
        ui.close_menu();
    }
    ui.separator();
    if ui
        .add_enabled(
            app.svc.edit_mode,
            egui::Button::new(app.i18n.t("rename_key")),
        )
        .clicked()
    {
        app.rename_dialog = Some(RenameDialog {
            value_in: None,
            target: path.clone(),
            from: path.name().to_string(),
            to: path.name().to_string(),
            error: None,
        });
        ui.close_menu();
    }
    if ui
        .add_enabled(
            app.svc.edit_mode && !path.is_root(),
            egui::Button::new(RichText::new(app.i18n.t("delete_key")).color(super::theme::DANGER)),
        )
        .clicked()
    {
        if app.settings.confirm_delete {
            app.confirm = Some(ConfirmAction::DeleteKey { path: path.clone() });
        } else {
            app.execute_pending(PendingWrite::DeleteKey { path: path.clone() }, false);
        }
        ui.close_menu();
    }
}

fn favorites(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("★ {}", app.i18n.t("favorites"))).strong());
        if !app.settings.favorites.is_empty()
            && ui.small_button(app.i18n.t("clear_favorites")).clicked()
        {
            app.settings.favorites.clear();
            app.settings.save();
        }
    });
    if app.settings.favorites.is_empty() {
        ui.label(RichText::new(app.i18n.t("no_favorites")).weak().small());
    }
    let favs = app.settings.favorites.clone();
    for (i, fav) in favs.iter().enumerate() {
        ui.horizontal(|ui| {
            let short = RegPath(fav.clone()).name().to_string();
            if ui
                .selectable_label(app.current.0 == *fav, &short)
                .on_hover_text(fav)
                .clicked()
            {
                app.goto(fav);
            }
            if ui.small_button("↑").clicked() {
                app.settings.move_favorite(i, -1);
            }
            if ui.small_button("↓").clicked() {
                app.settings.move_favorite(i, 1);
            }
            if ui.small_button("✕").clicked() {
                app.settings.remove_favorite(fav);
            }
        });
    }
}

fn recent(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(app.i18n.t("recent")).strong());
        if !app.settings.recent.is_empty() && ui.small_button(app.i18n.t("clear_recent")).clicked()
        {
            app.settings.recent.clear();
            app.settings.save();
        }
    });
    if app.settings.recent.is_empty() {
        ui.label(RichText::new(app.i18n.t("no_recent")).weak().small());
    }
    let recent = app.settings.recent.clone();
    for entry in recent.iter().take(12) {
        let short = RegPath(entry.clone()).name().to_string();
        if ui
            .selectable_label(app.current.0 == *entry, &short)
            .on_hover_text(entry)
            .clicked()
        {
            app.goto(entry);
        }
    }
}
