//! Entry point only: window setup + system font loading.
//! All state lives in `app`, all drawing in `ui`, all logic in `core`.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod core;
mod i18n;
mod ui;

fn main() -> eframe::Result<()> {
    let app = app::App::new();
    let title = app.i18n.t("app_title");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1220.0, 780.0])
            .with_min_inner_size([860.0, 540.0])
            .with_title(title),
        ..Default::default()
    };
    eframe::run_native(
        "regtool",
        options,
        Box::new(move |cc| {
            install_system_fonts(&cc.egui_ctx);
            Ok(Box::new(Wrapper { app }))
        }),
    )
}

struct Wrapper {
    app: app::App,
}

impl eframe::App for Wrapper {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ui::draw(&mut self.app, ctx);
    }
}

/// egui's bundled fonts have no CJK glyphs; load the OS UI font so
/// Chinese (and other scripts) render instead of tofu boxes.
fn install_system_fonts(ctx: &egui::Context) {
    let candidates: &[&str] = if cfg!(windows) {
        &[
            "C:\\Windows\\Fonts\\msyh.ttc", // Microsoft YaHei
            "C:\\Windows\\Fonts\\msyhbd.ttc",
            "C:\\Windows\\Fonts\\simsun.ttc",
            "C:\\Windows\\Fonts\\segoeui.ttf",
        ]
    } else {
        &[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ]
    };
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts
                .font_data
                .insert("system".to_owned(), egui::FontData::from_owned(bytes));
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .insert(0, "system".to_owned());
            }
            ctx.set_fonts(fonts);
            return;
        }
    }
}
