//! Fluent-inspired theme: rounded corners, soft layered surfaces,
//! Fluent accent blue, real contrast in both light and dark mode.
use egui::{Color32, Rounding, Stroke};

pub const ACCENT: Color32 = Color32::from_rgb(0, 103, 192);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(76, 194, 255);
pub const DANGER: Color32 = Color32::from_rgb(196, 43, 28);

pub fn apply(ctx: &egui::Context, dark: bool, font_size: f32) {
    let mut style = (*ctx.style()).clone();
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let accent = if dark { ACCENT_DARK } else { ACCENT };
    visuals.selection.bg_fill = if dark {
        Color32::from_rgb(38, 79, 120)
    } else {
        Color32::from_rgb(204, 228, 247)
    };
    visuals.selection.stroke = Stroke::new(1.0_f32, accent);
    visuals.hyperlink_color = accent;
    visuals.panel_fill = if dark {
        Color32::from_rgb(32, 32, 32)
    } else {
        Color32::from_rgb(243, 243, 243)
    };
    visuals.window_fill = if dark {
        Color32::from_rgb(44, 44, 44)
    } else {
        Color32::WHITE
    };
    visuals.extreme_bg_color = if dark {
        Color32::from_rgb(26, 26, 26)
    } else {
        Color32::WHITE
    };
    visuals.faint_bg_color = if dark {
        Color32::from_rgb(40, 40, 40)
    } else {
        Color32::from_rgb(249, 249, 249)
    };
    visuals.widgets.noninteractive.rounding = Rounding::same(8.0);
    visuals.widgets.inactive.rounding = Rounding::same(6.0);
    visuals.widgets.hovered.rounding = Rounding::same(6.0);
    visuals.widgets.active.rounding = Rounding::same(6.0);
    visuals.widgets.open.rounding = Rounding::same(6.0);
    visuals.window_rounding = Rounding::same(12.0);
    visuals.menu_rounding = Rounding::same(8.0);
    visuals.widgets.inactive.bg_stroke = Stroke::new(
        1.0_f32,
        if dark {
            Color32::from_rgb(72, 72, 72)
        } else {
            Color32::from_rgb(216, 216, 216)
        },
    );
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, accent);
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.indent = 16.0;
    for (text_style, font) in style.text_styles.iter_mut() {
        font.size = match text_style {
            egui::TextStyle::Heading => font_size + 5.0,
            egui::TextStyle::Small => (font_size - 2.0).max(10.0),
            egui::TextStyle::Monospace => (font_size - 1.0).max(10.0),
            _ => font_size,
        };
    }
    ctx.set_style(style);
}
