//! Keypad definitions in the HP-48SX arrangement.
//!
//! Ten rows of dark keys. The first column holds the shift keys
//! (`'`, `alpha`, `f`, `g`); the rest are the numeric/function grid.
//! Each key carries a primary legend (white, bottom) plus optional
//! left-shift (`f`, purple, upper left) and right-shift (`g`, green,
//! upper right) legends, exactly as printed on the real calculator.
//! Hyperbolic functions are the `g` functions of `SIN`/`COS`/`TAN`,
//! and inverse trig are their `f` functions.

use calc_core::expr::BinOp;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorDir {
    Left,
    Right,
    Up,
    Down,
}

/// One physical key action.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    Digit(char),
    Dot,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Equals,
    Colon,
    Op(BinOp),
    Enter,
    Del,
    Drop,
    Dup,
    Clear,
    ClearEntry,
    Neg,
    Sqrt,
    CubeRoot,
    X2,
    X3,
    Yx,
    Recip,
    Pow10,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Asinh,
    Acosh,
    Atanh,
    Pi,
    E,
    Ln,
    Exp,
    Abs,
    ShiftF,
    ShiftG,
    Alpha,
    Quote,
    Eex,
    Eval,
    Space,
    Log,
    Cursor(CursorDir),
    DefineFn,
    DefineProg,
    RunProg,
    Store,
    Recall,
    VarX,
    Power,
    SaveKey,
    LoadKey,
    SoftMenu(SoftMenu),
    SwapKey,
    HistoryKey,
    Modes,
    NextMenu,
    Define,
    /// Placeholder for a blanked-out key slot (temporarily unused).
    AppNoop(&'static str),
}

/// Which shift, if any, is armed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShiftMode {
    #[default]
    None,
    F,
    G,
}

/// Soft-menu pages (the six keys above the keypad).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SoftMenu {
    #[default]
    Calc,
    Trig,
    Cas,
    Graph,
    Programs,
    Const,
}

impl SoftMenu {
    /// The next soft-menu page, wrapping from Const back to Calc.
    pub fn next(self) -> SoftMenu {
        match self {
            SoftMenu::Calc => SoftMenu::Trig,
            SoftMenu::Trig => SoftMenu::Cas,
            SoftMenu::Cas => SoftMenu::Graph,
            SoftMenu::Graph => SoftMenu::Programs,
            SoftMenu::Programs => SoftMenu::Const,
            SoftMenu::Const => SoftMenu::Calc,
        }
    }

    pub fn labels(self) -> &'static [&'static str] {
        match self {
            SoftMenu::Calc => &["ALPHA", "STO", "RCL", "DEFINE", "pfact"],
            SoftMenu::Trig => &[
                "sinh", "cosh", "tanh", "sinh-1", "cosh-1", "tanh-1", "sec", "csc", "cot", "sec-1",
                "csc-1", "cot-1",
            ],
            SoftMenu::Cas => &["d/dx", "int", "simplify", "expand", "factor"],
            SoftMenu::Graph => &["Plot", "Roots", "Zoom+", "Zoom-", "Reset"],
            SoftMenu::Programs => &["Define", "Run", "Save", "Load", "Autosave"],
            SoftMenu::Const => &[
                "pi", "e", "c", "h", "hbar", "G", "kB", "qe", "NA", "eps0", "mu0", "me",
            ],
        }
    }
}

/// A keypad button: primary legend plus optional f/g shifted legends.
#[derive(Debug, Clone)]
pub struct Key {
    pub label: &'static str,
    pub f: Option<(&'static str, KeyAction)>,
    pub g: Option<(&'static str, KeyAction)>,
    /// Alpha-mode letter shown on the right of the key (HP-48 style).
    pub alpha: Option<char>,
    pub action: KeyAction,
    /// HP-style colour role.
    pub kind: KeyKind,
    /// Span two grid columns (the wide ENTER).
    pub wide: bool,
}

impl Key {
    /// Resolve the action for the current shift state. When a shift
    /// is armed but this key has no shifted legend, returns `None`
    /// (a no-op, as on the HP-48) rather than the primary action.
    pub fn resolve(&self, shift: ShiftMode) -> Option<KeyAction> {
        match shift {
            ShiftMode::F => self.f.as_ref().map(|f| f.1.clone()),
            ShiftMode::G => self.g.as_ref().map(|g| g.1.clone()),
            ShiftMode::None => Some(self.action.clone()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Normal,
    Dark,
    Red,
    /// The `f` shift key — purple, matching its legends.
    Purple,
    /// The `g` shift key — green, matching its legends.
    Green,
}

/// The keypad, HP-48SX arrangement (rows of six, ENTER wide).
/// Built once and shared: the layout is static, so rebuilding it
/// every frame was pure allocation churn.
pub fn keypad() -> &'static Vec<Vec<Key>> {
    static KEYPAD: OnceLock<Vec<Vec<Key>>> = OnceLock::new();
    KEYPAD.get_or_init(build_keypad)
}

fn build_keypad() -> Vec<Vec<Key>> {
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
            alpha: None,
            action,
            kind,
            wide: false,
        }
    }
    fn ka(label: &'static str, action: KeyAction, kind: KeyKind, alpha: char) -> Key {
        Key {
            label,
            f: None,
            g: None,
            alpha: Some(alpha),
            action,
            kind,
            wide: false,
        }
    }
    fn wide(label: &'static str, action: KeyAction, kind: KeyKind) -> Key {
        Key {
            label,
            f: None,
            g: None,
            alpha: None,
            action,
            kind,
            wide: true,
        }
    }
    let rows = vec![
        vec![
            k("GRAPH", SoftMenuAction::Graph.into(), Normal, None, None),
            k("CAS", SoftMenuAction::Cas.into(), Normal, None, None),
            k("HISTORY", HistoryKey, Normal, None, None),
            k("MODES", Modes, Normal, None, None),
            k("CONST", SoftMenuAction::Const.into(), Normal, None, None),
            k(">", Cursor(CursorDir::Right), Normal, None, None),
        ],
        vec![
            k("MTH", SoftMenuAction::Trig.into(), Normal, None, None),
            k("PRG", SoftMenuAction::Programs.into(), Normal, None, None),
            k("RCL", Recall, Normal, None, None),
            k("VAR", SoftMenuAction::Calc.into(), Normal, None, None),
            k("^", Cursor(CursorDir::Up), Normal, None, None),
            k("=", Equals, Normal, None, None),
        ],
        vec![
            k(
                "(",
                LParen,
                Normal,
                Some(("[", LBracket)),
                Some(("{", LBrace)),
            ),
            k(
                ")",
                RParen,
                Normal,
                Some(("]", RBracket)),
                Some(("}", RBrace)),
            ),
            k("DEF", Define, Normal, None, None),
            k("", AppNoop(""), Normal, None, None),
            ka("STO", Store, Normal, 'N'),
            ka("EVAL", Eval, Normal, 'B'),
        ],
        vec![
            k(
                "sin",
                Sin,
                Normal,
                Some(("sin-1", Asin)),
                Some(("sinh", Sinh)),
            ),
            k(
                "cos",
                Cos,
                Normal,
                Some(("cos-1", Acos)),
                Some(("cosh", Cosh)),
            ),
            k(
                "tan",
                Tan,
                Normal,
                Some(("tan-1", Atan)),
                Some(("tanh", Tanh)),
            ),
            k("1/x", Recip, Normal, None, None),
            k("y^x", Yx, Normal, Some(("10^x", Pow10)), None),
            k("EXP", Exp, Normal, None, None),
        ],
        vec![
            k("x^2", X2, Normal, None, None),
            k("x^3", X3, Normal, None, None),
            k("sqrt", Sqrt, Normal, None, None),
            k("cubrt", CubeRoot, Normal, None, None),
            k("LOG", Log, Normal, Some(("LN", Ln)), None),
            k("ABS", Abs, Normal, None, None),
        ],
        vec![
            k("EEX", Eex, Normal, None, None),
            k("e", E, Normal, Some(("e^x", Exp)), None),
            k("π", Pi, Normal, None, None),
            k("DUP", Dup, Normal, None, None),
            k("x", VarX, Normal, None, None),
            k("SWAP", SwapKey, Normal, None, None),
        ],
        vec![
            wide("ENTER", Enter, Dark),
            k("+/-", Neg, Normal, None, None),
            k("DEL", Del, Normal, None, None),
            k("CLEAR", Clear, Normal, Some(("C", ClearEntry)), None),
            k("DROP", Drop, Normal, None, None),
        ],
        vec![
            k("alpha", Alpha, Normal, None, None),
            ka("7", Digit('7'), Normal, 'G'),
            ka("8", Digit('8'), Normal, 'H'),
            ka("9", Digit('9'), Normal, 'I'),
            ka("/", Op(BinOp::Div), Normal, 'V'),
            ka("'", Quote, Normal, 'A'),
        ],
        vec![
            k("f", ShiftF, Purple, None, None),
            ka("4", Digit('4'), Normal, 'J'),
            ka("5", Digit('5'), Normal, 'K'),
            ka("6", Digit('6'), Normal, 'L'),
            ka("*", Op(BinOp::Mul), Normal, 'U'),
            k(":", Colon, Normal, None, None),
        ],
        vec![
            k("g", ShiftG, Green, None, None),
            ka("1", Digit('1'), Normal, 'M'),
            ka("2", Digit('2'), Normal, 'O'),
            ka("3", Digit('3'), Normal, 'P'),
            ka("-", Op(BinOp::Sub), Normal, 'W'),
            k("LOAD", LoadKey, Normal, None, None),
        ],
        vec![
            k("ON", Power, Red, None, None),
            ka("0", Digit('0'), Normal, 'Q'),
            ka(".", Dot, Normal, 'T'),
            ka("SPC", Space, Normal, 'S'),
            ka("+", Op(BinOp::Add), Normal, 'R'),
            k("SAVE", SaveKey, Normal, None, None),
        ],
    ];
    rows
}

/// Soft-menu selection, carried as a key action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoftMenuAction {
    Calc,
    Trig,
    Cas,
    Graph,
    Programs,
    Const,
}

impl From<SoftMenuAction> for KeyAction {
    fn from(a: SoftMenuAction) -> Self {
        match a {
            SoftMenuAction::Calc => KeyAction::SoftMenu(SoftMenu::Calc),
            SoftMenuAction::Trig => KeyAction::SoftMenu(SoftMenu::Trig),
            SoftMenuAction::Cas => KeyAction::SoftMenu(SoftMenu::Cas),
            SoftMenuAction::Graph => KeyAction::SoftMenu(SoftMenu::Graph),
            SoftMenuAction::Programs => KeyAction::SoftMenu(SoftMenu::Programs),
            SoftMenuAction::Const => KeyAction::SoftMenu(SoftMenu::Const),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trig_soft_menu_labels_include_reciprocal_trig() {
        assert_eq!(
            SoftMenu::Trig.labels(),
            &[
                "sinh", "cosh", "tanh", "sinh-1", "cosh-1", "tanh-1", "sec", "csc", "cot", "sec-1",
                "csc-1", "cot-1"
            ]
        );
    }

    #[test]
    fn keypad_is_built_once() {
        assert!(std::ptr::eq(keypad(), keypad()));
        assert_eq!(keypad().len(), 11);
        assert_eq!(keypad()[0].len(), 6);
    }
}
