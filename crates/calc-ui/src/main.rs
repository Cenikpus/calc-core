use eframe::egui;

mod app;
mod keypad;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("HP-48GX Graphing Calculator")
            .with_inner_size([1100.0, 750.0]),
        ..Default::default()
    };
    eframe::run_native(
        "HP-48GX Graphing Calculator",
        options,
        Box::new(|_cc| Ok(Box::new(app::CalcApp::default()))),
    )
}
