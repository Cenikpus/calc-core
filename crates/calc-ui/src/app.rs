//! Calculator application state and UI (layout B: keypad left,
//! graph/CAS/history right).

use calc_core::cas;
use calc_core::eval::{AngleMode, Value};
use calc_core::expr::{BinOp, Expr};
use calc_core::graph::{sample_curve, Curve, Viewport};
use calc_core::number::Precision;
use calc_core::parser;
use calc_core::stack::Calculator;
use calc_core::workspace::{load_workspace, save_workspace_with_sources};
use eframe::egui;
use std::collections::BTreeMap;
use std::time::Instant;

use crate::keypad::{keypad, KeyAction, KeyKind, ShiftMode, SoftMenu};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Graph,
    Cas,
    History,
    Modes,
}

#[derive(Debug, Clone)]
pub struct PlotEntry {
    pub label: String,
    pub expr: String,
}

/// Outcome of flushing the entry line into the stack.
///
/// `Plotted` (an `x`-expression was plotted and the entry restored)
/// and `Failed` must not be treated as a successful push: callers
/// that then operate on the stack top would act on a stale value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlushOutcome {
    Empty,
    Evaluated,
    Plotted,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlphaMode {
    #[default]
    Off,
    OneShot,
    Locked,
}

pub struct CalcApp {
    pub calc: Calculator,
    pub entry: String,
    pub shift: ShiftMode,
    pub alpha: AlphaMode,
    pub soft_menu: SoftMenu,
    pub history: Vec<String>,
    pub tab: Tab,
    pub viewport: Viewport,
    pub plots: Vec<PlotEntry>,
    pub cas_input: String,
    pub cas_result: String,
    pub cas_result_expr: Option<Expr>,
    pub typeset_math: bool,
    pub math_cache: std::collections::HashMap<String, eframe::egui::TextureHandle>,
    pub cas_var: String,
    pub series_center: String,
    pub series_terms: String,
    pub precision_digits: u32,
    pub angle_degrees: bool,
    pub path: String,
    pub status: String,
    pub program_sources: BTreeMap<String, String>,
    dirty: bool,
    last_autosave: Instant,
}

impl Default for CalcApp {
    fn default() -> Self {
        CalcApp {
            calc: Calculator::new(),
            entry: String::new(),
            shift: ShiftMode::None,
            alpha: AlphaMode::Off,
            soft_menu: SoftMenu::default(),
            history: Vec::new(),
            tab: Tab::default(),
            viewport: Viewport::default(),
            plots: Vec::new(),
            cas_input: String::new(),
            cas_result: String::new(),
            cas_result_expr: None,
            typeset_math: true,
            math_cache: std::collections::HashMap::new(),
            cas_var: "x".to_string(),
            series_center: "0".to_string(),
            series_terms: "4".to_string(),
            precision_digits: 34,
            angle_degrees: false,
            path: "workspace.json".to_string(),
            status: "Ready".to_string(),
            program_sources: BTreeMap::new(),
            dirty: false,
            last_autosave: Instant::now(),
        }
    }
}

impl CalcApp {
    fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn set_precision(&mut self, digits: u32) {
        self.precision_digits = digits;
        self.calc.ctx.precision = if digits == 0 {
            Precision::Double
        } else {
            Precision::from_digits(digits).unwrap_or(Precision::DEFAULT)
        };
    }

    pub fn set_angle_degrees(&mut self, degrees: bool) {
        self.angle_degrees = degrees;
        self.calc.ctx.angle_mode = if degrees {
            AngleMode::Degrees
        } else {
            AngleMode::Radians
        };
    }

    fn flush_entry(&mut self) -> FlushOutcome {
        if self.entry.trim().is_empty() {
            return FlushOutcome::Empty;
        }
        let text = balance_parens(&std::mem::take(&mut self.entry));
        match self.calc.enter_expr(&text) {
            Ok(v) => {
                self.history.push(format!("{text} = {v}"));
                self.status = format!("{v}");
                FlushOutcome::Evaluated
            }
            Err(e) => {
                // An expression in x cannot be evaluated without a
                // value for x: plot it instead of losing it. Keep
                // the function in the entry line so it stays visible.
                // An expression in x cannot be evaluated without a
                // value for x: plot it instead of losing it. Keep
                // the function in the entry line so it stays visible.
                if matches!(e, calc_core::error::CalcError::UndefinedVariable(_)) {
                    let balanced = balance_parens(&text);
                    if let Ok(expr) = parser::parse(&balanced) {
                        if contains_var(&expr, "x")
                            && !self.plots.iter().any(|p| p.expr == balanced)
                        {
                            self.plots.push(PlotEntry {
                                label: balanced.clone(),
                                expr: balanced.clone(),
                            });
                            self.tab = Tab::Graph;
                            self.status = format!("Plotted {balanced}");
                            self.entry = text;
                            return FlushOutcome::Plotted;
                        }
                    }
                }
                // Never destroy the entry on an error.
                self.entry = text;
                self.status = format!("Error: {e}");
                FlushOutcome::Failed
            }
        }
    }

    pub fn apply_key(&mut self, action: KeyAction) {
        match action {
            KeyAction::Digit(d) => self.entry.push(d),
            KeyAction::Dot => {
                // One decimal point per number, not per entry.
                let segment = self
                    .entry
                    .rsplit(['+', '-', '*', '/', '^', '('])
                    .next()
                    .unwrap_or("");
                if !segment.contains('.') {
                    self.entry.push('.');
                }
            }
            KeyAction::LParen => self.entry.push('('),
            KeyAction::RParen => self.entry.push(')'),
            // f/g toggle: pressing the armed shift again returns to
            // the default (unshifted) functions.
            KeyAction::ShiftF => {
                self.shift = if self.shift == ShiftMode::F {
                    ShiftMode::None
                } else {
                    ShiftMode::F
                };
            }
            KeyAction::ShiftG => {
                self.shift = if self.shift == ShiftMode::G {
                    ShiftMode::None
                } else {
                    ShiftMode::G
                };
            }
            KeyAction::Alpha => {
                self.alpha = match self.alpha {
                    AlphaMode::Off => AlphaMode::OneShot,
                    AlphaMode::OneShot => AlphaMode::Locked,
                    AlphaMode::Locked => AlphaMode::Off,
                };
                self.status = match self.alpha {
                    AlphaMode::OneShot => "Alpha: next key only".to_string(),
                    AlphaMode::Locked => "Alpha locked".to_string(),
                    AlphaMode::Off => "Alpha off".to_string(),
                };
            }
            KeyAction::Quote => self.entry.push('\''),
            KeyAction::Eval => {
                self.flush_entry();
            }
            KeyAction::Cursor(dir) => {
                if self.tab != Tab::Graph {
                    return;
                }
                let (dx, dy) = match dir {
                    crate::keypad::CursorDir::Left => (-0.1, 0.0),
                    crate::keypad::CursorDir::Right => (0.1, 0.0),
                    crate::keypad::CursorDir::Up => (0.0, 0.1),
                    crate::keypad::CursorDir::Down => (0.0, -0.1),
                };
                let w = self.viewport.xmax - self.viewport.xmin;
                let h = self.viewport.ymax - self.viewport.ymin;
                self.viewport.xmin += dx * w;
                self.viewport.xmax += dx * w;
                self.viewport.ymin += dy * h;
                self.viewport.ymax += dy * h;
            }
            KeyAction::Asin => self.entry.push_str("asin("),
            KeyAction::Acos => self.entry.push_str("acos("),
            KeyAction::Atan => self.entry.push_str("atan("),
            KeyAction::Pow10 => self.entry.push_str("10^("),
            KeyAction::X3 => {
                if !self.entry.trim().is_empty()
                    && !matches!(self.flush_entry(), FlushOutcome::Evaluated)
                {
                    return;
                }
                if self.calc.stack.is_empty() {
                    self.status = "Error: stack underflow".to_string();
                    return;
                }
                self.calc.enter(Value::Rational(
                    calc_core::number::Rational::from_i64(3, 1).unwrap(),
                ));
                match self.calc.binary(BinOp::Pow) {
                    Ok(v) => self.status = format!("{v}"),
                    Err(e) => self.status = format!("Error: {e}"),
                }
            }
            KeyAction::Recip => {
                if !self.entry.trim().is_empty()
                    && !matches!(self.flush_entry(), FlushOutcome::Evaluated)
                {
                    return;
                }
                if self.calc.stack.is_empty() {
                    self.status = "Error: stack underflow".to_string();
                    return;
                }
                self.calc.enter(Value::Rational(
                    calc_core::number::Rational::from_i64(1, 1).unwrap(),
                ));
                if let Err(e) = self.calc.swap() {
                    self.status = format!("Error: {e}");
                    return;
                }
                match self.calc.binary(BinOp::Div) {
                    Ok(v) => self.status = format!("{v}"),
                    Err(e) => self.status = format!("Error: {e}"),
                }
            }
            KeyAction::Enter => {
                self.alpha = AlphaMode::Off;
                if self.entry.trim().is_empty() {
                    // HP-48: ENTER with no entry duplicates level 1.
                    match self.calc.dup() {
                        Ok(()) => self.status = "Duplicated".to_string(),
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                } else {
                    self.flush_entry();
                }
            }
            KeyAction::Del => {
                if self.entry.is_empty() {
                    // HP-48: DEL with no entry drops level 1.
                    match self.calc.drop() {
                        Ok(()) => self.status = "Dropped".to_string(),
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                } else {
                    self.entry.pop();
                }
            }
            KeyAction::Drop => match self.calc.drop() {
                Ok(()) => self.status = "Dropped".to_string(),
                Err(e) => self.status = format!("Error: {e}"),
            },
            KeyAction::Dup => match self.calc.dup() {
                Ok(()) => self.status = "Duplicated".to_string(),
                Err(e) => self.status = format!("Error: {e}"),
            },
            KeyAction::Clear => {
                // HP CLEAR: entry and stack only; plot definitions
                // survive.
                self.entry.clear();
                self.calc.clear();
                self.status = "Cleared".to_string();
            }
            KeyAction::Power => {
                self.status = "ON".to_string();
            }
            KeyAction::Equals => self.entry.push('='),
            KeyAction::Colon => self.entry.push(':'),
            KeyAction::ClearEntry => {
                self.entry.clear();
                self.status = "Entry cleared".to_string();
            }
            KeyAction::Neg => {
                if self.entry.starts_with('-') {
                    self.entry.remove(0);
                } else if !self.entry.is_empty() {
                    self.entry.insert(0, '-');
                } else if let Ok(v) = self.calc.pop() {
                    let _ = self.calc.enter_expr(&format!("-({v})"));
                }
            }
            KeyAction::Pi => self.entry.push_str("pi"),
            KeyAction::E => self.entry.push('e'),
            KeyAction::Sin => self.entry.push_str("sin("),
            KeyAction::Cos => self.entry.push_str("cos("),
            KeyAction::Tan => self.entry.push_str("tan("),
            KeyAction::Sinh => self.entry.push_str("sinh("),
            KeyAction::Cosh => self.entry.push_str("cosh("),
            KeyAction::Tanh => self.entry.push_str("tanh("),
            KeyAction::Asinh => self.entry.push_str("asinh("),
            KeyAction::Acosh => self.entry.push_str("acosh("),
            KeyAction::Atanh => self.entry.push_str("atanh("),
            KeyAction::CubeRoot => {
                if !self.entry.trim().is_empty()
                    && !matches!(self.flush_entry(), FlushOutcome::Evaluated)
                {
                    return;
                }
                if self.calc.stack.is_empty() {
                    self.status = "Error: stack underflow".to_string();
                    return;
                }
                self.calc.enter(Value::Rational(
                    calc_core::number::Rational::from_i64(1, 3).unwrap(),
                ));
                match self.calc.binary(BinOp::Pow) {
                    Ok(v) => self.status = format!("{v}"),
                    Err(e) => self.status = format!("Error: {e}"),
                }
            }
            KeyAction::Eex => self.entry.push('E'),
            KeyAction::Space => self.entry.push(' '),
            KeyAction::Log => self.entry.push_str("log10("),
            KeyAction::AppNoop(label) => {
                self.status = format!("{label} is not implemented in this build")
            }
            KeyAction::SoftMenu(menu) => {
                self.soft_menu = menu;
                if menu == SoftMenu::Cas {
                    self.tab = Tab::Cas;
                }
            }
            KeyAction::SwapKey => match self.calc.swap() {
                Ok(()) => self.status = "Swapped".to_string(),
                Err(e) => self.status = format!("Error: {e}"),
            },
            KeyAction::VarX => self.entry.push('x'),
            KeyAction::HistoryKey => self.tab = Tab::History,
            KeyAction::Modes => self.tab = Tab::Modes,
            KeyAction::NextMenu => self.soft_menu = self.soft_menu.next(),
            KeyAction::Define => {
                if self.entry.contains('=') {
                    self.apply_key(KeyAction::DefineFn);
                } else if self.entry.contains(':') {
                    self.apply_key(KeyAction::DefineProg);
                } else {
                    self.status =
                        "Enter a definition like f(x) = x ^ 2 or a program like name: 1 2 + in the entry line"
                            .to_string();
                }
            }
            KeyAction::SaveKey => self.save(),
            KeyAction::LoadKey => self.load(),
            KeyAction::Ln => self.entry.push_str("ln("),
            KeyAction::Exp => self.entry.push_str("exp("),
            KeyAction::Abs => self.entry.push_str("abs("),
            KeyAction::Sqrt => {
                if !self.entry.trim().is_empty()
                    && !matches!(self.flush_entry(), FlushOutcome::Evaluated)
                {
                    return;
                }
                match self.calc.unary("sqrt") {
                    Ok(v) => self.status = format!("{v}"),
                    Err(e) => self.status = format!("Error: {e}"),
                }
            }
            KeyAction::X2 => {
                if !self.entry.trim().is_empty()
                    && !matches!(self.flush_entry(), FlushOutcome::Evaluated)
                {
                    return;
                }
                if self.calc.stack.is_empty() {
                    self.status = "Error: stack underflow".to_string();
                    return;
                }
                self.calc.enter(Value::Rational(
                    calc_core::number::Rational::from_i64(2, 1).unwrap(),
                ));
                match self.calc.binary(BinOp::Pow) {
                    Ok(v) => self.status = format!("{v}"),
                    Err(e) => self.status = format!("Error: {e}"),
                }
            }
            KeyAction::Yx => {
                // Entry is the exponent; stack top is the base.
                if matches!(
                    self.flush_entry(),
                    FlushOutcome::Empty | FlushOutcome::Evaluated
                ) {
                    match self.calc.binary(BinOp::Pow) {
                        Ok(v) => self.status = format!("{v}"),
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                }
            }
            KeyAction::Op(op) => {
                // While building an expression (it contains a letter,
                // e.g. `x^3` or `sin(x)`), an operator continues the
                // expression instead of flushing and applying it.
                if self.entry.chars().any(|c| c.is_ascii_alphabetic()) {
                    self.entry.push(match op {
                        BinOp::Add => '+',
                        BinOp::Sub => '-',
                        BinOp::Mul => '*',
                        BinOp::Div => '/',
                        BinOp::Pow => '^',
                    });
                } else if matches!(
                    self.flush_entry(),
                    FlushOutcome::Empty | FlushOutcome::Evaluated
                ) {
                    match self.calc.binary(op) {
                        Ok(v) => self.status = format!("{v}"),
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                }
            }
            KeyAction::DefineFn => {
                let src = self.entry.clone();
                if !src.contains('=') {
                    self.status =
                        "Enter a definition like f(x) = x ^ 2 in the entry line".to_string();
                } else if let Err(e) = self.calc.define_function_from_str(&src) {
                    self.status = format!("Error: {e}");
                } else {
                    self.entry.clear();
                    self.status = format!("Defined {src}");
                }
                self.mark_dirty();
            }
            KeyAction::DefineProg => {
                let src = self.entry.clone();
                if src.trim().is_empty() {
                    self.status = "Enter a program like name: 1 2 + in the entry line".to_string();
                } else if let Err(e) = self.calc.define_program_from_str(&src) {
                    self.status = format!("Error: {e}");
                } else {
                    self.entry.clear();
                    if let Some(name) = src.split(':').next() {
                        self.program_sources
                            .insert(name.trim().to_string(), src.clone());
                    }
                    self.status = format!("Defined program {src}");
                }
                self.mark_dirty();
            }
            KeyAction::RunProg => {
                let name = self.entry.trim().to_string();
                match self.calc.run_program(&name) {
                    Ok(()) => {
                        self.entry.clear();
                        self.status = "Program finished".to_string();
                    }
                    Err(e) => self.status = format!("Error: {e}"),
                }
                self.mark_dirty();
            }
            KeyAction::Store => {
                let name = self.entry.trim().to_string();
                if name.is_empty() {
                    self.status = "Enter a variable name first".to_string();
                } else {
                    match self.calc.store(&name) {
                        Ok(()) => {
                            self.entry.clear();
                            self.status = "Stored".to_string();
                        }
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                }
                self.mark_dirty();
            }
            KeyAction::Recall => {
                let name = self.entry.trim().to_string();
                match self.calc.env.lookup_variable(&name) {
                    Ok(v) => {
                        self.calc.enter(v.clone());
                        self.entry.clear();
                        self.status = format!("{v}");
                    }
                    Err(e) => self.status = format!("Error: {e}"),
                }
            }
        }
        self.mark_dirty();
    }

    fn apply_soft(&mut self, idx: usize) {
        match self.soft_menu {
            SoftMenu::Calc => match idx {
                0 => self.apply_key(KeyAction::Alpha),
                1 => self.apply_key(KeyAction::Store),
                2 => self.apply_key(KeyAction::Recall),
                3 => self.apply_key(KeyAction::DefineFn),
                4 => self.entry.push_str("pfact("),
                _ => {}
            },
            SoftMenu::Trig => match idx {
                0 => self.entry.push_str("sinh("),
                1 => self.entry.push_str("cosh("),
                2 => self.entry.push_str("tanh("),
                3 => self.entry.push_str("asinh("),
                4 => self.entry.push_str("acosh("),
                5 => self.entry.push_str("atanh("),
                _ => {}
            },
            SoftMenu::Cas => {
                // The calculator entry line drives the CAS soft keys;
                // never use a stale CAS-tab input instead.
                let input = self.entry.clone();
                if input.trim().is_empty() {
                    self.status = "Enter an expression for the CAS first".to_string();
                    return;
                }
                self.cas_input = input.clone();
                self.cas_op(idx);
                self.tab = Tab::Cas;
            }
            SoftMenu::Graph => match idx {
                0 => {
                    if !self.entry.trim().is_empty() {
                        let balanced = balance_parens(&self.entry);
                        if parser::parse(&balanced).is_ok()
                            && !self.plots.iter().any(|p| p.expr == balanced)
                        {
                            self.plots.push(PlotEntry {
                                label: balanced.clone(),
                                expr: balanced,
                            });
                            // Keep the function in the entry line.
                            self.status = "Plot added".to_string();
                            self.tab = Tab::Graph;
                        } else {
                            self.status = format!("Error: could not parse {}", self.entry);
                        }
                    }
                }
                1 => {
                    if !self.entry.trim().is_empty() {
                        match parser::parse(&self.entry).and_then(|e| {
                            calc_core::graph::find_roots(
                                &e,
                                &self.viewport,
                                &self.calc.env,
                                &self.calc.ctx,
                            )
                        }) {
                            Ok(roots) => {
                                let vals: Vec<String> =
                                    roots.iter().map(|r| format!("{r:.6}")).collect();
                                self.status = format!("Roots: {}", vals.join(", "));
                            }
                            Err(e) => self.status = format!("Error: {e}"),
                        }
                    }
                }
                2 => self.zoom(0.5),
                3 => self.zoom(2.0),
                4 => self.viewport = Viewport::default(),
                _ => {}
            },
            SoftMenu::Programs => match idx {
                0 => self.apply_key(KeyAction::DefineProg),
                1 => self.apply_key(KeyAction::RunProg),
                2 => self.save(),
                3 => self.load(),
                4 => self.autosave(true),
                _ => {}
            },
        }
    }

    fn zoom(&mut self, factor: f64) {
        let cx = 0.5 * (self.viewport.xmin + self.viewport.xmax);
        let cy = 0.5 * (self.viewport.ymin + self.viewport.ymax);
        let hx = 0.5 * (self.viewport.xmax - self.viewport.xmin) * factor;
        let hy = 0.5 * (self.viewport.ymax - self.viewport.ymin) * factor;
        self.viewport = Viewport {
            xmin: cx - hx,
            xmax: cx + hx,
            ymin: cy - hy,
            ymax: cy + hy,
        };
    }

    fn autosave(&mut self, force: bool) {
        if !self.dirty && !force {
            return;
        }
        if !force && self.last_autosave.elapsed().as_secs() < 1 {
            return;
        }
        if save_workspace_with_sources(
            &self.path,
            &self.calc,
            &self.plot_strings(),
            &self.program_sources,
        )
        .is_ok()
        {
            self.dirty = false;
            self.last_autosave = Instant::now();
        }
    }

    fn plot_strings(&self) -> Vec<String> {
        self.plots
            .iter()
            .map(|p| format!("function: {}", p.expr))
            .collect()
    }

    fn save(&mut self) {
        match save_workspace_with_sources(
            &self.path,
            &self.calc,
            &self.plot_strings(),
            &self.program_sources,
        ) {
            Ok(()) => {
                self.status = format!("Saved to {}", self.path);
                self.dirty = false;
            }
            Err(e) => self.status = format!("Error: {e}"),
        }
    }

    fn load(&mut self) {
        match load_workspace(&self.path) {
            Ok((calc, plots, sources)) => {
                self.calc = calc;
                self.program_sources = sources;
                self.dirty = false;
                self.plots = plots
                    .iter()
                    .filter_map(|s| {
                        s.strip_prefix("function: ").map(|expr| PlotEntry {
                            label: expr.to_string(),
                            expr: expr.to_string(),
                        })
                    })
                    .collect();
                self.status = format!("Loaded from {}", self.path);
            }
            Err(e) => self.status = format!("Error: {e}"),
        }
    }

    fn apply_keyboard(&mut self, ui: &mut egui::Ui) {
        fn key_letter(key: egui::Key) -> Option<char> {
            Some(match key {
                egui::Key::A => 'A',
                egui::Key::B => 'B',
                egui::Key::C => 'C',
                egui::Key::D => 'D',
                egui::Key::E => 'E',
                egui::Key::F => 'F',
                egui::Key::G => 'G',
                egui::Key::H => 'H',
                egui::Key::I => 'I',
                egui::Key::J => 'J',
                egui::Key::K => 'K',
                egui::Key::L => 'L',
                egui::Key::M => 'M',
                egui::Key::N => 'N',
                egui::Key::O => 'O',
                egui::Key::P => 'P',
                egui::Key::Q => 'Q',
                egui::Key::R => 'R',
                egui::Key::S => 'S',
                egui::Key::T => 'T',
                egui::Key::U => 'U',
                egui::Key::V => 'V',
                egui::Key::W => 'W',
                egui::Key::X => 'X',
                egui::Key::Y => 'Y',
                egui::Key::Z => 'Z',
                _ => return None,
            })
        }
        // Collect (key, shift-held) pairs pressed this frame.
        let mut keys: Vec<egui::Key> = vec![
            egui::Key::Num0,
            egui::Key::Num1,
            egui::Key::Num2,
            egui::Key::Num3,
            egui::Key::Num4,
            egui::Key::Num5,
            egui::Key::Num6,
            egui::Key::Num7,
            egui::Key::Num8,
            egui::Key::Num9,
            egui::Key::Period,
            egui::Key::Enter,
            egui::Key::Backspace,
            egui::Key::Delete,
            egui::Key::Escape,
            egui::Key::Plus,
            egui::Key::Minus,
            egui::Key::Slash,
            egui::Key::Space,
            egui::Key::OpenBracket,
            egui::Key::CloseBracket,
            egui::Key::Equals,
            egui::Key::Colon,
            egui::Key::Quote,
            egui::Key::Comma,
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
            egui::Key::ArrowUp,
            egui::Key::ArrowDown,
        ];
        for letter in [
            egui::Key::A,
            egui::Key::B,
            egui::Key::C,
            egui::Key::D,
            egui::Key::E,
            egui::Key::F,
            egui::Key::G,
            egui::Key::H,
            egui::Key::I,
            egui::Key::J,
            egui::Key::K,
            egui::Key::L,
            egui::Key::M,
            egui::Key::N,
            egui::Key::O,
            egui::Key::P,
            egui::Key::Q,
            egui::Key::R,
            egui::Key::S,
            egui::Key::T,
            egui::Key::U,
            egui::Key::V,
            egui::Key::W,
            egui::Key::X,
            egui::Key::Y,
            egui::Key::Z,
        ] {
            keys.push(letter);
        }
        let pressed: Vec<(egui::Key, bool)> = ui.input(|i| {
            let shift = i.modifiers.shift;
            keys.into_iter()
                .filter(|k| i.key_pressed(*k))
                .map(|k| (k, shift))
                .collect()
        });
        // `^` has no Key variant; it arrives as text input.
        let caret_pressed = ui.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Text(t) if t == "^"))
        });
        if caret_pressed {
            self.entry.push('^');
        }
        let any_pressed = !pressed.is_empty();
        for (key, shift) in pressed {
            // Letter keys type into the entry: uppercase in alpha
            // mode, lowercase otherwise (so `x` works for functions).
            if let Some(ch) = key_letter(key) {
                self.entry.push(if self.alpha != AlphaMode::Off {
                    ch
                } else {
                    ch.to_ascii_lowercase()
                });
                if self.alpha == AlphaMode::OneShot {
                    self.alpha = AlphaMode::Off;
                }
                continue;
            }
            if matches!(key, egui::Key::OpenBracket) {
                self.entry.push('(');
                continue;
            }
            if matches!(key, egui::Key::CloseBracket) {
                self.entry.push(')');
                continue;
            }
            match (key, shift) {
                // Shifted number keys act as math symbols (numpad
                // style): Shift+8 = *, Shift+7 = /, Shift+9 = (,
                // Shift+0 = ), Shift+6 = ^.
                (egui::Key::Num8, true) => self.apply_key(KeyAction::Op(BinOp::Mul)),
                (egui::Key::Num7, true) => self.apply_key(KeyAction::Op(BinOp::Div)),
                (egui::Key::Num9, true) => self.entry.push('('),
                (egui::Key::Num0, true) => self.entry.push(')'),
                // Shift+6 (`^`) arrives as Event::Text above; do not
                // also handle it here or it is typed twice.
                (egui::Key::Num6, true) => {}
                (egui::Key::Num1, true) => self.entry.push('!'),
                (egui::Key::Num2, true) => self.entry.push('@'),
                (egui::Key::Num3, true) => self.entry.push('#'),
                (egui::Key::Num4, true) => self.entry.push('$'),
                (egui::Key::Num5, true) => self.entry.push('%'),
                (egui::Key::Num0, _) => self.entry.push('0'),
                (egui::Key::Num1, _) => self.entry.push('1'),
                (egui::Key::Num2, _) => self.entry.push('2'),
                (egui::Key::Num3, _) => self.entry.push('3'),
                (egui::Key::Num4, _) => self.entry.push('4'),
                (egui::Key::Num5, _) => self.entry.push('5'),
                (egui::Key::Num6, _) => self.entry.push('6'),
                (egui::Key::Num7, _) => self.entry.push('7'),
                (egui::Key::Num8, _) => self.entry.push('8'),
                (egui::Key::Num9, _) => self.entry.push('9'),
                (egui::Key::Period, _) => {
                    if !self.entry.contains('.') {
                        self.entry.push('.');
                    }
                }
                (egui::Key::Enter, _) => {
                    self.flush_entry();
                }
                (egui::Key::Backspace, _) => {
                    self.apply_key(KeyAction::Del);
                }
                (egui::Key::Delete, _) => {
                    if self.entry.is_empty() {
                        self.apply_key(KeyAction::Drop);
                    } else {
                        self.apply_key(KeyAction::Del);
                    }
                }
                (egui::Key::Escape, _) => {
                    self.entry.clear();
                }
                (egui::Key::Plus, _) => self.apply_key(KeyAction::Op(BinOp::Add)),
                (egui::Key::Minus, _) => self.apply_key(KeyAction::Op(BinOp::Sub)),
                (egui::Key::Slash, _) => self.apply_key(KeyAction::Op(BinOp::Div)),
                (egui::Key::Space, _) => self.apply_key(KeyAction::Space),
                (egui::Key::Equals, _) => self.entry.push('='),
                (egui::Key::Colon, _) => self.entry.push(':'),
                (egui::Key::Quote, _) => self.entry.push('\''),
                (egui::Key::Comma, _) => self.entry.push(','),
                (egui::Key::ArrowLeft, _) => {
                    self.apply_key(KeyAction::Cursor(crate::keypad::CursorDir::Left))
                }
                (egui::Key::ArrowRight, _) => {
                    self.apply_key(KeyAction::Cursor(crate::keypad::CursorDir::Right))
                }
                (egui::Key::ArrowUp, _) => {
                    self.apply_key(KeyAction::Cursor(crate::keypad::CursorDir::Up))
                }
                (egui::Key::ArrowDown, _) => {
                    self.apply_key(KeyAction::Cursor(crate::keypad::CursorDir::Down))
                }
                _ => {}
            }
        }
        // Only mark dirty when a key actually acted.
        if any_pressed {
            self.mark_dirty();
        }
    }
}

impl eframe::App for CalcApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::SidePanel::left("keypad")
            .resizable(true)
            .default_width(500.0)
            .min_width(500.0)
            .max_width(500.0)
            .frame(
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(28, 28, 28))
                    .inner_margin(egui::Margin::symmetric(8, 8)),
            )
            .show(ctx, |ui| self.keypad_panel(ui));
        egui::CentralPanel::default().show(ctx, |ui| {
            self.apply_keyboard(ui);
            self.right_panel(ui);
        });
        self.autosave(false);
    }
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

/// Draw a legend twice with a small offset to fake a bold face.
fn draw_legend_bold(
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
fn draw_arrow(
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
fn measured_legend_width(painter: &egui::Painter, text: &str, size: f32) -> f32 {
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
    match text {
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
    }
}

/// Draw a key legend, raising any `^` part as a superscript:
/// `x^2` renders as x with a small raised 2, `y^x` as y with a
/// raised x. The anchor is the bottom-left for f/g legends (drawn
/// top-aligned by the caller with `pos` at the top-left corner) —
/// handled here by drawing the base at `pos` and the exponent
/// raised and shifted right by the base width.
fn draw_legend(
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

/// Append `)` for every unclosed `(` (ignoring parens in strings).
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

fn balance_parens(text: &str) -> String {
    let mut depth: i32 = 0;
    for ch in text.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = (depth - 1).max(0),
            _ => {}
        }
    }
    let mut out = text.to_string();
    for _ in 0..depth {
        out.push(')');
    }
    out
}

/// Does `expr` reference variable `name`?
fn contains_var(expr: &calc_core::expr::Expr, name: &str) -> bool {
    use calc_core::expr::Expr;
    match expr {
        Expr::Variable(n) => n == name,
        Expr::Neg(inner) => contains_var(inner, name),
        Expr::BinOp { lhs, rhs, .. } => contains_var(lhs, name) || contains_var(rhs, name),
        Expr::Call { args, .. } => args.iter().any(|a| contains_var(a, name)),
        _ => false,
    }
}

impl CalcApp {
    fn keypad_panel(&mut self, ui: &mut egui::Ui) {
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
                ui.label(if self.entry.is_empty() {
                    " ".to_string()
                } else {
                    self.entry.clone()
                });
            });
        // Soft menu: labels follow the selected page.
        ui.horizontal(|ui| {
            for (i, label) in self.soft_menu.labels().iter().enumerate() {
                if ui.button(*label).clicked() {
                    self.apply_soft(i);
                }
            }
        });
        ui.horizontal(|ui| {
            for (menu, label) in [
                (SoftMenu::Calc, "CALC"),
                (SoftMenu::Trig, "TRIG"),
                (SoftMenu::Cas, "CAS"),
                (SoftMenu::Graph, "GRAPH"),
                (SoftMenu::Programs, "PROG"),
            ] {
                if ui.selectable_label(self.soft_menu == menu, label).clicked() {
                    self.soft_menu = menu;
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
                for key in &row {
                    let width = if key.wide { key_w * 2.0 + 4.0 } else { key_w };
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(width, 57.6), egui::Sense::click());
                    if response.clicked() {
                        if self.alpha != AlphaMode::Off {
                            if let Some(letter) = key.alpha {
                                self.entry.push(letter);
                                if self.alpha == AlphaMode::OneShot {
                                    self.alpha = AlphaMode::Off;
                                }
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
        ui.label(&self.status);
    }

    fn right_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Graph, "Graph");
            ui.selectable_value(&mut self.tab, Tab::Cas, "CAS");
            ui.selectable_value(&mut self.tab, Tab::History, "History");
            ui.selectable_value(&mut self.tab, Tab::Modes, "MODES");
        });
        match self.tab {
            Tab::Graph => self.graph_panel(ui),
            Tab::Cas => self.cas_panel(ui),
            Tab::Modes => self.modes_panel(ui),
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
        // Guard against inverted ranges from the DragValues.
        if self.viewport.xmin >= self.viewport.xmax {
            std::mem::swap(&mut self.viewport.xmin, &mut self.viewport.xmax);
        }
        if self.viewport.ymin >= self.viewport.ymax {
            std::mem::swap(&mut self.viewport.ymin, &mut self.viewport.ymax);
        }
        // Show what is currently being graphed.
        if self.plots.is_empty() {
            ui.label("No plots yet — type a function of x and press ENTER.");
        } else {
            for (idx, plot) in self.plots.iter().enumerate() {
                ui.colored_label(plot_color(idx), format!("y = {}", plot.expr));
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
            }
        });
        let available = ui.available_rect_before_wrap();
        let (rect, response) = ui.allocate_exact_size(available.size(), egui::Sense::hover());
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(247, 251, 255));
        let to_screen = |x: f64, y: f64| {
            egui::pos2(
                rect.left()
                    + ((x - self.viewport.xmin) / (self.viewport.xmax - self.viewport.xmin)
                        * rect.width() as f64) as f32,
                rect.bottom()
                    - ((y - self.viewport.ymin) / (self.viewport.ymax - self.viewport.ymin)
                        * rect.height() as f64) as f32,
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
        for (idx, plot) in self.plots.iter().enumerate() {
            let Ok(expr) = parser::parse(&plot.expr) else {
                continue;
            };
            let Ok(lines) = sample_curve(
                &Curve::Function(expr),
                &self.viewport,
                &self.calc.env,
                &self.calc.ctx,
            ) else {
                continue;
            };
            let color = plot_color(idx);
            for line in &lines {
                for pair in line.windows(2) {
                    painter.line_segment(
                        [
                            to_screen(pair[0].x, pair[0].y),
                            to_screen(pair[1].x, pair[1].y),
                        ],
                        egui::Stroke::new(2.0_f32, color),
                    );
                }
            }
            if let Some(pointer) = response.hover_pos() {
                if let Some(nearest) = lines.iter().flat_map(|l| l.iter()).min_by(|a, b| {
                    let da = (to_screen(a.x, a.y) - pointer).length();
                    let db = (to_screen(b.x, b.y) - pointer).length();
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                }) {
                    trace_text = format!("{}: ({:.4}, {:.4})", plot.label, nearest.x, nearest.y);
                }
            }
        }
        if !trace_text.is_empty() {
            ui.label(trace_text);
        }
        ui.horizontal(|ui| {
            if ui.button("Clear plots").clicked() {
                self.plots.clear();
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

    fn cas_op(&mut self, idx: usize) {
        // Fall back to the calculator entry line when the CAS-tab
        // field is empty, so either input drives the CAS.
        let input = if self.cas_input.trim().is_empty() {
            self.entry.clone()
        } else {
            self.cas_input.clone()
        };
        self.cas_input = input.clone();
        let parsed = match parser::parse(&input) {
            Ok(e) => e,
            Err(e) => {
                self.cas_result_expr = None;
                self.cas_result = format!("Error: {e}");
                self.status = format!("Error: {e}");
                return;
            }
        };
        let result = match idx {
            0 => cas::differentiate_with_angle(
                &parsed,
                &self.cas_var.clone(),
                self.calc.ctx.angle_mode,
            ),
            1 => cas::integrate(&parsed, &self.cas_var.clone()),
            2 => cas::simplify(&parsed),
            3 => cas::expand(&parsed),
            4 => cas::factor(&parsed),
            _ => unreachable!(),
        };
        self.cas_result_expr = match &result {
            Ok(e) => Some(e.clone()),
            Err(_) => None,
        };
        self.cas_result = result
            .map(|e| e.to_string())
            .unwrap_or_else(|e| format!("Error: {e}"));
        self.status = self.cas_result.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_entry_evaluates() {
        let mut app = CalcApp {
            entry: "2 + 3 * 4".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::Enter);
        assert_eq!(app.history.last().unwrap(), "2 + 3 * 4 = 14");
    }

    #[test]
    fn enter_plots_expression_in_x() {
        let mut app = CalcApp {
            entry: "sin(2x + 3)".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::Enter);
        assert_eq!(app.plots.len(), 1);
        assert_eq!(app.plots[0].expr, "sin(2x + 3)");
        // Plotting keeps the function in the entry line.
        assert_eq!(app.entry, "sin(2x + 3)");
    }

    #[test]
    fn series_params_parse_and_fallback() {
        assert_eq!(parse_series_params("1", "6"), (1.0, 6));
        assert_eq!(parse_series_params("bad", "nope"), (0.0, 4));
        assert_eq!(parse_series_params("  -1.5 ", " 3 "), (-1.5, 3));
    }

    #[test]
    fn balance_parens_closes_unbalanced() {
        assert_eq!(balance_parens("sin(x"), "sin(x)");
        assert_eq!(balance_parens("((x+1"), "((x+1))");
        assert_eq!(balance_parens("x+1"), "x+1");
        assert_eq!(balance_parens("sin(x))"), "sin(x))");
    }

    #[test]
    fn enter_preserves_entry_on_error() {
        let mut app = CalcApp {
            entry: "1 / 0".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::Enter);
        assert_eq!(app.entry, "1 / 0");
    }

    #[test]
    fn cas_soft_key_differentiates() {
        let mut app = CalcApp {
            entry: "5x^3".to_string(),
            soft_menu: SoftMenu::Cas,
            ..Default::default()
        };
        app.apply_soft(0);
        assert_eq!(
            app.cas_result, "15 * x ^ 2",
            "cas_result was {:?}",
            app.cas_result
        );
    }

    #[test]
    fn modes_key_selects_modes_tab() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Modes);
        assert_eq!(app.tab, Tab::Modes);
    }

    #[test]
    fn set_precision_updates_context() {
        let mut app = CalcApp::default();
        app.set_precision(50);
        assert_eq!(app.precision_digits, 50);
        assert_eq!(app.calc.ctx.precision, Precision::Digits(50));
    }

    #[test]
    fn set_precision_zero_is_double() {
        let mut app = CalcApp::default();
        app.set_precision(0);
        assert_eq!(app.precision_digits, 0);
        assert_eq!(app.calc.ctx.precision, Precision::Double);
    }

    #[test]
    fn set_angle_degrees_updates_context() {
        let mut app = CalcApp::default();
        app.set_angle_degrees(true);
        assert!(app.angle_degrees);
        assert_eq!(app.calc.ctx.angle_mode, AngleMode::Degrees);
        app.set_angle_degrees(false);
        assert!(!app.angle_degrees);
        assert_eq!(app.calc.ctx.angle_mode, AngleMode::Radians);
    }

    #[test]
    fn nxt_cycles_soft_menu_and_wraps() {
        let mut app = CalcApp::default();
        assert_eq!(app.soft_menu, SoftMenu::Calc);
        app.apply_key(KeyAction::NextMenu);
        assert_eq!(app.soft_menu, SoftMenu::Trig);
        app.apply_key(KeyAction::NextMenu);
        assert_eq!(app.soft_menu, SoftMenu::Cas);
        app.apply_key(KeyAction::NextMenu);
        assert_eq!(app.soft_menu, SoftMenu::Graph);
        app.apply_key(KeyAction::NextMenu);
        assert_eq!(app.soft_menu, SoftMenu::Programs);
        app.apply_key(KeyAction::NextMenu);
        assert_eq!(app.soft_menu, SoftMenu::Calc);
    }

    #[test]
    fn define_dispatches_function() {
        let mut app = CalcApp {
            entry: "f(x) = x ^ 2".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::Define);
        assert_eq!(app.status, "Defined f(x) = x ^ 2");
        assert_eq!(app.entry, "");
        let v = app.calc.enter_expr("f(3)").unwrap();
        assert_eq!(v.to_string(), "9");
    }

    #[test]
    fn define_dispatches_program() {
        let mut app = CalcApp {
            entry: "add2: 2 +".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::Define);
        assert!(app.status.starts_with("Defined program"));
        assert!(app.calc.env.lookup_program("add2").is_some());
    }

    #[test]
    fn define_rejects_plain_entry_preserving_it() {
        let mut app = CalcApp {
            entry: "42".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::Define);
        assert_eq!(app.entry, "42");
        assert!(app.status.contains("f(x) = x ^ 2"));
        assert!(app.status.contains("name: 1 2 +"));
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
    fn op_flushes_entry_and_applies() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Digit('3'));
        app.apply_key(KeyAction::Enter);
        app.apply_key(KeyAction::Digit('4'));
        app.apply_key(KeyAction::Op(BinOp::Add));
        assert_eq!(app.status, "7");
    }

    #[test]
    fn x2_after_plotting_does_not_modify_stack() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Digit('5'));
        app.apply_key(KeyAction::Enter);
        assert_eq!(app.calc.stack.len(), 1);
        app.entry = "x^2".to_string();
        app.apply_key(KeyAction::X2);
        assert_eq!(app.plots.len(), 1);
        assert_eq!(app.entry, "x^2");
        assert_eq!(app.calc.stack.len(), 1);
        assert_eq!(app.calc.stack[0].to_string(), "5");
    }

    #[test]
    fn sqrt_after_plotting_does_not_modify_stack() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Digit('5'));
        app.apply_key(KeyAction::Enter);
        assert_eq!(app.calc.stack.len(), 1);
        app.entry = "x^2".to_string();
        app.apply_key(KeyAction::Sqrt);
        assert_eq!(app.plots.len(), 1);
        assert_eq!(app.entry, "x^2");
        assert_eq!(app.calc.stack.len(), 1);
        assert_eq!(app.calc.stack[0].to_string(), "5");
    }

    #[test]
    fn runprog_unknown_program_preserves_entry() {
        let mut app = CalcApp {
            entry: "nosuchprog".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::RunProg);
        assert_eq!(app.entry, "nosuchprog");
        assert!(app.status.starts_with("Error"));
    }

    #[test]
    fn recall_undefined_variable_preserves_entry() {
        let mut app = CalcApp {
            entry: "undefined_var_xyz".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::Recall);
        assert_eq!(app.entry, "undefined_var_xyz");
        assert!(app.status.starts_with("Error"));
    }

    #[test]
    fn cas_parse_error_clears_stale_result_expr() {
        let mut app = CalcApp {
            entry: "5x^3".to_string(),
            soft_menu: SoftMenu::Cas,
            ..Default::default()
        };
        app.apply_soft(0);
        assert!(app.cas_result_expr.is_some());
        assert_eq!(app.cas_result, "15 * x ^ 2");
        app.cas_input = "@".to_string();
        app.cas_op(0);
        assert!(app.cas_result_expr.is_none());
        assert!(app.cas_result.starts_with("Error"));
    }

    #[test]
    fn x2_squares_normal_numeric_entry() {
        let mut app = CalcApp {
            entry: "5".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::X2);
        assert_eq!(app.calc.stack.len(), 1);
        assert_eq!(app.calc.stack[0].to_string(), "25");
    }
}
