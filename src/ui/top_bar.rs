//! Top bar: navigation, address bar with autocomplete, edit-mode toggle,
//! search box with scope/filter options.
use crate::app::{App, ImportDialog};
use egui::RichText;

pub fn draw(app: &mut App, ctx: &egui::Context) {
    egui::TopBottomPanel::top("top")
        .frame(
            egui::Frame::none()
                .fill(ctx.style().visuals.panel_fill)
                .inner_margin(egui::Margin::symmetric(12.0, 8.0)),
        )
        .show(ctx, |ui| {
            nav_row(app, ui, ctx);
            ui.add_space(4.0);
            action_row(app, ui);
        });
}

fn nav_row(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.horizontal(|ui| {
        ui.heading(RichText::new(app.i18n.t("app_title")).strong());
        ui.separator();
        if ui
            .add_enabled(app.history_pos > 0, egui::Button::new("←"))
            .on_hover_text(app.i18n.t("back"))
            .clicked()
        {
            app.back();
        }
        if ui
            .add_enabled(
                app.history_pos + 1 < app.history.len(),
                egui::Button::new("→"),
            )
            .on_hover_text(app.i18n.t("forward"))
            .clicked()
        {
            app.forward();
        }
        if ui
            .add_enabled(app.current.parent().is_some(), egui::Button::new("↑"))
            .on_hover_text(app.i18n.t("up"))
            .clicked()
        {
            app.up();
        }
        if ui
            .button("⟳")
            .on_hover_text(format!("{} (F5)", app.i18n.t("refresh")))
            .clicked()
        {
            app.invalidate_cache();
        }

        // Address bar: shows current path, editable with autocomplete.
        if !app.goto_focused {
            app.goto_text = app.current.0.clone();
        }
        let resp = ui.add(
            egui::TextEdit::singleline(&mut app.goto_text)
                .hint_text(app.i18n.t("goto_hint"))
                .desired_width(460.0)
                .font(egui::TextStyle::Monospace),
        );
        if app.focus_goto {
            resp.request_focus();
            app.focus_goto = false;
        }
        app.goto_focused = resp.has_focus();
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if enter && app.goto(&app.goto_text.clone()) {
            app.goto_focused = false;
        }
        if resp.has_focus() {
            let suggestions = app.goto_suggestions(&app.goto_text.clone());
            if !suggestions.is_empty() {
                egui::Area::new(egui::Id::new("goto_suggestions"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(resp.rect.left_bottom() + egui::vec2(0.0, 4.0))
                    .show(ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.set_min_width(440.0);
                            for s in suggestions {
                                if ui
                                    .selectable_label(false, RichText::new(&s).monospace().small())
                                    .clicked()
                                {
                                    app.goto_text = s.clone();
                                    if app.goto(&s) {
                                        app.goto_focused = false;
                                    }
                                }
                            }
                        });
                    });
            }
        }
        if ui.button(app.i18n.t("copy_path")).clicked() {
            ctx.copy_text(app.current.0.clone());
            app.set_status(app.i18n.t("copied"));
        }
        let is_fav = app.settings.is_favorite(&app.current.0);
        let star = if is_fav { "★" } else { "☆" };
        if ui
            .button(star)
            .on_hover_text(if is_fav {
                app.i18n.t("remove_favorite")
            } else {
                app.i18n.t("add_favorite")
            })
            .clicked()
        {
            let path = app.current.0.clone();
            if is_fav {
                app.settings.remove_favorite(&path);
            } else {
                app.settings.add_favorite(&path);
            }
        }
    });
}

fn action_row(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let edit_label = if app.svc.edit_mode {
            RichText::new(app.i18n.t("edit_mode"))
                .color(super::theme::DANGER)
                .strong()
        } else {
            RichText::new(app.i18n.t("read_only"))
        };
        let mut edit = app.svc.edit_mode;
        if ui.toggle_value(&mut edit, edit_label).changed() {
            app.svc.edit_mode = edit;
        }
        if !app.svc.edit_mode {
            ui.label(RichText::new(app.i18n.t("readonly_hint")).weak().small());
        }
        ui.separator();
        let can_undo = app.svc.journal.undoable_count() > 0;
        if ui
            .add_enabled(can_undo, egui::Button::new(app.i18n.t("undo")))
            .clicked()
        {
            app.undo();
        }
        if ui.button(app.i18n.t("trace_open")).clicked() {
            app.open_trace();
        }
        if ui.button(app.i18n.t("health_open")).clicked() {
            app.open_health();
        }
        if ui.button(app.i18n.t("snapshot_open")).clicked() {
            app.open_snapshot();
        }
        if ui.button(app.i18n.t("force_open")).clicked() {
            app.open_force_uninstall();
        }
        if ui.button(app.i18n.t("map_open")).clicked() {
            app.open_map();
        }
        ui.menu_button(app.i18n.t("ai_mode"), |ui| {
            if ui.button(app.i18n.t("ai_copy_key")).clicked() {
                let text = app.ai_context_current_key();
                ui.ctx().copy_text(text);
                app.set_status(app.i18n.t("ai_copied"));
                ui.close_menu();
            }
            if ui
                .add_enabled(
                    app.health.report.is_some(),
                    egui::Button::new(app.i18n.t("ai_copy_health")),
                )
                .clicked()
            {
                if let Some(text) = app.ai_context_health() {
                    ui.ctx().copy_text(text);
                    app.set_status(app.i18n.t("ai_copied"));
                }
                ui.close_menu();
            }
            if ui
                .add_enabled(
                    app.force.selected.is_some(),
                    egui::Button::new(app.i18n.t("ai_copy_app")),
                )
                .clicked()
            {
                if let Some(text) = app.ai_context_selected_app() {
                    ui.ctx().copy_text(text);
                    app.set_status(app.i18n.t("ai_copied"));
                }
                ui.close_menu();
            }
            ui.separator();
            ui.label(
                egui::RichText::new(app.i18n.t("ai_cli_hint"))
                    .weak()
                    .small(),
            );
        });
        if ui.button(app.i18n.t("journal")).clicked() {
            app.show_journal = !app.show_journal;
        }
        if ui.button(app.i18n.t("export")).clicked() {
            super::values::export_current(app);
        }
        if ui.button(app.i18n.t("import")).clicked() {
            app.import_dialog = Some(ImportDialog {
                file_path: String::new(),
                entries: None,
                preview: None,
                error: None,
            });
        }
        if ui.button(app.i18n.t("settings")).clicked() {
            app.show_settings = !app.show_settings;
        }
        ui.separator();
        search_box(app, ui);
    });
}

fn search_box(app: &mut App, ui: &mut egui::Ui) {
    let resp = ui.add(
        egui::TextEdit::singleline(&mut app.query)
            .hint_text(app.i18n.t("search_hint"))
            .desired_width(240.0),
    );
    if app.focus_search {
        resp.request_focus();
        app.focus_search = false;
    }
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if enter || (resp.changed() && app.query.trim().len() >= 2) {
        app.start_search();
    }
    if app.search.running {
        ui.spinner();
        if ui.button(app.i18n.t("search_cancel")).clicked() {
            app.search.cancel();
        }
    } else if !app.query.is_empty() && ui.button("✕").clicked() {
        app.query.clear();
        app.search.clear();
    }
    ui.menu_button("⚙", |ui| {
        let mut changed = false;
        changed |= ui
            .radio_value(
                &mut app.search_all_hives,
                false,
                app.i18n.t("search_scope_current"),
            )
            .changed();
        changed |= ui
            .radio_value(
                &mut app.search_all_hives,
                true,
                app.i18n.t("search_scope_all"),
            )
            .changed();
        ui.separator();
        changed |= ui
            .checkbox(&mut app.search_opts.match_keys, app.i18n.t("match_keys"))
            .changed();
        changed |= ui
            .checkbox(
                &mut app.search_opts.match_value_names,
                app.i18n.t("match_value_names"),
            )
            .changed();
        changed |= ui
            .checkbox(&mut app.search_opts.match_data, app.i18n.t("match_data"))
            .changed();
        changed |= ui
            .checkbox(
                &mut app.search_opts.case_sensitive,
                app.i18n.t("case_sensitive"),
            )
            .changed();
        if changed && !app.query.trim().is_empty() {
            app.start_search();
        }
    });
}
