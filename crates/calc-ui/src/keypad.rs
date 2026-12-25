//! Keypad definitions: HP-style keys with stacked f/g legends.
//!
//! Each key carries a primary legend (large, at the bottom) and
//! optional `f`/`g` shifted legends (smaller, above it) — the way
//! HP-48 keys are printed. Pressing `f` or `g` then a key performs
//! that key's shifted function.

use calc_core::expr::BinOp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorDir {
    Left,
    Right,
    Up,
    Down,
}

/// One physical key action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    Digit(char),
    Dot,
    Op(BinOp),
    Enter,
    Del,
    Clear,
    Neg,
    Sqrt,
    X2,
    X3,
    Yx,
    Recip,
    Pow10,
    Sin,
    Cos,
    Asin,
    Acos,
    Atan,
    Pi,
    E,
    Ln,
    Exp,
    Abs,
    ShiftF,
    ShiftG,
    Cursor(CursorDir),
    DefineFn,
    DefineProg,
    RunProg,
    Store,
    Recall,
}

/// Which shift, if any, is armed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShiftMode {
    #[default]
    None,
    F,
    G,
}

/// Soft-menu pages (the five keys above the keypad).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SoftMenu {
    #[default]
    Calc,
    Trig,
    Cas,
    Graph,
    Programs,
}

impl SoftMenu {
    pub fn labels(self) -> [&'static str; 5] {
        match self {
            SoftMenu::Calc => ["ALPHA", "STO", "RCL", "DEFINE", "PROG"],
            SoftMenu::Trig => ["sin", "cos", "tan", "x^2", "sqrt"],
            SoftMenu::Cas => ["d/dx", "int", "simplify", "expand", "factor"],
            SoftMenu::Graph => ["Plot", "Roots", "Zoom+", "Zoom-", "Reset"],
            SoftMenu::Programs => ["Define", "Run", "Save", "Load", "Autosave"],
        }
    }
}

/// A keypad button: primary legend plus optional f/g shifted legends.
#[derive(Debug, Clone)]
pub struct Key {
    pub label: &'static str,
    pub f: Option<(&'static str, KeyAction)>,
    pub g: Option<(&'static str, KeyAction)>,
    pub action: KeyAction,
    /// HP-style colour role.
    pub kind: KeyKind,
}

impl Key {
    /// Resolve the action for the current shift state.
    pub fn resolve(&self, shift: ShiftMode) -> KeyAction {
        match shift {
            ShiftMode::F => self
                .f
                .as_ref()
                .map(|f| f.1.clone())
                .unwrap_or_else(|| self.action.clone()),
            ShiftMode::G => self
                .g
                .as_ref()
                .map(|g| g.1.clone())
                .unwrap_or_else(|| self.action.clone()),
            ShiftMode::None => self.action.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Normal,
    Blue,
    Dark,
    Red,
}

/// The keypad grid, six columns, HP-48SX-like arrangement. Each key
/// lists (primary, f-shift, g-shift).
pub fn keypad() -> Vec<Key> {
    use KeyAction::*;
    use KeyKind::*;
    fn k(
        label: &'static str,
        action: KeyAction,
        kind: KeyKind,
        f: Option<(&'static str, KeyAction)>,
        g: Option<(&'static str, KeyAction)>,
    ) -> Key {
        Key {
            label,
            f,
            g,
            action,
            kind,
        }
    }
    vec![
        k("f", ShiftF, Blue, None, None),
        k("g", ShiftG, Blue, None, None),
        k("<", Cursor(CursorDir::Left), Normal, None, None),
        k(">", Cursor(CursorDir::Right), Normal, None, None),
        k("^", Cursor(CursorDir::Up), Normal, None, None),
        k("v", Cursor(CursorDir::Down), Normal, None, None),
        k("7", Digit('7'), Normal, Some(("sin-1", Asin)), None),
        k("8", Digit('8'), Normal, Some(("cos-1", Acos)), None),
        k("9", Digit('9'), Normal, Some(("tan-1", Atan)), None),
        k("/", Op(BinOp::Div), Normal, Some(("1/x", Recip)), None),
        k("DEL", Del, Normal, Some(("C", Clear)), None),
        k("RCL", Recall, Normal, Some(("STO", Store)), None),
        k("4", Digit('4'), Normal, Some(("ln", Ln)), None),
        k("5", Digit('5'), Normal, Some(("e^x", Exp)), None),
        k("6", Digit('6'), Normal, Some(("10^x", Pow10)), None),
        k("*", Op(BinOp::Mul), Normal, None, None),
        k("x^2", X2, Normal, Some(("1/x", Recip)), Some(("x^3", X3))),
        k("y^x", Yx, Normal, None, None),
        k("1", Digit('1'), Normal, Some(("pi", Pi)), None),
        k("2", Digit('2'), Normal, Some(("e", E)), None),
        k("3", Digit('3'), Normal, Some(("abs", Abs)), None),
        k("-", Op(BinOp::Sub), Normal, None, None),
        k("sin", Sin, Normal, Some(("sin-1", Asin)), None),
        k("cos", Cos, Normal, Some(("cos-1", Acos)), None),
        k("0", Digit('0'), Normal, None, None),
        k(".", Dot, Normal, None, None),
        k("+/-", Neg, Normal, None, None),
        k("+", Op(BinOp::Add), Normal, None, None),
        k("ON", Clear, Red, None, None),
        k("ENTER", Enter, Dark, None, None),
    ]
}
