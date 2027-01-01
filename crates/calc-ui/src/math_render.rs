//! Typeset rendering of `Expr` trees with egui: stacked fractions,
//! raised superscripts, radicals, and matrix grids, instead of
//! plain `3*x^2 + 3` text.

use calc_core::expr::{BinOp, Constant, Expr};
use eframe::egui::{Align2, Color32, FontId, Painter, Pos2, Stroke, Ui, Vec2};
use std::collections::HashMap;

const BASE_SIZE: f32 = 22.0;

/// Draw `expr` typeset in the UI, allocating exactly its measured size.
pub fn draw_math(ui: &mut Ui, expr: &Expr) {
    // One cache per top-level pass: `measure` and `draw_at` share it, so
    // subtrees re-measured during drawing are served from the cache
    // instead of being re-laid-out. The cache is dropped with the pass,
    // so it can never serve metrics computed under a different font set.
    let mut cache = MetricsCache::new();
    let (w, h, _) = measure(ui.painter(), expr, BASE_SIZE, &mut cache);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), eframe::egui::Sense::hover());
    let color = ui.visuals().text_color();
    let painter = ui.painter().clone();
    draw_at(
        &painter,
        rect.left_top(),
        expr,
        BASE_SIZE,
        color,
        &mut cache,
    );
}

/// (width, height, baseline offset from the top)
type Metrics = (f32, f32, f32);

/// Maximum number of entries in a [`MetricsCache`]. Inserting past the
/// cap clears the cache first, bounding memory for pathological trees.
const METRICS_CACHE_CAP: usize = 1024;

/// Key for a cached measurement.
///
/// `expr_hash` is the deterministic structural hash of the subtree.
/// `size_bits` / `pixels_per_point_bits` capture the font identity as
/// used by the painter: every measurement in this module goes through
/// `text_size`, which always uses `FontId::proportional(size)`, so the
/// family is fixed and only the size (and the painter's
/// pixels-per-point, which scales glyph rasterisation) can change the
/// result. The underlying font *definitions* are not finger-printable
/// through egui's public `Fonts` API, which is why a `MetricsCache`
/// must live only for a single `draw_math` pass against one painter:
/// within that pass the font set cannot change, so `(size,
/// pixels_per_point)` plus the subtree hash is a complete key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct CacheKey {
    expr_hash: u64,
    size_bits: u32,
    pixels_per_point_bits: u32,
}

/// Bounded cache of subtree metrics, shared by `measure` and `draw_at`
/// within one top-level pass. See [`CacheKey`] for why it must not
/// outlive that pass.
#[derive(Debug, Default)]
struct MetricsCache {
    entries: HashMap<CacheKey, Metrics>,
    hits: usize,
    misses: usize,
}

impl MetricsCache {
    fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn hits(&self) -> usize {
        self.hits
    }

    #[cfg(test)]
    fn misses(&self) -> usize {
        self.misses
    }

    fn get(&mut self, key: &CacheKey) -> Option<Metrics> {
        match self.entries.get(key) {
            Some(metrics) => {
                self.hits += 1;
                Some(*metrics)
            }
            None => {
                self.misses += 1;
                None
            }
        }
    }

    fn insert(&mut self, key: CacheKey, metrics: Metrics) {
        if self.entries.len() >= METRICS_CACHE_CAP {
            self.entries.clear();
        }
        self.entries.insert(key, metrics);
    }
}

fn cache_key(painter: &Painter, expr: &Expr, size: f32) -> CacheKey {
    CacheKey {
        expr_hash: expr_hash(expr),
        size_bits: size.to_bits(),
        pixels_per_point_bits: painter.pixels_per_point().to_bits(),
    }
}

/// Deterministic structural hash of an `Expr` tree.
///
/// `Expr` does not derive `Hash` (and `Rational` has no public
/// numerator/denominator accessors), so this hashes the canonical
/// `Display` form of numbers and recurses over every variant,
/// distinguishing variant, operand order, string payloads, and
/// collection lengths. It deliberately does not use
/// `std::collections::hash_map::DefaultHasher`, whose keys are
/// randomised per instance and would make hashes differ between calls.
fn expr_hash(expr: &Expr) -> u64 {
    let mut state = 0xcbf2_9ce4_8422_2325u64;
    hash_expr(&mut state, expr);
    state
}

fn hash_mix(state: u64, value: u64) -> u64 {
    state
        ^ value
            .wrapping_add(0x9e37_79b9_7f4a_7c15)
            .wrapping_add(state << 6)
            .wrapping_add(state >> 2)
}

fn hash_str(state: &mut u64, s: &str) {
    *state = hash_mix(*state, s.len() as u64);
    for &byte in s.as_bytes() {
        *state = hash_mix(*state, u64::from(byte));
    }
    // Terminator so a string cannot be confused with the following field.
    *state = hash_mix(*state, 0xff);
}

fn hash_expr(state: &mut u64, expr: &Expr) {
    match expr {
        Expr::Number(n) => {
            *state = hash_mix(*state, 1);
            hash_str(state, &n.to_string());
        }
        Expr::Variable(name) => {
            *state = hash_mix(*state, 2);
            hash_str(state, name);
        }
        Expr::Constant(constant) => {
            *state = hash_mix(*state, 3);
            *state = hash_mix(
                *state,
                match constant {
                    Constant::Pi => 0,
                    Constant::E => 1,
                    Constant::SpeedOfLight => 2,
                    Constant::Planck => 3,
                    Constant::ReducedPlanck => 4,
                    Constant::Gravitational => 5,
                    Constant::Boltzmann => 6,
                    Constant::ElementaryCharge => 7,
                    Constant::Avogadro => 8,
                    Constant::VacuumPermittivity => 9,
                    Constant::VacuumPermeability => 10,
                    Constant::ElectronMass => 11,
                },
            );
        }
        Expr::Neg(inner) => {
            *state = hash_mix(*state, 4);
            hash_expr(state, inner);
        }
        Expr::BinOp { op, lhs, rhs } => {
            *state = hash_mix(*state, 5);
            *state = hash_mix(
                *state,
                match op {
                    BinOp::Add => 0,
                    BinOp::Sub => 1,
                    BinOp::Mul => 2,
                    BinOp::Div => 3,
                    BinOp::Pow => 4,
                },
            );
            hash_expr(state, lhs);
            hash_expr(state, rhs);
        }
        Expr::Call { name, args } => {
            *state = hash_mix(*state, 6);
            hash_str(state, name);
            *state = hash_mix(*state, args.len() as u64);
            for arg in args {
                hash_expr(state, arg);
            }
        }
        Expr::Text(s) => {
            *state = hash_mix(*state, 7);
            hash_str(state, s);
        }
        Expr::Matrix(rows) => {
            *state = hash_mix(*state, 8);
            *state = hash_mix(*state, rows.len() as u64);
            for row in rows {
                *state = hash_mix(*state, row.len() as u64);
                for cell in row {
                    hash_expr(state, cell);
                }
            }
        }
        Expr::Unit(amount, unit) => {
            *state = hash_mix(*state, 9);
            hash_expr(state, amount);
            hash_str(state, unit);
        }
    }
}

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

fn measure(painter: &Painter, expr: &Expr, size: f32, cache: &mut MetricsCache) -> Metrics {
    let key = cache_key(painter, expr, size);
    if let Some(metrics) = cache.get(&key) {
        return metrics;
    }
    let metrics = measure_uncached(painter, expr, size, cache);
    cache.insert(key, metrics);
    metrics
}

fn measure_uncached(
    painter: &Painter,
    expr: &Expr,
    size: f32,
    cache: &mut MetricsCache,
) -> Metrics {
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
        Expr::Constant(c) => {
            let (w, h) = text_size(painter, &Expr::Constant(*c).to_string(), size);
            (w, h, h * 0.8)
        }
        Expr::Neg(inner) => {
            let (mw, mh, mb) = measure(painter, inner, size, cache);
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
                let (nw, nh, _) = measure(painter, lhs, size, cache);
                let (dw, dh, _) = measure(painter, rhs, size, cache);
                let w = nw.max(dw) + 6.0;
                let h = nh + dh + 4.0;
                (w, h, nh + 2.0)
            }
            BinOp::Pow => {
                let (bw, bh, bb) = measure_child(painter, lhs, BinOp::Pow, true, size, cache);
                let (ew, eh, eb) = measure(painter, rhs, size * 0.7, cache);
                let top = bb - 0.45 * size - eb;
                let pad = (-top).max(0.0);
                let h = pad + bh.max(top + eh);
                (bw + ew, h, pad + bb)
            }
            _ => {
                let (lw, lh, lb) = measure_child(painter, lhs, *op, true, size, cache);
                let (rw, rh, rb) = measure_child(painter, rhs, *op, false, size, cache);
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
                let (aw, ah, ab) = measure(painter, &args[0], size, cache);
                let (rw, rh) = text_size(painter, "√", size);
                (rw + aw + 2.0, ah.max(rh), ab.max(rh * 0.8))
            } else if name == "exp" && args.len() == 1 {
                let (bw, bh) = text_size(painter, "e", size);
                let bb = bh * 0.8;
                let (ew, eh, eb) = measure(painter, &args[0], size * 0.7, cache);
                let top = bb - 0.45 * size - eb;
                let pad = (-top).max(0.0);
                let h = pad + bh.max(top + eh);
                (bw + ew, h, pad + bb)
            } else if name == "abs" && args.len() == 1 {
                let (aw, ah, ab) = measure(painter, &args[0], size, cache);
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
                    let (aw, ah, ab) = measure(painter, arg, size, cache);
                    w += aw;
                    h = h.max(ah);
                    baseline = baseline.max(ab);
                }
                (w, h, baseline)
            }
        }
        Expr::Unit(amount, unit) => {
            let (aw, ah, ab) = measure(painter, amount, size, cache);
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
                    let (w, h, b) = measure(painter, cell, size, cache);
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
    cache: &mut MetricsCache,
) -> Metrics {
    let (w, h, b) = measure(painter, child, size, cache);
    if needs_parens(child, parent, is_left) {
        let ps = paren_size(painter, h, size);
        let (pw, ph) = text_size(painter, "(", ps);
        (w + 2.0 * pw, h.max(ph), b)
    } else {
        (w, h, b)
    }
}

// Cache threading adds one argument to the pre-existing 7-argument
// signature; the parameter list mirrors `draw_at` plus the parent op.
#[allow(clippy::too_many_arguments)]
fn draw_child(
    painter: &Painter,
    pos: Pos2,
    child: &Expr,
    parent: BinOp,
    is_left: bool,
    size: f32,
    color: Color32,
    cache: &mut MetricsCache,
) -> Metrics {
    if !needs_parens(child, parent, is_left) {
        return draw_at(painter, pos, child, size, color, cache);
    }
    let (_, mh, _) = measure(painter, child, size, cache);
    let ps = paren_size(painter, mh, size);
    let (_pw, ph) = text_size(painter, "(", ps);
    // Center the parens vertically on the child's height.
    let paren_y = pos.y + (mh - ph) / 2.0;
    let (pw, _) = draw_text(painter, Pos2::new(pos.x, paren_y), "(", ps, color);
    let (mw2, mh2, mb2) = draw_at(
        painter,
        Pos2::new(pos.x + pw, pos.y),
        child,
        size,
        color,
        cache,
    );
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

fn draw_at(
    painter: &Painter,
    pos: Pos2,
    expr: &Expr,
    size: f32,
    color: Color32,
    cache: &mut MetricsCache,
) -> Metrics {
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
        Expr::Constant(c) => {
            let (w, h) = draw_text(painter, pos, &Expr::Constant(*c).to_string(), size, color);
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
                    cache,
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
                let (mw, mh, mb) = draw_at(
                    painter,
                    Pos2::new(pos.x + sw, pos.y),
                    inner,
                    size,
                    color,
                    cache,
                );
                (sw + mw, mh.max(sh), mb.max(sh * 0.8))
            }
        }
        Expr::BinOp { op, lhs, rhs } => match op {
            BinOp::Div => {
                let (nw, _nh, _) = measure(painter, lhs, size, cache);
                let (dw, _dh, _) = measure(painter, rhs, size, cache);
                let w = nw.max(dw) + 6.0;
                let num_pos = Pos2::new(pos.x + (w - nw) / 2.0, pos.y);
                let (_, nh2, _) = draw_at(painter, num_pos, lhs, size, color, cache);
                let den_pos = Pos2::new(pos.x + (w - dw) / 2.0, pos.y + nh2 + 2.0);
                let (_, dh2, _) = draw_at(painter, den_pos, rhs, size, color, cache);
                let bar_y = pos.y + nh2 + 2.0;
                painter.line_segment(
                    [Pos2::new(pos.x, bar_y), Pos2::new(pos.x + w, bar_y)],
                    Stroke::new(1.0_f32, color),
                );
                (w, nh2 + dh2 + 4.0, nh2 + 2.0)
            }
            BinOp::Pow => {
                let (_, bh, bb) = measure_child(painter, lhs, BinOp::Pow, true, size, cache);
                let (_, eh, eb) = measure(painter, rhs, size * 0.7, cache);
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
                    cache,
                );
                let (ew, _, _) = draw_at(
                    painter,
                    Pos2::new(pos.x + bw, pos.y + pad + top),
                    rhs,
                    size * 0.7,
                    color,
                    cache,
                );
                (bw + ew, pad + bh.max(top + eh), pad + bb)
            }
            _ => {
                // Center operands against each other's *content*
                // heights (excluding paren padding), so a coefficient
                // aligns with its parenthesized term, not the parens.
                let (lw, lh, lb) = measure(painter, lhs, size, cache);
                let (rw, rh, rb) = measure(painter, rhs, size, cache);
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
                    cache,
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
                    cache,
                );
                (x - pos.x + rw2, lh.max(rh2).max(sh), baseline)
            }
        },
        Expr::Call { name, args } => {
            if name == "sqrt" && args.len() == 1 {
                let (rw, _) = draw_text(painter, pos, "√", size, color);
                let arg_pos = Pos2::new(pos.x + rw, pos.y);
                let (aw, ah, ab) = draw_at(painter, arg_pos, &args[0], size, color, cache);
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
                let (_, bh, _) = measure(painter, &Expr::Constant(Constant::E), size, cache);
                let (_, eh, eb) = measure(painter, &args[0], size * 0.7, cache);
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
                    cache,
                );
                return (bw + ew2, pad + bh.max(top + eh), pad + bb);
            }
            if name == "abs" && args.len() == 1 {
                let (bw, bh) = draw_text(painter, pos, "|", size, color);
                let (aw, ah, ab) = draw_at(
                    painter,
                    Pos2::new(pos.x + bw, pos.y),
                    &args[0],
                    size,
                    color,
                    cache,
                );
                draw_text(painter, Pos2::new(pos.x + bw + aw, pos.y), "|", size, color);
                return (aw + 2.0 * bw, ah.max(bh), ab.max(bh * 0.8));
            }
            let label = call_label(name);
            let (lw, lh) = draw_text(painter, pos, label, size, color);
            let (pw, _) = draw_text(painter, Pos2::new(pos.x + lw, pos.y), "(", size, color);
            // Measure first so arguments can be box-centered
            // against the tallest argument.
            let arg_metrics: Vec<Metrics> = args
                .iter()
                .map(|a| measure(painter, a, size, cache))
                .collect();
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
                    cache,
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
            let (aw, ah, ab) = draw_at(painter, pos, amount, size, color, cache);
            let upos = Pos2::new(pos.x + aw, pos.y + ab - 0.35 * size);
            let (uw, uh, _) = draw_at(
                painter,
                upos,
                &Expr::Variable(unit.clone()),
                size * 0.7,
                color,
                cache,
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
                    let (w, h, b) = measure(painter, cell, size, cache);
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
                    let (cw, _, cb) = measure(painter, cell, size, cache);
                    draw_at(
                        painter,
                        Pos2::new(x + (col_w[j] - cw) / 2.0, y + row_base[i] - cb),
                        cell,
                        size,
                        color,
                        cache,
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

    fn test_painter() -> Painter {
        let ctx = Context::default();
        // Load fonts before any layout.
        let _ = ctx.run(eframe::egui::RawInput::default(), |_| {});
        Painter::new(
            ctx.clone(),
            LayerId::background(),
            Rect::from_min_size(Pos2::ZERO, Vec2::new(2000.0, 1000.0)),
        )
    }

    #[test]
    fn draw_math_smoke() {
        let painter = test_painter();
        let mut cache = MetricsCache::new();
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
            let (w, h, _) = measure(&painter, &expr, BASE_SIZE, &mut cache);
            assert!(w > 0.0 && h > 0.0, "bad metrics for {src}: {w}x{h}");
            let (w2, h2, _) = draw_at(
                &painter,
                Pos2::new(0.0, 0.0),
                &expr,
                BASE_SIZE,
                color,
                &mut cache,
            );
            assert!(
                (w - w2).abs() < 1e-3 && (h - h2).abs() < 1e-3,
                "measure/draw mismatch for {src}: ({w}, {h}) vs ({w2}, {h2})"
            );
        }
        // Rational fraction rendering path.
        let n = Expr::Number(Rational::from_i64(3, 2).unwrap());
        let (w, h, _) = draw_at(
            &painter,
            Pos2::new(0.0, 0.0),
            &n,
            BASE_SIZE,
            color,
            &mut cache,
        );
        assert!(w > 0.0 && h > 0.0);
        // Parenthesized fraction: coefficient baseline must match
        // the fraction bar, and parens must cover the full height.
        let expr = parse("6 * (x + 2 / 3)").unwrap();
        let (w, h, b) = measure(&painter, &expr, BASE_SIZE, &mut cache);

        let (w2, h2, b2) = draw_at(
            &painter,
            Pos2::new(0.0, 0.0),
            &expr,
            BASE_SIZE,
            color,
            &mut cache,
        );
        eprintln!("6*(x+2/3) measure: w={w} h={h} baseline={b}");
        eprintln!("6*(x+2/3) draw: w={w2} h={h2} baseline={b2}");
        let (_, ph) = text_size(&painter, "(", BASE_SIZE);
        eprintln!("paren text height at base size: {ph}");
        let child = parse("x + 2 / 3").unwrap();
        let (cw, ch, cb) = measure(&painter, &child, BASE_SIZE, &mut cache);
        eprintln!(
            "child measure: w={cw} h={ch} baseline={cb} paren_size={}",
            paren_size(&painter, ch, BASE_SIZE)
        );

        assert!((w - w2).abs() < 1e-3 && (h - h2).abs() < 1e-3 && (b - b2).abs() < 1e-3);
        let frac = parse("2 / 3").unwrap();
        let (_, _fh, fb) = measure(&painter, &frac, BASE_SIZE, &mut cache);

        assert!(
            (b - fb).abs() < 1e-3,
            "coefficient baseline {b} != bar {fb}"
        );
    }

    #[test]
    fn measure_twice_with_same_cache_is_identical_and_hits() {
        let painter = test_painter();
        let expr = parse("3 * x ^ 2 + 3").unwrap();
        let mut cache = MetricsCache::new();
        let first = measure(&painter, &expr, BASE_SIZE, &mut cache);
        let hits_before = cache.hits();
        let misses_before = cache.misses();
        let len_before = cache.len();
        let second = measure(&painter, &expr, BASE_SIZE, &mut cache);
        assert_eq!(first, second);
        assert!(
            cache.hits() > hits_before,
            "second measure of the same expression should be served from the cache"
        );
        assert_eq!(
            cache.misses(),
            misses_before,
            "second measure should not miss the cache"
        );
        assert_eq!(
            cache.len(),
            len_before,
            "second measure should not insert new entries"
        );
        // draw_at shares the same cache and must agree with measure.
        let drawn = draw_at(
            &painter,
            Pos2::new(0.0, 0.0),
            &expr,
            BASE_SIZE,
            Color32::WHITE,
            &mut cache,
        );
        assert!(
            (first.0 - drawn.0).abs() < 1e-3
                && (first.1 - drawn.1).abs() < 1e-3
                && (first.2 - drawn.2).abs() < 1e-3,
            "measure/draw mismatch with cache: {first:?} vs {drawn:?}"
        );
    }

    #[test]
    fn deeply_nested_expression_measures_and_draws() {
        let painter = test_painter();
        // 50 levels of nested calls.
        let mut expr = Expr::Variable("x".to_string());
        for _ in 0..50 {
            expr = Expr::Call {
                name: "sin".to_string(),
                args: vec![expr],
            };
        }
        let mut cache = MetricsCache::new();
        let (w, h, _) = measure(&painter, &expr, BASE_SIZE, &mut cache);
        assert!(w > 0.0 && h > 0.0, "bad metrics for nested calls: {w}x{h}");
        let (w2, h2, _) = draw_at(
            &painter,
            Pos2::new(0.0, 0.0),
            &expr,
            BASE_SIZE,
            Color32::WHITE,
            &mut cache,
        );
        assert!(
            (w - w2).abs() < 1e-3 && (h - h2).abs() < 1e-3,
            "measure/draw mismatch for nested calls: ({w}, {h}) vs ({w2}, {h2})"
        );
        // 50 levels of parentheses around a growing sum.
        let mut src = "x".to_string();
        for _ in 0..50 {
            src = format!("({src} + 1)");
        }
        let expr = parse(&src).unwrap();
        let mut cache = MetricsCache::new();
        let (w, h, _) = measure(&painter, &expr, BASE_SIZE, &mut cache);
        assert!(w > 0.0 && h > 0.0, "bad metrics for nested parens: {w}x{h}");
        let (w2, h2, _) = draw_at(
            &painter,
            Pos2::new(0.0, 0.0),
            &expr,
            BASE_SIZE,
            Color32::WHITE,
            &mut cache,
        );
        assert!(
            (w - w2).abs() < 1e-3 && (h - h2).abs() < 1e-3,
            "measure/draw mismatch for nested parens: ({w}, {h}) vs ({w2}, {h2})"
        );
    }

    #[test]
    fn structurally_different_expressions_do_not_collide() {
        // Hash distinguishes structure, operand order, and payloads
        // across every Expr variant.
        assert_ne!(
            expr_hash(&parse("x + 1").unwrap()),
            expr_hash(&parse("x + 2").unwrap())
        );
        assert_ne!(
            expr_hash(&parse("x + 1").unwrap()),
            expr_hash(&parse("1 + x").unwrap())
        );
        assert_ne!(
            expr_hash(&Expr::Number(Rational::from_i64(1, 2).unwrap())),
            expr_hash(&Expr::Number(Rational::from_i64(1, 3).unwrap()))
        );
        assert_ne!(
            expr_hash(&Expr::Variable("x".to_string())),
            expr_hash(&Expr::Variable("y".to_string()))
        );
        assert_ne!(
            expr_hash(&Expr::Constant(Constant::Pi)),
            expr_hash(&Expr::Constant(Constant::E))
        );
        assert_ne!(
            expr_hash(&Expr::Neg(Box::new(Expr::Variable("x".to_string())))),
            expr_hash(&Expr::Variable("x".to_string()))
        );
        assert_ne!(
            expr_hash(&parse("sin(x)").unwrap()),
            expr_hash(&parse("cos(x)").unwrap())
        );
        assert_ne!(
            expr_hash(&Expr::Text("a".to_string())),
            expr_hash(&Expr::Variable("a".to_string()))
        );
        assert_ne!(
            expr_hash(&parse("[[1]]").unwrap()),
            expr_hash(&parse("[[2]]").unwrap())
        );
        assert_ne!(
            expr_hash(&parse("5_m").unwrap()),
            expr_hash(&parse("5_s").unwrap())
        );
        // Deterministic: hashing the same tree twice gives the same value.
        let expr = parse("(x ^ 2 - 4) / (x + 2)").unwrap();
        assert_eq!(expr_hash(&expr), expr_hash(&expr));

        // Distinct expressions occupy distinct cache entries and yield
        // distinct metrics when they render differently.
        let painter = test_painter();
        let mut cache = MetricsCache::new();
        let short = parse("x").unwrap();
        let long = parse("long_variable_name").unwrap();
        let (sw, _, _) = measure(&painter, &short, BASE_SIZE, &mut cache);
        let (lw, _, _) = measure(&painter, &long, BASE_SIZE, &mut cache);
        assert_eq!(cache.len(), 2, "distinct leaves should be distinct entries");
        assert!(lw > sw, "longer name should be wider: {lw} vs {sw}");
        // Same expression at a different size is a different entry.
        let (sw_small, _, _) = measure(&painter, &short, BASE_SIZE * 0.7, &mut cache);
        assert_eq!(cache.len(), 3, "different size should be a different entry");
        assert!(sw_small < sw, "smaller size should be narrower");
    }

    #[test]
    fn metrics_cache_clears_when_full() {
        let mut cache = MetricsCache::new();
        let key = |i: u64| CacheKey {
            expr_hash: i,
            size_bits: BASE_SIZE.to_bits(),
            pixels_per_point_bits: 1.0f32.to_bits(),
        };
        for i in 0..=METRICS_CACHE_CAP as u64 {
            cache.insert(key(i), (1.0, 2.0, 3.0));
        }
        assert!(
            cache.len() <= METRICS_CACHE_CAP,
            "cache exceeded its cap: {}",
            cache.len()
        );
        // Inserting past the cap clears first, so only the last entry remains.
        assert_eq!(cache.len(), 1);
        assert_eq!(
            cache.get(&key(METRICS_CACHE_CAP as u64)),
            Some((1.0, 2.0, 3.0))
        );
        assert_eq!(cache.get(&key(0)), None);
    }
}
