use eframe::egui;

mod app;
mod keypad;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        // No persistence: window size/position stay deterministic
        // instead of restoring a stale layout from a previous run.
        persistence_path: None,
        viewport: egui::ViewportBuilder::default()
            .with_title("HP-48GX Graphing Calculator")
            .with_inner_size([1100.0, 780.0])
            .with_position([40.0, 30.0]),
        ..Default::default()
    };
    eframe::run_native(
        "HP-48GX Graphing Calculator",
        options,
        Box::new(|_cc| Ok(Box::new(app::CalcApp::default()))),
    )
}
