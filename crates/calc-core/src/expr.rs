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

/// Named mathematical constants, printed as the parser accepts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Constant {
    Pi,
    E,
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
