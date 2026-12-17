//! Non-modal windows: operation journal and settings.
use crate::app::App;
use egui::RichText;

pub fn journal_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_journal {
        return;
    }
    let mut open = true;
    egui::Window::new(app.i18n.t("journal"))
        .open(&mut open)
        .default_width(560.0)
        .show(ctx, |ui| {
            if app.svc.journal.entries.is_empty() {
                ui.label(RichText::new(app.i18n.t("journal_empty")).weak());
                return;
            }
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .show(ui, |ui| {
                    let entries: Vec<_> = app
                        .svc
                        .journal
                        .entries
                        .iter()
                        .enumerate()
                        .rev()
                        .map(|(i, e)| {
                            (
                                i,
                                e.time.clone(),
                                e.summary.clone(),
                                e.undone,
                                e.backup_file.clone(),
                            )
                        })
                        .collect();
                    for (index, time, summary, undone, backup) in entries {
                        ui.horizontal(|ui| {
                            let mark = if undone { "↩" } else { "•" };
                            let text = format!("{mark} {time}  {summary}");
                            ui.label(if undone {
                                RichText::new(text).weak().strikethrough()
                            } else {
                                RichText::new(text)
                            });
                            if !undone && ui.small_button(app.i18n.t("undo_to_here")).clicked() {
                                match app.svc.undo_to(index) {
                                    Ok(n) => {
                                        app.set_status(format!("{} ×{n}", app.i18n.t("undone")));
                                        app.invalidate_cache();
                                    }
                                    Err(e) => app.set_error(&e),
                                }
                            }
                        });
                        if let Some(file) = backup {
                            ui.label(RichText::new(file).small().weak());
                        }
                    }
                });
        });
    app.show_journal = open;
}

pub fn settings_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_settings {
        return;
    }
    let mut open = true;
    egui::Window::new(app.i18n.t("settings"))
        .open(&mut open)
        .default_width(440.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(app.i18n.t("language"));
                for (code, label, _) in App::language_options() {
                    if ui
                        .selectable_label(app.i18n.code == *code, *label)
                        .clicked()
                    {
                        app.set_language(code);
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(app.i18n.t("theme"));
                if ui
                    .selectable_label(app.settings.dark.is_none(), app.i18n.t("system"))
                    .clicked()
                {
                    app.settings.dark = None;
                    app.settings.save();
                }
                if ui
                    .selectable_label(app.settings.dark == Some(false), app.i18n.t("light"))
                    .clicked()
                {
                    app.settings.dark = Some(false);
                    app.settings.save();
                }
                if ui
                    .selectable_label(app.settings.dark == Some(true), app.i18n.t("dark"))
                    .clicked()
                {
                    app.settings.dark = Some(true);
                    app.settings.save();
                }
            });
            if ui
                .checkbox(&mut app.settings.auto_backup, app.i18n.t("auto_backup"))
                .changed()
            {
                app.svc.auto_backup = app.settings.auto_backup;
                app.settings.save();
            }
            ui.horizontal(|ui| {
                ui.label(app.i18n.t("backup_dir"));
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut app.settings.backup_dir)
                        .hint_text(app.svc.backup_dir.to_string_lossy().as_ref())
                        .desired_width(240.0),
                );
                if resp.lost_focus() {
                    if app.settings.backup_dir.trim().is_empty() {
                        app.svc.backup_dir = crate::core::service::default_backup_dir();
                    } else {
                        app.svc.backup_dir = app.settings.backup_dir.clone().into();
                    }
                    app.settings.save();
                }
            });
            if ui.button(app.i18n.t("open_backup_dir")).clicked() {
                open_folder(&app.svc.backup_dir);
            }
            let mut wow64 = app.settings.wow64_32;
            if ui.checkbox(&mut wow64, app.i18n.t("wow64")).changed() {
                app.set_wow64(wow64);
            }
            if ui
                .checkbox(
                    &mut app.settings.confirm_delete,
                    app.i18n.t("confirm_delete_setting"),
                )
                .changed()
            {
                app.settings.save();
            }
            ui.horizontal(|ui| {
                ui.label(app.i18n.t("font_size"));
                if ui
                    .add(egui::Slider::new(&mut app.settings.font_size, 11.0..=20.0))
                    .changed()
                {
                    app.settings.save();
                }
            });
            ui.horizontal(|ui| {
                ui.label(app.i18n.t("search_limit_setting"));
                let mut limit = app.settings.search_limit as u32;
                if ui
                    .add(egui::DragValue::new(&mut limit).range(50..=10000))
                    .changed()
                {
                    app.settings.search_limit = limit as usize;
                    app.settings.save();
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(if crate::core::elevate::is_admin() {
                    app.i18n.t("admin_yes")
                } else {
                    app.i18n.t("admin_no")
                });
                if !crate::core::elevate::is_admin()
                    && ui.button(app.i18n.t("run_as_admin")).clicked()
                {
                    super::values::elevate(app, ctx);
                }
            });
            if !cfg!(windows) {
                ui.label(RichText::new(app.i18n.t("demo_mode")).weak().small());
            }
        });
    app.show_settings = open;
}

fn open_folder(path: &std::path::Path) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}
