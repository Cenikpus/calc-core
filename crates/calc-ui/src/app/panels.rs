//! UI panels: keypad, right-hand tab area, graph, CAS, and modes.

use super::actions::split_top_level_comma;
use super::legend::{draw_arrow, draw_legend_bold, measured_legend_width};
use super::*;
use crate::keypad::{keypad, CursorDir, KeyAction, KeyKind, ShiftMode, SoftMenu};
use calc_core::cas;
use calc_core::expr::{BinOp, Expr};
use calc_core::graph::{sample_curve, Curve, Polyline};
use calc_core::parser;

/// Guard against inverted or degenerate viewport ranges: an empty
/// range (`xmin == xmax`) must be widened, not swapped in place.
pub(crate) fn normalize_viewport(vp: &mut Viewport) {
    if vp.xmin > vp.xmax {
        std::mem::swap(&mut vp.xmin, &mut vp.xmax);
    }
    if vp.xmin == vp.xmax {
        vp.xmax = vp.xmin + 1.0;
    }
    if vp.ymin > vp.ymax {
        std::mem::swap(&mut vp.ymin, &mut vp.ymax);
    }
    if vp.ymin == vp.ymax {
        vp.ymax = vp.ymin + 1.0;
    }
}

/// Cache key for sampled curves, as a string: the expression, the
/// viewport bits, the evaluation context, and a fingerprint of the
/// environment (stored variables and user functions) that sampling
/// consults. (Precision/AngleMode do not implement Hash, so they are
/// encoded textually.)
fn graph_cache_key(
    expr: &str,
    vp: &Viewport,
    ctx: &calc_core::eval::Context,
    env_fingerprint: &str,
) -> String {
    format!(
        "{expr}|{}|{}|{}|{}|{ctx:?}|{env_fingerprint}",
        vp.xmin.to_bits(),
        vp.xmax.to_bits(),
        vp.ymin.to_bits(),
        vp.ymax.to_bits(),
    )
}

/// Full common name for a CONST soft-menu button, shown as a
/// hover tooltip. `None` for non-constant labels.
fn const_hover_text(label: &str) -> Option<&'static str> {
    Some(match label {
        "pi" => "π — pi",
        "e" => "e — Euler's number",
        "c" => "c — speed of light in vacuum",
        "h" => "h — Planck constant",
        "hbar" => "ħ — reduced Planck constant",
        "G" => "G — gravitational constant",
        "kB" => "kB — Boltzmann constant",
        "qe" => "qe — elementary charge",
        "NA" => "NA — Avogadro constant",
        "eps0" => "ε₀ — vacuum permittivity",
        "mu0" => "μ₀ — vacuum permeability",
        "me" => "me — electron mass",
        _ => return None,
    })
}

/// Colour for the plot at `idx`, cycling the palette. Labels and
/// curves must both use this so they always match.
fn plot_color(idx: usize) -> egui::Color32 {
    const COLORS: [egui::Color32; 4] = [
        egui::Color32::from_rgb(21, 101, 192),
        egui::Color32::from_rgb(198, 40, 40),
        egui::Color32::from_rgb(46, 125, 50),
        egui::Color32::from_rgb(194, 124, 0),
    ];
    COLORS[idx % COLORS.len()]
}

/// Lighten a colour by `amt` per channel (for subtle backlighting).
fn lighten(c: egui::Color32, amt: u8) -> egui::Color32 {
    egui::Color32::from_rgb(
        c.r().saturating_add(amt),
        c.g().saturating_add(amt),
        c.b().saturating_add(amt),
    )
}

/// Split `lhs <op> rhs` at the first top-level comparison operator
/// (`<=`, `>=`, `<`, `>`) outside parens.
fn split_inequality(text: &str) -> Option<(String, calc_core::cas::Ineq, String)> {
    use calc_core::cas::Ineq;
    let bytes = text.as_bytes();
    let mut depth: i32 = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth = (depth - 1).max(0),
            b'<' | b'>' if depth == 0 => {
                let (rel, len) = if bytes.get(i + 1) == Some(&b'=') {
                    if bytes[i] == b'<' {
                        (Ineq::Le, 2)
                    } else {
                        (Ineq::Ge, 2)
                    }
                } else if bytes[i] == b'<' {
                    (Ineq::Lt, 1)
                } else {
                    (Ineq::Gt, 1)
                };
                let lhs = text[..i].trim();
                let rhs = text[i + len..].trim();
                if lhs.is_empty() || rhs.is_empty() {
                    return None;
                }
                return Some((lhs.to_string(), rel, rhs.to_string()));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Parse series center/term-count fields, falling back to 0 and 4.
fn parse_series_params(center: &str, terms: &str) -> (f64, usize) {
    (
        center.trim().parse::<f64>().unwrap_or(0.0),
        terms.trim().parse::<usize>().unwrap_or(4),
    )
}

/// Split `lhs = rhs` at the first top-level `=` (outside parens).
fn split_equation(text: &str) -> Option<(String, String)> {
    let mut depth: i32 = 0;
    for (i, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = (depth - 1).max(0),
            '=' if depth == 0 => {
                let (lhs, rhs) = text.split_at(i);
                let lhs = lhs.trim();
                let rhs = rhs[1..].trim();
                if lhs.is_empty() || rhs.is_empty() {
                    return None;
                }
                return Some((lhs.to_string(), rhs.to_string()));
            }
            _ => {}
        }
    }
    None
}

/// Entry line as displayed: a `|` caret at the cursor's char
/// boundary when the entry is non-empty, a single space when empty.
/// Purely presentational — `self.entry` is never modified.
pub(crate) fn entry_display_text(entry: &str, cursor: usize) -> String {
    if entry.is_empty() {
        return " ".to_string();
    }
    let mut pos = cursor.min(entry.len());
    while pos > 0 && !entry.is_char_boundary(pos) {
        pos -= 1;
    }
    let mut out = String::with_capacity(entry.len() + 1);
    out.push_str(&entry[..pos]);
    out.push('|');
    out.push_str(&entry[pos..]);
    out
}

/// Width/height of a Graph-tab arrow key: half the face keys' size
/// (77 × 57.6) in both dimensions.
const GRAPH_ARROW_KEY_W: f32 = 29.0;
const GRAPH_ARROW_KEY_H: f32 = 22.0;

/// Draw one Graph-tab arrow key as a beveled white key with a filled
/// black triangle arrow. Returns true on click.
fn draw_graph_arrow_key(ui: &mut egui::Ui, dir: CursorDir) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(GRAPH_ARROW_KEY_W, GRAPH_ARROW_KEY_H),
        egui::Sense::click(),
    );
    let painter = ui.painter().clone();
    let fill = egui::Color32::WHITE;
    let hi = egui::Color32::from_rgb(200, 200, 200);
    let lo = egui::Color32::from_rgb(140, 140, 140);
    painter.rect(
        rect,
        6.0,
        fill,
        egui::Stroke::new(1.0_f32, lo),
        egui::StrokeKind::Inside,
    );
    painter.line_segment(
        [rect.left_top(), rect.right_top()],
        egui::Stroke::new(1.5_f32, hi),
    );
    painter.line_segment(
        [rect.left_top(), rect.left_bottom()],
        egui::Stroke::new(1.5_f32, hi),
    );
    painter.line_segment(
        [rect.right_bottom(), rect.left_bottom()],
        egui::Stroke::new(1.5_f32, lo),
    );
    painter.line_segment(
        [rect.right_top(), rect.right_bottom()],
        egui::Stroke::new(1.5_f32, lo),
    );
    draw_arrow(&painter, rect.center(), dir, 6.5, egui::Color32::BLACK);
    response.clicked()
}

/// Variable names in a formula, in first-appearance order.
fn equation_variables(formula: &str) -> Result<Vec<String>, calc_core::error::CalcError> {
    fn walk(expr: &calc_core::expr::Expr, out: &mut Vec<String>) {
        use calc_core::expr::Expr;
        match expr {
            Expr::Variable(name) => {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
            Expr::Neg(inner) => walk(inner, out),
            Expr::BinOp { lhs, rhs, .. } => {
                walk(lhs, out);
                walk(rhs, out);
            }
            Expr::Call { args, .. } => {
                for arg in args {
                    walk(arg, out);
                }
            }
            Expr::Matrix(rows) => {
                for row in rows {
                    for cell in row {
                        walk(cell, out);
                    }
                }
            }
            Expr::Unit(amount, _) => walk(amount, out),
            _ => {}
        }
    }
    let mut vars = Vec::new();
    walk(&parser::parse(formula)?, &mut vars);
    Ok(vars)
}

/// Replace non-empty variable values in a formula with numeric
/// literals, leaving blank fields symbolic.
fn substitute_equation(
    formula: &str,
    values: &std::collections::BTreeMap<String, String>,
) -> Result<String, String> {
    fn substitute(
        expr: &calc_core::expr::Expr,
        values: &std::collections::BTreeMap<String, calc_core::number::Rational>,
    ) -> calc_core::expr::Expr {
        use calc_core::expr::Expr;
        match expr {
            Expr::Variable(name) => match values.get(name) {
                Some(r) => Expr::Number(r.clone()),
                None => expr.clone(),
            },
            Expr::Neg(inner) => Expr::Neg(Box::new(substitute(inner, values))),
            Expr::BinOp { op, lhs, rhs } => Expr::BinOp {
                op: *op,
                lhs: Box::new(substitute(lhs, values)),
                rhs: Box::new(substitute(rhs, values)),
            },
            Expr::Call { name, args } => Expr::Call {
                name: name.clone(),
                args: args.iter().map(|a| substitute(a, values)).collect(),
            },
            Expr::Matrix(rows) => Expr::Matrix(
                rows.iter()
                    .map(|row| row.iter().map(|c| substitute(c, values)).collect())
                    .collect(),
            ),
            Expr::Unit(amount, unit) => {
                Expr::Unit(Box::new(substitute(amount, values)), unit.clone())
            }
            other => other.clone(),
        }
    }
    let mut parsed_values = std::collections::BTreeMap::new();
    for (name, text) in values {
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let value = calc_core::number::Rational::from_decimal_str(text)
            .map_err(|_| format!("invalid value for {name}: {text:?}"))?;
        parsed_values.insert(name.clone(), value);
    }
    Ok(substitute(
        &parser::parse(formula).map_err(|e| e.to_string())?,
        &parsed_values,
    )
    .to_string())
}

impl CalcApp {
    fn env_fingerprint(&self) -> String {
        let mut vars: Vec<String> = self
            .calc
            .env
            .variables()
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        vars.sort();
        let mut funcs: Vec<String> = self
            .calc
            .env
            .functions()
            .iter()
            .map(|(k, f)| format!("{k}({})={}", f.params.join(","), f.body))
            .collect();
        funcs.sort();
        format!("{}|{}", vars.join(";"), funcs.join(";"))
    }

    /// Sample `plot` over the current viewport, reusing the cached
    /// polylines when expression, viewport, context, and environment
    /// are unchanged since the last sample.
    fn sampled_curve(&mut self, plot: &PlotEntry) -> Option<Vec<Polyline>> {
        let key = graph_cache_key(
            &plot.label,
            &self.viewport,
            &self.calc.ctx,
            &self.env_fingerprint(),
        );
        if let Some(lines) = self.graph_cache.get(&key) {
            return Some(lines.clone());
        }
        let curve = match plot.kind {
            PlotKind::Function => Curve::Function(parser::parse(&plot.expr).ok()?),
            PlotKind::Parametric => {
                let (x_part, y_part) = split_top_level_comma(&plot.expr)?;
                Curve::parametric(parser::parse(&x_part).ok()?, parser::parse(&y_part).ok()?)
            }
            PlotKind::Polar => Curve::polar(parser::parse(&plot.expr).ok()?),
            PlotKind::Implicit => Curve::implicit(parser::parse(&plot.expr).ok()?),
            PlotKind::Sequence => Curve::sequence(parser::parse(&plot.expr).ok()?),
        };
        let lines = sample_curve(&curve, &self.viewport, &self.calc.env, &self.calc.ctx).ok()?;
        if self.graph_cache.len() >= 32 {
            self.graph_cache.clear();
        }
        self.graph_cache.insert(key, lines.clone());
        Some(lines)
    }

    pub(crate) fn keypad_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading(
            egui::RichText::new("MagiCalc")
                .color(egui::Color32::WHITE)
                .strong(),
        );
        // LCD stack display: always four stack lines plus an entry
        // line, at a readable size.
        egui::Frame::new()
            .fill(egui::Color32::from_rgb(185, 198, 166))
            .inner_margin(egui::Margin::symmetric(10, 10))
            .show(ui, |ui| {
                ui.style_mut().override_font_id = Some(egui::FontId::monospace(16.0));
                // HP-48 ordering: the newest entry sits at the
                // bottom as level 1, older entries move up to 2,
                // 3, 4 as new entries are pushed.
                let stack = &self.calc.stack;
                for slot in 0..4 {
                    // slot 0 is the top line (level 4), slot 3 the
                    // bottom line (level 1). Only show slots that
                    // correspond to a real stack entry.
                    let index = stack.len() as i64 - 4 + slot as i64;
                    if index >= 0 && (index as usize) < stack.len() {
                        ui.label(format!("{}: {}", 4 - slot, stack[index as usize]));
                    } else {
                        ui.label(" ");
                    }
                }
                ui.separator();
                ui.label(entry_display_text(&self.entry, self.entry_cursor));
            });
        // Soft menu: labels follow the selected page. Render in
        // rows of six so wider pages (e.g. TRIG with 12 labels) do
        // not overflow one horizontal row.
        for (row, group) in self.soft_menu.labels().chunks(6).enumerate() {
            ui.horizontal(|ui| {
                for (j, label) in group.iter().enumerate() {
                    let i = row * 6 + j;
                    let response = ui.button(*label);
                    let clicked = response.clicked();
                    if self.soft_menu == SoftMenu::Const {
                        if let Some(tip) = const_hover_text(label) {
                            response.on_hover_text(tip);
                        }
                    }
                    if clicked {
                        self.shift = ShiftMode::None;
                        self.apply_soft(i);
                    }
                }
            });
        }
        ui.horizontal(|ui| {
            for (menu, label) in [
                (SoftMenu::Calc, "CALC"),
                (SoftMenu::Trig, "TRIG"),
                (SoftMenu::Cas, "CAS"),
                (SoftMenu::Graph, "GRAPH"),
                (SoftMenu::Programs, "PROG"),
                (SoftMenu::Const, "CONST"),
            ] {
                if ui.selectable_label(self.soft_menu == menu, label).clicked() {
                    self.select_soft_menu(menu);
                }
            }
        });
        // Keypad: HP-48SX rows of beveled dark keys. The primary
        // legend sits at the bottom; the f legend (purple) at the
        // upper left and the g legend (green) at the upper right.
        // Arming f or g backlights the corresponding legends.
        // One key width for every row, derived once from the panel
        // width with a fixed allowance of five 4px gaps (the wide
        // ENTER key's internal split counts as one gap), so all rows
        // are exactly the same total width.
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        let key_w = ((ui.available_width() - 20.0) / 6.0).clamp(40.0, 77.0);
        for row in keypad() {
            ui.horizontal(|ui| {
                for key in row {
                    let width = if key.wide { key_w * 2.0 + 4.0 } else { key_w };
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(width, 57.6), egui::Sense::click());
                    if response.clicked() {
                        if self.alpha != AlphaMode::Off {
                            if let Some(letter) = key.alpha {
                                self.insert_entry_char(letter);
                                if self.alpha == AlphaMode::OneShot {
                                    self.alpha = AlphaMode::Off;
                                }
                                self.mark_dirty();
                                continue;
                            }
                        }
                        // Shift keys toggle themselves: do not resolve
                        // them against the current shift state, or a
                        // second press would re-arm instead of clearing.
                        if matches!(key.action, KeyAction::ShiftF | KeyAction::ShiftG) {
                            self.apply_key(key.action.clone());
                        } else if let Some(action) = key.resolve(self.shift) {
                            self.shift = ShiftMode::None;
                            self.apply_key(action);
                        } else {
                            // Armed shift on a key with no shifted
                            // legend: no-op, shift cancels.
                            self.shift = ShiftMode::None;
                        }
                    }
                    let painter = ui.painter().clone();
                    let (fill, hi, lo) = match key.kind {
                        KeyKind::Normal => (
                            egui::Color32::from_rgb(52, 52, 52),
                            egui::Color32::from_rgb(120, 120, 120),
                            egui::Color32::from_rgb(12, 12, 12),
                        ),
                        KeyKind::Dark => (
                            egui::Color32::from_rgb(40, 40, 40),
                            egui::Color32::from_rgb(110, 110, 110),
                            egui::Color32::from_rgb(8, 8, 8),
                        ),
                        KeyKind::Red => (
                            egui::Color32::from_rgb(170, 45, 45),
                            egui::Color32::from_rgb(230, 110, 110),
                            egui::Color32::from_rgb(100, 20, 20),
                        ),
                        KeyKind::Purple => (
                            egui::Color32::from_rgb(140, 80, 200),
                            egui::Color32::from_rgb(200, 160, 250),
                            egui::Color32::from_rgb(80, 40, 130),
                        ),
                        KeyKind::Green => (
                            egui::Color32::from_rgb(60, 140, 90),
                            egui::Color32::from_rgb(140, 220, 160),
                            egui::Color32::from_rgb(25, 80, 45),
                        ),
                    };
                    // Beveled key face: base fill, then a light edge
                    // along the top/left and a dark edge along the
                    // bottom/right, giving a raised plastic look.
                    painter.rect(
                        rect,
                        6.0,
                        fill,
                        egui::Stroke::new(1.0_f32, lo),
                        egui::StrokeKind::Inside,
                    );
                    painter.line_segment(
                        [rect.left_top(), rect.right_top()],
                        egui::Stroke::new(1.5_f32, hi),
                    );
                    painter.line_segment(
                        [rect.left_top(), rect.left_bottom()],
                        egui::Stroke::new(1.5_f32, hi),
                    );
                    painter.line_segment(
                        [rect.right_bottom(), rect.left_bottom()],
                        egui::Stroke::new(1.5_f32, lo),
                    );
                    painter.line_segment(
                        [rect.right_top(), rect.right_bottom()],
                        egui::Stroke::new(1.5_f32, lo),
                    );
                    let text_color = egui::Color32::WHITE;
                    // f legend: upper left, purple. Arming f lightens
                    // the key face subtly and outlines the legend.
                    if let Some((f_label, _)) = key.f {
                        if self.shift == ShiftMode::F {
                            painter.rect(
                                egui::Rect::from_min_max(
                                    egui::pos2(rect.left() + 1.0, rect.top() + 1.0),
                                    egui::pos2(
                                        rect.left()
                                            + measured_legend_width(&painter, f_label, 14.0)
                                            + 7.0,
                                        rect.top() + 20.0,
                                    ),
                                ),
                                3.0,
                                lighten(fill, 45),
                                egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(190, 130, 245)),
                                egui::StrokeKind::Inside,
                            );
                        }
                        draw_legend_bold(
                            &painter,
                            egui::pos2(rect.left() + 3.0, rect.top() + 2.0),
                            f_label,
                            14.0,
                            egui::Color32::from_rgb(200, 150, 250),
                        );
                    }
                    // g legend: upper right, green; backlit when g armed.
                    if let Some((g_label, _)) = key.g {
                        let g_width = measured_legend_width(&painter, g_label, 14.0);
                        if self.shift == ShiftMode::G {
                            painter.rect(
                                egui::Rect::from_min_max(
                                    egui::pos2(rect.right() - g_width - 7.0, rect.top() + 1.0),
                                    egui::pos2(rect.right() - 1.0, rect.top() + 20.0),
                                ),
                                3.0,
                                lighten(fill, 45),
                                egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(110, 230, 130)),
                                egui::StrokeKind::Inside,
                            );
                        }
                        draw_legend_bold(
                            &painter,
                            egui::pos2(rect.right() - 3.0 - g_width, rect.top() + 2.0),
                            g_label,
                            14.0,
                            egui::Color32::from_rgb(120, 235, 140),
                        );
                    }
                    // Alpha letter (bottom right, white) when present.
                    if let Some(letter) = key.alpha {
                        painter.text(
                            egui::pos2(rect.right() - 3.0, rect.bottom() - 3.0),
                            egui::Align2::RIGHT_BOTTOM,
                            letter.to_string(),
                            egui::FontId::proportional(11.0),
                            if self.alpha != AlphaMode::Off {
                                egui::Color32::from_rgb(255, 240, 120)
                            } else {
                                egui::Color32::from_rgb(220, 220, 220)
                            },
                        );
                    }
                    // Primary legend, vertically centred, with
                    // superscripts drawn raised (x^2, y^x).
                    if let KeyAction::Cursor(dir) = key.action {
                        draw_arrow(&painter, rect.center(), dir, 13.0, text_color);
                    } else {
                        let primary_width = measured_legend_width(&painter, key.label, 18.0);
                        // The 1/x fraction is taller than a single
                        // glyph, so raise it further to centre its
                        // full height on the key, like y^x.
                        let primary_y = if key.label == "1/x" {
                            rect.center().y - 18.0
                        } else {
                            rect.center().y - 18.0 * 0.55
                        };
                        draw_legend_bold(
                            &painter,
                            egui::pos2(rect.center().x - primary_width / 2.0, primary_y),
                            key.label,
                            18.0,
                            text_color,
                        );
                    }
                }
            });
        }
        ui.separator();
        ui.label(
            egui::RichText::new(&self.status)
                .color(egui::Color32::WHITE)
                .strong(),
        );
    }

    pub(crate) fn right_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Graph, "Graph");
            ui.selectable_value(&mut self.tab, Tab::Cas, "CAS");
            ui.selectable_value(&mut self.tab, Tab::History, "History");
            ui.selectable_value(&mut self.tab, Tab::Modes, "MODES");
            ui.selectable_value(&mut self.tab, Tab::Units, "Units");
            ui.selectable_value(&mut self.tab, Tab::Equations, "Equations");
        });
        match self.tab {
            Tab::Graph => self.graph_panel(ui),
            Tab::Cas => self.cas_panel(ui),
            Tab::Modes => self.modes_panel(ui),
            Tab::Units => self.units_panel(ui),
            Tab::Equations => self.equations_panel(ui),
            Tab::History => {
                for line in self.history.iter().rev() {
                    ui.label(line);
                }
                if self.history.is_empty() {
                    ui.label("No history yet.");
                }
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Path:");
            ui.text_edit_singleline(&mut self.path);
        });
    }

    /// Units offered per dimension, mirroring `calc_core::units`.
    const DIMENSION_UNITS: &[(&str, &[&str])] = &[
        ("Length", &["mm", "cm", "m", "km", "in", "ft", "yd", "mi"]),
        ("Mass", &["mg", "g", "kg", "t", "oz", "lb"]),
        ("Time", &["ms", "s", "min", "h", "d"]),
        ("Energy", &["J", "kJ", "cal", "kcal", "Wh"]),
        ("Volume", &["mL", "L", "floz", "cup", "pt", "qt", "gal"]),
        ("Temperature", &["K", "C", "F"]),
    ];

    /// Switch dimension, resetting from/to to the dimension's first
    /// two units.
    pub(crate) fn set_units_dimension(&mut self, dimension: &str) {
        self.units_dimension = dimension.to_string();
        if let Some((_, units)) = Self::DIMENSION_UNITS
            .iter()
            .find(|(name, _)| *name == dimension)
        {
            self.units_from = units[0].to_string();
            self.units_to = units.get(1).copied().unwrap_or(units[0]).to_string();
        }
    }

    /// Convert `units_amount` from `units_from` to `units_to` via
    /// the engine's `convert` builtin.
    pub(crate) fn convert_units(&mut self) {
        let amount = self.units_amount.trim();
        if amount.is_empty() {
            self.units_result = "Error: enter an amount".to_string();
            return;
        }
        // Display decimals, not exact fractions: the Units tab is a
        // convenience converter, unlike entry-line `convert`.
        let expr = format!(
            "real(convert({amount}, \"{}\", \"{}\"))",
            self.units_from, self.units_to
        );
        match calc_core::eval::eval_str(&expr, &self.calc.env, &self.calc.ctx) {
            Ok(value) => {
                self.units_result =
                    format!("{amount} {} = {value} {}", self.units_from, self.units_to);
            }
            Err(e) => self.units_result = format!("Error: {e}"),
        }
    }

    fn units_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Dimension:");
            egui::ComboBox::from_id_salt("units_dimension")
                .selected_text(&self.units_dimension)
                .show_ui(ui, |ui| {
                    for (name, _) in Self::DIMENSION_UNITS {
                        if ui.button(*name).clicked() {
                            self.set_units_dimension(name);
                        }
                    }
                });
        });
        let units: &[&str] = Self::DIMENSION_UNITS
            .iter()
            .find(|(name, _)| *name == self.units_dimension)
            .map(|(_, units)| *units)
            .unwrap_or(&[]);
        ui.horizontal(|ui| {
            ui.label("Amount:");
            let amount_response = ui.text_edit_singleline(&mut self.units_amount);
            // Enter in the amount field submits the conversion.
            if amount_response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.convert_units();
            }
            ui.label("from");
            egui::ComboBox::from_id_salt("units_from")
                .selected_text(&self.units_from)
                .show_ui(ui, |ui| {
                    for unit in units {
                        ui.selectable_value(&mut self.units_from, unit.to_string(), *unit);
                    }
                });
            ui.label("to");
            egui::ComboBox::from_id_salt("units_to")
                .selected_text(&self.units_to)
                .show_ui(ui, |ui| {
                    for unit in units {
                        ui.selectable_value(&mut self.units_to, unit.to_string(), *unit);
                    }
                });
            if ui.button("Convert").clicked() {
                self.convert_units();
            }
        });
        if !self.units_result.is_empty() {
            ui.label(&self.units_result);
        }
    }

    /// Equation library: (category, [(name, formula), ...]).
    /// Formulas insert into the entry line as written; variables
    /// are left for the user to substitute or store.
    pub(crate) const EQUATIONS: &[(&str, &[(&str, &str)])] = &[
        (
            "Math",
            &[
                // A/B/C, not a/b/c: bare `c` parses as the speed
                // of light constant.
                (
                    "Quadratic formula (positive root)",
                    "(-B + sqrt(B ^ 2 - 4 * A * C)) / (2 * A)",
                ),
                ("Discriminant", "B ^ 2 - 4 * A * C"),
                ("Slope", "(y2 - y1) / (x2 - x1)"),
                ("Sum of first n integers", "n * (n + 1) / 2"),
                ("Sum of squares", "n * (n + 1) * (2 * n + 1) / 6"),
                ("Arithmetic series sum", "n / 2 * (a + l)"),
                ("Geometric series sum", "a * (1 - r ^ n) / (1 - r)"),
                ("Golden ratio", "(1 + sqrt(5)) / 2"),
            ],
        ),
        (
            "Geometry",
            &[
                ("Circle area", "pi * r ^ 2"),
                ("Circumference", "2 * pi * r"),
                ("Triangle area", "1/2 * b * H"),
                ("Sphere volume", "4/3 * pi * r ^ 3"),
                ("Sphere surface area", "4 * pi * r ^ 2"),
                ("Cylinder volume", "pi * r ^ 2 * H"),
                ("Cone volume", "1/3 * pi * r ^ 2 * H"),
                ("Annulus area", "pi * (R ^ 2 - r ^ 2)"),
                ("Pythagorean (hypotenuse)", "sqrt(a ^ 2 + b ^ 2)"),
            ],
        ),
        (
            "Trigonometry",
            &[
                (
                    "Law of cosines (side a)",
                    "sqrt(b ^ 2 + c ^ 2 - 2 * b * c * cos(A))",
                ),
                ("Law of sines (side a)", "b * sin(A) / sin(B)"),
                ("Triangle area via sine", "1/2 * a * b * sin(C)"),
                ("Degrees to radians", "deg * pi / 180"),
                ("Radians to degrees", "rad * 180 / pi"),
                ("Double-angle sin", "2 * sin(x) * cos(x)"),
                ("Double-angle cos", "cos(x) ^ 2 - sin(x) ^ 2"),
            ],
        ),
        (
            "Physics",
            &[
                ("Newton's second law", "m * a"),
                ("Kinetic energy", "1/2 * m * v ^ 2"),
                ("Gravitational potential energy", "m * g * H"),
                ("Momentum", "m * v"),
                ("Work", "F * d"),
                ("Power", "W / t"),
                ("Gravitational force", "G * m1 * m2 / r ^ 2"),
                ("Escape velocity", "sqrt(2 * G * M / r)"),
            ],
        ),
        (
            "Chemistry",
            &[
                ("Ideal gas law (pressure)", "n * R * T / V"),
                ("Molarity", "n / V"),
                ("Density", "m / V"),
                ("pH", "-log10(conc)"),
                ("Radioactive decay", "N * exp(-lambda * t)"),
                ("Arrhenius", "A * exp(-Ea / (R * T))"),
                ("Dilution", "M1 * V1 / V2"),
                ("Percent yield", "actual / theoretical * 100"),
            ],
        ),
        (
            "Finance",
            &[
                ("Compound interest", "P * (1 + r / n) ^ (n * t)"),
                ("Simple interest", "P * r * t"),
                ("Future value of annuity", "PMT * ((1 + r) ^ n - 1) / r"),
                (
                    "Mortgage payment",
                    "P * r * (1 + r) ^ n / ((1 + r) ^ n - 1)",
                ),
                ("CAGR", "(EV / BV) ^ (1 / n) - 1"),
                ("Rule of 72 (years to double)", "72 / r"),
                ("ROI (%)", "(gain - cost) / cost * 100"),
                ("Discount factor", "1 / (1 + r) ^ n"),
            ],
        ),
        (
            "Statistics",
            &[
                ("Z-score", "(x - mu) / sigma"),
                ("Standard error", "sigma / sqrt(n)"),
                ("Sample variance", "sum_sq_dev / (n - 1)"),
                (
                    "Normal density",
                    "exp(-(x - mu) ^ 2 / (2 * sigma ^ 2)) / (sigma * sqrt(2 * pi))",
                ),
                (
                    "Binomial coefficient",
                    "factorial(n) / (factorial(k) * factorial(n - k))",
                ),
            ],
        ),
        (
            "Electrical",
            &[
                ("Ohm's law", "I * R"),
                ("Power", "V * I"),
                ("Parallel resistance", "1 / (1 / R1 + 1 / R2)"),
                ("Voltage divider", "Vin * R2 / (R1 + R2)"),
                ("Capacitor energy", "1/2 * C * V ^ 2"),
                ("Decibels (power ratio)", "10 * log10(P / P0)"),
            ],
        ),
        (
            "Fluids",
            &[
                ("Bernoulli pressure", "P + 1/2 * rho * v ^ 2 + rho * g * H"),
                ("Reynolds number", "rho * v * D / mu"),
                ("Continuity (velocity 2)", "A1 * v1 / A2"),
                ("Hydrostatic pressure", "rho * g * H"),
            ],
        ),
    ];

    pub(crate) fn equations_for(category: &str) -> &'static [(&'static str, &'static str)] {
        Self::EQUATIONS
            .iter()
            .find(|(name, _)| *name == category)
            .map(|(_, entries)| *entries)
            .unwrap_or(&[])
    }

    /// Insert a library formula into the entry line at the cursor.
    pub(crate) fn insert_equation(&mut self, formula: &str) {
        self.insert_entry_str(formula);
        self.mark_dirty();
    }

    /// Select an equation for value entry, clearing stale values.
    pub(crate) fn select_equation(&mut self, name: &str) {
        self.equations_selected = Some(name.to_string());
        self.equations_values.clear();
    }

    /// Insert the selected equation with `equations_values`
    /// substituted; blank fields stay symbolic.
    pub(crate) fn insert_equation_with_values(&mut self, formula: &str) {
        match substitute_equation(formula, &self.equations_values) {
            Ok(text) => self.insert_equation(&text),
            Err(e) => self.status = format!("Error: {e}"),
        }
    }

    fn equations_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Category:");
            egui::ComboBox::from_id_salt("equations_category")
                .selected_text(&self.equations_category)
                .show_ui(ui, |ui| {
                    for (name, _) in Self::EQUATIONS {
                        if ui.button(*name).clicked() {
                            self.equations_category = name.to_string();
                            self.equations_selected = None;
                            self.equations_values.clear();
                        }
                    }
                });
        });
        let entries: Vec<(&str, &str)> = Self::equations_for(&self.equations_category).to_vec();
        for (name, formula) in &entries {
            if ui.button(format!("{name}  —  {formula}")).clicked() {
                self.select_equation(name);
            }
        }
        // Variable fields for the selected equation.
        if let Some(selected) = self.equations_selected.clone() {
            if let Some((_, formula)) = entries.iter().find(|(name, _)| *name == selected) {
                ui.separator();
                ui.label(format!("Values for {selected}:"));
                if let Ok(vars) = equation_variables(formula) {
                    for var in vars {
                        ui.horizontal(|ui| {
                            ui.label(&var);
                            let entry = self.equations_values.entry(var.clone()).or_default();
                            ui.text_edit_singleline(entry);
                        });
                    }
                    if ui.button("Insert with values").clicked() {
                        self.insert_equation_with_values(formula);
                    }
                    if ui.button("Insert as written").clicked() {
                        self.insert_equation(formula);
                    }
                }
            }
        }
    }

    fn modes_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Angle:");
            if ui
                .selectable_label(!self.angle_degrees, "Radians")
                .clicked()
            {
                self.set_angle_degrees(false);
            }
            if ui.selectable_label(self.angle_degrees, "Degrees").clicked() {
                self.set_angle_degrees(true);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Precision:");
            let choices = [
                (0, "Double"),
                (25, "25"),
                (34, "34"),
                (50, "50"),
                (100, "100"),
            ];
            for (digits, label) in choices {
                if ui
                    .selectable_label(self.precision_digits == digits, label)
                    .clicked()
                {
                    self.set_precision(digits);
                }
            }
        });
    }

    fn graph_panel(&mut self, ui: &mut egui::Ui) {
        // Guard against inverted or degenerate ranges from the
        // DragValues (an empty range would divide by zero below).
        normalize_viewport(&mut self.viewport);
        // Show what is currently being graphed.
        if self.plots.is_empty() {
            ui.label("No plots yet — type a function of x and press ENTER.");
        } else {
            for (idx, plot) in self.plots.iter().enumerate() {
                let text = match plot.kind {
                    PlotKind::Function => format!("y = {}", plot.expr),
                    _ => plot.label.clone(),
                };
                ui.colored_label(plot_color(idx), text);
            }
        }
        ui.horizontal(|ui| {
            ui.label("x:");
            ui.add(egui::DragValue::new(&mut self.viewport.xmin));
            ui.label("..");
            ui.add(egui::DragValue::new(&mut self.viewport.xmax));
            ui.label("y:");
            ui.add(egui::DragValue::new(&mut self.viewport.ymin));
            ui.label("..");
            ui.add(egui::DragValue::new(&mut self.viewport.ymax));
            if ui.button("Reset").clicked() {
                self.viewport = Viewport::default();
                self.root_markers.clear();
            }
        });
        // Arrow keys: same action as the face arrow keys
        // (`KeyAction::Cursor`), which pan the viewport by 10%, drawn
        // as beveled white keys with filled black triangle arrows like the
        // face keys. Laid out like the face keys: left/down/right on
        // top, up centered below the down key. Zoom+/Zoom-/Reset sit
        // to the right of the arrows, matching the Graph soft menu.
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    if draw_graph_arrow_key(ui, CursorDir::Left) {
                        self.apply_key(KeyAction::Cursor(CursorDir::Left));
                    }
                    if draw_graph_arrow_key(ui, CursorDir::Down) {
                        self.apply_key(KeyAction::Cursor(CursorDir::Down));
                    }
                    if draw_graph_arrow_key(ui, CursorDir::Right) {
                        self.apply_key(KeyAction::Cursor(CursorDir::Right));
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_space(GRAPH_ARROW_KEY_W + 4.0);
                    if draw_graph_arrow_key(ui, CursorDir::Up) {
                        self.apply_key(KeyAction::Cursor(CursorDir::Up));
                    }
                });
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Zoom+").clicked() {
                    self.zoom(0.5);
                }
                if ui.button("Zoom-").clicked() {
                    self.zoom(2.0);
                }
                if ui.button("Reset").clicked() {
                    self.viewport = Viewport::default();
                    self.root_markers.clear();
                }
            });
        });
        let available = ui.available_rect_before_wrap();
        let (rect, response) = ui.allocate_exact_size(available.size(), egui::Sense::hover());
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(247, 251, 255));
        let vp = self.viewport;
        let to_screen = |x: f64, y: f64| {
            egui::pos2(
                rect.left() + ((x - vp.xmin) / (vp.xmax - vp.xmin) * rect.width() as f64) as f32,
                rect.bottom() - ((y - vp.ymin) / (vp.ymax - vp.ymin) * rect.height() as f64) as f32,
            )
        };
        // Axes.
        if self.viewport.xmin < 0.0 && self.viewport.xmax > 0.0 {
            let p = to_screen(0.0, 0.0);
            painter.line_segment(
                [egui::pos2(p.x, rect.top()), egui::pos2(p.x, rect.bottom())],
                egui::Stroke::new(1.0_f32, egui::Color32::GRAY),
            );
        }
        if self.viewport.ymin < 0.0 && self.viewport.ymax > 0.0 {
            let p = to_screen(0.0, 0.0);
            painter.line_segment(
                [egui::pos2(rect.left(), p.y), egui::pos2(rect.right(), p.y)],
                egui::Stroke::new(1.0_f32, egui::Color32::GRAY),
            );
        }
        let mut trace_text = String::new();
        // Sample each plot once (cached) and project every sample to
        // screen coordinates once, so drawing and hover tracing both
        // reuse the same positions instead of recomputing per pair.
        type SampledPlot = (usize, PlotEntry, Vec<Vec<egui::Pos2>>, Vec<Vec<(f64, f64)>>);
        let mut sampled: Vec<SampledPlot> = Vec::new();
        for idx in 0..self.plots.len() {
            let plot = self.plots[idx].clone();
            let Some(lines) = self.sampled_curve(&plot) else {
                continue;
            };
            let screen: Vec<Vec<egui::Pos2>> = lines
                .iter()
                .map(|line| line.iter().map(|pt| to_screen(pt.x, pt.y)).collect())
                .collect();
            let data: Vec<Vec<(f64, f64)>> = lines
                .iter()
                .map(|line| line.iter().map(|pt| (pt.x, pt.y)).collect())
                .collect();
            sampled.push((idx, plot, screen, data));
        }
        for (idx, plot, screen, data) in &sampled {
            let color = plot_color(*idx);
            for line in screen {
                for pair in line.windows(2) {
                    painter.line_segment([pair[0], pair[1]], egui::Stroke::new(2.0_f32, color));
                }
            }
            if let Some(pointer) = response.hover_pos() {
                if let Some(nearest) = screen
                    .iter()
                    .zip(data.iter())
                    .flat_map(|(s, d)| s.iter().zip(d.iter()))
                    .min_by(|a, b| {
                        let da = (*a.0 - pointer).length();
                        let db = (*b.0 - pointer).length();
                        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                    })
                {
                    trace_text =
                        format!("{}: ({:.4}, {:.4})", plot.label, nearest.1 .0, nearest.1 .1);
                }
            }
        }
        // Root markers from the Graph menu's Roots action: filled
        // circles in the plot's color on the x-axis.
        for (idx, x) in &self.root_markers {
            if (vp.xmin..=vp.xmax).contains(x) {
                let p = to_screen(*x, 0.0);
                painter.circle_filled(p, 5.0, plot_color(*idx));
                painter.circle_stroke(p, 5.0, egui::Stroke::new(1.0_f32, egui::Color32::WHITE));
            }
        }
        if !trace_text.is_empty() {
            ui.label(trace_text);
        }
        ui.horizontal(|ui| {
            if ui.button("Clear plots").clicked() {
                self.plots.clear();
                self.root_markers.clear();
            }
        });
    }

    fn cas_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Expression:");
            ui.text_edit_singleline(&mut self.cas_input);
        });
        ui.horizontal(|ui| {
            ui.label("Variable:");
            for v in ["x", "y", "z", "t"] {
                ui.selectable_value(&mut self.cas_var, v.to_string(), v);
            }
            ui.label("Series center:");
            ui.text_edit_singleline(&mut self.series_center);
            ui.label("terms:");
            ui.text_edit_singleline(&mut self.series_terms);
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.typeset_math, "typeset");
            if ui.button("LaTeX").clicked() {
                if let Some(expr) = &self.cas_result_expr {
                    self.cas_result = expr.to_latex();
                    self.typeset_math = false;
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.button("d/dx").clicked() {
                self.cas_op(0);
            }
            if ui.button("int").clicked() {
                self.cas_op(1);
            }
            if ui.button("simplify").clicked() {
                self.cas_op(2);
            }
            if ui.button("expand").clicked() {
                self.cas_op(3);
            }
            if ui.button("factor").clicked() {
                self.cas_op(4);
            }
        });
        ui.horizontal(|ui| {
            if ui.button("ineq").clicked() {
                self.cas_result_expr = None;
                let solved = match split_inequality(&self.cas_input) {
                    Some((lhs, rel, rhs)) => parser::parse(&lhs)
                        .and_then(|l| parser::parse(&rhs).map(|r| (l, rel, r)))
                        .and_then(|(l, rel, r)| {
                            cas::solve_inequality(
                                &Expr::BinOp {
                                    op: BinOp::Sub,
                                    lhs: Box::new(l),
                                    rhs: Box::new(r),
                                },
                                rel,
                                "x",
                                self.calc.ctx.angle_mode,
                            )
                        }),
                    None => Err(calc_core::error::CalcError::Parse {
                        pos: 0,
                        message: "expected an inequality such as x ^ 2 - 4 > 0".to_string(),
                    }),
                };
                match solved {
                    Ok(intervals) => {
                        self.cas_result = intervals
                            .iter()
                            .map(|iv| iv.to_string())
                            .collect::<Vec<_>>()
                            .join(" U ");
                    }
                    Err(e) => self.cas_result = format!("Error: {e}"),
                }
            }
            if ui.button("solve").clicked() {
                self.cas_result_expr = None;
                let solved = match split_equation(&self.cas_input) {
                    Some((lhs, rhs)) => parser::parse(&lhs)
                        .and_then(|l| parser::parse(&rhs).map(|r| (l, r)))
                        .and_then(|(l, r)| {
                            cas::solve_eq(&l, &r, &self.cas_var.clone(), self.calc.ctx.angle_mode)
                        }),
                    None => parser::parse(&self.cas_input).and_then(|e| {
                        cas::solve_with_angle(&e, &self.cas_var.clone(), self.calc.ctx.angle_mode)
                    }),
                };
                match solved {
                    Ok(roots) => {
                        self.cas_result = roots
                            .iter()
                            .map(|r| r.to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                    Err(e) => self.cas_result = format!("Error: {e}"),
                }
            }
            let limits: [(&str, f64, calc_core::cas::LimitDirection); 4] = [
                ("limit x->0", 0.0, calc_core::cas::LimitDirection::TwoSided),
                ("limit x->0+", 0.0, calc_core::cas::LimitDirection::Right),
                ("limit x->0-", 0.0, calc_core::cas::LimitDirection::Left),
                (
                    "limit x->inf",
                    f64::INFINITY,
                    calc_core::cas::LimitDirection::TwoSided,
                ),
            ];
            for (label, point, dir) in limits {
                if ui.button(label).clicked() {
                    self.cas_result_expr = None;
                    match parser::parse(&self.cas_input).and_then(|e| {
                        cas::limit_directional(
                            &e,
                            &self.cas_var.clone(),
                            point,
                            dir,
                            self.calc.ctx.angle_mode,
                        )
                    }) {
                        Ok(v) => self.cas_result = v.to_string(),
                        Err(e) => self.cas_result = format!("Error: {e}"),
                    }
                }
            }
            if ui.button("series").clicked() {
                let (center, terms) = parse_series_params(&self.series_center, &self.series_terms);
                match parser::parse(&self.cas_input).and_then(|e| {
                    cas::series_with_angle(
                        &e,
                        &self.cas_var.clone(),
                        center,
                        terms,
                        self.calc.ctx.angle_mode,
                    )
                }) {
                    Ok(s) => {
                        self.cas_result_expr = Some(s.clone());
                        self.cas_result = format!("{} + ...", s);
                    }
                    Err(e) => {
                        self.cas_result_expr = None;
                        self.cas_result = format!("Error: {e}");
                    }
                }
            }
        });
        if self.typeset_math {
            if let Some(expr) = &self.cas_result_expr {
                if crate::typst_render::draw_typst_math(ui, expr, &mut self.math_cache) {
                    return;
                }
                crate::math_render::draw_math(ui, expr);
                return;
            }
        }
        ui.label(&self.cas_result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use calc_core::eval::Value;

    fn units_value(result: &str) -> f64 {
        // "1 km = 1000.000... m" -> the numeric part.
        result
            .split('=')
            .nth(1)
            .unwrap()
            .trim()
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }

    #[test]
    fn convert_units_length_and_temperature() {
        let mut app = CalcApp {
            units_amount: "1".to_string(),
            units_from: "km".to_string(),
            units_to: "m".to_string(),
            ..Default::default()
        };
        app.convert_units();
        assert!(
            app.units_result.starts_with("1 km = "),
            "{}",
            app.units_result
        );
        assert!(!app.units_result.contains('/'), "{}", app.units_result);
        assert!((units_value(&app.units_result) - 1000.0).abs() < 1e-9);

        let mut app = CalcApp {
            units_amount: "32".to_string(),
            units_from: "F".to_string(),
            units_to: "C".to_string(),
            ..Default::default()
        };
        app.convert_units();
        assert!(
            app.units_result.starts_with("32 F = "),
            "{}",
            app.units_result
        );
        assert!((units_value(&app.units_result)).abs() < 1e-9);
    }

    #[test]
    fn convert_units_cm_to_ft() {
        let mut app = CalcApp {
            units_amount: "400".to_string(),
            units_from: "cm".to_string(),
            units_to: "ft".to_string(),
            ..Default::default()
        };
        app.convert_units();
        assert!(
            app.units_result.starts_with("400 cm = "),
            "{}",
            app.units_result
        );
        assert!(!app.units_result.contains('/'), "{}", app.units_result);
        assert!((units_value(&app.units_result) - 5000.0 / 381.0).abs() < 1e-9);
    }

    #[test]
    fn convert_units_incompatible_and_bad_amount_are_errors() {
        let mut app = CalcApp {
            units_amount: "1".to_string(),
            units_from: "km".to_string(),
            units_to: "kg".to_string(),
            ..Default::default()
        };
        app.convert_units();
        assert!(
            app.units_result.starts_with("Error:"),
            "{}",
            app.units_result
        );

        let mut app = CalcApp {
            units_amount: "abc".to_string(),
            units_from: "km".to_string(),
            units_to: "m".to_string(),
            ..Default::default()
        };
        app.convert_units();
        assert!(
            app.units_result.starts_with("Error:"),
            "{}",
            app.units_result
        );
    }

    #[test]
    fn set_units_dimension_resets_from_and_to() {
        let mut app = CalcApp::default();
        app.set_units_dimension("Mass");
        assert_eq!(app.units_dimension, "Mass");
        assert_eq!(app.units_from, "mg");
        assert_eq!(app.units_to, "g");
    }

    #[test]
    fn equations_table_is_well_formed() {
        let mut names = std::collections::HashSet::new();
        let mut total = 0;
        for (category, entries) in CalcApp::EQUATIONS {
            assert!(!entries.is_empty(), "category {category} is empty");
            for (name, formula) in *entries {
                assert!(
                    names.insert((*category, *name)),
                    "duplicate {category}/{name}"
                );
                assert!(
                    calc_core::parser::parse(formula).is_ok(),
                    "formula for {category}/{name} does not parse: {formula}"
                );
                total += 1;
            }
        }
        assert!(total >= 60, "expected ~63 equations, got {total}");
        assert_eq!(CalcApp::equations_for("Math").len(), 8);
        assert_eq!(CalcApp::equations_for("Fluids").len(), 4);
        assert!(CalcApp::equations_for("Nope").is_empty());
    }

    #[test]
    fn equation_variables_in_first_appearance_order() {
        assert_eq!(
            equation_variables("(-B + sqrt(B ^ 2 - 4 * A * C)) / (2 * A)").unwrap(),
            vec!["B", "A", "C"]
        );
        assert_eq!(equation_variables("pi * r ^ 2").unwrap(), vec!["r"]);
        assert_eq!(equation_variables("2 + 3").unwrap(), Vec::<String>::new());
        assert!(equation_variables("sqrt(").is_err());
    }

    #[test]
    fn substitute_equation_replaces_values_and_keeps_blanks_symbolic() {
        let mut values = std::collections::BTreeMap::new();
        values.insert("A".to_string(), "1".to_string());
        values.insert("B".to_string(), "2".to_string());
        values.insert("C".to_string(), "3".to_string());
        let out = substitute_equation("(-B + sqrt(B ^ 2 - 4 * A * C)) / (2 * A)", &values).unwrap();
        assert!(equation_variables(&out).unwrap().is_empty(), "out: {out}");
        assert!(out.contains("sqrt(2 ^ 2 - 4 * 1 * 3)"), "out: {out}");

        // Blank fields stay symbolic.
        let mut values = std::collections::BTreeMap::new();
        values.insert("a".to_string(), "1".to_string());
        values.insert("b".to_string(), "".to_string());
        let out = substitute_equation("a * b", &values).unwrap();
        assert_eq!(equation_variables(&out).unwrap(), vec!["b"]);

        // Non-numeric values are errors, not silent substitutions.
        let mut values = std::collections::BTreeMap::new();
        values.insert("a".to_string(), "abc".to_string());
        assert!(substitute_equation("a * b", &values).is_err());
    }

    #[test]
    fn insert_equation_with_values_sets_entry_or_status() {
        let mut app = CalcApp {
            equations_values: {
                let mut m = std::collections::BTreeMap::new();
                m.insert("m".to_string(), "5".to_string());
                m.insert("a".to_string(), "2".to_string());
                m
            },
            ..Default::default()
        };
        app.insert_equation_with_values("m * a");
        assert_eq!(app.entry, "5 * 2");

        let mut app = CalcApp {
            equations_values: {
                let mut m = std::collections::BTreeMap::new();
                m.insert("m".to_string(), "oops".to_string());
                m
            },
            ..Default::default()
        };
        app.insert_equation_with_values("m * a");
        assert!(
            app.status.starts_with("Error:"),
            "status was {:?}",
            app.status
        );
        assert_eq!(app.entry, "");
    }

    #[test]
    fn insert_equation_inserts_formula_at_cursor() {
        let mut app = CalcApp::default();
        app.insert_equation("pi * r ^ 2");
        assert_eq!(app.entry, "pi * r ^ 2");
        assert_eq!(app.entry_cursor, app.entry.len());
    }

    #[test]
    fn const_hover_text_covers_all_const_labels() {
        for label in SoftMenu::Const.labels() {
            assert!(
                const_hover_text(label).is_some(),
                "missing tooltip for {label}"
            );
        }
        assert_eq!(const_hover_text("c"), Some("c — speed of light in vacuum"));
        assert_eq!(const_hover_text("sin"), None);
    }

    #[test]
    fn plot_color_cycles_palette() {
        assert_eq!(plot_color(0), egui::Color32::from_rgb(21, 101, 192));
        assert_eq!(plot_color(1), egui::Color32::from_rgb(198, 40, 40));
        assert_eq!(plot_color(2), egui::Color32::from_rgb(46, 125, 50));
        assert_eq!(plot_color(3), egui::Color32::from_rgb(194, 124, 0));
        assert_eq!(plot_color(4), plot_color(0));
    }

    #[test]
    fn series_params_parse_and_fallback() {
        assert_eq!(parse_series_params("1", "6"), (1.0, 6));
        assert_eq!(parse_series_params("bad", "nope"), (0.0, 4));
        assert_eq!(parse_series_params("  -1.5 ", " 3 "), (-1.5, 3));
    }

    #[test]
    fn normalize_viewport_guards_equality_and_inversion() {
        let mut vp = Viewport {
            xmin: 5.0,
            xmax: 5.0,
            ymin: -3.0,
            ymax: -3.0,
        };
        normalize_viewport(&mut vp);
        assert_eq!(vp.xmax, 6.0);
        assert_eq!(vp.ymax, -2.0);
        assert!(vp.xmin < vp.xmax && vp.ymin < vp.ymax);

        let mut vp = Viewport {
            xmin: 10.0,
            xmax: -10.0,
            ymin: 10.0,
            ymax: -10.0,
        };
        normalize_viewport(&mut vp);
        assert_eq!((vp.xmin, vp.xmax), (-10.0, 10.0));
        assert_eq!((vp.ymin, vp.ymax), (-10.0, 10.0));
    }

    #[test]
    fn sampled_curve_caches_by_expr_viewport_and_ctx() {
        let mut app = CalcApp::default();
        let plot = PlotEntry {
            kind: PlotKind::Function,
            label: "sin(x)".to_string(),
            expr: "sin(x)".to_string(),
        };
        let first = app.sampled_curve(&plot).expect("sample sin(x)");
        assert!(!first.is_empty());
        assert_eq!(app.graph_cache.len(), 1);
        let second = app.sampled_curve(&plot).expect("cached sample");
        assert_eq!(app.graph_cache.len(), 1, "second call must hit cache");
        assert_eq!(first, second);

        app.viewport.xmax = 5.0;
        app.sampled_curve(&plot).expect("resample new viewport");
        assert_eq!(app.graph_cache.len(), 2, "viewport change must miss");

        app.set_angle_degrees(true);
        app.sampled_curve(&plot).expect("resample degrees");
        assert_eq!(app.graph_cache.len(), 3, "angle change must miss");
    }

    #[test]
    fn sampled_curve_dispatches_all_plot_kinds() {
        let mut app = CalcApp::default();
        for (kind, expr) in [
            (PlotKind::Function, "x ^ 2".to_string()),
            (PlotKind::Parametric, "cos(t), sin(t)".to_string()),
            (PlotKind::Polar, "1".to_string()),
            (PlotKind::Implicit, "x ^ 2 + y ^ 2 - 1".to_string()),
            (PlotKind::Sequence, "n ^ 2".to_string()),
        ] {
            let plot = PlotEntry {
                kind,
                label: format!("{}: {expr}", kind.prefix()),
                expr,
            };
            let lines = app
                .sampled_curve(&plot)
                .unwrap_or_else(|| panic!("sample {kind:?}"));
            assert!(
                lines.iter().map(Vec::len).sum::<usize>() > 0,
                "{kind:?} produced no points"
            );
        }
    }

    #[test]
    fn sampled_curve_cache_invalidates_on_env_change() {
        let mut app = CalcApp::default();
        app.calc.env.define_variable(
            "a",
            Value::Rational(calc_core::number::Rational::from_i64(2, 1).unwrap()),
        );
        let plot = PlotEntry {
            kind: PlotKind::Function,
            label: "a * x".to_string(),
            expr: "a * x".to_string(),
        };
        app.sampled_curve(&plot).expect("sample a*x");
        assert_eq!(app.graph_cache.len(), 1);
        app.calc.env.define_variable(
            "a",
            Value::Rational(calc_core::number::Rational::from_i64(3, 1).unwrap()),
        );
        app.sampled_curve(&plot).expect("resample after env change");
        assert_eq!(app.graph_cache.len(), 2, "env change must miss cache");
    }

    #[test]
    fn cursor_arrows_pan_viewport_only_on_graph_tab() {
        // The graph-tab arrow buttons call the same Cursor action as
        // the face arrow keys: pan by 10% of the viewport.
        let mut app = CalcApp {
            tab: Tab::Graph,
            ..Default::default()
        };
        let before = app.viewport;
        app.apply_key(KeyAction::Cursor(CursorDir::Right));
        assert_eq!(
            app.viewport.xmin,
            before.xmin + 0.1 * (before.xmax - before.xmin)
        );
        assert_eq!(
            app.viewport.xmax,
            before.xmax + 0.1 * (before.xmax - before.xmin)
        );
        app.apply_key(KeyAction::Cursor(CursorDir::Up));
        assert_eq!(
            app.viewport.ymin,
            before.ymin + 0.1 * (before.ymax - before.ymin)
        );
        assert_eq!(
            app.viewport.ymax,
            before.ymax + 0.1 * (before.ymax - before.ymin)
        );
        // Off the Graph tab the arrows are a no-op, as on the face keys.
        app.tab = Tab::Cas;
        let before = app.viewport;
        app.apply_key(KeyAction::Cursor(CursorDir::Left));
        assert_eq!(app.viewport, before);
    }

    #[test]
    fn cursor_arrows_with_empty_entry_pan_and_keep_entry_cursor_at_zero() {
        // Keyboard arrows fall through to the Cursor pan behaviour
        // only when the entry is empty; the entry cursor stays put.
        let mut app = CalcApp {
            tab: Tab::Graph,
            ..Default::default()
        };
        assert!(app.entry.is_empty());
        let before = app.viewport;
        app.apply_key(KeyAction::Cursor(CursorDir::Right));
        assert_ne!(app.viewport, before);
        assert_eq!(app.entry_cursor, 0);
        assert_eq!(app.entry, "");
    }

    #[test]
    fn entry_display_text_inserts_caret_at_cursor() {
        assert_eq!(entry_display_text("132", 2), "13|2");
        assert_eq!(entry_display_text("12", 0), "|12");
        assert_eq!(entry_display_text("12", 2), "12|");
        assert_eq!(entry_display_text("aé1", 1), "a|é1");
        assert_eq!(entry_display_text("aé1", 3), "aé|1");
        assert_eq!(entry_display_text("", 0), " ");
    }
}
