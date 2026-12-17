//! Health-check window: score, severity counts, and the issue
//! list (worst first). Clicking an issue jumps to its key.
//! The scan itself runs in app::features_state on a background
//! thread; this file only draws.
use crate::app::App;
use crate::core::health::Severity;
use crate::core::model::RegPath;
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
        .default_height(560.0)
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
            // Virtualized rows; clicks collected, applied after the
            // borrow of the report ends.
            let mut clicked: Option<String> = None;
            let row_height = 52.0;
            egui::ScrollArea::vertical()
                .id_salt("health_issues")
                .max_height(380.0)
                .show_rows(ui, row_height, report.issues.len(), |ui, range| {
                    for issue in &report.issues[range] {
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), row_height),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.horizontal(|ui| {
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
                            },
                        );
                    }
                });
            if let Some(path) = clicked {
                if let Some(p) = RegPath::parse(&path) {
                    if app.svc.backend.key_exists(&p) {
                        app.navigate(p);
                    }
                }
            }
        });
    app.show_health = open;
}
