//! Input dispatch: keypad keys, soft-menu keys, physical keyboard,
//! entry flushing, and CAS operations.

use super::*;
use crate::keypad::KeyAction;
use calc_core::cas;
use calc_core::eval::Value;
use calc_core::expr::BinOp;
use calc_core::parser;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DefineKind {
    Fn,
    Prog,
}

/// Which kind of definition `entry` describes. A program's `:` comes
/// before any `=` in its body, so `:` takes precedence over `=`.
pub(crate) fn define_dispatch(entry: &str) -> Option<DefineKind> {
    if entry.contains(':') {
        Some(DefineKind::Prog)
    } else if entry.contains('=') {
        Some(DefineKind::Fn)
    } else {
        None
    }
}

/// Does the numeric segment ending at `cursor` already contain a
/// decimal point? The segment starts after the last operator or
/// opening paren before the cursor, so `1.5+2` (cursor at end) can
/// gain a point but `1.5+2.5` cannot gain a second one.
fn segment_before_cursor_has_dot(entry: &str, cursor: usize) -> bool {
    let cursor = cursor.min(entry.len());
    let segment = entry[..cursor]
        .rsplit(['+', '-', '*', '/', '^', '('])
        .next()
        .unwrap_or("");
    segment.contains('.')
}

/// A small-integer rational as a stack value. Denominator 1 is
/// non-zero, so construction cannot fail.
fn rational_value(n: i64) -> Value {
    Value::Rational(calc_core::number::Rational::from_i64(n, 1).expect("denominator 1 is non-zero"))
}

/// Append `)` for every unclosed `(`.
pub(crate) fn balance_parens(text: &str) -> String {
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
pub(crate) fn contains_var(expr: &calc_core::expr::Expr, name: &str) -> bool {
    use calc_core::expr::Expr;
    match expr {
        Expr::Variable(n) => n == name,
        Expr::Neg(inner) => contains_var(inner, name),
        Expr::BinOp { lhs, rhs, .. } => contains_var(lhs, name) || contains_var(rhs, name),
        Expr::Call { args, .. } => args.iter().any(|a| contains_var(a, name)),
        _ => false,
    }
}

/// Split an explicit plot definition prefix (`"parametric: ..."`)
/// into its kind and body. Returns `None` for bare expressions and
/// for unknown prefixes.
pub(crate) fn split_plot_prefix(text: &str) -> Option<(PlotKind, String)> {
    let (prefix, body) = text.trim().split_once(':')?;
    let kind = match prefix.trim() {
        "function" => PlotKind::Function,
        "parametric" => PlotKind::Parametric,
        "polar" => PlotKind::Polar,
        "implicit" => PlotKind::Implicit,
        "sequence" => PlotKind::Sequence,
        _ => return None,
    };
    let body = body.trim();
    if body.is_empty() {
        return None;
    }
    Some((kind, body.to_string()))
}

/// Split on the first comma at bracket depth 0 (parametric `x, y`).
pub(crate) fn split_top_level_comma(text: &str) -> Option<(String, String)> {
    let mut depth: i32 = 0;
    for (i, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                return Some((
                    text[..i].trim().to_string(),
                    text[i + 1..].trim().to_string(),
                ));
            }
            _ => {}
        }
    }
    None
}

/// Validate a plot body for its kind: it must parse and reference
/// the driving variable(s).
fn validate_plot(kind: PlotKind, body: &str) -> Result<(), String> {
    if kind == PlotKind::Parametric {
        let (x_part, y_part) = split_top_level_comma(body).ok_or_else(|| {
            "parametric plot needs two expressions: parametric: x(t), y(t)".to_string()
        })?;
        for part in [&x_part, &y_part] {
            let e = parser::parse(part).map_err(|e| format!("could not parse {part}: {e}"))?;
            if !contains_var(&e, "t") {
                return Err(format!("parametric expression {part:?} must contain t"));
            }
        }
        return Ok(());
    }
    let parsed = parser::parse(body).map_err(|e| format!("could not parse {body}: {e}"))?;
    match kind {
        PlotKind::Function => {
            if !contains_var(&parsed, "x") {
                return Err("plot expression must contain x".to_string());
            }
        }
        PlotKind::Parametric => unreachable!(),
        PlotKind::Polar => {}
        PlotKind::Implicit => {
            if !contains_var(&parsed, "x") || !contains_var(&parsed, "y") {
                return Err("implicit plot expression must contain x and y".to_string());
            }
        }
        PlotKind::Sequence => {
            if !contains_var(&parsed, "n") {
                return Err("sequence plot expression must contain n".to_string());
            }
        }
    }
    Ok(())
}

impl CalcApp {
    /// Add a validated plot, rejecting duplicates. Keeps the entry
    /// line as typed and switches to the Graph tab.
    fn plot_definition(&mut self, kind: PlotKind, body: &str) -> bool {
        let body = body.trim().to_string();
        if self.plots.iter().any(|p| p.kind == kind && p.expr == body) {
            self.status = format!("Already plotted: {body}");
            return false;
        }
        self.plots.push(PlotEntry {
            kind,
            label: if kind == PlotKind::Function {
                body.clone()
            } else {
                format!("{}: {body}", kind.prefix())
            },
            expr: body,
        });
        self.root_markers.clear();
        self.tab = Tab::Graph;
        self.status = "Plot added".to_string();
        self.mark_dirty();
        true
    }

    /// Clamp `entry_cursor` to a char boundary within `entry`.
    fn clamp_entry_cursor(&mut self) {
        let mut pos = self.entry_cursor.min(self.entry.len());
        while pos > 0 && !self.entry.is_char_boundary(pos) {
            pos -= 1;
        }
        self.entry_cursor = pos;
    }

    pub(crate) fn insert_entry_char(&mut self, ch: char) {
        self.clamp_entry_cursor();
        let pos = self.entry_cursor;
        self.entry.insert(pos, ch);
        self.entry_cursor = pos + ch.len_utf8();
    }

    pub(crate) fn insert_entry_str(&mut self, s: &str) {
        self.clamp_entry_cursor();
        let pos = self.entry_cursor;
        self.entry.insert_str(pos, s);
        self.entry_cursor = pos + s.len();
    }

    pub(crate) fn entry_cursor_to_start(&mut self) {
        self.entry_cursor = 0;
    }

    pub(crate) fn entry_cursor_to_end(&mut self) {
        self.entry_cursor = self.entry.len();
    }

    pub(crate) fn entry_cursor_left(&mut self) {
        self.clamp_entry_cursor();
        if self.entry_cursor > 0 {
            let prev = self.entry[..self.entry_cursor]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0);
            self.entry_cursor = prev;
        }
    }

    pub(crate) fn entry_cursor_right(&mut self) {
        self.clamp_entry_cursor();
        if let Some(ch) = self.entry[self.entry_cursor..].chars().next() {
            self.entry_cursor += ch.len_utf8();
        }
    }

    /// Backspace: remove the char before the cursor and move the
    /// cursor back one char. No-op at cursor 0.
    pub(crate) fn delete_char_before_cursor(&mut self) {
        self.clamp_entry_cursor();
        if self.entry_cursor > 0 {
            let prev = self.entry[..self.entry_cursor]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0);
            self.entry.remove(prev);
            self.entry_cursor = prev;
        }
    }

    /// Forward delete: remove the char at the cursor, if any, and
    /// leave the cursor where it is. No-op at the end of the entry.
    pub(crate) fn delete_char_at_cursor(&mut self) {
        self.clamp_entry_cursor();
        if self.entry_cursor < self.entry.len() {
            self.entry.remove(self.entry_cursor);
        }
    }

    fn flush_entry(&mut self) -> FlushOutcome {
        if self.entry.trim().is_empty() {
            return FlushOutcome::Empty;
        }
        let text = balance_parens(&std::mem::take(&mut self.entry));
        self.entry_cursor = 0;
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
                if matches!(e, calc_core::error::CalcError::UndefinedVariable(_)) {
                    let balanced = balance_parens(&text);
                    if let Ok(expr) = parser::parse(&balanced) {
                        if contains_var(&expr, "x")
                            && !self.plots.iter().any(|p| p.expr == balanced)
                        {
                            self.plots.push(PlotEntry {
                                kind: PlotKind::Function,
                                label: balanced.clone(),
                                expr: balanced.clone(),
                            });
                            self.root_markers.clear();
                            self.tab = Tab::Graph;
                            self.status = format!("Plotted {balanced}");
                            self.entry = text;
                            self.entry_cursor = 0;
                            return FlushOutcome::Plotted;
                        }
                    }
                }
                // Never destroy the entry on an error.
                self.entry = text;
                self.entry_cursor = 0;
                self.status = format!("Error: {e}");
                FlushOutcome::Failed
            }
        }
    }

    pub fn apply_key(&mut self, action: KeyAction) {
        match action {
            KeyAction::Digit(d) => {
                self.insert_entry_char(d);
                self.mark_dirty();
            }
            KeyAction::Dot => {
                if !segment_before_cursor_has_dot(&self.entry, self.entry_cursor) {
                    self.insert_entry_char('.');
                }
                self.mark_dirty();
            }
            KeyAction::LParen => {
                self.insert_entry_char('(');
                self.mark_dirty();
            }
            KeyAction::RParen => {
                self.insert_entry_char(')');
                self.mark_dirty();
            }
            KeyAction::LBracket => {
                self.insert_entry_char('[');
                self.mark_dirty();
            }
            KeyAction::RBracket => {
                self.insert_entry_char(']');
                self.mark_dirty();
            }
            KeyAction::LBrace => {
                self.insert_entry_char('{');
                self.mark_dirty();
            }
            KeyAction::RBrace => {
                self.insert_entry_char('}');
                self.mark_dirty();
            }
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
            KeyAction::Quote => {
                self.insert_entry_char('\'');
                self.mark_dirty();
            }
            KeyAction::DoubleQuote => {
                self.insert_entry_char('"');
                self.mark_dirty();
            }
            KeyAction::Eval => {
                self.flush_entry();
                self.mark_dirty();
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
                self.root_markers.clear();
                self.mark_dirty();
            }
            KeyAction::Asin => {
                self.insert_entry_str("asin(");
                self.mark_dirty();
            }
            KeyAction::Acos => {
                self.insert_entry_str("acos(");
                self.mark_dirty();
            }
            KeyAction::Atan => {
                self.insert_entry_str("atan(");
                self.mark_dirty();
            }
            KeyAction::Pow10 => {
                self.insert_entry_str("10^(");
                self.mark_dirty();
            }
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
                self.calc.enter(rational_value(3));
                match self.calc.binary(BinOp::Pow) {
                    Ok(v) => self.status = format!("{v}"),
                    Err(e) => self.status = format!("Error: {e}"),
                }
                self.mark_dirty();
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
                self.calc.enter(rational_value(1));
                if let Err(e) = self.calc.swap() {
                    self.status = format!("Error: {e}");
                    return;
                }
                match self.calc.binary(BinOp::Div) {
                    Ok(v) => self.status = format!("{v}"),
                    Err(e) => self.status = format!("Error: {e}"),
                }
                self.mark_dirty();
            }
            KeyAction::Enter => {
                self.alpha = AlphaMode::Off;
                // On the Units tab, Enter with an empty entry converts
                // instead of duplicating level 1 (which would report
                // stack underflow on an empty stack).
                if self.tab == Tab::Units && self.entry.trim().is_empty() {
                    self.convert_units();
                    self.mark_dirty();
                    return;
                }
                // An explicit plot prefix (`parametric: ...`, ...) is
                // a plot definition, not a stack value.
                if let Some((kind, body)) = split_plot_prefix(&self.entry) {
                    match validate_plot(kind, &body) {
                        Ok(()) => {
                            self.plot_definition(kind, &body);
                        }
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                    self.mark_dirty();
                    return;
                }
                if self.entry.trim().is_empty() {
                    // HP-48: ENTER with no entry duplicates level 1.
                    match self.calc.dup() {
                        Ok(()) => self.status = "Duplicated".to_string(),
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                } else {
                    self.flush_entry();
                }
                self.mark_dirty();
            }
            KeyAction::Del => {
                if self.entry.is_empty() {
                    // HP-48: DEL with no entry drops level 1.
                    match self.calc.drop() {
                        Ok(()) => self.status = "Dropped".to_string(),
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                } else {
                    // Backspace: delete the char before the cursor.
                    // At cursor 0 with a non-empty entry this is a
                    // no-op (do not drop the stack).
                    self.delete_char_before_cursor();
                }
                self.mark_dirty();
            }
            KeyAction::Drop => {
                match self.calc.drop() {
                    Ok(()) => self.status = "Dropped".to_string(),
                    Err(e) => self.status = format!("Error: {e}"),
                }
                self.mark_dirty();
            }
            KeyAction::Dup => {
                match self.calc.dup() {
                    Ok(()) => self.status = "Duplicated".to_string(),
                    Err(e) => self.status = format!("Error: {e}"),
                }
                self.mark_dirty();
            }
            KeyAction::Clear => {
                // HP CLEAR: entry and stack only; plot definitions
                // survive.
                self.entry.clear();
                self.entry_cursor = 0;
                self.calc.clear();
                self.shift = ShiftMode::None;
                self.alpha = AlphaMode::Off;
                self.status = "Cleared".to_string();
                self.mark_dirty();
            }
            KeyAction::Power => {
                self.status = "ON".to_string();
            }
            // Blanked-out placeholder slot: intentionally inert.
            KeyAction::AppNoop(_) => {}
            KeyAction::Equals => {
                self.insert_entry_char('=');
                self.mark_dirty();
            }
            KeyAction::Colon => {
                self.insert_entry_char(':');
                self.mark_dirty();
            }
            KeyAction::ClearEntry => {
                self.entry.clear();
                self.entry_cursor = 0;
                self.shift = ShiftMode::None;
                self.alpha = AlphaMode::Off;
                self.status = "Entry cleared".to_string();
                self.mark_dirty();
            }
            KeyAction::Neg => {
                if self.entry.starts_with('-') {
                    self.entry.remove(0);
                    if self.entry_cursor > 0 {
                        self.entry_cursor -= 1;
                    }
                } else if !self.entry.is_empty() {
                    // Wrap so `2+3` becomes `-(2+3)`, not `-2+3`.
                    self.entry = format!("-({})", self.entry);
                    self.entry_cursor = self.entry.len();
                } else if let Some(top) = self.calc.stack.last().cloned() {
                    // Evaluate the negation before popping, so a
                    // failed negation leaves the stack untouched.
                    match calc_core::eval::eval_str(
                        &format!("-({top})"),
                        &self.calc.env,
                        &self.calc.ctx,
                    ) {
                        Ok(negated) => {
                            let _ = self.calc.pop();
                            self.calc.enter(negated);
                        }
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                } else {
                    self.status = "Error: stack underflow".to_string();
                }
                self.mark_dirty();
            }
            KeyAction::Pi => {
                self.insert_entry_str("pi");
                self.mark_dirty();
            }
            KeyAction::E => {
                self.insert_entry_char('e');
                self.mark_dirty();
            }
            KeyAction::Sin => {
                self.insert_entry_str("sin(");
                self.mark_dirty();
            }
            KeyAction::Cos => {
                self.insert_entry_str("cos(");
                self.mark_dirty();
            }
            KeyAction::Tan => {
                self.insert_entry_str("tan(");
                self.mark_dirty();
            }
            KeyAction::Sinh => {
                self.insert_entry_str("sinh(");
                self.mark_dirty();
            }
            KeyAction::Cosh => {
                self.insert_entry_str("cosh(");
                self.mark_dirty();
            }
            KeyAction::Tanh => {
                self.insert_entry_str("tanh(");
                self.mark_dirty();
            }
            KeyAction::Asinh => {
                self.insert_entry_str("asinh(");
                self.mark_dirty();
            }
            KeyAction::Acosh => {
                self.insert_entry_str("acosh(");
                self.mark_dirty();
            }
            KeyAction::Atanh => {
                self.insert_entry_str("atanh(");
                self.mark_dirty();
            }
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
                    calc_core::number::Rational::from_i64(1, 3).expect("denominator 3 is non-zero"),
                ));
                match self.calc.binary(BinOp::Pow) {
                    Ok(v) => self.status = format!("{v}"),
                    Err(e) => self.status = format!("Error: {e}"),
                }
                self.mark_dirty();
            }
            KeyAction::Eex => {
                self.insert_entry_char('E');
                self.mark_dirty();
            }
            KeyAction::Space => {
                self.insert_entry_char(' ');
                self.mark_dirty();
            }
            KeyAction::Log => {
                self.insert_entry_str("log10(");
                self.mark_dirty();
            }
            KeyAction::SoftMenu(menu) => {
                self.select_soft_menu(menu);
            }
            KeyAction::SwapKey => {
                match self.calc.swap() {
                    Ok(()) => self.status = "Swapped".to_string(),
                    Err(e) => self.status = format!("Error: {e}"),
                }
                self.mark_dirty();
            }
            KeyAction::VarX => {
                self.insert_entry_char('x');
                self.mark_dirty();
            }
            KeyAction::HistoryKey => self.tab = Tab::History,
            KeyAction::Modes => self.tab = Tab::Modes,
            KeyAction::Units => self.tab = Tab::Units,
            KeyAction::Equations => self.tab = Tab::Equations,
            KeyAction::NextMenu => self.select_soft_menu(self.soft_menu.next()),
            KeyAction::Define => match define_dispatch(&self.entry) {
                Some(DefineKind::Fn) => self.apply_key(KeyAction::DefineFn),
                Some(DefineKind::Prog) => self.apply_key(KeyAction::DefineProg),
                None => {
                    self.status =
                            "Enter a definition like f(x) = x ^ 2 or a program like name: 1 2 + in the entry line"
                                .to_string();
                }
            },
            KeyAction::SaveKey => self.save(),
            KeyAction::LoadKey => self.load(),
            KeyAction::Ln => {
                self.insert_entry_str("ln(");
                self.mark_dirty();
            }
            KeyAction::Exp => {
                self.insert_entry_str("exp(");
                self.mark_dirty();
            }
            KeyAction::Abs => {
                self.insert_entry_str("abs(");
                self.mark_dirty();
            }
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
                self.mark_dirty();
            }
            KeyAction::Real => {
                if !self.entry.trim().is_empty()
                    && !matches!(self.flush_entry(), FlushOutcome::Evaluated)
                {
                    return;
                }
                match self.calc.unary("real") {
                    Ok(v) => self.status = format!("{v}"),
                    Err(e) => self.status = format!("Error: {e}"),
                }
                self.mark_dirty();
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
                self.calc.enter(rational_value(2));
                match self.calc.binary(BinOp::Pow) {
                    Ok(v) => self.status = format!("{v}"),
                    Err(e) => self.status = format!("Error: {e}"),
                }
                self.mark_dirty();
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
                self.mark_dirty();
            }
            KeyAction::Op(op) => {
                // While building an expression (it contains a letter,
                // e.g. `x^3` or `sin(x)`, or an opening bracket/paren,
                // e.g. a matrix literal `[[1, 2], [3, 4]]`), an
                // operator continues the expression instead of
                // flushing and applying it.
                if self
                    .entry
                    .chars()
                    .any(|c| c.is_ascii_alphabetic() || matches!(c, '[' | '{' | '('))
                {
                    self.insert_entry_char(match op {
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
                self.mark_dirty();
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
                    self.entry_cursor = 0;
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
                    self.entry_cursor = 0;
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
                        self.entry_cursor = 0;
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
                            self.entry_cursor = 0;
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
                        self.entry_cursor = 0;
                        self.status = format!("{v}");
                    }
                    Err(e) => self.status = format!("Error: {e}"),
                }
                self.mark_dirty();
            }
        }
    }

    pub(crate) fn apply_soft(&mut self, idx: usize) {
        match self.soft_menu {
            SoftMenu::Calc => match idx {
                0 => self.apply_key(KeyAction::Alpha),
                1 => self.apply_key(KeyAction::Store),
                2 => self.apply_key(KeyAction::Recall),
                3 => self.apply_key(KeyAction::DefineFn),
                4 => {
                    self.insert_entry_str("pfact(");
                    self.mark_dirty();
                }
                _ => {}
            },
            SoftMenu::Trig => {
                match idx {
                    0 => self.insert_entry_str("sinh("),
                    1 => self.insert_entry_str("cosh("),
                    2 => self.insert_entry_str("tanh("),
                    3 => self.insert_entry_str("asinh("),
                    4 => self.insert_entry_str("acosh("),
                    5 => self.insert_entry_str("atanh("),
                    6 => self.insert_entry_str("sec("),
                    7 => self.insert_entry_str("csc("),
                    8 => self.insert_entry_str("cot("),
                    9 => self.insert_entry_str("arcsec("),
                    10 => self.insert_entry_str("arccsc("),
                    11 => self.insert_entry_str("arccot("),
                    _ => {}
                }
                self.mark_dirty();
            }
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
                        // Explicit prefix (`parametric: ...`, ...) or
                        // a bare function of x.
                        let (kind, body) = match split_plot_prefix(&self.entry) {
                            Some((kind, body)) => (kind, body),
                            None => (PlotKind::Function, balance_parens(&self.entry)),
                        };
                        match validate_plot(kind, &body) {
                            Ok(()) => {
                                self.plot_definition(kind, &body);
                            }
                            Err(e) => self.status = format!("Error: {e}"),
                        }
                    }
                }
                1 => {
                    if !self.plots.is_empty() {
                        // Roots of every plotted *function*, over the
                        // current viewport; markers are drawn on the
                        // x-axis in the graph panel. Other curve kinds
                        // have no x-intercepts in this sense.
                        let mut markers: Vec<(usize, f64)> = Vec::new();
                        let mut parts: Vec<String> = Vec::new();
                        let mut failed = false;
                        let mut skipped = false;
                        for (idx, plot) in self.plots.iter().enumerate() {
                            if plot.kind != PlotKind::Function {
                                skipped = true;
                                continue;
                            }
                            match parser::parse(&plot.expr).and_then(|e| {
                                calc_core::graph::find_roots(
                                    &e,
                                    &self.viewport,
                                    &self.calc.env,
                                    &self.calc.ctx,
                                )
                            }) {
                                Ok(roots) => {
                                    for r in &roots {
                                        markers.push((idx, *r));
                                    }
                                    let vals: Vec<String> =
                                        roots.iter().map(|r| format!("{r:.6}")).collect();
                                    parts.push(format!("y = {}: {}", plot.expr, vals.join(", ")));
                                }
                                Err(e) => {
                                    failed = true;
                                    parts.push(format!("y = {}: Error: {e}", plot.expr));
                                }
                            }
                        }
                        self.root_markers = markers;
                        self.tab = Tab::Graph;
                        self.status = if parts.is_empty() && skipped {
                            "Roots apply to function plots only".to_string()
                        } else if parts.is_empty() {
                            "No roots found in view".to_string()
                        } else if failed {
                            parts.join("; ")
                        } else if self.root_markers.is_empty() {
                            "No roots found in view".to_string()
                        } else {
                            format!("Roots: {}", parts.join("; "))
                        };
                    } else if !self.entry.trim().is_empty() {
                        self.root_markers.clear();
                        match parser::parse(&balance_parens(&self.entry)).and_then(|e| {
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
                    } else {
                        self.status =
                            "No plots yet — type a function of x and press ENTER.".to_string();
                    }
                }
                2 => self.zoom(0.5),
                3 => self.zoom(2.0),
                4 => {
                    self.viewport = Viewport::default();
                    self.root_markers.clear();
                }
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
            SoftMenu::Const => {
                // Insert the constant's name; ENTER evaluates it.
                if let Some(name) = SoftMenu::Const.labels().get(idx) {
                    self.insert_entry_str(name);
                    self.mark_dirty();
                }
            }
        }
    }

    pub(crate) fn zoom(&mut self, factor: f64) {
        self.root_markers.clear();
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

    /// Paste clipboard text into the entry at the cursor, dropping
    /// control characters (the entry is a single line).
    pub(crate) fn paste_into_entry(&mut self, text: &str) {
        let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
        if !cleaned.is_empty() {
            self.insert_entry_str(&cleaned);
            self.mark_dirty();
        }
    }

    pub(crate) fn apply_keyboard(&mut self, ui: &mut egui::Ui) {
        // A text edit (CAS/path fields) owns the keyboard: do not
        // also mutate the calculator entry from the same keystrokes.
        if ui.ctx().wants_keyboard_input() {
            return;
        }
        // Ctrl+V arrives as a Paste event (generated by egui-winit).
        let pasted: Vec<String> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Paste(text) => Some(text.clone()),
                    _ => None,
                })
                .collect()
        });
        for text in pasted {
            self.paste_into_entry(&text);
        }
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
        // `^`, `{`, and `}` have no Key variant; they arrive as text
        // input.
        let text_pressed: Vec<char> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Text(t) if ["^", "{", "}"].contains(&t.as_str()) => {
                        Some(t.chars().next().unwrap())
                    }
                    _ => None,
                })
                .collect()
        });
        for ch in text_pressed {
            self.insert_entry_char(ch);
            self.mark_dirty();
        }
        for (key, shift) in pressed {
            // Letter keys type into the entry: uppercase in alpha
            // mode or when Shift is held, lowercase otherwise (so
            // `x` works for functions).
            if let Some(ch) = key_letter(key) {
                self.insert_entry_char(if self.alpha != AlphaMode::Off || shift {
                    ch
                } else {
                    ch.to_ascii_lowercase()
                });
                if self.alpha == AlphaMode::OneShot {
                    self.alpha = AlphaMode::Off;
                }
                self.mark_dirty();
                continue;
            }
            if matches!(key, egui::Key::OpenBracket) {
                self.apply_key(KeyAction::LBracket);
                continue;
            }
            if matches!(key, egui::Key::CloseBracket) {
                self.apply_key(KeyAction::RBracket);
                continue;
            }
            match (key, shift) {
                // Shifted number keys act as math symbols (numpad
                // style): Shift+8 = *, Shift+7 = /, Shift+9 = (,
                // Shift+0 = ), Shift+6 = ^.
                (egui::Key::Num8, true) => self.apply_key(KeyAction::Op(BinOp::Mul)),
                (egui::Key::Num7, true) => self.apply_key(KeyAction::Op(BinOp::Div)),
                (egui::Key::Num9, true) => self.apply_key(KeyAction::LParen),
                (egui::Key::Num0, true) => self.apply_key(KeyAction::RParen),
                // Shift+6 (`^`) arrives as Event::Text above; do not
                // also handle it here or it is typed twice.
                (egui::Key::Num6, true) => {}
                (egui::Key::Num1, true) => {
                    self.insert_entry_char('!');
                    self.mark_dirty();
                }
                (egui::Key::Num2, true) => {
                    self.insert_entry_char('@');
                    self.mark_dirty();
                }
                (egui::Key::Num3, true) => {
                    self.insert_entry_char('#');
                    self.mark_dirty();
                }
                (egui::Key::Num4, true) => {
                    self.insert_entry_char('$');
                    self.mark_dirty();
                }
                (egui::Key::Num5, true) => {
                    self.insert_entry_char('%');
                    self.mark_dirty();
                }
                (egui::Key::Num0, _) => self.apply_key(KeyAction::Digit('0')),
                (egui::Key::Num1, _) => self.apply_key(KeyAction::Digit('1')),
                (egui::Key::Num2, _) => self.apply_key(KeyAction::Digit('2')),
                (egui::Key::Num3, _) => self.apply_key(KeyAction::Digit('3')),
                (egui::Key::Num4, _) => self.apply_key(KeyAction::Digit('4')),
                (egui::Key::Num5, _) => self.apply_key(KeyAction::Digit('5')),
                (egui::Key::Num6, _) => self.apply_key(KeyAction::Digit('6')),
                (egui::Key::Num7, _) => self.apply_key(KeyAction::Digit('7')),
                (egui::Key::Num8, _) => self.apply_key(KeyAction::Digit('8')),
                (egui::Key::Num9, _) => self.apply_key(KeyAction::Digit('9')),
                (egui::Key::Period, _) => self.apply_key(KeyAction::Dot),
                (egui::Key::Enter, _) => {
                    // Keypad Enter: reset alpha, duplicate on empty
                    // entry, otherwise flush.
                    self.apply_key(KeyAction::Enter);
                }
                (egui::Key::Backspace, _) => {
                    self.apply_key(KeyAction::Del);
                }
                (egui::Key::Delete, _) => {
                    if self.entry.is_empty() {
                        self.apply_key(KeyAction::Drop);
                    } else {
                        self.delete_char_at_cursor();
                        self.mark_dirty();
                    }
                }
                (egui::Key::Escape, _) => {
                    self.entry.clear();
                    self.entry_cursor = 0;
                    self.mark_dirty();
                }
                (egui::Key::Plus, _) => self.apply_key(KeyAction::Op(BinOp::Add)),
                (egui::Key::Minus, _) => self.apply_key(KeyAction::Op(BinOp::Sub)),
                (egui::Key::Slash, _) => self.apply_key(KeyAction::Op(BinOp::Div)),
                (egui::Key::Space, _) => self.apply_key(KeyAction::Space),
                (egui::Key::Equals, _) => self.apply_key(KeyAction::Equals),
                (egui::Key::Colon, _) => self.apply_key(KeyAction::Colon),
                (egui::Key::Quote, true) => self.apply_key(KeyAction::DoubleQuote),
                (egui::Key::Quote, false) => self.apply_key(KeyAction::Quote),
                (egui::Key::Comma, _) => {
                    self.insert_entry_char(',');
                    self.mark_dirty();
                }
                (egui::Key::ArrowLeft, _) => {
                    if self.entry.is_empty() {
                        self.apply_key(KeyAction::Cursor(crate::keypad::CursorDir::Left))
                    } else {
                        self.entry_cursor_left();
                    }
                }
                (egui::Key::ArrowRight, _) => {
                    if self.entry.is_empty() {
                        self.apply_key(KeyAction::Cursor(crate::keypad::CursorDir::Right))
                    } else {
                        self.entry_cursor_right();
                    }
                }
                (egui::Key::ArrowUp, _) => {
                    if self.entry.is_empty() {
                        self.apply_key(KeyAction::Cursor(crate::keypad::CursorDir::Up))
                    } else {
                        self.entry_cursor_to_start();
                    }
                }
                (egui::Key::ArrowDown, _) => {
                    if self.entry.is_empty() {
                        self.apply_key(KeyAction::Cursor(crate::keypad::CursorDir::Down))
                    } else {
                        self.entry_cursor_to_end();
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn cas_op(&mut self, idx: usize) {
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
            _ => {
                self.cas_result_expr = None;
                self.cas_result = "Error: unknown CAS operation".to_string();
                self.status = self.cas_result.clone();
                return;
            }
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
    fn enter_on_units_tab_converts_instead_of_duplicating() {
        let mut app = CalcApp {
            tab: Tab::Units,
            units_amount: "400".to_string(),
            units_from: "cm".to_string(),
            units_to: "ft".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::Enter);
        assert!(
            app.units_result.starts_with("400 cm = "),
            "{}",
            app.units_result
        );
        assert!(!app.units_result.contains('/'), "{}", app.units_result);
        assert!(app.calc.stack.is_empty());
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
    fn equations_key_selects_equations_tab() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Equations);
        assert_eq!(app.tab, Tab::Equations);
    }

    #[test]
    fn unit_key_selects_units_tab() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Units);
        assert_eq!(app.tab, Tab::Units);
    }

    #[test]
    fn modes_key_selects_modes_tab() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Modes);
        assert_eq!(app.tab, Tab::Modes);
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
        assert_eq!(app.soft_menu, SoftMenu::Const);
        app.apply_key(KeyAction::NextMenu);
        assert_eq!(app.soft_menu, SoftMenu::Calc);
    }

    #[test]
    fn const_soft_menu_inserts_constant_names() {
        let mut app = CalcApp {
            soft_menu: SoftMenu::Const,
            ..Default::default()
        };
        app.apply_soft(2); // c
        assert_eq!(app.entry, "c");
        app.apply_soft(6); // kB
        assert_eq!(app.entry, "ckB");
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
    fn sto_then_rcl_round_trip() {
        let mut app = CalcApp {
            entry: "42".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::Enter);
        assert_eq!(app.calc.stack_snapshot().len(), 1);
        // STO takes the variable name from the entry line.
        app.entry = "myvar".to_string();
        app.apply_key(KeyAction::Store);
        assert_eq!(app.status, "Stored");
        assert_eq!(app.entry, "");
        // HP-48 STO leaves the stack unchanged.
        assert_eq!(app.calc.stack_snapshot().len(), 1);
        app.apply_key(KeyAction::Drop);
        assert!(app.calc.stack_snapshot().is_empty());
        app.entry = "myvar".to_string();
        app.apply_key(KeyAction::Recall);
        assert_eq!(app.entry, "");
        assert_eq!(app.calc.stack_snapshot().len(), 1);
        assert_eq!(app.status, "42");
    }

    #[test]
    fn double_quote_key_inserts_double_quote() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::DoubleQuote);
        assert_eq!(app.entry, "\"");
        app.apply_key(KeyAction::Quote);
        assert_eq!(app.entry, "\"'");
    }

    #[test]
    fn bracket_and_brace_keys_insert_characters() {
        let mut app = CalcApp::default();
        for (action, ch) in [
            (KeyAction::LBracket, '['),
            (KeyAction::RBracket, ']'),
            (KeyAction::LBrace, '{'),
            (KeyAction::RBrace, '}'),
        ] {
            app.apply_key(action);
            assert!(app.entry.ends_with(ch), "entry was {:?}", app.entry);
        }
        assert_eq!(app.entry, "[]{}");
    }

    #[test]
    fn paste_into_entry_inserts_at_cursor_and_strips_controls() {
        let mut app = CalcApp {
            entry: "12".to_string(),
            entry_cursor: 1,
            ..Default::default()
        };
        app.paste_into_entry("3+4\n");
        assert_eq!(app.entry, "13+42");
        assert_eq!(app.entry_cursor, 4);
    }

    #[test]
    fn op_appends_after_matrix_literal_instead_of_flushing() {
        let mut app = CalcApp {
            entry: "[[1, 2], [3, 4]]".to_string(),
            entry_cursor: 16,
            ..Default::default()
        };
        app.apply_key(KeyAction::Op(BinOp::Mul));
        assert_eq!(app.entry, "[[1, 2], [3, 4]]*");
        assert!(app.calc.stack_snapshot().is_empty());
    }

    #[test]
    fn zoom_halves_and_doubles_span_about_centre() {
        let mut app = CalcApp::default();
        app.zoom(0.5);
        assert_eq!(
            (
                app.viewport.xmin,
                app.viewport.xmax,
                app.viewport.ymin,
                app.viewport.ymax
            ),
            (-5.0, 5.0, -5.0, 5.0)
        );
        app.zoom(2.0);
        assert_eq!(
            (
                app.viewport.xmin,
                app.viewport.xmax,
                app.viewport.ymin,
                app.viewport.ymax
            ),
            (-10.0, 10.0, -10.0, 10.0)
        );
        app.zoom(1.0);
        assert_eq!(app.viewport, Viewport::default());
    }

    #[test]
    fn zoom_preserves_nonzero_centre() {
        let mut app = CalcApp {
            viewport: Viewport {
                xmin: 2.0,
                xmax: 6.0,
                ymin: -4.0,
                ymax: 0.0,
            },
            ..Default::default()
        };
        app.zoom(0.5);
        assert_eq!(
            (
                app.viewport.xmin,
                app.viewport.xmax,
                app.viewport.ymin,
                app.viewport.ymax
            ),
            (3.0, 5.0, -3.0, -1.0)
        );
    }

    #[test]
    fn zoom_clears_root_markers() {
        let mut app = CalcApp {
            root_markers: vec![(0, 1.5), (1, -2.5)],
            ..Default::default()
        };
        app.zoom(0.5);
        assert!(app.root_markers.is_empty());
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

    // --- Regression tests for the Important/Minor review findings ---

    #[test]
    fn neg_wraps_nontrivial_entry_in_parens() {
        let mut app = CalcApp {
            entry: "2+3".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::Neg);
        assert_eq!(app.entry, "-(2+3)");
        app.apply_key(KeyAction::Enter);
        assert_eq!(app.calc.stack.last().unwrap().to_string(), "-5");
    }

    #[test]
    fn neg_empty_entry_negates_stack_value() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Digit('5'));
        app.apply_key(KeyAction::Enter);
        app.apply_key(KeyAction::Neg);
        assert_eq!(app.calc.stack.len(), 1);
        assert_eq!(app.calc.stack[0].to_string(), "-5");
    }

    #[test]
    fn neg_empty_entry_preserves_stack_on_failure() {
        let mut app = CalcApp::default();
        app.calc.enter(Value::Text("hi".to_string()));
        app.apply_key(KeyAction::Neg);
        assert_eq!(app.calc.stack.len(), 1);
        assert_eq!(app.calc.stack[0].to_string(), "\"hi\"");
    }

    #[test]
    fn clear_and_clear_entry_clear_shift_and_alpha() {
        let mut app = CalcApp {
            entry: "1".to_string(),
            shift: ShiftMode::F,
            alpha: AlphaMode::Locked,
            ..Default::default()
        };
        app.apply_key(KeyAction::Clear);
        assert_eq!(app.shift, ShiftMode::None);
        assert_eq!(app.alpha, AlphaMode::Off);

        let mut app = CalcApp {
            entry: "1".to_string(),
            shift: ShiftMode::G,
            alpha: AlphaMode::OneShot,
            ..Default::default()
        };
        app.apply_key(KeyAction::ClearEntry);
        assert_eq!(app.shift, ShiftMode::None);
        assert_eq!(app.alpha, AlphaMode::Off);
    }

    #[test]
    fn cas_op_out_of_range_reports_error_not_panic() {
        let mut app = CalcApp {
            cas_input: "x".to_string(),
            ..Default::default()
        };
        app.cas_op(99);
        assert!(
            app.cas_result.starts_with("Error"),
            "got {:?}",
            app.cas_result
        );
        assert!(app.cas_result_expr.is_none());
    }

    #[test]
    fn apply_soft_trig_and_pfact_mark_dirty() {
        let mut app = CalcApp {
            soft_menu: SoftMenu::Trig,
            ..Default::default()
        };
        app.apply_soft(0);
        assert!(app.dirty, "Trig soft key must mark dirty");
        assert_eq!(app.entry, "sinh(");

        let mut app = CalcApp {
            soft_menu: SoftMenu::Calc,
            ..Default::default()
        };
        app.apply_soft(4);
        assert!(app.dirty, "pfact soft key must mark dirty");
        assert_eq!(app.entry, "pfact(");
    }

    #[test]
    fn apply_soft_trig_reciprocal_inverse() {
        for (idx, expected) in [
            (6, "sec("),
            (7, "csc("),
            (8, "cot("),
            (9, "arcsec("),
            (10, "arccsc("),
            (11, "arccot("),
        ] {
            let mut app = CalcApp {
                soft_menu: SoftMenu::Trig,
                ..Default::default()
            };
            app.apply_soft(idx);
            assert_eq!(app.entry, expected, "idx {idx}");
            assert!(app.dirty);
        }
    }

    #[test]
    fn power_is_read_only_and_does_not_mark_dirty() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Power);
        assert!(!app.dirty);
    }

    #[test]
    fn append_dot_uses_current_segment_only() {
        // Cursor at the end: the segment before the cursor decides.
        assert!(!segment_before_cursor_has_dot("1.5+2", 5));
        assert!(segment_before_cursor_has_dot("1.5+2.5", 7));
        assert!(segment_before_cursor_has_dot("1.5", 3));
        let mut app = CalcApp {
            entry: "1.5+2".to_string(),
            entry_cursor: 5,
            ..Default::default()
        };
        app.apply_key(KeyAction::Dot);
        assert_eq!(app.entry, "1.5+2.");
        assert_eq!(app.entry_cursor, 6);
        let mut app = CalcApp {
            entry: "1.5+2.5".to_string(),
            entry_cursor: 7,
            ..Default::default()
        };
        app.apply_key(KeyAction::Dot);
        assert_eq!(app.entry, "1.5+2.5");
        assert_eq!(app.entry_cursor, 7);
    }

    #[test]
    fn op_appends_when_entry_has_letter() {
        // Pinned behaviour: an operator continues an expression that
        // contains a letter instead of flushing it.
        let mut app = CalcApp {
            entry: "x^2".to_string(),
            entry_cursor: 3,
            ..Default::default()
        };
        app.apply_key(KeyAction::Op(BinOp::Add));
        assert_eq!(app.entry, "x^2+");
        assert!(app.calc.stack.is_empty());

        let mut app = CalcApp {
            entry: "sin(x)".to_string(),
            entry_cursor: 6,
            ..Default::default()
        };
        app.apply_key(KeyAction::Op(BinOp::Sub));
        assert_eq!(app.entry, "sin(x)-");
        assert!(app.calc.stack.is_empty());
    }

    #[test]
    fn define_dispatch_checks_colon_first() {
        assert_eq!(define_dispatch("p: 1 = 2"), Some(DefineKind::Prog));
        assert_eq!(define_dispatch("add2: 1 2 +"), Some(DefineKind::Prog));
        assert_eq!(define_dispatch("f(x) = x ^ 2"), Some(DefineKind::Fn));
        assert_eq!(define_dispatch("42"), None);
    }

    #[test]
    fn soft_menu_key_graph_switches_to_graph_tab() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::SoftMenu(SoftMenu::Graph));
        assert_eq!(app.tab, Tab::Graph);
    }

    #[test]
    fn next_menu_to_cas_switches_tab() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::NextMenu); // -> Trig
        assert_eq!(app.tab, Tab::Graph);
        app.apply_key(KeyAction::NextMenu); // -> Cas
        assert_eq!(app.tab, Tab::Cas);
    }

    #[test]
    fn graph_plot_rejects_non_x_and_distinguishes_duplicate() {
        let mut app = CalcApp {
            entry: "2+3".to_string(),
            soft_menu: SoftMenu::Graph,
            ..Default::default()
        };
        app.apply_soft(0);
        assert!(app.plots.is_empty());
        assert!(app.status.contains('x'), "status was {:?}", app.status);

        let mut app = CalcApp {
            entry: "x^2".to_string(),
            soft_menu: SoftMenu::Graph,
            ..Default::default()
        };
        app.apply_soft(0);
        assert_eq!(app.plots.len(), 1);
        assert!(app.dirty, "Graph Plot must mark dirty");
        app.apply_soft(0);
        assert_eq!(app.plots.len(), 1);
        assert!(
            app.status.to_lowercase().contains("already")
                || app.status.to_lowercase().contains("duplicate"),
            "duplicate status was {:?}",
            app.status
        );
    }

    #[test]
    fn graph_roots_uses_balance_parens() {
        let mut app = CalcApp {
            entry: "(x - 1".to_string(),
            soft_menu: SoftMenu::Graph,
            ..Default::default()
        };
        app.apply_soft(1);
        assert!(app.status.contains("Roots:"), "status was {:?}", app.status);
    }

    #[test]
    fn graph_roots_computes_markers_for_plots_with_empty_entry() {
        let mut app = CalcApp {
            plots: vec![PlotEntry {
                kind: PlotKind::Function,
                label: "x^2 - 1".to_string(),
                expr: "x^2 - 1".to_string(),
            }],
            soft_menu: SoftMenu::Graph,
            ..Default::default()
        };
        app.apply_soft(1);
        assert_eq!(app.root_markers.len(), 2);
        assert!((app.root_markers[0].1 - (-1.0)).abs() < 1e-6);
        assert!((app.root_markers[1].1 - 1.0).abs() < 1e-6);
        assert!(app.status.contains("Roots:"), "status was {:?}", app.status);
        assert_eq!(app.tab, Tab::Graph);
    }

    #[test]
    fn split_plot_prefix_recognizes_all_kinds() {
        assert_eq!(
            split_plot_prefix("parametric: cos(t), sin(t)"),
            Some((PlotKind::Parametric, "cos(t), sin(t)".to_string()))
        );
        assert_eq!(
            split_plot_prefix("polar: 1 + t"),
            Some((PlotKind::Polar, "1 + t".to_string()))
        );
        assert_eq!(
            split_plot_prefix("implicit: x ^ 2 + y ^ 2 - 1"),
            Some((PlotKind::Implicit, "x ^ 2 + y ^ 2 - 1".to_string()))
        );
        assert_eq!(
            split_plot_prefix("sequence: n ^ 2"),
            Some((PlotKind::Sequence, "n ^ 2".to_string()))
        );
        assert_eq!(
            split_plot_prefix("function: x ^ 2"),
            Some((PlotKind::Function, "x ^ 2".to_string()))
        );
        assert_eq!(split_plot_prefix("x ^ 2"), None);
        assert_eq!(split_plot_prefix("foo: x"), None);
        assert_eq!(split_plot_prefix("polar:"), None);
        assert_eq!(split_plot_prefix("polar:   "), None);
    }

    #[test]
    fn plot_soft_key_adds_parametric_polar_implicit_sequence() {
        for (entry, kind) in [
            ("parametric: cos(t), sin(t)", PlotKind::Parametric),
            ("polar: 1", PlotKind::Polar),
            ("implicit: x ^ 2 + y ^ 2 - 1", PlotKind::Implicit),
            ("sequence: n ^ 2", PlotKind::Sequence),
        ] {
            let mut app = CalcApp {
                entry: entry.to_string(),
                soft_menu: SoftMenu::Graph,
                ..Default::default()
            };
            app.apply_soft(0);
            assert_eq!(
                app.plots.len(),
                1,
                "entry {entry:?} status {:?}",
                app.status
            );
            assert_eq!(app.plots[0].kind, kind);
            assert_eq!(app.tab, Tab::Graph);
            // Duplicate is rejected.
            app.apply_soft(0);
            assert_eq!(app.plots.len(), 1, "duplicate {entry:?} must be rejected");
        }
    }

    #[test]
    fn plot_soft_key_rejects_bad_definitions() {
        for entry in [
            "parametric: cos(t)",    // only one expression
            "parametric: cos(t), 1", // second lacks t
            "polar: 1",              // no t (polar: 1 is valid? see below)
            "implicit: x ^ 2 - 1",   // no y
            "sequence: 2 ^ n + 1",   // valid? contains n
            "sequence: 5",           // no n
        ] {
            let mut app = CalcApp {
                entry: entry.to_string(),
                soft_menu: SoftMenu::Graph,
                ..Default::default()
            };
            app.apply_soft(0);
            // Only the two valid ones plot; the rest must not.
            let should_plot = matches!(entry, "polar: 1" | "sequence: 2 ^ n + 1");
            assert_eq!(
                app.plots.len(),
                usize::from(should_plot),
                "entry {entry:?} status {:?}",
                app.status
            );
        }
    }

    #[test]
    fn enter_with_plot_prefix_plots_instead_of_evaluating() {
        let mut app = CalcApp {
            entry: "polar: 1".to_string(),
            ..Default::default()
        };
        app.apply_key(KeyAction::Enter);
        assert_eq!(app.plots.len(), 1);
        assert_eq!(app.plots[0].kind, PlotKind::Polar);
        assert!(app.calc.stack.is_empty());
    }

    #[test]
    fn roots_skip_non_function_plots() {
        let mut app = CalcApp {
            plots: vec![
                PlotEntry {
                    kind: PlotKind::Parametric,
                    label: "parametric: cos(t), sin(t)".to_string(),
                    expr: "cos(t), sin(t)".to_string(),
                },
                PlotEntry {
                    kind: PlotKind::Function,
                    label: "x^2 - 1".to_string(),
                    expr: "x^2 - 1".to_string(),
                },
            ],
            soft_menu: SoftMenu::Graph,
            ..Default::default()
        };
        app.apply_soft(1);
        assert_eq!(app.root_markers.len(), 2);
        assert!(app.status.contains("Roots:"), "status was {:?}", app.status);
    }

    #[test]
    fn balance_parens_closes_unbalanced() {
        assert_eq!(balance_parens("sin(x"), "sin(x)");
        assert_eq!(balance_parens("((x+1"), "((x+1))");
        assert_eq!(balance_parens("x+1"), "x+1");
        assert_eq!(balance_parens("sin(x))"), "sin(x))");
    }

    // --- Entry-cursor editing ---

    #[test]
    fn typing_after_left_inserts_at_cursor() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Digit('1'));
        app.apply_key(KeyAction::Digit('2'));
        assert_eq!(app.entry, "12");
        assert_eq!(app.entry_cursor, 2);
        app.entry_cursor_left();
        assert_eq!(app.entry_cursor, 1);
        app.apply_key(KeyAction::Digit('3'));
        assert_eq!(app.entry, "132");
        assert_eq!(app.entry_cursor, 2, "cursor must sit after the inserted 3");
    }

    #[test]
    fn entry_cursor_left_at_start_and_right_at_end_are_noops() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Digit('1'));
        app.apply_key(KeyAction::Digit('2'));
        app.entry_cursor_left();
        app.entry_cursor_left();
        app.entry_cursor_left();
        assert_eq!(app.entry_cursor, 0);
        assert_eq!(app.entry, "12");
        app.entry_cursor_right();
        app.entry_cursor_right();
        app.entry_cursor_right();
        app.entry_cursor_right();
        assert_eq!(app.entry_cursor, 2);
        assert_eq!(app.entry, "12");
    }

    #[test]
    fn backspace_with_cursor_in_middle_deletes_char_before_cursor() {
        let mut app = CalcApp::default();
        for d in ['1', '2', '3'] {
            app.apply_key(KeyAction::Digit(d));
        }
        app.entry_cursor_left();
        assert_eq!(app.entry_cursor, 2);
        app.apply_key(KeyAction::Del);
        assert_eq!(app.entry, "13");
        assert_eq!(app.entry_cursor, 1);
    }

    #[test]
    fn backspace_at_cursor_start_does_nothing_and_keeps_stack() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Digit('5'));
        app.apply_key(KeyAction::Enter);
        assert_eq!(app.calc.stack.len(), 1);
        app.apply_key(KeyAction::Digit('1'));
        app.apply_key(KeyAction::Digit('2'));
        app.entry_cursor_to_start();
        app.apply_key(KeyAction::Del);
        assert_eq!(app.entry, "12");
        assert_eq!(app.entry_cursor, 0);
        assert_eq!(
            app.calc.stack.len(),
            1,
            "Del at cursor 0 with a non-empty entry must not drop level 1"
        );
    }

    #[test]
    fn del_with_empty_entry_still_drops_stack() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Digit('5'));
        app.apply_key(KeyAction::Enter);
        app.apply_key(KeyAction::Del);
        assert!(app.calc.stack.is_empty());
    }

    #[test]
    fn delete_with_cursor_in_middle_deletes_char_at_cursor() {
        let mut app = CalcApp::default();
        for d in ['1', '2', '3'] {
            app.apply_key(KeyAction::Digit(d));
        }
        app.entry_cursor_left();
        assert_eq!(app.entry_cursor, 2);
        app.delete_char_at_cursor();
        assert_eq!(app.entry, "12");
        assert_eq!(app.entry_cursor, 2, "forward delete leaves cursor in place");
        // Forward delete at the end is a no-op.
        app.delete_char_at_cursor();
        assert_eq!(app.entry, "12");
        assert_eq!(app.entry_cursor, 2);
    }

    #[test]
    fn up_and_down_move_entry_cursor_to_start_and_end() {
        let mut app = CalcApp::default();
        for d in ['1', '2', '3'] {
            app.apply_key(KeyAction::Digit(d));
        }
        app.entry_cursor_to_start();
        assert_eq!(app.entry_cursor, 0);
        app.entry_cursor_to_end();
        assert_eq!(app.entry_cursor, 3);
        app.entry_cursor_left();
        assert_eq!(app.entry_cursor, 2);
        app.entry_cursor_to_start();
        app.entry_cursor_right();
        assert_eq!(app.entry_cursor, 1);
    }

    #[test]
    fn insert_entry_str_inserts_at_cursor() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Digit('1'));
        app.apply_key(KeyAction::Digit('2'));
        app.entry_cursor_left();
        app.apply_key(KeyAction::Sin);
        assert_eq!(app.entry, "1sin(2");
        assert_eq!(app.entry_cursor, 1 + "sin(".len());
    }

    #[test]
    fn dot_inserts_at_cursor_and_respects_segment() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Digit('1'));
        app.apply_key(KeyAction::Digit('2'));
        app.entry_cursor_left();
        app.apply_key(KeyAction::Dot);
        assert_eq!(app.entry, "1.2");
        assert_eq!(app.entry_cursor, 2);
        // A second dot in the same segment is ignored.
        app.apply_key(KeyAction::Dot);
        assert_eq!(app.entry, "1.2");
        assert_eq!(app.entry_cursor, 2);
    }

    #[test]
    fn clear_entry_and_clear_reset_entry_cursor() {
        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Digit('1'));
        app.apply_key(KeyAction::Digit('2'));
        app.apply_key(KeyAction::ClearEntry);
        assert_eq!(app.entry, "");
        assert_eq!(app.entry_cursor, 0);

        let mut app = CalcApp::default();
        app.apply_key(KeyAction::Digit('1'));
        app.apply_key(KeyAction::Digit('2'));
        app.apply_key(KeyAction::Clear);
        assert_eq!(app.entry, "");
        assert_eq!(app.entry_cursor, 0);
    }

    #[test]
    fn entry_cursor_helpers_clamp_to_char_boundaries() {
        // Directly-assigned entries have cursor 0 by default; helpers
        // must never panic or land mid-character.
        let mut app = CalcApp {
            entry: "aé1".to_string(),
            ..Default::default()
        };
        app.entry_cursor_to_end();
        assert_eq!(app.entry_cursor, "aé1".len());
        app.entry_cursor_left();
        assert_eq!(app.entry_cursor, "aé".len());
        app.entry_cursor_left();
        assert_eq!(app.entry_cursor, 1);
        app.entry_cursor_left();
        assert_eq!(app.entry_cursor, 0);
        app.entry_cursor_left();
        assert_eq!(app.entry_cursor, 0);
        app.insert_entry_char('X');
        assert_eq!(app.entry, "Xaé1");
        assert_eq!(app.entry_cursor, 1);
    }
}
