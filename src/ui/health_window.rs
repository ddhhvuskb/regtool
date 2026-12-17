//! Health-check window: score, severity counts, and the issue
//! list (worst first) with per-issue cleanup checkboxes.
//! Clicking an issue jumps to its key; checking issues and
//! pressing Optimize runs the confirmed cleanup in
//! app::features_state. The scan itself runs on a background
//! thread; this file only draws.
use crate::app::App;
use crate::core::health::{IssueKind, Severity};
use crate::core::model::RegPath;
use crate::core::optimize::{fix_for_issue, plan_from_issues, OutcomeStatus};
use egui::RichText;

fn severity_color(severity: Severity) -> egui::Color32 {
    match severity {
        Severity::High => super::theme::DANGER,
        Severity::Medium => egui::Color32::from_rgb(0xb2, 0x6a, 0x00),
        Severity::Low => egui::Color32::GRAY,
    }
}

fn score_color(score: u32) -> egui::Color32 {
    match score {
        90..=100 => egui::Color32::from_rgb(0x2e, 0x7d, 0x32),
        70..=89 => egui::Color32::from_rgb(0x8a, 0x6d, 0x00),
        _ => super::theme::DANGER,
    }
}

fn grade_key(score: u32) -> &'static str {
    match score {
        90..=100 => "health_grade_excellent",
        70..=89 => "health_grade_good",
        50..=69 => "health_grade_fair",
        _ => "health_grade_poor",
    }
}

pub fn health_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_health {
        return;
    }
    let mut open = true;
    egui::Window::new(app.i18n.t("health_title"))
        .open(&mut open)
        .default_width(820.0)
        .default_height(600.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(app.i18n.t("health_hint")).weak().small());
            ui.horizontal(|ui| {
                if app.health.scanning {
                    ui.spinner();
                    ui.label(
                        RichText::new(format!(
                            "{} {}",
                            app.i18n.t("health_scanning"),
                            app.health.progress
                        ))
                        .weak()
                        .small(),
                    );
                    if ui.button(app.i18n.t("cancel")).clicked() {
                        app.cancel_health();
                    }
                } else if ui.button(app.i18n.t("health_rescan")).clicked() {
                    app.start_health();
                }
            });
            last_optimize_summary(app, ui);
            let Some(report) = &app.health.report else {
                return;
            };
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(report.score.to_string())
                        .size(40.0)
                        .strong()
                        .color(score_color(report.score)),
                );
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} · {}",
                            app.i18n.t("health_score"),
                            app.i18n.t(grade_key(report.score))
                        ))
                        .strong(),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} {} · {} {} · {} {} · {} {}",
                            app.i18n.t("health_checked"),
                            report.checked,
                            app.i18n.t("severity_high"),
                            report.count(Severity::High),
                            app.i18n.t("severity_medium"),
                            report.count(Severity::Medium),
                            app.i18n.t("severity_low"),
                            report.count(Severity::Low),
                        ))
                        .weak()
                        .small(),
                    );
                    if report.cancelled {
                        ui.label(
                            RichText::new(app.i18n.t("health_cancelled"))
                                .color(super::theme::DANGER)
                                .small(),
                        );
                    }
                    if report.truncated {
                        ui.label(RichText::new(app.i18n.t("health_truncated")).weak().small());
                    }
                });
            });
            ui.separator();
            if report.issues.is_empty() {
                if !app.health.scanning {
                    ui.label(RichText::new(app.i18n.t("health_no_issues")).strong());
                }
                return;
            }
            // Cleanup toolbar: select all/none + one-click optimize
            // for exactly the checked issues (default: none).
            let selected = app.selected_issue_count();
            let mut select_all = false;
            let mut select_none = false;
            let mut optimize = false;
            ui.label(RichText::new(app.i18n.t("optimize_hint")).weak().small());
            ui.horizontal(|ui| {
                if ui.button(app.i18n.t("optimize_select_all")).clicked() {
                    select_all = true;
                }
                if ui.button(app.i18n.t("optimize_select_none")).clicked() {
                    select_none = true;
                }
                let label = app
                    .i18n
                    .t("optimize_run")
                    .replace("{n}", &selected.to_string());
                if ui
                    .add_enabled(
                        selected > 0 && !app.health.scanning,
                        egui::Button::new(RichText::new(label).strong()),
                    )
                    .clicked()
                {
                    optimize = true;
                }
            });
            if select_all {
                app.health.selected.iter_mut().for_each(|s| *s = true);
            }
            if select_none {
                app.health.selected.iter_mut().for_each(|s| *s = false);
            }
            // Virtualized rows; clicks/toggles collected, applied
            // after the borrow of the report ends.
            let mut clicked: Option<String> = None;
            let mut toggles: Vec<(usize, bool)> = Vec::new();
            let row_height = 68.0;
            egui::ScrollArea::vertical()
                .id_salt("health_issues")
                .max_height(380.0)
                .show_rows(ui, row_height, report.issues.len(), |ui, range| {
                    for idx in range {
                        let issue = &report.issues[idx];
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), row_height),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.horizontal(|ui| {
                                    let mut checked =
                                        app.health.selected.get(idx).copied().unwrap_or(false);
                                    if ui.checkbox(&mut checked, "").changed() {
                                        toggles.push((idx, checked));
                                    }
                                    ui.label(
                                        RichText::new(app.i18n.t(issue.severity.i18n_key()))
                                            .color(severity_color(issue.severity))
                                            .strong()
                                            .small(),
                                    );
                                    ui.label(
                                        RichText::new(app.i18n.t(issue.kind.i18n_key())).small(),
                                    );
                                    ui.label(RichText::new(&issue.title).strong().small());
                                });
                                let hover = if issue.detail.is_empty() {
                                    issue.key_path.clone()
                                } else {
                                    format!("{}\n{}", issue.key_path, issue.detail)
                                };
                                if ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new(&issue.evidence).monospace().small(),
                                        )
                                        .truncate()
                                        .sense(egui::Sense::click()),
                                    )
                                    .on_hover_text(hover)
                                    .clicked()
                                {
                                    clicked = Some(issue.key_path.clone());
                                }
                                ui.label(
                                    RichText::new(app.i18n.t(fix_for_issue(issue).i18n_key()))
                                        .weak()
                                        .small(),
                                );
                            },
                        );
                    }
                });
            if optimize {
                app.request_optimize();
            }
            for (idx, checked) in toggles {
                if let Some(slot) = app.health.selected.get_mut(idx) {
                    *slot = checked;
                }
            }
            if let Some(path) = clicked {
                if let Some(p) = RegPath::parse(&path) {
                    if app.svc.backend.key_exists(&p) {
                        app.navigate(p);
                    }
                }
            }
        });
    app.show_health = open;
    confirm_optimize_dialog(app, ctx);
}

/// Outcome of the previous cleanup, shown above the fresh report
/// after the automatic re-scan.
fn last_optimize_summary(app: &App, ui: &mut egui::Ui) {
    let Some(outcome) = &app.health.last_optimize else {
        return;
    };
    ui.separator();
    ui.label(
        RichText::new(format!(
            "{}: {} {} · {} {} · {} {}",
            app.i18n.t("optimize_result"),
            app.i18n.t("optimize_done"),
            outcome.count(OutcomeStatus::Done),
            app.i18n.t("optimize_failed"),
            outcome.count(OutcomeStatus::Failed),
            app.i18n.t("optimize_skipped"),
            outcome.count(OutcomeStatus::Skipped),
        ))
        .small(),
    );
    for o in &outcome.outcomes {
        if o.status == OutcomeStatus::Done {
            continue;
        }
        let reason = o
            .reason
            .as_deref()
            .map(|r| app.i18n.error(r))
            .unwrap_or_default();
        ui.label(
            RichText::new(format!(
                "{} {} — {} {}",
                app.i18n.t(o.status.i18n_key()),
                o.item.title,
                o.item.action.target_label(),
                reason,
            ))
            .color(super::theme::DANGER)
            .small(),
        );
    }
    if !outcome.backups.is_empty() {
        ui.label(
            RichText::new(format!(
                "{}: {}",
                app.i18n.t("optimize_backups"),
                outcome.backups.join(" · ")
            ))
            .weak()
            .small(),
        );
    }
}

/// Second confirmation: lists every deletion the selected cleanup
/// will perform, before anything is touched.
fn confirm_optimize_dialog(app: &mut App, ctx: &egui::Context) {
    if !app.health.confirm_optimize {
        return;
    }
    let Some(report) = &app.health.report else {
        app.health.confirm_optimize = false;
        return;
    };
    let plan = plan_from_issues(
        report
            .issues
            .iter()
            .zip(app.health.selected.iter())
            .filter(|(_, selected)| **selected)
            .map(|(issue, _)| issue),
    );
    let has_install_location = plan
        .iter()
        .any(|i| i.kind == IssueKind::MissingInstallLocation);
    let mut execute = false;
    let mut cancel = false;
    egui::Window::new(
        RichText::new(format!(
            "{} ({})",
            app.i18n.t("optimize_confirm_title"),
            plan.len()
        ))
        .color(super::theme::DANGER),
    )
    .collapsible(false)
    .resizable(true)
    .default_width(640.0)
    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
    .show(ctx, |ui| {
        ui.label(app.i18n.t("optimize_confirm_body"));
        if has_install_location {
            ui.label(
                RichText::new(app.i18n.t("optimize_confirm_install_location_note"))
                    .strong()
                    .small(),
            );
        }
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("optimize_confirm_list")
            .max_height(320.0)
            .show(ui, |ui| {
                for item in &plan {
                    ui.label(
                        RichText::new(format!(
                            "{} · {}",
                            app.i18n.t(item.kind.i18n_key()),
                            item.title
                        ))
                        .strong()
                        .small(),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{}: {}",
                            app.i18n.t(item.action.i18n_key()),
                            item.action.target_label()
                        ))
                        .monospace()
                        .small(),
                    );
                }
            });
        ui.separator();
        ui.horizontal(|ui| {
            if ui
                .button(RichText::new(app.i18n.t("ok")).color(super::theme::DANGER))
                .clicked()
            {
                execute = true;
            }
            if ui.button(app.i18n.t("cancel")).clicked() {
                cancel = true;
            }
        });
    });
    if execute {
        app.execute_optimize();
    } else if cancel {
        app.health.confirm_optimize = false;
    }
}
