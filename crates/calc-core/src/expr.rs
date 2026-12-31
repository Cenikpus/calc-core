use crate::number::Rational;
use std::fmt;

/// Binary operators, in infix form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

impl BinOp {
    pub fn precedence(&self) -> u8 {
        match self {
            BinOp::Add | BinOp::Sub => 1,
            BinOp::Mul | BinOp::Div => 2,
            BinOp::Pow => 3,
        }
    }

    fn symbol(&self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Pow => "^",
        }
    }
}

/// Named mathematical and physical constants, printed as the parser
/// accepts them. Physical values are CODATA 2018; `c`, `h`, `kB`,
/// `qe`, and `NA` are exact by SI definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Constant {
    Pi,
    E,
    /// Speed of light in vacuum, `c` (exact).
    SpeedOfLight,
    /// Planck constant, `h` (exact).
    Planck,
    /// Reduced Planck constant, `hbar`.
    ReducedPlanck,
    /// Gravitational constant, `G`.
    Gravitational,
    /// Boltzmann constant, `kB` (exact).
    Boltzmann,
    /// Elementary charge, `qe` (exact).
    ElementaryCharge,
    /// Avogadro constant, `NA` (exact).
    Avogadro,
    /// Vacuum permittivity, `eps0`.
    VacuumPermittivity,
    /// Vacuum permeability, `mu0`.
    VacuumPermeability,
    /// Electron mass, `me`.
    ElectronMass,
}

/// An algebraic expression tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Number(Rational),
    Variable(String),
    Constant(Constant),
    Neg(Box<Expr>),
    BinOp {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
    /// String literal, e.g. `"km"`.
    Text(String),
    /// Matrix literal, e.g. `[[1, 2], [3, 4]]`.
    Matrix(Vec<Vec<Expr>>),
    /// Unit object, e.g. `5_m` (amount expression plus unit name).
    Unit(Box<Expr>, String),
}

/// A user-defined function: `name(params) = body`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserFunction {
    pub name: String,
    pub params: Vec<String>,
    pub body: Expr,
}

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
            // Equal precedence: `Pow` is right-associative, so only its
            // left child needs parentheses. Every other operator is
            // left-associative, so a right child with the same precedence
            // needs parentheses: without them, `1 + (2 - 3)` would
            // display as `1 + 2 - 3` and reparse as `(1 + 2) - 3`.
            // Parenthesizing all right equal-precedence children keeps
            // display round-trip preserving.
            match parent {
                BinOp::Pow => is_left,
                _ => !is_left,
            }
        }
        // `-x ^ 2` would parse as `-(x ^ 2)` (unary binds looser than
        // `^`), so a negated left operand of `Pow` needs parentheses.
        Expr::Neg(_) => parent == BinOp::Pow && is_left,
        _ => false,
    }
}

fn write_child(
    f: &mut fmt::Formatter<'_>,
    child: &Expr,
    parent: BinOp,
    is_left: bool,
) -> fmt::Result {
    if needs_parens(child, parent, is_left) {
        write!(f, "({child})")
    } else {
        fmt::Display::fmt(child, f)
    }
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Expr::Number(n) => fmt::Display::fmt(n, f),
            Expr::Variable(name) => fmt::Display::fmt(name, f),
            Expr::Constant(Constant::Pi) => f.write_str("pi"),
            Expr::Constant(Constant::E) => f.write_str("e"),
            Expr::Constant(Constant::SpeedOfLight) => f.write_str("c"),
            Expr::Constant(Constant::Planck) => f.write_str("h"),
            Expr::Constant(Constant::ReducedPlanck) => f.write_str("hbar"),
            Expr::Constant(Constant::Gravitational) => f.write_str("G"),
            Expr::Constant(Constant::Boltzmann) => f.write_str("kB"),
            Expr::Constant(Constant::ElementaryCharge) => f.write_str("qe"),
            Expr::Constant(Constant::Avogadro) => f.write_str("NA"),
            Expr::Constant(Constant::VacuumPermittivity) => f.write_str("eps0"),
            Expr::Constant(Constant::VacuumPermeability) => f.write_str("mu0"),
            Expr::Constant(Constant::ElectronMass) => f.write_str("me"),
            Expr::Neg(operand) => match operand.as_ref() {
                Expr::BinOp { .. } => write!(f, "-({operand})"),
                _ => write!(f, "-{operand}"),
            },
            Expr::BinOp { op, lhs, rhs } => {
                write_child(f, lhs, *op, true)?;
                write!(f, " {} ", op.symbol())?;
                write_child(f, rhs, *op, false)
            }
            Expr::Call { name, args } => {
                write!(f, "{name}(")?;
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    fmt::Display::fmt(arg, f)?;
                }
                f.write_str(")")
            }
            Expr::Unit(amount, unit) => write!(f, "{amount}_{unit}"),
            Expr::Text(s) => write!(f, "\"{s}\""),
            Expr::Matrix(rows) => {
                write!(f, "[")?;
                for (i, row) in rows.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "[")?;
                    for (j, cell) in row.iter().enumerate() {
                        if j > 0 {
                            f.write_str(", ")?;
                        }
                        fmt::Display::fmt(cell, f)?;
                    }
                    write!(f, "]")?;
                }
                write!(f, "]")
            }
        }
    }
}

impl Expr {
    /// Render the expression as LaTeX source, e.g. `3x^{2}+3`,
    /// `\frac{1}{2}`, `\sin(x)`, `\sqrt{x}`.
    pub fn to_latex(&self) -> String {
        match self {
            Expr::Number(n) => match n.to_string().split_once('/') {
                Some((num, den)) => format!(r"\frac{{{num}}}{{{den}}}"),
                None => n.to_string(),
            },
            Expr::Variable(name) => name.clone(),
            Expr::Constant(Constant::Pi) => r"\pi".to_string(),
            Expr::Constant(Constant::E) => "e".to_string(),
            Expr::Constant(Constant::SpeedOfLight) => "c".to_string(),
            Expr::Constant(Constant::Planck) => "h".to_string(),
            Expr::Constant(Constant::ReducedPlanck) => r"\hbar".to_string(),
            Expr::Constant(Constant::Gravitational) => "G".to_string(),
            Expr::Constant(Constant::Boltzmann) => r"k_B".to_string(),
            Expr::Constant(Constant::ElementaryCharge) => r"q_e".to_string(),
            Expr::Constant(Constant::Avogadro) => r"N_A".to_string(),
            Expr::Constant(Constant::VacuumPermittivity) => r"\varepsilon_0".to_string(),
            Expr::Constant(Constant::VacuumPermeability) => r"\mu_0".to_string(),
            Expr::Constant(Constant::ElectronMass) => r"m_e".to_string(),
            Expr::Neg(operand) => match operand.as_ref() {
                Expr::BinOp { .. } => format!("-({})", operand.to_latex()),
                _ => format!("-{}", operand.to_latex()),
            },
            Expr::BinOp { op, lhs, rhs } => match op {
                BinOp::Add => format!(
                    "{} + {}",
                    lhs.to_latex_paren(*op, true),
                    rhs.to_latex_paren(*op, false)
                ),
                BinOp::Sub => format!(
                    "{} - {}",
                    lhs.to_latex_paren(*op, true),
                    rhs.to_latex_paren(*op, false)
                ),
                BinOp::Mul => {
                    let l = lhs.to_latex_paren(*op, true);
                    let r = rhs.to_latex_paren(*op, false);
                    if mul_implicit(lhs, rhs) {
                        format!("{l}{r}")
                    } else {
                        format!(r"{l} \cdot {r}")
                    }
                }
                BinOp::Div => format!(r"\frac{{{}}}{{{}}}", lhs.to_latex(), rhs.to_latex()),
                BinOp::Pow => format!("{}^{{{}}}", lhs.to_latex_paren(*op, true), rhs.to_latex()),
            },
            Expr::Call { name, args } => match name.as_str() {
                "sin" | "cos" | "tan" | "sec" | "csc" | "cot" | "ln" | "exp" | "abs" | "sinh"
                | "cosh" | "tanh" | "asin" | "acos" | "atan" | "arcsec" | "arccsc" | "arccot"
                | "asinh" | "acosh" | "atanh" | "erf" | "erfi" | "fresnels" | "fresnelc" | "ei"
                | "ci" | "si" | "gamma" | "digamma" | "lambertw" => {
                    if name == "exp" && args.len() == 1 {
                        return format!("e^{{{}}}", args[0].to_latex());
                    }
                    if name == "abs" && args.len() == 1 {
                        return format!(r"\left| {} \right|", args[0].to_latex());
                    }
                    let cmd = match name.as_str() {
                        "ln" => r"\ln",
                        "sin" => r"\sin",
                        "cos" => r"\cos",
                        "tan" => r"\tan",
                        "sec" => r"\sec",
                        "csc" => r"\csc",
                        "cot" => r"\cot",
                        "sinh" => r"\sinh",
                        "cosh" => r"\cosh",
                        "tanh" => r"\tanh",
                        "asin" => r"\arcsin",
                        "acos" => r"\arccos",
                        "atan" => r"\arctan",
                        "arcsec" => r"\operatorname{arcsec}",
                        "arccsc" => r"\operatorname{arccsc}",
                        "arccot" => r"\operatorname{arccot}",
                        "asinh" => r"\operatorname{arsinh}",
                        "acosh" => r"\operatorname{arcosh}",
                        "atanh" => r"\operatorname{artanh}",
                        "erf" => r"\operatorname{erf}",
                        "erfi" => r"\operatorname{erfi}",
                        "fresnels" => r"\operatorname{S}",
                        "fresnelc" => r"\operatorname{C}",
                        "ei" => r"\operatorname{Ei}",
                        "ci" => r"\operatorname{Ci}",
                        "si" => r"\operatorname{Si}",
                        "gamma" => r"\Gamma",
                        "digamma" => r"\psi",
                        "lambertw" => r"\operatorname{W}",
                        // Defensive fallback: the outer match already
                        // restricts `name` to the arms above, but a
                        // future addition there must not panic here.
                        _ => return format!(r"\operatorname{{{name}}}"),
                    };
                    format!(
                        "{cmd}({})",
                        args.iter()
                            .map(|a| a.to_latex())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
                "sqrt" if args.len() == 1 => format!(r"\sqrt{{{}}}", args[0].to_latex()),
                "log10" if args.len() == 1 => format!(r"\log_{{10}}({})", args[0].to_latex()),
                _ => format!(
                    "{}({})",
                    name,
                    args.iter()
                        .map(|a| a.to_latex())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            },
            Expr::Unit(amount, unit) => format!("{}\\ \\mathrm{{{unit}}}", amount.to_latex()),
            Expr::Text(s) => format!("\"{s}\""),
            Expr::Matrix(rows) => {
                let body = rows
                    .iter()
                    .map(|row| {
                        row.iter()
                            .map(|cell| cell.to_latex())
                            .collect::<Vec<_>>()
                            .join(" & ")
                    })
                    .collect::<Vec<_>>()
                    .join(r" \\ ");
                format!(r"\begin{{pmatrix}} {body} \end{{pmatrix}}")
            }
        }
    }

    fn to_latex_paren(&self, parent: BinOp, is_left: bool) -> String {
        if needs_parens(self, parent, is_left) {
            format!("({})", self.to_latex())
        } else {
            self.to_latex()
        }
    }
}

/// Implicit multiplication in LaTeX: `3x`, `xy`, `2\sin(x)`,
/// `(x+1)(x+2)`.
fn mul_implicit(lhs: &Expr, rhs: &Expr) -> bool {
    let juxtaposable = |e: &Expr| {
        matches!(
            e,
            Expr::Variable(_)
                | Expr::Constant(_)
                | Expr::Call { .. }
                | Expr::BinOp {
                    op: BinOp::Add | BinOp::Sub | BinOp::Pow,
                    ..
                }
        )
    };
    if matches!(lhs, Expr::Number(_)) {
        juxtaposable(rhs)
    } else if matches!(rhs, Expr::Number(_)) {
        juxtaposable(lhs)
    } else {
        juxtaposable(lhs) && juxtaposable(rhs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::number::Rational;

    fn num(n: i64) -> Expr {
        Expr::Number(Rational::from_i64(n, 1).unwrap())
    }

    fn var(name: &str) -> Expr {
        Expr::Variable(name.to_string())
    }

    fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
        Expr::BinOp {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        }
    }

    #[test]
    fn latex_polynomial_and_fractions() {
        let e = bin(
            BinOp::Add,
            bin(BinOp::Mul, num(3), bin(BinOp::Pow, var("x"), num(2))),
            num(3),
        );
        assert_eq!(e.to_latex(), "3x^{2} + 3");
        let e = bin(BinOp::Div, num(1), num(2));
        assert_eq!(e.to_latex(), r"\frac{1}{2}");
        let e = bin(BinOp::Div, var("x"), bin(BinOp::Add, var("x"), num(1)));
        assert_eq!(e.to_latex(), r"\frac{x}{x + 1}");
        let e = bin(BinOp::Mul, var("x"), var("y"));
        assert_eq!(e.to_latex(), "xy");
        let e = bin(
            BinOp::Mul,
            bin(BinOp::Add, var("x"), num(1)),
            bin(BinOp::Add, var("x"), num(2)),
        );
        assert_eq!(e.to_latex(), "(x + 1)(x + 2)");
    }

    #[test]
    fn latex_calls_and_constants() {
        let e = Expr::Call {
            name: "sin".to_string(),
            args: vec![var("x")],
        };
        assert_eq!(e.to_latex(), r"\sin(x)");
        let e = Expr::Call {
            name: "sqrt".to_string(),
            args: vec![var("x")],
        };
        assert_eq!(e.to_latex(), r"\sqrt{x}");
        let e = Expr::Call {
            name: "exp".to_string(),
            args: vec![var("x")],
        };
        assert_eq!(e.to_latex(), "e^{x}");
        for (name, latex) in [
            ("arcsec", r"\operatorname{arcsec}(x)"),
            ("arccsc", r"\operatorname{arccsc}(x)"),
            ("arccot", r"\operatorname{arccot}(x)"),
        ] {
            let e = Expr::Call {
                name: name.to_string(),
                args: vec![var("x")],
            };
            assert_eq!(e.to_latex(), latex);
        }
        assert_eq!(Expr::Constant(Constant::Pi).to_latex(), r"\pi");
        assert_eq!(Expr::Constant(Constant::E).to_latex(), "e");
    }

    #[test]
    fn display_add_mul_parenthesizes() {
        let expr = bin(BinOp::Add, num(1), bin(BinOp::Mul, num(2), var("x")));
        assert_eq!(expr.to_string(), "1 + 2 * x");
    }

    #[test]
    fn display_mul_of_add_parenthesizes() {
        let expr = bin(BinOp::Mul, bin(BinOp::Add, num(1), num(2)), var("x"));
        assert_eq!(expr.to_string(), "(1 + 2) * x");
    }

    #[test]
    fn display_pow_is_right_associative() {
        let expr = bin(BinOp::Pow, num(2), bin(BinOp::Pow, num(3), num(2)));
        assert_eq!(expr.to_string(), "2 ^ 3 ^ 2");
    }

    #[test]
    fn display_call() {
        let expr = Expr::Call {
            name: "sin".to_string(),
            args: vec![bin(BinOp::Add, var("x"), num(1))],
        };
        assert_eq!(expr.to_string(), "sin(x + 1)");
    }

    #[test]
    fn binop_precedence_values() {
        assert_eq!(BinOp::Add.precedence(), 1);
        assert_eq!(BinOp::Sub.precedence(), 1);
        assert_eq!(BinOp::Mul.precedence(), 2);
        assert_eq!(BinOp::Div.precedence(), 2);
        assert_eq!(BinOp::Pow.precedence(), 3);
    }

    #[test]
    fn display_pow_left_child_parenthesizes() {
        let expr = bin(BinOp::Pow, bin(BinOp::Pow, num(2), num(3)), num(2));
        assert_eq!(expr.to_string(), "(2 ^ 3) ^ 2");
    }

    #[test]
    fn display_sub_right_child_parenthesizes() {
        let expr = bin(BinOp::Sub, num(1), bin(BinOp::Sub, num(2), num(3)));
        assert_eq!(expr.to_string(), "1 - (2 - 3)");
    }

    #[test]
    fn display_div_right_child_parenthesizes() {
        let expr = bin(BinOp::Div, num(1), bin(BinOp::Mul, num(2), num(3)));
        assert_eq!(expr.to_string(), "1 / (2 * 3)");
    }

    #[test]
    fn display_sub_left_child_no_parentheses() {
        let expr = bin(BinOp::Sub, bin(BinOp::Sub, num(1), num(2)), num(3));
        assert_eq!(expr.to_string(), "1 - 2 - 3");
    }

    #[test]
    fn display_neg_binop_parenthesizes() {
        let expr = Expr::Neg(Box::new(bin(BinOp::Add, var("x"), num(1))));
        assert_eq!(expr.to_string(), "-(x + 1)");
    }

    #[test]
    fn display_neg_simple() {
        let expr = Expr::Neg(Box::new(var("x")));
        assert_eq!(expr.to_string(), "-x");
    }

    #[test]
    fn display_neg_left_of_pow_parenthesizes() {
        let expr = bin(BinOp::Pow, Expr::Neg(Box::new(var("x"))), num(2));
        assert_eq!(expr.to_string(), "(-x) ^ 2");
    }

    #[test]
    fn display_constants_and_number() {
        let expr = bin(
            BinOp::Add,
            Expr::Constant(Constant::Pi),
            Expr::Constant(Constant::E),
        );
        assert_eq!(expr.to_string(), "pi + e");
        assert_eq!(num(42).to_string(), "42");
    }

    #[test]
    fn user_function_fields() {
        let func = UserFunction {
            name: "f".to_string(),
            params: vec!["x".to_string(), "y".to_string()],
            body: bin(BinOp::Add, bin(BinOp::Pow, var("x"), num(2)), var("y")),
        };
        assert_eq!(func.name, "f");
        assert_eq!(func.params, vec!["x", "y"]);
        assert_eq!(func.body.to_string(), "x ^ 2 + y");
    }
}
