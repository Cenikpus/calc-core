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
    Real,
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
    DoubleQuote,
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
    Units,
    Equations,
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
    let mut rows = vec![
        vec![
            k("GRAPH", SoftMenuAction::Graph.into(), Normal, None, None),
            k("CAS", SoftMenuAction::Cas.into(), Normal, None, None),
            k("HISTORY", HistoryKey, Normal, None, None),
            k("MODES", Modes, Normal, None, None),
            k("CONST", SoftMenuAction::Const.into(), Normal, None, None),
            k("UNIT", Units, Normal, None, None),
        ],
        vec![
            k("MTH", SoftMenuAction::Trig.into(), Normal, None, None),
            k("PRG", SoftMenuAction::Programs.into(), Normal, None, None),
            k("VAR", SoftMenuAction::Calc.into(), Normal, None, None),
            ka("STO", Store, Normal, 'N'),
            k("RCL", Recall, Normal, None, None),
            k("EQNS", Equations, Normal, None, None),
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
            k("REAL", Real, Normal, None, None),
            k("EEX", Eex, Normal, None, None),
            ka("EVAL", Eval, Normal, 'B'),
        ],
        vec![
            k("sin", Sin, Normal, Some(("asin", Asin)), None),
            k("cos", Cos, Normal, Some(("acos", Acos)), None),
            k("tan", Tan, Normal, Some(("atan", Atan)), None),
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
            k("e^x", Exp, Normal, None, None),
            k("π", Pi, Normal, None, None),
            k("=", Equals, Normal, None, None),
            {
                let mut key = k("'", Quote, Normal, Some(("\"", DoubleQuote)), None);
                key.alpha = Some('A');
                key
            },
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
            k("DUP", Dup, Normal, None, None),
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
    // Alpha letters: assigned in alphabetical order starting at
    // row 3, skipping ENTER, alpha, f, g, and ON. The alphabet
    // runs out after 26 keys, so later keys have no alpha letter.
    for row in rows.iter_mut() {
        for key in row.iter_mut() {
            key.alpha = None;
        }
    }
    let mut next = b'A';
    for row in rows.iter_mut().skip(2) {
        for key in row.iter_mut() {
            if matches!(
                key.action,
                KeyAction::Enter
                    | KeyAction::Alpha
                    | KeyAction::ShiftF
                    | KeyAction::ShiftG
                    | KeyAction::Power
            ) {
                continue;
            }
            if next > b'Z' {
                break;
            }
            key.alpha = Some(next as char);
            next += 1;
        }
        if next > b'Z' {
            break;
        }
    }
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

    #[test]
    fn every_row_spans_six_columns() {
        // The wide ENTER occupies two columns, so its row has five
        // keys but still spans six.
        for (i, row) in keypad().iter().enumerate() {
            let span: usize = row.iter().map(|k| 1 + usize::from(k.wide)).sum();
            assert_eq!(span, 6, "row {i} spans {span} columns");
        }
        assert_eq!(
            keypad().iter().filter(|r| r.iter().any(|k| k.wide)).count(),
            1
        );
        assert_eq!(
            keypad().iter().flatten().filter(|k| k.wide).count(),
            1,
            "exactly one wide key"
        );
    }

    #[test]
    fn unique_singleton_keys_and_all_digits_once() {
        let all: Vec<&Key> = keypad().iter().flatten().collect();
        let count = |pred: &dyn Fn(&Key) -> bool| all.iter().filter(|k| pred(k)).count();
        assert_eq!(count(&|k| k.action == KeyAction::Enter), 1);
        assert_eq!(count(&|k| k.action == KeyAction::Power), 1);
        assert_eq!(count(&|k| k.action == KeyAction::ShiftF), 1);
        assert_eq!(count(&|k| k.action == KeyAction::ShiftG), 1);
        assert_eq!(count(&|k| k.action == KeyAction::Alpha), 1);
        assert_eq!(count(&|k| k.action == KeyAction::Units), 1);
        assert_eq!(count(&|k| k.action == KeyAction::Equations), 1);
        assert_eq!(count(&|k| matches!(k.action, KeyAction::AppNoop(_))), 0);
        for d in '0'..='9' {
            assert_eq!(
                count(&|k| k.action == KeyAction::Digit(d)),
                1,
                "digit {d} must appear exactly once"
            );
        }
    }

    #[test]
    fn primary_actions_are_unique_except_exp() {
        // `EXP` and `e^x` both evaluate Exp by design; every other
        // primary action must be unique so a key swap cannot
        // silently duplicate a function.
        let mut seen: Vec<(KeyAction, &str)> = Vec::new();
        for key in keypad().iter().flatten() {
            if key.action == KeyAction::Exp {
                continue;
            }
            assert!(
                !seen.iter().any(|(action, _)| *action == key.action),
                "duplicate primary action {:?} on keys {:?} and {:?}",
                key.action,
                seen.iter().find(|(action, _)| *action == key.action),
                key.label
            );
            seen.push((key.action.clone(), key.label));
        }
        assert_eq!(
            keypad()
                .iter()
                .flatten()
                .filter(|k| k.action == KeyAction::Exp)
                .count(),
            2
        );
    }

    #[test]
    fn shift_legends_and_alpha_letters_are_unique() {
        let mut f_labels = std::collections::HashSet::new();
        let mut g_labels = std::collections::HashSet::new();
        let mut alphas = std::collections::HashSet::new();
        for key in keypad().iter().flatten() {
            if let Some((label, _)) = key.f {
                assert!(f_labels.insert(label), "duplicate f legend {label:?}");
                assert_ne!(label, key.label, "f legend duplicates primary on {label:?}");
            }
            if let Some((label, _)) = key.g {
                assert!(g_labels.insert(label), "duplicate g legend {label:?}");
                assert_ne!(label, key.label, "g legend duplicates primary on {label:?}");
            }
            if let Some(alpha) = key.alpha {
                assert!(alphas.insert(alpha), "duplicate alpha letter {alpha}");
            }
        }
        assert!(!f_labels.is_empty() && !g_labels.is_empty());
        let mut letters: Vec<char> = alphas.into_iter().collect();
        letters.sort_unstable();
        // A-Z in row order from row 3; the alphabet runs out
        // before the last rows, so exactly 26 keys have letters.
        assert_eq!(letters, ('A'..='Z').collect::<Vec<_>>());
        // Spot-check the assignment order.
        let find = |label: &str| {
            keypad()
                .iter()
                .flatten()
                .find(|k| k.label == label)
                .unwrap_or_else(|| panic!("missing key {label}"))
        };
        assert_eq!(find("(").alpha, Some('A'));
        assert_eq!(find("EVAL").alpha, Some('F'));
        assert_eq!(find("sin").alpha, Some('G'));
        assert_eq!(find("SWAP").alpha, Some('X'));
        assert_eq!(find("+/-").alpha, Some('Y'));
        assert_eq!(find("DEL").alpha, Some('Z'));
        assert_eq!(find("CLEAR").alpha, None);
        assert_eq!(find("7").alpha, None);
        assert_eq!(find("GRAPH").alpha, None);
    }

    #[test]
    fn trig_keys_have_inverse_f_shifts() {
        let find = |label: &str| {
            keypad()
                .iter()
                .flatten()
                .find(|k| k.label == label)
                .unwrap_or_else(|| panic!("missing key {label}"))
        };
        assert_eq!(find("sin").resolve(ShiftMode::F), Some(KeyAction::Asin));
        assert_eq!(find("cos").resolve(ShiftMode::F), Some(KeyAction::Acos));
        assert_eq!(find("tan").resolve(ShiftMode::F), Some(KeyAction::Atan));
        // No g shifts on trig keys.
        assert_eq!(find("sin").resolve(ShiftMode::G), None);
        assert_eq!(find("cos").resolve(ShiftMode::G), None);
        assert_eq!(find("tan").resolve(ShiftMode::G), None);
    }

    #[test]
    fn real_key_replaces_right_arrow() {
        let all: Vec<&Key> = keypad().iter().flatten().collect();
        assert_eq!(
            all.iter().filter(|k| k.action == KeyAction::Real).count(),
            1
        );
        assert!(
            !all.iter()
                .any(|k| k.action == KeyAction::Cursor(CursorDir::Right)),
            "right arrow key must be gone from the keypad"
        );
        assert_eq!(keypad()[2][3].label, "REAL");
    }

    #[test]
    fn quote_key_f_shift_is_double_quote() {
        let quote = keypad()
            .iter()
            .flatten()
            .find(|k| k.label == "'")
            .expect("quote key");
        assert_eq!(quote.resolve(ShiftMode::None), Some(KeyAction::Quote));
        assert_eq!(quote.resolve(ShiftMode::F), Some(KeyAction::DoubleQuote));
        assert_eq!(quote.resolve(ShiftMode::G), None);
        assert_eq!(quote.alpha, Some('V'));
    }

    #[test]
    fn shift_armed_key_without_legend_is_noop() {
        let x2 = keypad()
            .iter()
            .flatten()
            .find(|k| k.label == "x^2")
            .expect("x^2 key");
        assert_eq!(x2.resolve(ShiftMode::None), Some(KeyAction::X2));
        assert_eq!(x2.resolve(ShiftMode::F), None);
        assert_eq!(x2.resolve(ShiftMode::G), None);
        let paren = keypad()
            .iter()
            .flatten()
            .find(|k| k.label == "(")
            .expect("( key");
        assert_eq!(paren.resolve(ShiftMode::F), Some(KeyAction::LBracket));
        assert_eq!(paren.resolve(ShiftMode::G), Some(KeyAction::LBrace));
    }

    #[test]
    fn soft_menu_next_cycles_all_pages() {
        let mut seen = Vec::new();
        let mut menu = SoftMenu::Calc;
        for _ in 0..6 {
            assert!(!seen.contains(&menu), "soft menu {menu:?} repeated early");
            seen.push(menu);
            menu = menu.next();
        }
        assert_eq!(menu, SoftMenu::Calc);
    }
}
