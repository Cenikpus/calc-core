//! Shared helpers for the CAS submodules: expression constructors,
//! small predicates, and numeric-constant conversion.

use crate::expr::{BinOp, Expr};
use crate::number::{Precision, Rational};

pub(crate) const MAX_CAS_DEPTH: usize = 32;

// ---------- small expression constructors ----------

pub(crate) fn num(n: i64) -> Expr {
    Expr::Number(Rational::from_i64(n, 1).unwrap())
}

pub(crate) fn rat(r: Rational) -> Expr {
    Expr::Number(r)
}

pub(crate) fn vexpr(name: &str) -> Expr {
    Expr::Variable(name.to_string())
}

pub(crate) fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::BinOp {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

pub(crate) fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}

pub(crate) fn neg(e: Expr) -> Expr {
    Expr::Neg(Box::new(e))
}

pub(crate) fn is_number(e: &Expr) -> Option<Rational> {
    match e {
        Expr::Number(r) => Some(r.clone()),
        _ => None,
    }
}

pub(crate) fn is_zero(e: &Expr) -> bool {
    matches!(e, Expr::Number(r) if r.is_zero())
}

pub(crate) fn is_one(e: &Expr) -> bool {
    matches!(e, Expr::Number(r) if r.is_one())
}

/// Parse a `Rational`'s Display ("n" or "n/d") back into integer parts.
pub(crate) fn rational_parts(r: &Rational) -> Option<(i64, i64)> {
    let s = r.to_string();
    match s.split_once('/') {
        Some((n, d)) => Some((n.parse().ok()?, d.parse().ok()?)),
        None => Some((s.parse().ok()?, 1)),
    }
}

pub(crate) fn rational_is_zero(r: &Rational) -> bool {
    r.is_zero()
}

pub(crate) fn rational_is_one(r: &Rational) -> bool {
    r.is_one()
}

/// Extract a rational exponent from `Number`, `-Number`, `p / q`,
/// or `-(p / q)` forms.
pub(crate) fn exponent_rational(e: &Expr) -> Option<(i64, i64)> {
    match e {
        Expr::Number(n) => rational_parts(n),
        Expr::Neg(inner) => exponent_rational(inner).map(|(p, q)| (-p, q)),
        Expr::BinOp {
            op: BinOp::Div,
            lhs,
            rhs,
        } => match (exponent_rational(lhs), exponent_rational(rhs)) {
            (Some((pn, pd)), Some((qd, qe))) if pd == 1 && qe == 1 && qd != 0 => Some((pn, qd)),
            _ => None,
        },
        _ => None,
    }
}

/// Rationalize a float via continued fractions (denominator <= 1000).
/// Returns `None` when no convergent is within 1e-12.
pub(crate) fn rationalize(v: f64) -> Option<Rational> {
    if !v.is_finite() {
        return None;
    }
    let sign = if v < 0.0 { -1 } else { 1 };
    let mut x = v.abs();
    let mut p_prev: i64 = 0;
    let mut p_cur: i64 = 1;
    let mut q_prev: i64 = 1;
    let mut q_cur: i64 = 0;
    for _ in 0..20 {
        let a = x.trunc() as i64;
        let p_next = a * p_cur + p_prev;
        let q_next = a * q_cur + q_prev;
        if q_next > 1000 {
            break;
        }
        if (p_next as f64 / q_next as f64 - v.abs()).abs() < 1e-12 {
            return Rational::from_i64(sign * p_next, q_next).ok();
        }
        p_prev = p_cur;
        p_cur = p_next;
        q_prev = q_cur;
        q_cur = q_next;
        let frac = x - a as f64;
        if frac < 1e-15 {
            break;
        }
        x = 1.0 / frac;
    }
    None
}

pub(crate) fn rational_to_f64(r: &Rational) -> f64 {
    r.to_real(Precision::Double).to_f64_lossy()
}

/// Numeric constant value of a `Number`, `-Number`, or `p / q`
/// expression, as an exact rational.
pub(crate) fn const_value(e: &Expr) -> Option<Rational> {
    match e {
        Expr::Number(r) => Some(r.clone()),
        Expr::Neg(inner) => const_value(inner).map(|r| r.neg()),
        Expr::BinOp {
            op: BinOp::Div,
            lhs,
            rhs,
        } => Some(const_value(lhs)?.div(&const_value(rhs)?).ok()?),
        Expr::BinOp {
            op: BinOp::Sub,
            lhs,
            rhs,
        } => Some(const_value(lhs)?.sub(&const_value(rhs)?).ok()?),
        Expr::BinOp {
            op: BinOp::Pow,
            lhs,
            rhs,
        } => {
            let (p, q) = rational_parts(&const_value(rhs)?)?;
            if q == 1 && (-32..=32).contains(&p) {
                const_value(lhs)?.pow_int(p as i32).ok()
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::{bin, num};
    use crate::eval::{eval_f64, AngleMode};
    use crate::expr::{BinOp, Expr};
    use crate::parser::parse;
    use std::collections::HashMap;

    pub(crate) fn p(s: &str) -> Expr {
        parse(s).unwrap()
    }

    pub(crate) fn eval_num(e: &Expr, var: &str, x: f64) -> f64 {
        let mut b = HashMap::new();
        b.insert(var.to_string(), x);
        eval_f64(e, &b, AngleMode::Radians).unwrap()
    }

    pub(crate) fn deep_add_chain() -> Expr {
        let mut expr = num(1);
        for _ in 1..1000 {
            expr = bin(BinOp::Add, expr, num(1));
        }
        expr
    }
}
