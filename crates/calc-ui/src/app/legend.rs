//! Key-legend drawing helpers for the keypad panel.

use eframe::egui;

/// Draw a legend twice with a small offset to fake a bold face.
pub(crate) fn draw_legend_bold(
    painter: &egui::Painter,
    pos: egui::Pos2,
    text: &str,
    size: f32,
    color: egui::Color32,
) {
    draw_legend(painter, pos, text, size, color);
    draw_legend(
        painter,
        egui::pos2(pos.x + 0.7, pos.y + 0.7),
        text,
        size,
        color,
    );
}

/// Draw a filled triangle arrow centred at `center`.
pub(crate) fn draw_arrow(
    painter: &egui::Painter,
    center: egui::Pos2,
    dir: crate::keypad::CursorDir,
    size: f32,
    color: egui::Color32,
) {
    let (cx, cy) = (center.x, center.y);
    let pts: [egui::Pos2; 3] = match dir {
        crate::keypad::CursorDir::Up => [
            egui::pos2(cx, cy - size),
            egui::pos2(cx - size * 0.8, cy + size * 0.7),
            egui::pos2(cx + size * 0.8, cy + size * 0.7),
        ],
        crate::keypad::CursorDir::Down => [
            egui::pos2(cx, cy + size),
            egui::pos2(cx - size * 0.8, cy - size * 0.7),
            egui::pos2(cx + size * 0.8, cy - size * 0.7),
        ],
        crate::keypad::CursorDir::Left => [
            egui::pos2(cx - size, cy),
            egui::pos2(cx + size * 0.7, cy - size * 0.8),
            egui::pos2(cx + size * 0.7, cy + size * 0.8),
        ],
        crate::keypad::CursorDir::Right => [
            egui::pos2(cx + size, cy),
            egui::pos2(cx - size * 0.7, cy - size * 0.8),
            egui::pos2(cx - size * 0.7, cy + size * 0.8),
        ],
    };
    painter.add(egui::Shape::convex_polygon(
        pts.to_vec(),
        color,
        egui::Stroke::NONE,
    ));
}

/// Real pixel width of a legend at `size`, measured from the font
/// instead of guessed from character count (DejaVu is too wide for
/// a fixed per-character factor, which left labels off-centre).
/// Widths are cached per (text, size): the keypad legends are
/// static, so re-measuring every one every frame was wasted work.
pub(crate) fn measured_legend_width(painter: &egui::Painter, text: &str, size: f32) -> f32 {
    thread_local! {
        static LEGEND_WIDTHS: std::cell::RefCell<
            std::collections::HashMap<(String, u32), f32>,
        > = std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let key = (text.to_string(), size.to_bits());
    if let Some(w) = LEGEND_WIDTHS.with(|c| c.borrow().get(&key).copied()) {
        return w;
    }
    fn text_width(painter: &egui::Painter, text: &str, size: f32) -> f32 {
        painter
            .layout_no_wrap(
                text.to_string(),
                egui::FontId::proportional(size),
                egui::Color32::WHITE,
            )
            .rect
            .width()
    }
    let width = match text {
        // Strokes end at 1.35 * size; the radicand "x" starts at
        // 0.75 * size. Whichever extends further is the width.
        "sqrt" => (size * 1.35).max(size * 0.75 + text_width(painter, "x", size * 0.9)),
        // The fraction bar is drawn at this width by construction.
        "1/x" => size * 1.0,
        _ => match text.split_once('^') {
            Some((base, exp)) => {
                text_width(painter, base, size) + text_width(painter, exp, size * 0.72)
            }
            None => text_width(painter, text, size),
        },
    };
    LEGEND_WIDTHS.with(|c| {
        c.borrow_mut().insert(key, width);
    });
    width
}

/// Draw a key legend, raising any `^` part as a superscript:
/// `x^2` renders as x with a small raised 2, `y^x` as y with a
/// raised x. The anchor is the bottom-left for f/g legends (drawn
/// top-aligned by the caller with `pos` at the top-left corner) —
/// handled here by drawing the base at `pos` and the exponent
/// raised and shifted right by the base width.
pub(crate) fn draw_legend(
    painter: &egui::Painter,
    pos: egui::Pos2,
    text: &str,
    size: f32,
    color: egui::Color32,
) {
    // sqrt: draw the radical sign as strokes, then the radicand.
    if text == "sqrt" {
        let stroke = egui::Stroke::new(size * 0.12, color);
        painter.line_segment(
            [
                egui::pos2(pos.x, pos.y + size * 0.55),
                egui::pos2(pos.x + size * 0.45, pos.y + size * 0.85),
            ],
            stroke,
        );
        painter.line_segment(
            [
                egui::pos2(pos.x + size * 0.45, pos.y + size * 0.85),
                egui::pos2(pos.x + size * 0.65, pos.y + size * 0.15 + 2.0),
            ],
            stroke,
        );
        painter.line_segment(
            [
                egui::pos2(pos.x + size * 0.65, pos.y + size * 0.15 + 2.0),
                egui::pos2(pos.x + size * 1.35, pos.y + size * 0.15 + 2.0),
            ],
            stroke,
        );
        painter.text(
            egui::pos2(pos.x + size * 0.75, pos.y + size * 0.25),
            egui::Align2::LEFT_TOP,
            "x",
            egui::FontId::proportional(size * 0.9),
            color,
        );
        return;
    }
    // cubrt: like sqrt, plus a small 3 in the crook of the radical.
    if text == "cubrt" {
        let stroke = egui::Stroke::new(size * 0.12, color);
        painter.line_segment(
            [
                egui::pos2(pos.x, pos.y + size * 0.55),
                egui::pos2(pos.x + size * 0.45, pos.y + size * 0.85),
            ],
            stroke,
        );
        painter.line_segment(
            [
                egui::pos2(pos.x + size * 0.45, pos.y + size * 0.85),
                egui::pos2(pos.x + size * 0.65, pos.y + size * 0.15 + 2.0),
            ],
            stroke,
        );
        painter.line_segment(
            [
                egui::pos2(pos.x + size * 0.65, pos.y + size * 0.15 + 2.0),
                egui::pos2(pos.x + size * 1.35, pos.y + size * 0.15 + 2.0),
            ],
            stroke,
        );
        painter.text(
            egui::pos2(pos.x + size * 0.22 - 1.0, pos.y + size * 0.02 - 1.0),
            egui::Align2::LEFT_TOP,
            "3",
            egui::FontId::proportional(size * 0.55),
            color,
        );
        painter.text(
            egui::pos2(pos.x + size * 0.75, pos.y + size * 0.25),
            egui::Align2::LEFT_TOP,
            "x",
            egui::FontId::proportional(size * 0.9),
            color,
        );
        return;
    }
    // 1/x: draw a stacked fraction with a vinculum. Both digits
    // are centred on the line, the "1" sitting just above it and
    // the "x" just below it, at the same horizontal centre.
    if text == "1/x" {
        let box_w = measured_legend_width(painter, text, size);
        let glyph_w = size * 0.85 * 0.55;
        let cx = pos.x + box_w / 2.0;
        painter.text(
            egui::pos2(cx - glyph_w / 2.0, pos.y),
            egui::Align2::LEFT_TOP,
            "1",
            egui::FontId::proportional(size * 0.85),
            color,
        );
        painter.line_segment(
            [
                egui::pos2(pos.x, pos.y + size * 0.9),
                egui::pos2(pos.x + box_w, pos.y + size * 0.9),
            ],
            egui::Stroke::new(size * 0.1, color),
        );
        painter.text(
            egui::pos2(cx - glyph_w / 2.0, pos.y + size * 0.92 - 2.0),
            egui::Align2::LEFT_TOP,
            "x",
            egui::FontId::proportional(size * 0.85),
            color,
        );
        return;
    }
    let Some((base, exp)) = text.split_once('^') else {
        painter.text(
            pos,
            egui::Align2::LEFT_TOP,
            text,
            egui::FontId::proportional(size),
            color,
        );
        return;
    };
    painter.text(
        pos,
        egui::Align2::LEFT_TOP,
        base,
        egui::FontId::proportional(size),
        color,
    );
    let base_width = painter
        .layout_no_wrap(
            base.to_string(),
            egui::FontId::proportional(size),
            egui::Color32::WHITE,
        )
        .rect
        .width();
    painter.text(
        egui::pos2(pos.x + base_width, pos.y - size * 0.30),
        egui::Align2::LEFT_TOP,
        exp,
        egui::FontId::proportional(size * 0.72),
        color,
    );
}
