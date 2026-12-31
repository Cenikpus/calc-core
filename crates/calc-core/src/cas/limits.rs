//! Limits and Taylor/Maclaurin series (`limit`, `series`).

use super::common::{bin, const_value, is_one, num, rat, rational_is_one, rationalize, vexpr};
use super::diff::differentiate_with_angle;
use super::poly::substitute_var;
use super::simplify::simplify;
use crate::error::CalcError;
use crate::eval::{eval_f64, AngleMode, Context, Env, Value};
use crate::expr::{BinOp, Expr};
use crate::number::{Precision, Rational, Real};
use std::collections::HashMap;

/// Direction of approach for `limit_directional`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitDirection {
    TwoSided,
    Left,
    Right,
}

pub fn limit(expr: &Expr, var: &str, point: f64) -> Result<Value, CalcError> {
    limit_directional(
        expr,
        var,
        point,
        LimitDirection::TwoSided,
        AngleMode::Radians,
    )
}

/// Evaluate `f(var)` at `var = x` under the given angle mode.
fn eval_at_var(expr: &Expr, var: &str, x: f64, angle: AngleMode) -> Option<f64> {
    let mut b = HashMap::new();
    b.insert(var.to_string(), x);
    eval_f64(expr, &b, angle).ok()
}

/// Exact limits of the form `(1 + a/x)^(x/a)` and `(1 + a*x)^(1/x)`,
/// both equal to `e^a`, and `x^x -> 1` as `x -> 0+`.
fn pow_parts(e: &Expr) -> Option<(&Expr, &Expr)> {
    if let Expr::BinOp {
        op: BinOp::Pow,
        lhs,
        rhs,
    } = e
    {
        Some((lhs, rhs))
    } else {
        None
    }
}

/// Exact limits of the form `(1 + a/x)^(x/a)` and `(1 + a*x)^(1/x)`,
/// both equal to `e^a`, and `x^x -> 1` as `x -> 0+`.
fn exact_limit_pattern(expr: &Expr, var: &str, point: f64, dir: LimitDirection) -> Option<Value> {
    let (base, exponent) = pow_parts(expr)?;
    // Coefficient `a` when `e` is `a * var`, `var * a`, or `var`.
    let mul_coeff = |e: &Expr| -> Option<Rational> {
        if matches!(e, Expr::Variable(n) if n == var) {
            return Some(Rational::from_i64(1, 1).unwrap());
        }
        if let Expr::BinOp {
            op: BinOp::Mul,
            lhs,
            rhs,
        } = e
        {
            if matches!(lhs.as_ref(), Expr::Variable(n) if n == var) {
                return const_value(rhs);
            }
            if matches!(rhs.as_ref(), Expr::Variable(n) if n == var) {
                return const_value(lhs);
            }
        }
        None
    };
    // (1 + a*x)^(1/x) -> e^a.
    if let Expr::BinOp {
        op: BinOp::Add,
        lhs,
        rhs,
    } = base
    {
        if is_one(lhs) {
            if let Some(a) = mul_coeff(rhs) {
                if matches!(
                    exponent,
                    Expr::BinOp {
                        op: BinOp::Div,
                        lhs,
                        rhs,
                    } if is_one(lhs) && matches!(rhs.as_ref(), Expr::Variable(n) if n == var)
                ) {
                    return Real::from_rational(&a, Precision::DEFAULT)
                        .exp(Precision::DEFAULT)
                        .ok()
                        .map(Value::Real);
                }
            }
            // (1 + a/x)^(x/a) -> e^a.
            if let Expr::BinOp {
                op: BinOp::Div,
                lhs: dl,
                rhs: dr,
            } = rhs.as_ref()
            {
                if matches!(dl.as_ref(), Expr::Variable(n) if n == var) {
                    if let (Some(a), Some(ea)) = (const_value(dr), {
                        if let Expr::BinOp {
                            op: BinOp::Div,
                            lhs: el,
                            rhs: er,
                        } = exponent
                        {
                            if matches!(el.as_ref(), Expr::Variable(n) if n == var) {
                                const_value(er)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    }) {
                        if ea == a {
                            return Real::from_rational(&a, Precision::DEFAULT)
                                .exp(Precision::DEFAULT)
                                .ok()
                                .map(Value::Real);
                        }
                    }
                }
            }
        }
    }
    // x^x -> 1 as x -> 0+.
    if point == 0.0
        && dir == LimitDirection::Right
        && matches!(base, Expr::Variable(n) if n == var)
        && matches!(exponent, Expr::Variable(n) if n == var)
    {
        return Some(Value::Real(Real::from_integer(1, Precision::DEFAULT)));
    }
    None
}

pub fn limit_directional(
    expr: &Expr,
    var: &str,
    point: f64,
    dir: LimitDirection,
    angle: AngleMode,
) -> Result<Value, CalcError> {
    // Limits at infinity via the substitution var = 1/t.
    if point.is_infinite() {
        let substituted = simplify(&substitute_var(
            expr,
            var,
            &bin(BinOp::Div, num(1), vexpr(var)),
        ))?;

        return limit_directional(
            &substituted,
            var,
            0.0,
            if point > 0.0 {
                LimitDirection::Right
            } else {
                LimitDirection::Left
            },
            angle,
        );
    }
    if let Some(v) = exact_limit_pattern(expr, var, point, dir) {
        return Ok(v);
    }
    // Direct substitution when defined at the point.
    if let Some(v) = eval_at_var(expr, var, point, angle) {
        if v.is_finite() {
            return Ok(Value::Real(Real::from_f64(v, Precision::DEFAULT)?));
        }
    }
    // Repeated L'Hopital for 0/0 quotients.
    let mut current = expr.clone();
    for _ in 0..10 {
        let Expr::BinOp {
            op: BinOp::Div,
            lhs,
            rhs,
        } = &current
        else {
            break;
        };
        let (Some(n), Some(d)) = (
            eval_at_var(lhs, var, point, angle),
            eval_at_var(rhs, var, point, angle),
        ) else {
            break;
        };
        if !(n == 0.0 && d == 0.0) {
            break;
        }
        let dnum = differentiate_with_angle(lhs, var, angle)?;
        let dden = differentiate_with_angle(rhs, var, angle)?;
        current = bin(BinOp::Div, dnum, dden);
        if let Some(v) = eval_at_var(&current, var, point, angle) {
            if v.is_finite() {
                return Ok(Value::Real(Real::from_f64(v, Precision::DEFAULT)?));
            }
        }
    }
    // Numeric approach: sample on the requested side(s) with
    // shrinking deltas, returning +-inf when values grow without
    // bound in a consistent direction.
    let deltas = [1e-4, 1e-6, 1e-8, 1e-10, 1e-12];
    let sample = |side: f64| -> Vec<Option<f64>> {
        deltas
            .iter()
            .map(|&d| eval_at_var(expr, var, point + side * d, angle))
            .collect()
    };
    let converge = |vals: &[Option<f64>]| -> Option<f64> {
        let mut prev: Option<f64> = None;
        for v in vals.iter().flatten() {
            if !v.is_finite() {
                return None;
            }
            if let Some(p) = prev {
                if (v - p).abs() < 1e-5 {
                    return Some(*v);
                }
            }
            prev = Some(*v);
        }
        None
    };
    let diverges = |vals: &[Option<f64>]| -> Option<f64> {
        let finite: Vec<f64> = vals.iter().flatten().copied().collect();
        if finite.len() < 3 {
            return None;
        }
        let sign = finite[0].signum();
        if finite.iter().all(|v| v.is_finite() && v.signum() == sign)
            && finite.last().map(|v| v.abs()).unwrap_or(0.0) > 1e6
        {
            let mut growing = true;
            for w in finite.windows(2) {
                if w[1].abs() <= w[0].abs() {
                    growing = false;
                }
            }
            if growing {
                return Some(sign * f64::INFINITY);
            }
        }
        None
    };
    let right_vals = sample(1.0);
    let left_vals = sample(-1.0);
    match dir {
        LimitDirection::TwoSided => {
            if let (Some(l), Some(r)) = (converge(&left_vals), converge(&right_vals)) {
                if (l - r).abs() < 1e-5 {
                    return Ok(Value::Real(Real::from_f64(
                        0.5 * (l + r),
                        Precision::DEFAULT,
                    )?));
                }
            }
            if let (Some(l), Some(r)) = (diverges(&left_vals), diverges(&right_vals)) {
                if l == r {
                    return Ok(Value::Text(if l > 0.0 {
                        "inf".to_string()
                    } else {
                        "-inf".to_string()
                    }));
                }
            }
        }
        LimitDirection::Right => {
            if let Some(v) = converge(&right_vals) {
                return Ok(Value::Real(Real::from_f64(v, Precision::DEFAULT)?));
            }
            if let Some(v) = diverges(&right_vals) {
                return Ok(Value::Text(if v > 0.0 {
                    "inf".to_string()
                } else {
                    "-inf".to_string()
                }));
            }
        }
        LimitDirection::Left => {
            if let Some(v) = converge(&left_vals) {
                return Ok(Value::Real(Real::from_f64(v, Precision::DEFAULT)?));
            }
            if let Some(v) = diverges(&left_vals) {
                return Ok(Value::Text(if v > 0.0 {
                    "inf".to_string()
                } else {
                    "-inf".to_string()
                }));
            }
        }
    }
    Err(CalcError::DomainError(format!(
        "limit of {expr} as {var} -> {point} diverges or is undefined"
    )))
}

pub fn series(expr: &Expr, var: &str, center: f64, terms: usize) -> Result<Expr, CalcError> {
    series_with_angle(expr, var, center, terms, AngleMode::Radians)
}

fn contains_var(expr: &Expr, var: &str) -> bool {
    match expr {
        Expr::Variable(n) => n == var,
        Expr::Neg(inner) => contains_var(inner, var),
        Expr::BinOp { lhs, rhs, .. } => contains_var(lhs, var) || contains_var(rhs, var),
        Expr::Call { args, .. } => args.iter().any(|a| contains_var(a, var)),
        Expr::Matrix(rows) => rows.iter().flatten().any(|e| contains_var(e, var)),
        Expr::Unit(amount, _) => contains_var(amount, var),
        _ => false,
    }
}

pub fn series_with_angle(
    expr: &Expr,
    var: &str,
    center: f64,
    terms: usize,
    angle: AngleMode,
) -> Result<Expr, CalcError> {
    if terms == 0 {
        return Err(CalcError::DomainError(
            "series needs at least 1 term".to_string(),
        ));
    }
    // Center as an expression: exact rational when possible, else a
    // 15-digit decimal approximation.
    let center_expr = if center == 0.0 {
        num(0)
    } else if let Some(r) = rationalize(center) {
        rat(r)
    } else {
        rat(Rational::from_decimal_str(&format!("{center:.15}"))?)
    };
    let mut current = expr.clone();
    let mut parts: Vec<Expr> = Vec::new();
    let mut bindings = HashMap::new();
    bindings.insert(var.to_string(), center);
    // k! as an exact Rational, updated incrementally: an i64
    // factorial overflows at k = 21.
    let mut fact_rational = Rational::from_i64(1, 1).unwrap();
    for k in 0..terms {
        if k > 0 {
            fact_rational = fact_rational.mul(&Rational::from_i64(k as i64, 1)?)?;
        }
        // Prefer a symbolic coefficient: substitute the center and
        // simplify (keeps `e`, `pi`, `cos(1)`, ... exact).
        let coeff_expr: Option<Expr> = simplify(&substitute_var(&current, var, &center_expr))
            .ok()
            .filter(|e| !contains_var(e, var));
        let mut term = if let Some(coeff_expr) = coeff_expr {
            if k == 0 {
                coeff_expr
            } else {
                simplify(&bin(BinOp::Div, coeff_expr, rat(fact_rational.clone())))?
            }
        } else {
            let coeff = eval_f64(&current, &bindings, angle).map_err(|_| {
                CalcError::Unsupported(format!("series term {k} not evaluable at {center}"))
            })?;
            let mut fact = 1.0f64;
            for i in 2..=k {
                fact *= i as f64;
            }
            let coeff = coeff / fact;
            if let Some(r) = rationalize(coeff) {
                rat(r)
            } else {
                rat(Rational::from_decimal_str(&format!("{coeff:.15}"))?)
            }
        };
        if k > 0 {
            let offset = if center == 0.0 {
                vexpr(var)
            } else {
                bin(BinOp::Sub, vexpr(var), center_expr.clone())
            };
            let power = if k == 1 {
                offset
            } else {
                bin(BinOp::Pow, offset, num(k as i64))
            };
            let is_one_coeff = matches!(&term, Expr::Number(r) if rational_is_one(r));
            term = if is_one_coeff {
                power
            } else {
                bin(BinOp::Mul, term, power)
            };
        }
        parts.push(term);
        if k + 1 < terms {
            current = differentiate_with_angle(&current, var, angle)?;
        }
    }
    let mut result = parts.remove(0);
    for p in parts {
        result = bin(BinOp::Add, result, p);
    }
    simplify(&result)
}

// ---------- advanced CAS: sums, eigenvalues, ODEs ----------

pub(crate) fn value_to_real_local(v: &Value, ctx: &Context) -> Result<Real, CalcError> {
    match v {
        Value::Real(r) => Ok(r.clone()),
        Value::Rational(r) => Ok(Real::from_rational(r, ctx.precision)),
        _ => Err(CalcError::DomainError(
            "non-numeric series term".to_string(),
        )),
    }
}

/// Evaluate `expr` with `var` bound to integer `n`, borrowing `env`
/// via a temporary binding instead of cloning it per term.
pub(crate) fn eval_with_int(
    expr: &Expr,
    var: &str,
    n: i64,
    env: &Env,
    ctx: &Context,
) -> Result<Value, CalcError> {
    crate::eval::eval_with_bindings(
        expr,
        env,
        ctx,
        &[(var, Value::Rational(Rational::from_i64(n, 1).unwrap()))],
    )
}

#[cfg(test)]
mod tests {
    use super::super::common::test_support::p;
    use super::super::solve::value_to_f64;
    use super::*;

    #[test]
    fn limit_sin_over_x() {
        let v = limit(&p("sin(x) / x"), "x", 0.0).unwrap();
        assert!((value_to_f64(&v) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn limit_repeated_lhopital_and_infinity() {
        // Three rounds of L'Hopital: (x - sin x)/x^3 -> 1/6.
        let v = limit(&p("(x - sin(x)) / x ^ 3"), "x", 0.0).unwrap();
        assert!((value_to_f64(&v) - 1.0 / 6.0).abs() < 1e-6);
        // One-sided infinities.
        let v = limit_directional(
            &p("1 / x"),
            "x",
            0.0,
            LimitDirection::Right,
            AngleMode::Radians,
        )
        .unwrap();
        assert!(matches!(&v, Value::Text(s) if s == "inf"));
        let v = limit_directional(
            &p("1 / x"),
            "x",
            0.0,
            LimitDirection::Left,
            AngleMode::Radians,
        )
        .unwrap();
        assert!(matches!(&v, Value::Text(s) if s == "-inf"));
        // Limit at infinity: (1 + 1/x)^x -> e.
        let v = limit_directional(
            &p("(1 + 1 / x) ^ x"),
            "x",
            f64::INFINITY,
            LimitDirection::TwoSided,
            AngleMode::Radians,
        )
        .unwrap();
        assert!((value_to_f64(&v) - std::f64::consts::E).abs() < 1e-12);
        // Degrees mode: sin(x)/x -> pi/180.
        let v = limit_directional(
            &p("sin(x) / x"),
            "x",
            0.0,
            LimitDirection::TwoSided,
            AngleMode::Degrees,
        )
        .unwrap();
        assert!((value_to_f64(&v) - std::f64::consts::PI / 180.0).abs() < 1e-9);
        // (1 + 2x)^(1/x) -> e^2.
        let v = limit(&p("(1 + 2 * x) ^ (1 / x)"), "x", 0.0).unwrap();
        assert!((value_to_f64(&v) - std::f64::consts::E.powi(2)).abs() < 1e-12);
        // x^x -> 1 as x -> 0+.
        let v = limit_directional(
            &p("x ^ x"),
            "x",
            0.0,
            LimitDirection::Right,
            AngleMode::Radians,
        )
        .unwrap();
        assert!((value_to_f64(&v) - 1.0).abs() < 1e-12);
        // Divergent two-sided limit errors; one-sided 1/x^2 -> +inf.
        assert!(limit(&p("1 / x"), "x", 0.0).is_err());
        let v = limit_directional(
            &p("1 / x ^ 2"),
            "x",
            0.0,
            LimitDirection::Left,
            AngleMode::Radians,
        )
        .unwrap();
        assert!(matches!(&v, Value::Text(s) if s == "inf"));
    }

    #[test]
    fn series_exp_more_than_20_terms() {
        let s = series(&p("exp(x)"), "x", 0.0, 26).unwrap();
        let text = s.to_string();
        // 1/24! and 1/25! coefficients must appear exactly (no i64
        // factorial overflow for k >= 21).
        assert!(text.contains("1/620448401733239439360000"), "got {text}");
        assert!(text.contains("1/15511210043330985984000000"), "got {text}");
        assert!(text.contains("x ^ 24"), "got {text}");
        assert!(text.contains("x ^ 25"), "got {text}");
    }

    #[test]
    fn series_exp() {
        let s = series(&p("exp(x)"), "x", 0.0, 4).unwrap();
        assert_eq!(s.to_string(), "1 + x + 1/2 * x ^ 2 + 1/6 * x ^ 3");
    }

    #[test]
    fn series_symbolic_coefficients() {
        // Coefficients stay symbolic at nonzero centers.
        let s = series(&p("exp(x)"), "x", 1.0, 3).unwrap();
        assert!(s.to_string().contains("exp(1)"), "got {s}");
        let s = series(&p("sin(x)"), "x", 1.0, 3).unwrap();
        assert!(s.to_string().contains("sin(1)"), "got {s}");
        assert!(s.to_string().contains("cos(1)"), "got {s}");
        // Rational coefficients stay exact.
        let s = series(&p("1 / (1 + x)"), "x", 0.0, 4).unwrap();
        assert_eq!(s.to_string(), "1 - x + x ^ 2 - x ^ 3");
        // Irrational centers are accepted.
        let s = series(&p("exp(x)"), "x", (2.0f64).sqrt(), 2).unwrap();
        let mut b = HashMap::new();
        b.insert("x".to_string(), (2.0f64).sqrt());
        let v = eval_f64(&s, &b, AngleMode::Radians).unwrap();
        assert!((v - (2.0f64).sqrt().exp()).abs() < 1e-12);
        // Degrees mode scales the linear coefficient by pi/180.
        let s = series_with_angle(&p("sin(x)"), "x", 0.0, 2, AngleMode::Degrees).unwrap();
        let mut b = HashMap::new();
        b.insert("x".to_string(), 0.5);
        let v = eval_f64(&s, &b, AngleMode::Degrees).unwrap();
        assert!((v - (0.5f64).to_radians().sin()).abs() < 1e-6);
    }
}
