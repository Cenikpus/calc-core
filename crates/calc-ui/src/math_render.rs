//! Typeset rendering of `Expr` trees with egui: stacked fractions,
//! raised superscripts, radicals, and matrix grids, instead of
//! plain `3*x^2 + 3` text.

use calc_core::expr::{BinOp, Constant, Expr};
use eframe::egui::{Align2, Color32, FontId, Painter, Pos2, Stroke, Ui, Vec2};

const BASE_SIZE: f32 = 22.0;

/// Draw `expr` typeset in the UI, allocating exactly its measured size.
pub fn draw_math(ui: &mut Ui, expr: &Expr) {
    let (w, h, _) = measure(ui.painter(), expr, BASE_SIZE);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), eframe::egui::Sense::hover());
    let color = ui.visuals().text_color();
    let painter = ui.painter().clone();
    draw_at(&painter, rect.left_top(), expr, BASE_SIZE, color);
}

/// (width, height, baseline offset from the top)
type Metrics = (f32, f32, f32);

fn text_size(painter: &Painter, s: &str, size: f32) -> (f32, f32) {
    let g = painter.layout_no_wrap(
        s.to_string(),
        FontId::proportional(size),
        painter.ctx().style().visuals.text_color(),
    );
    (g.rect.width(), g.rect.height())
}

fn draw_text(painter: &Painter, pos: Pos2, s: &str, size: f32, color: Color32) -> (f32, f32) {
    let g = painter.text(pos, Align2::LEFT_TOP, s, FontId::proportional(size), color);
    (g.width(), g.height())
}

fn measure(painter: &Painter, expr: &Expr, size: f32) -> Metrics {
    let base = |e: &Expr| measure(painter, e, size);
    match expr {
        Expr::Number(n) => match n.to_string().split_once('/') {
            Some((num, den)) => {
                let (nw, nh) = text_size(painter, num, size);
                let (dw, dh) = text_size(painter, den, size);
                let w = nw.max(dw) + 6.0;
                let h = nh + dh + 4.0;
                (w, h, nh + 2.0)
            }
            None => {
                let (w, h) = text_size(painter, &n.to_string(), size);
                (w, h, h * 0.8)
            }
        },
        Expr::Variable(name) => {
            let (w, h) = text_size(painter, name, size);
            (w, h, h * 0.8)
        }
        Expr::Constant(Constant::Pi) => {
            let (w, h) = text_size(painter, "π", size);
            (w, h, h * 0.8)
        }
        Expr::Constant(Constant::E) => {
            let (w, h) = text_size(painter, "e", size);
            (w, h, h * 0.8)
        }
        Expr::Neg(inner) => {
            let (mw, mh, mb) = base(inner);
            let (sw, sh) = text_size(painter, "-", size);
            if matches!(inner.as_ref(), Expr::BinOp { .. }) {
                let (pw, ph) = text_size(painter, "(", size);
                (mw + sw + 2.0 * pw, mh.max(sh).max(ph), mb.max(sh * 0.8))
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
                let (bw, bh, bb) = measure_child(painter, lhs, BinOp::Pow, true, size);
                let (ew, eh, eb) = measure(painter, rhs, size * 0.7);
                let top = bb - 0.45 * size - eb;
                let pad = (-top).max(0.0);
                let h = pad + bh.max(top + eh);
                (bw + ew, h, pad + bb)
            }
            _ => {
                let (lw, lh, lb) = measure_child(painter, lhs, *op, true, size);
                let (rw, rh, rb) = measure_child(painter, rhs, *op, false, size);
                let (sw, sh) = match op {
                    BinOp::Add => text_size(painter, "+", size),
                    BinOp::Sub => text_size(painter, "−", size),
                    BinOp::Mul => {
                        // Juxtapose a numeric coefficient with its
                        // term (`6(x + ...)`, `28x^6`); otherwise a
                        // small gap.
                        if matches!(lhs.as_ref(), Expr::Number(_))
                            || matches!(rhs.as_ref(), Expr::Number(_))
                        {
                            (0.0, size * 0.6)
                        } else {
                            (0.25 * size, size * 0.6)
                        }
                    }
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
                let (rw, rh) = text_size(painter, "√", size);
                (rw + aw + 2.0, ah.max(rh), ab.max(rh * 0.8))
            } else if name == "exp" && args.len() == 1 {
                let (bw, bh) = text_size(painter, "e", size);
                let bb = bh * 0.8;
                let (ew, eh, eb) = measure(painter, &args[0], size * 0.7);
                let top = bb - 0.45 * size - eb;
                let pad = (-top).max(0.0);
                let h = pad + bh.max(top + eh);
                (bw + ew, h, pad + bb)
            } else if name == "abs" && args.len() == 1 {
                let (aw, ah, ab) = base(&args[0]);
                let (bw, bh) = text_size(painter, "|", size);
                (aw + 2.0 * bw, ah.max(bh), ab.max(bh * 0.8))
            } else {
                let label = call_label(name);
                let (lw, lh) = text_size(painter, label, size);
                let (pw, ph) = text_size(painter, "(", size);
                let (cw, ch) = text_size(painter, ")", size);
                let mut w = lw + pw + cw;
                let mut h = lh.max(ph).max(ch);
                let mut baseline = lh * 0.8;
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        let (kw, kh) = text_size(painter, ", ", size);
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
            let (uw, uh) = text_size(painter, unit, size * 0.7);
            let h = ah.max(ab + uh - 0.7 * size * 0.8 + 0.35 * size);
            (aw + uw, h, ab)
        }
        Expr::Text(s) => {
            let (w, h) = text_size(painter, &format!("\"{s}\""), size);
            (w, h, h * 0.8)
        }
        Expr::Matrix(rows) => {
            if rows.is_empty() {
                let (w, h) = text_size(painter, "[]", size);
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
            let (bw, _) = text_size(painter, "[", size);
            (
                grid_w + 2.0 * bw,
                total_h,
                baselines.first().copied().unwrap_or(size * 0.8),
            )
        }
    }
}

/// Mirror of `needs_parens` in calc-core: whether `child` needs
/// parentheses when displayed under `parent`.
fn needs_parens(child: &Expr, parent: BinOp, is_left: bool) -> bool {
    match child {
        Expr::BinOp { op, .. } => {
            let child_prec = op.precedence();
            let parent_prec = parent.precedence();
            if child_prec < parent_prec {
                return true;
            }
            if child_prec > parent_prec {
                return false;
            }
            match parent {
                BinOp::Pow => is_left,
                _ => !is_left,
            }
        }
        Expr::Neg(_) => parent == BinOp::Pow && is_left,
        _ => false,
    }
}

/// Font size for a parenthesis that covers a child of height `h`.
/// Overshoot slightly so the glyph ink reaches past the child's ink.
fn paren_size(painter: &Painter, h: f32, size: f32) -> f32 {
    let (_, ph) = text_size(painter, "(", size);
    if ph <= 0.0 {
        return size;
    }
    (h / ph * size * 1.2).clamp(size, size * 3.5)
}

/// Measure a child, adding parenthesis widths when required.
fn measure_child(
    painter: &Painter,
    child: &Expr,
    parent: BinOp,
    is_left: bool,
    size: f32,
) -> Metrics {
    let (w, h, b) = measure(painter, child, size);
    if needs_parens(child, parent, is_left) {
        let ps = paren_size(painter, h, size);
        let (pw, ph) = text_size(painter, "(", ps);
        (w + 2.0 * pw, h.max(ph), b)
    } else {
        (w, h, b)
    }
}

fn draw_child(
    painter: &Painter,
    pos: Pos2,
    child: &Expr,
    parent: BinOp,
    is_left: bool,
    size: f32,
    color: Color32,
) -> Metrics {
    if !needs_parens(child, parent, is_left) {
        return draw_at(painter, pos, child, size, color);
    }
    let (_, mh, _) = measure(painter, child, size);
    let ps = paren_size(painter, mh, size);
    let (_pw, ph) = text_size(painter, "(", ps);
    // Center the parens vertically on the child's height.
    let paren_y = pos.y + (mh - ph) / 2.0;
    let (pw, _) = draw_text(painter, Pos2::new(pos.x, paren_y), "(", ps, color);
    let (mw2, mh2, mb2) = draw_at(painter, Pos2::new(pos.x + pw, pos.y), child, size, color);
    let (pw2, _) = draw_text(
        painter,
        Pos2::new(pos.x + pw + mw2, paren_y),
        ")",
        ps,
        color,
    );
    (pw + mw2 + pw2, mh2.max(ph), mb2)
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

fn draw_at(painter: &Painter, pos: Pos2, expr: &Expr, size: f32, color: Color32) -> Metrics {
    match expr {
        Expr::Number(n) => match n.to_string().split_once('/') {
            Some((num, den)) => {
                let (nw, _nh) = text_size(painter, num, size);
                let (dw, _dh) = text_size(painter, den, size);
                let w = nw.max(dw) + 6.0;
                let num_pos = Pos2::new(pos.x + (w - nw) / 2.0, pos.y);
                let (_, nh2) = draw_text(painter, num_pos, num, size, color);
                let den_pos = Pos2::new(pos.x + (w - dw) / 2.0, pos.y + nh2 + 2.0);
                let (_, dh2) = draw_text(painter, den_pos, den, size, color);
                let bar_y = pos.y + nh2 + 2.0;
                painter.line_segment(
                    [Pos2::new(pos.x, bar_y), Pos2::new(pos.x + w, bar_y)],
                    Stroke::new(1.0_f32, color),
                );
                (w, nh2 + dh2 + 4.0, nh2 + 2.0)
            }
            None => {
                let (w, h) = draw_text(painter, pos, &n.to_string(), size, color);
                (w, h, h * 0.8)
            }
        },
        Expr::Variable(name) => {
            let (w, h) = draw_text(painter, pos, name, size, color);
            (w, h, h * 0.8)
        }
        Expr::Constant(Constant::Pi) => {
            let (w, h) = draw_text(painter, pos, "π", size, color);
            (w, h, h * 0.8)
        }
        Expr::Constant(Constant::E) => {
            let (w, h) = draw_text(painter, pos, "e", size, color);
            (w, h, h * 0.8)
        }
        Expr::Neg(inner) => {
            let (sw, sh) = draw_text(painter, pos, "-", size, color);
            if matches!(inner.as_ref(), Expr::BinOp { .. }) {
                let (pw, _) = draw_text(painter, Pos2::new(pos.x + sw, pos.y), "(", size, color);
                let (mw, mh, mb) = draw_at(
                    painter,
                    Pos2::new(pos.x + sw + pw, pos.y),
                    inner,
                    size,
                    color,
                );
                let (pw2, ph) = draw_text(
                    painter,
                    Pos2::new(pos.x + sw + pw + mw, pos.y),
                    ")",
                    size,
                    color,
                );
                (sw + pw + mw + pw2, mh.max(sh).max(ph), mb.max(sh * 0.8))
            } else {
                let (mw, mh, mb) =
                    draw_at(painter, Pos2::new(pos.x + sw, pos.y), inner, size, color);
                (sw + mw, mh.max(sh), mb.max(sh * 0.8))
            }
        }
        Expr::BinOp { op, lhs, rhs } => match op {
            BinOp::Div => {
                let (nw, _nh, _) = measure(painter, lhs, size);
                let (dw, _dh, _) = measure(painter, rhs, size);
                let w = nw.max(dw) + 6.0;
                let num_pos = Pos2::new(pos.x + (w - nw) / 2.0, pos.y);
                let (_, nh2, _) = draw_at(painter, num_pos, lhs, size, color);
                let den_pos = Pos2::new(pos.x + (w - dw) / 2.0, pos.y + nh2 + 2.0);
                let (_, dh2, _) = draw_at(painter, den_pos, rhs, size, color);
                let bar_y = pos.y + nh2 + 2.0;
                painter.line_segment(
                    [Pos2::new(pos.x, bar_y), Pos2::new(pos.x + w, bar_y)],
                    Stroke::new(1.0_f32, color),
                );
                (w, nh2 + dh2 + 4.0, nh2 + 2.0)
            }
            BinOp::Pow => {
                let (_, bh, bb) = measure_child(painter, lhs, BinOp::Pow, true, size);
                let (_, eh, eb) = measure(painter, rhs, size * 0.7);
                let top = bb - 0.45 * size - eb;
                let pad = (-top).max(0.0);
                let (bw, _, _) = draw_child(
                    painter,
                    Pos2::new(pos.x, pos.y + pad),
                    lhs,
                    BinOp::Pow,
                    true,
                    size,
                    color,
                );
                let (ew, _, _) = draw_at(
                    painter,
                    Pos2::new(pos.x + bw, pos.y + pad + top),
                    rhs,
                    size * 0.7,
                    color,
                );
                (bw + ew, pad + bh.max(top + eh), pad + bb)
            }
            _ => {
                // Center operands against each other's *content*
                // heights (excluding paren padding), so a coefficient
                // aligns with its parenthesized term, not the parens.
                let (lw, lh, lb) = measure(painter, lhs, size);
                let (rw, rh, rb) = measure(painter, rhs, size);
                let (sw, sh) = match op {
                    BinOp::Add => text_size(painter, "+", size),
                    BinOp::Sub => text_size(painter, "−", size),
                    BinOp::Mul => {
                        // Juxtapose a numeric coefficient with its
                        // term (`6(x + ...)`, `28x^6`); otherwise a
                        // small gap.
                        if matches!(lhs.as_ref(), Expr::Number(_))
                            || matches!(rhs.as_ref(), Expr::Number(_))
                        {
                            (0.0, size * 0.6)
                        } else {
                            (0.25 * size, size * 0.6)
                        }
                    }
                    _ => (0.0, 0.0),
                };
                let gap = if matches!(op, BinOp::Add | BinOp::Sub) {
                    size * 0.3
                } else {
                    0.0
                };
                let h = lh.max(rh).max(sh);
                let baseline = lb.max(rb).max(sh * 0.8);
                let (lw2, _, _) = draw_child(
                    painter,
                    Pos2::new(pos.x, pos.y + (h - lh) / 2.0),
                    lhs,
                    *op,
                    true,
                    size,
                    color,
                );
                let _ = (lw2, rw, rh);
                let mut x = pos.x + lw + gap;
                match op {
                    BinOp::Add => {
                        draw_text(
                            painter,
                            Pos2::new(x, pos.y + (h - sh) / 2.0),
                            "+",
                            size,
                            color,
                        );
                    }
                    BinOp::Sub => {
                        draw_text(
                            painter,
                            Pos2::new(x, pos.y + (h - sh) / 2.0),
                            "−",
                            size,
                            color,
                        );
                    }
                    _ => {}
                }
                x += sw + gap;
                let (rw2, rh2, _) = draw_child(
                    painter,
                    Pos2::new(x, pos.y + (h - rh) / 2.0),
                    rhs,
                    *op,
                    false,
                    size,
                    color,
                );
                (x - pos.x + rw2, lh.max(rh2).max(sh), baseline)
            }
        },
        Expr::Call { name, args } => {
            if name == "sqrt" && args.len() == 1 {
                let (rw, _) = draw_text(painter, pos, "√", size, color);
                let arg_pos = Pos2::new(pos.x + rw, pos.y);
                let (aw, ah, ab) = draw_at(painter, arg_pos, &args[0], size, color);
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
                let (_, bh, _) = measure(painter, &Expr::Constant(Constant::E), size);
                let (_, eh, eb) = measure(painter, &args[0], size * 0.7);
                let bb = bh * 0.8;
                let top = bb - 0.45 * size - eb;
                let pad = (-top).max(0.0);
                let (bw, _) = draw_text(painter, Pos2::new(pos.x, pos.y + pad), "e", size, color);
                let (ew2, _, _) = draw_at(
                    painter,
                    Pos2::new(pos.x + bw, pos.y + pad + top),
                    &args[0],
                    size * 0.7,
                    color,
                );
                return (bw + ew2, pad + bh.max(top + eh), pad + bb);
            }
            if name == "abs" && args.len() == 1 {
                let (bw, bh) = draw_text(painter, pos, "|", size, color);
                let (aw, ah, ab) =
                    draw_at(painter, Pos2::new(pos.x + bw, pos.y), &args[0], size, color);
                draw_text(painter, Pos2::new(pos.x + bw + aw, pos.y), "|", size, color);
                return (aw + 2.0 * bw, ah.max(bh), ab.max(bh * 0.8));
            }
            let label = call_label(name);
            let (lw, lh) = draw_text(painter, pos, label, size, color);
            let (pw, _) = draw_text(painter, Pos2::new(pos.x + lw, pos.y), "(", size, color);
            // Measure first so arguments can be box-centered
            // against the tallest argument.
            let arg_metrics: Vec<Metrics> =
                args.iter().map(|a| measure(painter, a, size)).collect();
            let (_, ph) = text_size(painter, "(", size);
            let (_, ch) = text_size(painter, ")", size);
            let mut h = lh.max(ph).max(ch);
            for (i, (_, ah, _)) in arg_metrics.iter().enumerate() {
                h = h.max(*ah);
                if i > 0 {
                    let (_, kh) = text_size(painter, ", ", size);
                    h = h.max(kh);
                }
            }
            let mut baseline = lh * 0.8;
            for (_, _, ab) in &arg_metrics {
                baseline = baseline.max(*ab);
            }
            let mut x = pos.x + lw + pw;
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    let (kw, _) = draw_text(
                        painter,
                        Pos2::new(x, pos.y + (h - text_size(painter, ", ", size).1) / 2.0),
                        ", ",
                        size,
                        color,
                    );
                    x += kw;
                }
                let (_, ah, _) = arg_metrics[i];
                let (aw, _, _) = draw_at(
                    painter,
                    Pos2::new(x, pos.y + (h - ah) / 2.0),
                    arg,
                    size,
                    color,
                );
                x += aw;
            }
            let (cw, _) = draw_text(
                painter,
                Pos2::new(x, pos.y + (h - ch) / 2.0),
                ")",
                size,
                color,
            );
            (x - pos.x + cw, h, baseline)
        }
        Expr::Unit(amount, unit) => {
            let (aw, ah, ab) = draw_at(painter, pos, amount, size, color);
            let upos = Pos2::new(pos.x + aw, pos.y + ab - 0.35 * size);
            let (uw, uh, _) = draw_at(
                painter,
                upos,
                &Expr::Variable(unit.clone()),
                size * 0.7,
                color,
            );
            let h = ah.max(ab + uh - 0.7 * size * 0.8 + 0.35 * size);
            (aw + uw, h, ab)
        }
        Expr::Text(s) => {
            let (w, h) = draw_text(painter, pos, &format!("\"{s}\""), size, color);
            (w, h, h * 0.8)
        }
        Expr::Matrix(rows) => {
            if rows.is_empty() {
                let (w, h) = draw_text(painter, pos, "[]", size, color);
                return (w, h, h * 0.8);
            }
            let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
            let mut col_w = vec![0.0f32; cols];
            let mut row_h = vec![0.0f32; rows.len()];
            let mut row_base = vec![0.0f32; rows.len()];
            for (i, row) in rows.iter().enumerate() {
                for (j, cell) in row.iter().enumerate() {
                    let (w, h, b) = measure(painter, cell, size);
                    col_w[j] = col_w[j].max(w);
                    row_h[i] = row_h[i].max(h);
                    row_base[i] = row_base[i].max(b);
                }
            }
            let (bw, _) = text_size(painter, "[", size);
            let mut y = pos.y;
            for (i, row) in rows.iter().enumerate() {
                let mut x = pos.x + bw;
                for (j, cell) in row.iter().enumerate() {
                    let (cw, _, cb) = measure(painter, cell, size);
                    draw_at(
                        painter,
                        Pos2::new(x + (col_w[j] - cw) / 2.0, y + row_base[i] - cb),
                        cell,
                        size,
                        color,
                    );
                    x += col_w[j] + 0.3 * size;
                }
                y += row_h[i] + 0.25 * size;
            }
            draw_text(painter, pos, "[", size, color);
            let grid_w: f32 =
                col_w.iter().sum::<f32>() + 0.3 * size * (cols.saturating_sub(1)) as f32;
            draw_text(
                painter,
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

#[cfg(test)]
mod tests {
    use super::*;
    use calc_core::number::Rational;
    use calc_core::parser::parse;
    use eframe::egui::{Context, LayerId, Rect};

    #[test]
    fn draw_math_smoke() {
        let ctx = Context::default();
        // Load fonts before any layout.
        let _ = ctx.run(eframe::egui::RawInput::default(), |_| {});
        let painter = Painter::new(
            ctx.clone(),
            LayerId::background(),
            Rect::from_min_size(Pos2::ZERO, Vec2::new(2000.0, 1000.0)),
        );
        let color = Color32::WHITE;
        for src in [
            "3 * x ^ 2 + 3",
            "(x ^ 2 - 4) / (x + 2)",
            "1 / 2",
            "sqrt(x ^ 2 + 1)",
            "sin(x) + cos(2 * x)",
            "exp(x) + ln(x)",
            "[[1, 2], [3, 4]]",
            "5_m",
            "-x ^ 2",
            "6 * (x + 1 / 2)",
            "abs(x - 1)",
            "x ^ (1 / 2)",
            "(x + 1) ^ 3",
        ] {
            let expr = parse(src).unwrap();
            let (w, h, _) = measure(&painter, &expr, BASE_SIZE);
            assert!(w > 0.0 && h > 0.0, "bad metrics for {src}: {w}x{h}");
            let (w2, h2, _) = draw_at(&painter, Pos2::new(0.0, 0.0), &expr, BASE_SIZE, color);
            assert!(
                (w - w2).abs() < 1e-3 && (h - h2).abs() < 1e-3,
                "measure/draw mismatch for {src}: ({w}, {h}) vs ({w2}, {h2})"
            );
        }
        // Rational fraction rendering path.
        let n = Expr::Number(Rational::from_i64(3, 2).unwrap());
        let (w, h, _) = draw_at(&painter, Pos2::new(0.0, 0.0), &n, BASE_SIZE, color);
        assert!(w > 0.0 && h > 0.0);
        // Parenthesized fraction: coefficient baseline must match
        // the fraction bar, and parens must cover the full height.
        let expr = parse("6 * (x + 2 / 3)").unwrap();
        let (w, h, b) = measure(&painter, &expr, BASE_SIZE);

        let (w2, h2, b2) = draw_at(&painter, Pos2::new(0.0, 0.0), &expr, BASE_SIZE, color);
        eprintln!("6*(x+2/3) measure: w={w} h={h} baseline={b}");
        eprintln!("6*(x+2/3) draw: w={w2} h={h2} baseline={b2}");
        let (_, ph) = text_size(&painter, "(", BASE_SIZE);
        eprintln!("paren text height at base size: {ph}");
        let child = parse("x + 2 / 3").unwrap();
        let (cw, ch, cb) = measure(&painter, &child, BASE_SIZE);
        eprintln!(
            "child measure: w={cw} h={ch} baseline={cb} paren_size={}",
            paren_size(&painter, ch, BASE_SIZE)
        );

        assert!((w - w2).abs() < 1e-3 && (h - h2).abs() < 1e-3 && (b - b2).abs() < 1e-3);
        let frac = parse("2 / 3").unwrap();
        let (_, _fh, fb) = measure(&painter, &frac, BASE_SIZE);

        assert!(
            (b - fb).abs() < 1e-3,
            "coefficient baseline {b} != bar {fb}"
        );
    }
}
