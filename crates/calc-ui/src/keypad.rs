//! Keypad definitions: actions, HP-style key grid, and soft menus.

use calc_core::expr::BinOp;

/// One physical key action. Some variants are bound through soft
/// menus / future keypad rows rather than the current grid.
#[allow(dead_code)]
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
    Yx,
    Sin,
    Cos,
    Tan,
    Pi,
    E,
    Ln,
    Exp,
    Abs,
    Shift,
    Soft(usize),
    DefineFn,
    DefineProg,
    RunProg,
    Store,
    Recall,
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
            SoftMenu::Trig => ["sin", "cos", "tan", "x²", "√x"],
            SoftMenu::Cas => ["d/dx", "∫", "simplify", "expand", "factor"],
            SoftMenu::Graph => ["Plot", "Roots", "Zoom+", "Zoom-", "Reset"],
            SoftMenu::Programs => ["Define", "Run", "Save", "Load", "Autosave"],
        }
    }
}

/// A keypad button: label plus action.
#[derive(Debug, Clone)]
pub struct Key {
    pub label: &'static str,
    pub shifted_label: &'static str,
    pub action: KeyAction,
    /// HP-style colour role.
    pub kind: KeyKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Normal,
    Blue,
    Dark,
    Red,
}

/// The keypad grid, six columns, HP-48GX-like arrangement.
pub fn keypad() -> Vec<Key> {
    use KeyAction::*;
    use KeyKind::*;
    let k = |label: &'static str, action: KeyAction, kind: KeyKind| Key {
        label,
        shifted_label: label,
        action,
        kind,
    };
    vec![
        k("f", Shift, Blue),
        k("g", Shift, Blue),
        k("←", Del, Normal),
        k("→", Del, Normal),
        k("↑", Del, Normal),
        k("↓", Del, Normal),
        k("7", Digit('7'), Normal),
        k("8", Digit('8'), Normal),
        k("9", Digit('9'), Normal),
        k("÷", Op(BinOp::Div), Normal),
        k("DEL", Del, Normal),
        k("ENTER", Enter, Dark),
        k("4", Digit('4'), Normal),
        k("5", Digit('5'), Normal),
        k("6", Digit('6'), Normal),
        k("×", Op(BinOp::Mul), Normal),
        k("x²", X2, Normal),
        k("yˣ", Yx, Normal),
        k("1", Digit('1'), Normal),
        k("2", Digit('2'), Normal),
        k("3", Digit('3'), Normal),
        k("−", Op(BinOp::Sub), Normal),
        k("sin", Sin, Normal),
        k("cos", Cos, Normal),
        k("0", Digit('0'), Normal),
        k(".", Dot, Normal),
        k("+/-", Neg, Normal),
        k("+", Op(BinOp::Add), Normal),
        k("ON", Clear, Red),
        k("ENTER", Enter, Dark),
    ]
}
