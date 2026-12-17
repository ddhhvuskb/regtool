//! Drawing layer, split by panel. UI reads app state and calls app/core
//! services; it contains no registry logic of its own.
pub mod dialogs;
pub mod force_window;
pub mod health_window;
pub mod import_dialog;
pub mod map_window;
pub mod snapshot_window;
pub mod theme;
pub mod top_bar;
pub mod trace_window;
pub mod tree;
pub mod uninstall_dialog;
pub mod values;
pub mod windows;

use crate::app::App;
use egui::RichText;

pub fn draw(app: &mut App, ctx: &egui::Context) {
    let dark = app
        .settings
        .dark
        .unwrap_or_else(|| ctx.style().visuals.dark_mode);
    theme::apply(ctx, dark, app.settings.font_size);

    if app.search.poll()
        || app.poll_trace()
        || app.poll_health()
        || app.poll_snapshot()
        || app.poll_force()
        || app.poll_map()
    {
        ctx.request_repaint();
    }
    handle_dropped_files(app, ctx);
    handle_shortcuts(app, ctx);

    top_bar::draw(app, ctx);
    status_bar(app, ctx);
    tree::draw(app, ctx);
    values::draw(app, ctx);
    dialogs::draw(app, ctx);
    trace_window::trace_window(app, ctx);
    health_window::health_window(app, ctx);
    snapshot_window::snapshot_window(app, ctx);
    force_window::force_window(app, ctx);
    map_window::map_window(app, ctx);
    uninstall_dialog::uninstall_dialog(app, ctx);
}

fn handle_dropped_files(app: &mut App, ctx: &egui::Context) {
    let dropped: Vec<String> = ctx.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .filter_map(|f| f.path.as_ref().map(|p| p.to_string_lossy().to_string()))
            .collect()
    });
    if let Some(path) = dropped.into_iter().next() {
        import_dialog::load_import_file(app, &path);
    }
}

fn handle_shortcuts(app: &mut App, ctx: &egui::Context) {
    // Don't steal keys while typing in a text field, except Escape.
    let typing = ctx.memory(|m| m.focused().is_some());
    let (ctrl_f, ctrl_l, ctrl_z, f5, f2, delete, escape, alt_left, alt_right, alt_up) =
        ctx.input(|i| {
            (
                i.modifiers.ctrl && i.key_pressed(egui::Key::F),
                i.modifiers.ctrl && i.key_pressed(egui::Key::L),
                i.modifiers.ctrl && i.key_pressed(egui::Key::Z),
                i.key_pressed(egui::Key::F5),
                i.key_pressed(egui::Key::F2),
                i.key_pressed(egui::Key::Delete),
                i.key_pressed(egui::Key::Escape),
                i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft),
                i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight),
                i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp),
            )
        });
    if ctrl_f {
        app.focus_search = true;
    }
    if ctrl_l {
        app.focus_goto = true;
    }
    if escape {
        if app.confirm.is_some() {
            app.confirm = None;
        } else if !app.query.is_empty() {
            app.query.clear();
            app.search.clear();
        }
    }
    if typing {
        return;
    }
    if ctrl_z {
        app.undo();
    }
    if f5 {
        app.invalidate_cache();
    }
    if alt_left {
        app.back();
    }
    if alt_right {
        app.forward();
    }
    if alt_up {
        app.up();
    }
    if delete && app.svc.edit_mode {
        if let Some(name) = app.selected_value.clone() {
            values::request_delete_value(app, app.current.clone(), name);
        }
    }
    if f2 && app.svc.edit_mode {
        if let Some(name) = app.selected_value.clone() {
            if !name.is_empty() {
                app.rename_dialog = Some(crate::app::RenameDialog {
                    value_in: Some(app.current.clone()),
                    target: app.current.clone(),
                    from: name.clone(),
                    to: name,
                    error: None,
                });
            }
        }
    }
}

fn status_bar(app: &mut App, ctx: &egui::Context) {
    egui::TopBottomPanel::bottom("status")
        .frame(
            egui::Frame::none()
                .fill(ctx.style().visuals.panel_fill)
                .inner_margin(egui::Margin::symmetric(12.0, 5.0)),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let mode = if app.svc.edit_mode {
                    RichText::new(app.i18n.t("edit_mode"))
                        .color(theme::DANGER)
                        .strong()
                        .small()
                } else {
                    RichText::new(app.i18n.t("read_only")).small()
                };
                ui.label(mode);
                ui.separator();
                ui.label(
                    RichText::new(if app.svc.backend.wow64_32() {
                        app.i18n.t("view_32")
                    } else {
                        app.i18n.t("view_64")
                    })
                    .small(),
                );
                ui.separator();
                ui.label(
                    RichText::new(if crate::core::elevate::is_admin() {
                        app.i18n.t("admin_yes")
                    } else {
                        app.i18n.t("admin_no")
                    })
                    .small(),
                );
                ui.separator();
                let subkeys = app
                    .children(&app.current.clone())
                    .map(|c| c.len())
                    .unwrap_or(0);
                let values = app
                    .svc
                    .backend
                    .list_values(&app.current)
                    .map(|v| v.len())
                    .unwrap_or(0);
                ui.label(
                    RichText::new(format!(
                        "{} {} · {} {}",
                        subkeys,
                        app.i18n.t("subkeys"),
                        values,
                        app.i18n.t("values")
                    ))
                    .small()
                    .weak(),
                );
                if app.search.running {
                    ui.separator();
                    ui.spinner();
                    ui.label(
                        RichText::new(format!(
                            "{} {} {}",
                            app.i18n.t("searching"),
                            app.search.hits.len(),
                            app.i18n.t("search_results")
                        ))
                        .small(),
                    );
                }
                if !app.status.is_empty() {
                    ui.separator();
                    ui.label(if app.status_is_error {
                        RichText::new(&app.status).color(theme::DANGER).small()
                    } else {
                        RichText::new(&app.status).small()
                    });
                }
            });
        });
}
