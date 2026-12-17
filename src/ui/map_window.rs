//! Structure-map window: radial canvas of the sampled subtree.
//! Drag to pan, scroll to zoom, hover for path/stats, click a
//! node to jump to that key. Sampling/layout live in core.
use crate::app::App;
use crate::core::model::RegPath;
use crate::core::structure::ROOT_COLORS;
use egui::RichText;

fn hex_color(hex: &str) -> egui::Color32 {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x888888);
    egui::Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn node_color(app: &App, index: usize) -> egui::Color32 {
    let Some(map) = &app.map.map else {
        return egui::Color32::GRAY;
    };
    let node = &map.nodes[index];
    if app.map.color_by_recency {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        return match node.last_write {
            Some(t) if now - t < 7 * 86400 => egui::Color32::from_rgb(0x34, 0xa8, 0x53),
            Some(t) if now - t < 90 * 86400 => egui::Color32::from_rgb(0xf2, 0x99, 0x00),
            _ => egui::Color32::GRAY,
        };
    }
    hex_color(ROOT_COLORS[node.root_index.min(4)])
}

pub fn map_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_map {
        return;
    }
    let mut open = true;
    egui::Window::new(app.i18n.t("map_title"))
        .open(&mut open)
        .default_width(860.0)
        .default_height(640.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(app.i18n.t("map_hint")).weak().small());
            ui.horizontal_wrapped(|ui| {
                if ui
                    .radio_value(
                        &mut app.map.overview,
                        false,
                        app.i18n.t("map_scope_current"),
                    )
                    .changed()
                    || ui
                        .radio_value(&mut app.map.overview, true, app.i18n.t("map_scope_all"))
                        .changed()
                {
                    app.refresh_map();
                }
                ui.checkbox(
                    &mut app.map.color_by_recency,
                    app.i18n.t("map_color_recency"),
                );
                if app.map.loading {
                    ui.spinner();
                    ui.label(
                        RichText::new(format!(
                            "{} {}",
                            app.i18n.t("map_sampling"),
                            app.map.progress
                        ))
                        .weak()
                        .small(),
                    );
                    if ui.button(app.i18n.t("cancel")).clicked() {
                        app.cancel_map();
                    }
                } else if ui.button(app.i18n.t("map_regenerate")).clicked() {
                    app.refresh_map();
                }
                if ui.button(app.i18n.t("map_export_svg")).clicked() {
                    app.export_map(false);
                }
                if ui.button(app.i18n.t("map_export_html")).clicked() {
                    app.export_map(true);
                }
            });
            if let Some(map) = &app.map.map {
                ui.label(
                    RichText::new(format!(
                        "{} {} {} {}",
                        map.nodes.len(),
                        app.i18n.t("map_nodes"),
                        map.title,
                        if map.truncated {
                            app.i18n.t("map_truncated")
                        } else {
                            String::new()
                        }
                    ))
                    .weak()
                    .small(),
                );
            }
            canvas(app, ui);
        });
    app.show_map = open;
}

fn canvas(app: &mut App, ui: &mut egui::Ui) {
    let Some(map) = &app.map.map else {
        return;
    };
    if map.nodes.is_empty() || app.map.positions.len() != map.nodes.len() {
        return;
    }
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 460.0),
        egui::Sense::click_and_drag(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 8.0, ui.visuals().extreme_bg_color);

    // Pan by drag, zoom by scroll around the canvas centre.
    if response.dragged() {
        let d = response.drag_delta();
        app.map.pan.0 += d.x;
        app.map.pan.1 += d.y;
    }
    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            app.map.zoom = (app.map.zoom * (1.0 + scroll * 0.001)).clamp(0.2, 8.0);
        }
    }
    let max_radius = app
        .map
        .positions
        .iter()
        .map(|(x, y)| x.abs().max(y.abs()))
        .fold(1.0f32, f32::max);
    let base_scale = (rect.height().min(rect.width()) / 2.0 - 30.0) / max_radius;
    let scale = base_scale * app.map.zoom;
    let centre = rect.center() + egui::vec2(app.map.pan.0, app.map.pan.1);
    let to_px = |(x, y): (f32, f32)| centre + egui::vec2(x * scale, y * scale);

    let line_color = ui.visuals().weak_text_color();
    for (i, node) in map.nodes.iter().enumerate() {
        if let Some(parent) = node.parent {
            if parent < app.map.positions.len() {
                painter.line_segment(
                    [
                        to_px(app.map.positions[parent]),
                        to_px(app.map.positions[i]),
                    ],
                    egui::Stroke::new(1.0_f32, line_color),
                );
            }
        }
    }
    let pointer = response.hover_pos();
    let mut hovered: Option<usize> = None;
    let mut hover_dist = f32::MAX;
    for (i, node) in map.nodes.iter().enumerate() {
        let pos = to_px(app.map.positions[i]);
        if !rect.expand(20.0).contains(pos) {
            continue;
        }
        let radius = (3.0 + node.weight() * 2.2) * app.map.zoom.sqrt();
        painter.circle_filled(pos, radius, node_color(app, i));
        if node.depth <= 2 {
            painter.text(
                pos + egui::vec2(radius + 3.0, 0.0),
                egui::Align2::LEFT_CENTER,
                &node.name,
                egui::FontId::proportional(12.0),
                ui.visuals().text_color(),
            );
        }
        if let Some(p) = pointer {
            let dist = p.distance(pos);
            if dist < radius.max(8.0) && dist < hover_dist {
                hover_dist = dist;
                hovered = Some(i);
            }
        }
    }
    if let Some(i) = hovered {
        let node = &map.nodes[i];
        let text = format!(
            "{}\n{} {} · {} {}",
            if node.path.is_empty() {
                &node.name
            } else {
                &node.path
            },
            node.subkey_count,
            app.i18n.t("subkeys"),
            node.value_count,
            app.i18n.t("values")
        );
        egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), egui::Id::new("map_hover"), |ui| {
            ui.label(RichText::new(text).monospace().small());
        });
        if response.clicked() && !node.path.is_empty() {
            if let Some(path) = RegPath::parse(&node.path) {
                if app.svc.backend.key_exists(&path) {
                    app.navigate(path);
                }
            }
        }
    }
}
