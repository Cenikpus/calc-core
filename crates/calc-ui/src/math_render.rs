//! Typeset rendering of `Expr` trees with egui: stacked fractions,
//! raised superscripts, radicals, and matrix grids, instead of
//! plain `3*x^2 + 3` text.

use calc_core::expr::{BinOp, Constant, Expr};
use eframe::egui::{Align2, Color32, FontId, Painter, Pos2, Stroke, Ui, Vec2};

const BASE_SIZE: f32 = 22.0;

/// Draw `expr` typeset in the UI, allocating exactly its measured size.
pub fn draw_math(ui: &mut Ui, expr: &Expr) {
    let (w, h, _) = measure(ui, expr, BASE_SIZE);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), eframe::egui::Sense::hover());
    let color = ui.visuals().text_color();
    draw_at(ui, rect.left_top(), expr, BASE_SIZE, color);
}

/// (width, height, baseline offset from the top)
type Metrics = (f32, f32, f32);

fn text_size(ui: &Ui, s: &str, size: f32) -> (f32, f32) {
    let g = ui.painter().layout_no_wrap(
        s.to_string(),
        FontId::proportional(size),
        ui.visuals().text_color(),
    );
    (g.rect.width(), g.rect.height())
}

fn draw_text(painter: &Painter, pos: Pos2, s: &str, size: f32, color: Color32) -> (f32, f32) {
    let g = painter.text(pos, Align2::LEFT_TOP, s, FontId::proportional(size), color);
    (g.width(), g.height())
}

fn measure(ui: &Ui, expr: &Expr, size: f32) -> Metrics {
    let base = |e: &Expr| measure(ui, e, size);
    match expr {
        Expr::Number(n) => match n.to_string().split_once('/') {
            Some((num, den)) => {
                let (nw, nh) = text_size(ui, num, size);
                let (dw, dh) = text_size(ui, den, size);
                let w = nw.max(dw) + 6.0;
                let h = nh + dh + 4.0;
                (w, h, nh + 2.0)
            }
            None => {
                let (w, h) = text_size(ui, &n.to_string(), size);
                (w, h, h * 0.8)
            }
        },
        Expr::Variable(name) => {
            let (w, h) = text_size(ui, name, size);
            (w, h, h * 0.8)
        }
        Expr::Constant(Constant::Pi) => {
            let (w, h) = text_size(ui, "π", size);
            (w, h, h * 0.8)
        }
        Expr::Constant(Constant::E) => {
            let (w, h) = text_size(ui, "e", size);
            (w, h, h * 0.8)
        }
        Expr::Neg(inner) => {
            let (mw, mh, mb) = base(inner);
            let (sw, sh) = text_size(ui, "-", size);
            if matches!(inner.as_ref(), Expr::BinOp { .. }) {
                let (pw, ph) = text_size(ui, "(", size);
                (
                    mw + sw + 2.0 * pw + 2.0,
                    mh.max(sh).max(ph),
                    mb.max(sh * 0.8),
                )
            } else {
                (mw + sw, mh.max(sh), mb.max(sh * 0.8))
            }
        }
        Expr::BinOp { op, lhs, rhs } => match op {
            BinOp::Div => {
                let (nw, nh, _) = base(lhs);
                let (dw, dh, _) = base(rhs);
                let w = nw.max(dw) + 6.0;
                let h = nh + dh + 4.0;
                (w, h, nh + 2.0)
            }
            BinOp::Pow => {
                let (bw, bh, bb) = base(lhs);
                let (ew, eh, eb) = measure(ui, rhs, size * 0.7);
                let h = bh.max(bb + eh - eb + 0.4 * size).max(bb + 0.35 * size);
                (bw + ew, h, bb)
            }
            _ => {
                let (lw, lh, lb) = base(lhs);
                let (rw, rh, rb) = base(rhs);
                let (sw, sh) = match op {
                    BinOp::Add => text_size(ui, "+", size),
                    BinOp::Sub => text_size(ui, "−", size),
                    BinOp::Mul => (0.25 * size, size * 0.6),
                    _ => (0.0, 0.0),
                };
                let gap = if matches!(op, BinOp::Add | BinOp::Sub) {
                    size * 0.3
                } else {
                    0.0
                };
                let h = lh.max(rh).max(sh);
                let baseline = lb.max(rb).max(sh * 0.8);
                (lw + sw + rw + 2.0 * gap, h, baseline)
            }
        },
        Expr::Call { name, args } => {
            if name == "sqrt" && args.len() == 1 {
                let (aw, ah, ab) = base(&args[0]);
                let (rw, rh) = text_size(ui, "√", size);
                (rw + aw + 2.0, ah.max(rh), ab.max(rh * 0.8))
            } else if name == "exp" && args.len() == 1 {
                let (bw, bh) = text_size(ui, "e", size);
                let bb = bh * 0.8;
                let (ew, eh, eb) = measure(ui, &args[0], size * 0.7);
                let h = bh.max(bb + eh - eb + 0.4 * size).max(bb + 0.35 * size);
                (bw + ew, h, bb)
            } else if name == "abs" && args.len() == 1 {
                let (aw, ah, ab) = base(&args[0]);
                let (bw, bh) = text_size(ui, "|", size);
                (aw + 2.0 * bw, ah.max(bh), ab.max(bh * 0.8))
            } else {
                let label = call_label(name);
                let (lw, lh) = text_size(ui, label, size);
                let (pw, ph) = text_size(ui, "(", size);
                let (cw, ch) = text_size(ui, ")", size);
                let mut w = lw + pw + cw;
                let mut h = lh.max(ph).max(ch);
                let mut baseline = lh * 0.8;
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        let (kw, kh) = text_size(ui, ", ", size);
                        w += kw;
                        h = h.max(kh);
                    }
                    let (aw, ah, ab) = base(arg);
                    w += aw;
                    h = h.max(ah);
                    baseline = baseline.max(ab);
                }
                (w, h, baseline)
            }
        }
        Expr::Unit(amount, unit) => {
            let (aw, ah, ab) = base(amount);
            let (uw, uh) = text_size(ui, unit, size * 0.7);
            let h = ah.max(ab + uh - 0.7 * size * 0.8 + 0.35 * size);
            (aw + uw, h, ab)
        }
        Expr::Text(s) => {
            let (w, h) = text_size(ui, &format!("\"{s}\""), size);
            (w, h, h * 0.8)
        }
        Expr::Matrix(rows) => {
            if rows.is_empty() {
                let (w, h) = text_size(ui, "[]", size);
                return (w, h, h * 0.8);
            }
            let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
            let mut col_w = vec![0.0f32; cols];
            let mut row_h = vec![0.0f32; rows.len()];
            let mut baselines: Vec<f32> = Vec::new();
            for (i, row) in rows.iter().enumerate() {
                let mut row_base = 0.0f32;
                for (j, cell) in row.iter().enumerate() {
                    let (w, h, b) = base(cell);
                    col_w[j] = col_w[j].max(w);
                    row_h[i] = row_h[i].max(h);
                    row_base = row_base.max(b);
                }
                baselines.push(row_base);
            }
            let grid_w: f32 =
                col_w.iter().sum::<f32>() + 0.3 * size * (cols.saturating_sub(1)) as f32;
            let total_h: f32 =
                row_h.iter().sum::<f32>() + 0.25 * size * (rows.len().saturating_sub(1)) as f32;
            let (bw, _) = text_size(ui, "[", size);
            (
                grid_w + 2.0 * bw,
                total_h,
                baselines.first().copied().unwrap_or(size * 0.8),
            )
        }
    }
}

fn call_label(name: &str) -> &'static str {
    match name {
        "sin" => "sin",
        "cos" => "cos",
        "tan" => "tan",
        "sec" => "sec",
        "csc" => "csc",
        "cot" => "cot",
        "ln" => "ln",
        "sinh" => "sinh",
        "cosh" => "cosh",
        "tanh" => "tanh",
        "asin" => "arcsin",
        "acos" => "arccos",
        "atan" => "arctan",
        "asinh" => "arsinh",
        "acosh" => "arcosh",
        "atanh" => "artanh",
        "erf" => "erf",
        "erfi" => "erfi",
        "fresnels" => "S",
        "fresnelc" => "C",
        "ei" => "Ei",
        "ci" => "Ci",
        "si" => "Si",
        "gamma" => "Γ",
        "digamma" => "ψ",
        "lambertw" => "W",
        "log10" => "log₁₀",
        _ => "fn",
    }
}

fn draw_at(ui: &Ui, pos: Pos2, expr: &Expr, size: f32, color: Color32) -> Metrics {
    let painter = ui.painter().clone();
    match expr {
        Expr::Number(n) => match n.to_string().split_once('/') {
            Some((num, den)) => {
                let (nw, nh) = draw_text(&painter, pos, num, size, color);
                let (dw, _dh) = text_size(ui, den, size);
                let w = nw.max(dw) + 6.0;
                let den_pos = Pos2::new(pos.x + (w - dw) / 2.0, pos.y + nh + 2.0);
                let (_dw2, dh2) = draw_text(&painter, den_pos, den, size, color);
                let _ = (dw, dh2);
                let bar_y = pos.y + nh + 2.0;
                painter.line_segment(
                    [Pos2::new(pos.x, bar_y), Pos2::new(pos.x + w, bar_y)],
                    Stroke::new(1.0_f32, color),
                );
                (w, nh + dh2 + 4.0, nh + 2.0)
            }
            None => {
                let (w, h) = draw_text(&painter, pos, &n.to_string(), size, color);
                (w, h, h * 0.8)
            }
        },
        Expr::Variable(name) => {
            let (w, h) = draw_text(&painter, pos, name, size, color);
            (w, h, h * 0.8)
        }
        Expr::Constant(Constant::Pi) => {
            let (w, h) = draw_text(&painter, pos, "π", size, color);
            (w, h, h * 0.8)
        }
        Expr::Constant(Constant::E) => {
            let (w, h) = draw_text(&painter, pos, "e", size, color);
            (w, h, h * 0.8)
        }
        Expr::Neg(inner) => {
            let (sw, sh) = draw_text(&painter, pos, "-", size, color);
            if matches!(inner.as_ref(), Expr::BinOp { .. }) {
                let (pw, _) = draw_text(&painter, Pos2::new(pos.x + sw, pos.y), "(", size, color);
                let (mw, mh, mb) =
                    draw_at(ui, Pos2::new(pos.x + sw + pw, pos.y), inner, size, color);
                let (pw2, ph) = draw_text(
                    &painter,
                    Pos2::new(pos.x + sw + pw + mw, pos.y),
                    ")",
                    size,
                    color,
                );
                (sw + pw + mw + pw2, mh.max(sh).max(ph), mb.max(sh * 0.8))
            } else {
                let (mw, mh, mb) = draw_at(ui, Pos2::new(pos.x + sw, pos.y), inner, size, color);
                (sw + mw, mh.max(sh), mb.max(sh * 0.8))
            }
        }
        Expr::BinOp { op, lhs, rhs } => match op {
            BinOp::Div => {
                let (nw, nh, _) = draw_at(ui, pos, lhs, size, color);
                let (dw, _dh, _) = measure(ui, rhs, size);
                let w = nw.max(dw) + 6.0;
                let den_pos = Pos2::new(pos.x + (w - dw) / 2.0, pos.y + nh + 2.0);
                let (_, dh2, _) = draw_at(ui, den_pos, rhs, size, color);
                let bar_y = pos.y + nh + 2.0;
                painter.line_segment(
                    [Pos2::new(pos.x, bar_y), Pos2::new(pos.x + w, bar_y)],
                    Stroke::new(1.0_f32, color),
                );
                (w, nh + dh2 + 4.0, nh + 2.0)
            }
            BinOp::Pow => {
                let (bw, bh, bb) = draw_at(ui, pos, lhs, size, color);
                let exp_pos = Pos2::new(pos.x + bw, pos.y + bb - 0.45 * size);
                let (ew, eh, eb) = draw_at(ui, exp_pos, rhs, size * 0.7, color);
                let h = bh.max(bb + eh - eb + 0.4 * size).max(bb + 0.35 * size);
                (bw + ew, h, bb)
            }
            _ => {
                let (lw, _lh, lb) = draw_at(ui, pos, lhs, size, color);
                let (rw, rh, rb) = measure(ui, rhs, size);
                let (sw, sh) = match op {
                    BinOp::Add => text_size(ui, "+", size),
                    BinOp::Sub => text_size(ui, "−", size),
                    BinOp::Mul => (0.25 * size, size * 0.6),
                    _ => (0.0, 0.0),
                };
                let gap = if matches!(op, BinOp::Add | BinOp::Sub) {
                    size * 0.3
                } else {
                    0.0
                };
                let baseline = lb.max(rb).max(sh * 0.8);
                let mut x = pos.x + lw + gap;
                match op {
                    BinOp::Add => {
                        draw_text(
                            &painter,
                            Pos2::new(x, pos.y + baseline - sh * 0.8),
                            "+",
                            size,
                            color,
                        );
                    }
                    BinOp::Sub => {
                        draw_text(
                            &painter,
                            Pos2::new(x, pos.y + baseline - sh * 0.8),
                            "−",
                            size,
                            color,
                        );
                    }
                    _ => {}
                }
                x += sw + gap;
                let (rw2, rh2, _) =
                    draw_at(ui, Pos2::new(x, pos.y + baseline - rb), rhs, size, color);
                let _ = (rw, rh);
                (x - pos.x + rw2, rh2.max(sh), baseline)
            }
        },
        Expr::Call { name, args } => {
            if name == "sqrt" && args.len() == 1 {
                let (rw, _) = draw_text(&painter, pos, "√", size, color);
                let arg_pos = Pos2::new(pos.x + rw, pos.y);
                let (aw, ah, ab) = draw_at(ui, arg_pos, &args[0], size, color);
                painter.line_segment(
                    [
                        Pos2::new(arg_pos.x, pos.y - 1.0),
                        Pos2::new(arg_pos.x + aw, pos.y - 1.0),
                    ],
                    Stroke::new(1.0_f32, color),
                );
                return (rw + aw + 2.0, ah, ab);
            }
            if name == "exp" && args.len() == 1 {
                let (bw, bh) = draw_text(&painter, pos, "e", size, color);
                let bb = bh * 0.8;
                let exp_pos = Pos2::new(pos.x + bw, pos.y + bb - 0.45 * size);
                let (ew, eh, eb) = draw_at(ui, exp_pos, &args[0], size * 0.7, color);
                let h = bh.max(bb + eh - eb + 0.4 * size).max(bb + 0.35 * size);
                return (bw + ew, h, bb);
            }
            if name == "abs" && args.len() == 1 {
                let (bw, bh) = draw_text(&painter, pos, "|", size, color);
                let (aw, ah, ab) = draw_at(ui, Pos2::new(pos.x + bw, pos.y), &args[0], size, color);
                draw_text(
                    &painter,
                    Pos2::new(pos.x + bw + aw, pos.y),
                    "|",
                    size,
                    color,
                );
                return (aw + 2.0 * bw, ah.max(bh), ab.max(bh * 0.8));
            }
            let label = call_label(name);
            let (lw, lh) = draw_text(&painter, pos, label, size, color);
            let (pw, _) = draw_text(&painter, Pos2::new(pos.x + lw, pos.y), "(", size, color);
            let mut x = pos.x + lw + pw;
            let mut baseline = lh * 0.8;
            let mut h = lh;
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    let (kw, kh) = draw_text(&painter, Pos2::new(x, pos.y), ", ", size, color);
                    x += kw;
                    h = h.max(kh);
                }
                let (_, _, ab) = measure(ui, arg, size);
                let (aw, ah, ab2) =
                    draw_at(ui, Pos2::new(x, pos.y + baseline - ab), arg, size, color);
                x += aw;
                h = h.max(ah);
                baseline = baseline.max(ab2);
            }
            let (cw, ch) = draw_text(&painter, Pos2::new(x, pos.y), ")", size, color);
            (x - pos.x + cw, h.max(ch), baseline)
        }
        Expr::Unit(amount, unit) => {
            let (aw, ah, ab) = draw_at(ui, pos, amount, size, color);
            let upos = Pos2::new(pos.x + aw, pos.y + ab - 0.35 * size);
            let (uw, uh, _) = draw_at(ui, upos, &Expr::Variable(unit.clone()), size * 0.7, color);
            let h = ah.max(ab + uh - 0.7 * size * 0.8 + 0.35 * size);
            (aw + uw, h, ab)
        }
        Expr::Text(s) => {
            let (w, h) = draw_text(&painter, pos, &format!("\"{s}\""), size, color);
            (w, h, h * 0.8)
        }
        Expr::Matrix(rows) => {
            if rows.is_empty() {
                let (w, h) = draw_text(&painter, pos, "[]", size, color);
                return (w, h, h * 0.8);
            }
            let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
            let mut col_w = vec![0.0f32; cols];
            let mut row_h = vec![0.0f32; rows.len()];
            let mut row_base = vec![0.0f32; rows.len()];
            for (i, row) in rows.iter().enumerate() {
                for (j, cell) in row.iter().enumerate() {
                    let (w, h, b) = measure(ui, cell, size);
                    col_w[j] = col_w[j].max(w);
                    row_h[i] = row_h[i].max(h);
                    row_base[i] = row_base[i].max(b);
                }
            }
            let (bw, _) = text_size(ui, "[", size);
            let mut y = pos.y;
            for (i, row) in rows.iter().enumerate() {
                let mut x = pos.x + bw;
                for (j, cell) in row.iter().enumerate() {
                    let (cw, _, cb) = measure(ui, cell, size);
                    draw_at(
                        ui,
                        Pos2::new(x + (col_w[j] - cw) / 2.0, y + row_base[i] - cb),
                        cell,
                        size,
                        color,
                    );
                    x += col_w[j] + 0.3 * size;
                }
                y += row_h[i] + 0.25 * size;
            }
            draw_text(&painter, pos, "[", size, color);
            let grid_w: f32 =
                col_w.iter().sum::<f32>() + 0.3 * size * (cols.saturating_sub(1)) as f32;
            draw_text(
                &painter,
                Pos2::new(pos.x + bw + grid_w, pos.y),
                "]",
                size,
                color,
            );
            let total_h: f32 =
                row_h.iter().sum::<f32>() + 0.25 * size * (rows.len().saturating_sub(1)) as f32;
            (
                grid_w + 2.0 * bw,
                total_h,
                row_base.first().copied().unwrap_or(size * 0.8),
            )
        }
    }
}
