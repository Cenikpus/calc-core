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
    Pi,
    E,
    Ln,
    Exp,
    Abs,
    ShiftF,
    ShiftG,
    Alpha,
    Eex,
    Space,
    Log,
    Cursor(CursorDir),
    DefineFn,
    DefineProg,
    RunProg,
    Store,
    Recall,
    SoftMenu(SoftMenu),
    SwapKey,
    HistoryKey,
    /// Application keys not yet wired (e.g. PRINT, LIBRARY).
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
            SoftMenu::Trig => ["sinh", "cosh", "tanh", "x^2", "sqrt"],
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
    /// Span two grid columns (the wide ENTER).
    pub wide: bool,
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
    Dark,
    Red,
    /// The `f` shift key (orange on the HP-48SX).
    Orange,
    /// The `g` shift key (green on the HP-48SX).
    Green,
}

/// The keypad, HP-48SX arrangement (rows of six, ENTER wide).
pub fn keypad() -> Vec<Vec<Key>> {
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
            wide: false,
        }
    }
    fn wide(label: &'static str, action: KeyAction, kind: KeyKind) -> Key {
        Key {
            label,
            f: None,
            g: None,
            action,
            kind,
            wide: true,
        }
    }
    vec![
        vec![
            k("PRINT", AppNoop("PRINT"), Normal, None, None),
            k("IO", AppNoop("IO"), Normal, None, None),
            k("MODES", AppNoop("MODES"), Normal, None, None),
            k("MEMORY", AppNoop("MEMORY"), Normal, None, None),
            k("LIBRARY", AppNoop("LIBRARY"), Normal, None, None),
            k("PREV", AppNoop("PREV"), Normal, None, None),
        ],
        vec![
            k("MTH", SoftMenuAction::Trig.into(), Normal, None, None),
            k("PRG", SoftMenuAction::Programs.into(), Normal, None, None),
            k("CST", SoftMenuAction::Cas.into(), Normal, None, None),
            k("VAR", SoftMenuAction::Calc.into(), Normal, None, None),
            k("^", Cursor(CursorDir::Up), Normal, None, None),
            k(">", Cursor(CursorDir::Right), Normal, None, None),
        ],
        vec![
            k("UP", AppNoop("UP"), Normal, None, None),
            k("HOME", AppNoop("HOME"), Normal, None, None),
            k("DEF", AppNoop("DEF"), Normal, None, None),
            k("RCL", Recall, Normal, None, None),
            k("GRAPH", SoftMenuAction::Graph.into(), Normal, None, None),
            k("SWAP", SwapKey, Normal, None, None),
        ],
        vec![
            k(
                "SIN",
                Sin,
                Normal,
                Some(("sin-1", Asin)),
                Some(("sinh", Sinh)),
            ),
            k(
                "COS",
                Cos,
                Normal,
                Some(("cos-1", Acos)),
                Some(("cosh", Cosh)),
            ),
            k(
                "TAN",
                Tan,
                Normal,
                Some(("tan-1", Atan)),
                Some(("tanh", Tanh)),
            ),
            k(
                "sqrt",
                Sqrt,
                Normal,
                Some(("x^3", X3)),
                Some(("x^(1/3)", CubeRoot)),
            ),
            k("y^x", Yx, Normal, Some(("x^2", X2)), None),
            k("1/x", Recip, Normal, Some(("e^x", Exp)), Some(("LN", Ln))),
        ],
        vec![
            wide("ENTER", Enter, Dark),
            k("+/-", Neg, Normal, None, None),
            k("EEX", Eex, Normal, None, None),
            k(
                "DEL",
                Del,
                Normal,
                Some(("C", ClearEntry)),
                Some(("CLEAR", Clear)),
            ),
            k("<", Cursor(CursorDir::Left), Normal, None, None),
            k("v", Cursor(CursorDir::Down), Normal, None, None),
        ],
        vec![
            k("alpha", Alpha, Normal, None, None),
            k("7", Digit('7'), Normal, None, None),
            k("8", Digit('8'), Normal, None, None),
            k("9", Digit('9'), Normal, None, None),
            k("/", Op(BinOp::Div), Normal, None, None),
            k("HIST", HistoryKey, Normal, None, None),
        ],
        vec![
            k("f", ShiftF, Orange, None, None),
            k("4", Digit('4'), Normal, Some(("ln", Ln)), None),
            k("5", Digit('5'), Normal, Some(("e^x", Exp)), None),
            k("6", Digit('6'), Normal, Some(("10^x", Pow10)), None),
            k("*", Op(BinOp::Mul), Normal, None, None),
            k("LOG", Log, Normal, None, None),
        ],
        vec![
            k("g", ShiftG, Green, None, None),
            k("1", Digit('1'), Normal, Some(("pi", Pi)), None),
            k("2", Digit('2'), Normal, Some(("e", E)), None),
            k("3", Digit('3'), Normal, Some(("abs", Abs)), None),
            k("-", Op(BinOp::Sub), Normal, None, None),
            k("pi", Pi, Normal, None, None),
        ],
        vec![
            k("ON", Clear, Red, None, None),
            k("0", Digit('0'), Normal, None, None),
            k(".", Dot, Normal, None, None),
            k("SPC", Space, Normal, None, None),
            k("+", Op(BinOp::Add), Normal, None, None),
            k("e", E, Normal, None, None),
        ],
    ]
}

/// Soft-menu selection, carried as a key action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoftMenuAction {
    Calc,
    Trig,
    Cas,
    Graph,
    Programs,
}

impl From<SoftMenuAction> for KeyAction {
    fn from(a: SoftMenuAction) -> Self {
        match a {
            SoftMenuAction::Calc => KeyAction::SoftMenu(SoftMenu::Calc),
            SoftMenuAction::Trig => KeyAction::SoftMenu(SoftMenu::Trig),
            SoftMenuAction::Cas => KeyAction::SoftMenu(SoftMenu::Cas),
            SoftMenuAction::Graph => KeyAction::SoftMenu(SoftMenu::Graph),
            SoftMenuAction::Programs => KeyAction::SoftMenu(SoftMenu::Programs),
        }
    }
}
