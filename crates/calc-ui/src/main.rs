use eframe::egui;

mod app;
mod keypad;
mod math_render;
mod typst_render;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        // No persistence: window size/position stay deterministic
        // instead of restoring a stale layout from a previous run.
        persistence_path: None,
        viewport: egui::ViewportBuilder::default()
            .with_title("MagiCalc")
            .with_inner_size([1100.0, 920.0])
            .with_position([40.0, 30.0]),
        ..Default::default()
    };
    eframe::run_native(
        "MagiCalc",
        options,
        Box::new(|cc: &eframe::CreationContext| {
            // DejaVu Sans (Bitstream Vera License) as the primary
            // proportional font: its pi glyph is unambiguous, unlike
            // the bundled font's.
            let mut fonts = eframe::egui::FontDefinitions::default();
            fonts.font_data.insert(
                "DejaVu".to_string(),
                std::sync::Arc::new(eframe::egui::FontData::from_static(include_bytes!(
                    "../assets/DejaVuSans.ttf"
                ))),
            );
            if let Some(family) = fonts
                .families
                .get_mut(&eframe::egui::FontFamily::Proportional)
            {
                family.insert(0, "DejaVu".to_string());
            }
            cc.egui_ctx.set_fonts(fonts);
            Ok(Box::new(app::CalcApp::default()))
        }),
    )
}
