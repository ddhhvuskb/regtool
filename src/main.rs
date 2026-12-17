//! Entry point only: window setup + system font loading.
//! All state lives in `app`, all drawing in `ui`, all logic in `core`.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod core;
mod i18n;
mod ui;

fn main() -> eframe::Result<()> {
    // Headless AI mode: `regtool --ai <command>` prints JSON and
    // exits without opening a window. See docs/AI-MODE.md.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--ai") {
        std::process::exit(run_ai_cli(&args[1..]));
    }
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

/// Run one AI-mode command and print its JSON document.
/// Exit code 0 when the document reports ok, 1 otherwise.
fn run_ai_cli(args: &[String]) -> i32 {
    let doc = match core::ai::parse_args(args) {
        Ok(cmd) => {
            let mut svc = core::service::Service::new(core::backend::new_backend(false));
            core::ai::execute(&mut svc, &cmd)
        }
        Err(e) => serde_json::json!({"ok": false, "error": e}),
    };
    let ok = doc.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    print_stdout(&format!(
        "{}\n",
        serde_json::to_string_pretty(&doc).unwrap_or_default()
    ));
    if ok {
        0
    } else {
        1
    }
}

/// Print to stdout. Release builds use the Windows GUI subsystem
/// (no console of their own), so attach to the parent terminal
/// first and write through its handle; fall back to println!.
#[cfg(windows)]
fn print_stdout(text: &str) {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::WriteFile;
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
    };
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
        let handle = GetStdHandle(STD_OUTPUT_HANDLE);
        if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
            let bytes = text.as_bytes();
            let mut written = 0u32;
            WriteFile(
                handle,
                bytes.as_ptr(),
                bytes.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            );
            return;
        }
    }
    print!("{text}");
}

#[cfg(not(windows))]
fn print_stdout(text: &str) {
    print!("{text}");
}
