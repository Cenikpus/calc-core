//! Differentiation (`differentiate` and its helpers).

use super::common::{bin, call, exponent_rational, is_number, neg, num, rat, MAX_CAS_DEPTH};
use super::simplify::simplify;
use crate::error::CalcError;
use crate::eval::AngleMode;
use crate::expr::{BinOp, Constant, Expr};
use crate::number::Rational;

pub fn differentiate(expr: &Expr, var: &str) -> Result<Expr, CalcError> {
    differentiate_with_angle(expr, var, AngleMode::Radians)
}

pub fn differentiate_with_angle(
    expr: &Expr,
    var: &str,
    angle: AngleMode,
) -> Result<Expr, CalcError> {
    simplify(&differentiate_inner(expr, var, angle, 0)?)
}

pub(crate) fn differentiate_inner(
    expr: &Expr,
    var: &str,
    angle: AngleMode,
    depth: usize,
) -> Result<Expr, CalcError> {
    if depth > MAX_CAS_DEPTH {
        return Err(CalcError::RecursionLimit);
    }
    match expr {
        Expr::Variable(name) => Ok(num(if name == var { 1 } else { 0 })),
        Expr::Number(_) | Expr::Constant(_) => Ok(num(0)),
        Expr::Neg(inner) => Ok(neg(differentiate_inner(inner, var, angle, depth + 1)?)),
        Expr::BinOp { op, lhs, rhs } => match op {
            BinOp::Add => Ok(bin(
                BinOp::Add,
                differentiate_inner(lhs, var, angle, depth + 1)?,
                differentiate_inner(rhs, var, angle, depth + 1)?,
            )),
            BinOp::Sub => Ok(bin(
                BinOp::Sub,
                differentiate_inner(lhs, var, angle, depth + 1)?,
                differentiate_inner(rhs, var, angle, depth + 1)?,
            )),
            BinOp::Mul => {
                let dl = differentiate_inner(lhs, var, angle, depth + 1)?;
                let dr = differentiate_inner(rhs, var, angle, depth + 1)?;
                Ok(bin(
                    BinOp::Add,
                    bin(BinOp::Mul, dl, (**rhs).clone()),
                    bin(BinOp::Mul, (**lhs).clone(), dr),
                ))
            }
            BinOp::Div => {
                let dl = differentiate_inner(lhs, var, angle, depth + 1)?;
                let dr = differentiate_inner(rhs, var, angle, depth + 1)?;
                let numerator = bin(
                    BinOp::Sub,
                    bin(BinOp::Mul, dl, (**rhs).clone()),
                    bin(BinOp::Mul, (**lhs).clone(), dr),
                );
                Ok(bin(
                    BinOp::Div,
                    numerator,
                    bin(BinOp::Pow, (**rhs).clone(), num(2)),
                ))
            }
            BinOp::Pow => {
                // Constant rational exponent p/q (written as a
                // literal or as `p / q`): (p/q) * x^(p/q - 1) * dx.
                let exponent = exponent_rational(rhs);
                if let Some((ni, den)) = exponent {
                    if den > 0 && (-64..=64).contains(&ni) && den <= 64 {
                        let dbase = differentiate_inner(lhs, var, angle, depth + 1)?;
                        let coeff = Rational::from_i64(ni, den)?;
                        let new_exp = Rational::from_i64(ni - den, den)?;
                        let term = bin(
                            BinOp::Mul,
                            rat(coeff),
                            bin(BinOp::Pow, (**lhs).clone(), rat(new_exp)),
                        );
                        return Ok(bin(BinOp::Mul, term, dbase));
                    }
                }
                // Constant base a^x: a^x * ln(a) * dx (requires a > 0).
                // A negative literal parses as Neg(Number), not Number.
                let constant_base = match &**lhs {
                    Expr::Number(r) => Some(r.clone()),
                    Expr::Neg(inner) => is_number(inner).map(|r| r.neg()),
                    _ => None,
                };
                if let Some(a) = constant_base {
                    let a_str = a.to_string();
                    if a_str == "0" || a_str.starts_with('-') {
                        return Err(CalcError::Unsupported(format!(
                            "differentiation of {a_str}^{rhs} requires a positive base"
                        )));
                    }
                    let dexp = differentiate_inner(rhs, var, angle, depth + 1)?;
                    let term = bin(
                        BinOp::Mul,
                        bin(BinOp::Pow, (**lhs).clone(), (**rhs).clone()),
                        call("ln", vec![(**lhs).clone()]),
                    );
                    return Ok(bin(BinOp::Mul, term, dexp));
                }
                // General power u^v: u^v * (v' ln u + v * u'/u).
                let du = differentiate_inner(lhs, var, angle, depth + 1)?;
                let dv = differentiate_inner(rhs, var, angle, depth + 1)?;
                let bracket = bin(
                    BinOp::Add,
                    bin(BinOp::Mul, dv, call("ln", vec![(**lhs).clone()])),
                    bin(
                        BinOp::Mul,
                        (**rhs).clone(),
                        bin(BinOp::Div, du, (**lhs).clone()),
                    ),
                );
                Ok(bin(
                    BinOp::Mul,
                    bin(BinOp::Pow, (**lhs).clone(), (**rhs).clone()),
                    bracket,
                ))
            }
        },
        Expr::Call { name, args } => {
            if args.len() != 1 {
                return Err(CalcError::Unsupported(format!(
                    "differentiation of {name} with {} arguments",
                    args.len()
                )));
            }
            let u = &args[0];
            let du = differentiate_inner(u, var, angle, depth + 1)?;
            let inner: Expr = match name.as_str() {
                "sin" => call("cos", vec![u.clone()]),
                "cos" => neg(call("sin", vec![u.clone()])),
                "tan" => bin(
                    BinOp::Add,
                    num(1),
                    bin(BinOp::Pow, call("tan", vec![u.clone()]), num(2)),
                ),
                "sec" => bin(
                    BinOp::Mul,
                    call("sec", vec![u.clone()]),
                    call("tan", vec![u.clone()]),
                ),
                "csc" => neg(bin(
                    BinOp::Mul,
                    call("csc", vec![u.clone()]),
                    call("cot", vec![u.clone()]),
                )),
                "cot" => neg(bin(BinOp::Pow, call("csc", vec![u.clone()]), num(2))),
                "exp" => call("exp", vec![u.clone()]),
                "ln" => bin(BinOp::Div, num(1), u.clone()),
                "log10" => bin(
                    BinOp::Div,
                    num(1),
                    bin(BinOp::Mul, u.clone(), call("ln", vec![num(10)])),
                ),
                "sqrt" => bin(
                    BinOp::Div,
                    num(1),
                    bin(BinOp::Mul, num(2), call("sqrt", vec![u.clone()])),
                ),
                "asin" => bin(
                    BinOp::Div,
                    num(1),
                    call(
                        "sqrt",
                        vec![bin(BinOp::Sub, num(1), bin(BinOp::Pow, u.clone(), num(2)))],
                    ),
                ),
                "acos" => neg(bin(
                    BinOp::Div,
                    num(1),
                    call(
                        "sqrt",
                        vec![bin(BinOp::Sub, num(1), bin(BinOp::Pow, u.clone(), num(2)))],
                    ),
                )),
                "atan" => bin(
                    BinOp::Div,
                    num(1),
                    bin(BinOp::Add, num(1), bin(BinOp::Pow, u.clone(), num(2))),
                ),
                "arcsec" => bin(
                    BinOp::Div,
                    num(1),
                    bin(
                        BinOp::Mul,
                        call("abs", vec![u.clone()]),
                        call(
                            "sqrt",
                            vec![bin(BinOp::Sub, bin(BinOp::Pow, u.clone(), num(2)), num(1))],
                        ),
                    ),
                ),
                "arccsc" => neg(bin(
                    BinOp::Div,
                    num(1),
                    bin(
                        BinOp::Mul,
                        call("abs", vec![u.clone()]),
                        call(
                            "sqrt",
                            vec![bin(BinOp::Sub, bin(BinOp::Pow, u.clone(), num(2)), num(1))],
                        ),
                    ),
                )),
                "arccot" => neg(bin(
                    BinOp::Div,
                    num(1),
                    bin(BinOp::Add, num(1), bin(BinOp::Pow, u.clone(), num(2))),
                )),
                "sinh" => call("cosh", vec![u.clone()]),
                "cosh" => call("sinh", vec![u.clone()]),
                "tanh" => bin(
                    BinOp::Sub,
                    num(1),
                    bin(BinOp::Pow, call("tanh", vec![u.clone()]), num(2)),
                ),
                "asinh" => bin(
                    BinOp::Div,
                    num(1),
                    call(
                        "sqrt",
                        vec![bin(BinOp::Add, num(1), bin(BinOp::Pow, u.clone(), num(2)))],
                    ),
                ),
                "acosh" => bin(
                    BinOp::Div,
                    num(1),
                    call(
                        "sqrt",
                        vec![bin(BinOp::Sub, bin(BinOp::Pow, u.clone(), num(2)), num(1))],
                    ),
                ),
                "atanh" => bin(
                    BinOp::Div,
                    num(1),
                    bin(BinOp::Sub, num(1), bin(BinOp::Pow, u.clone(), num(2))),
                ),
                "erf" => bin(
                    BinOp::Mul,
                    bin(
                        BinOp::Div,
                        num(2),
                        call("sqrt", vec![Expr::Constant(Constant::Pi)]),
                    ),
                    call("exp", vec![neg(bin(BinOp::Pow, u.clone(), num(2)))]),
                ),
                "erfi" => bin(
                    BinOp::Mul,
                    bin(
                        BinOp::Div,
                        num(2),
                        call("sqrt", vec![Expr::Constant(Constant::Pi)]),
                    ),
                    call("exp", vec![bin(BinOp::Pow, u.clone(), num(2))]),
                ),
                "ei" => bin(BinOp::Div, call("exp", vec![u.clone()]), u.clone()),
                "si" => bin(BinOp::Div, call("sin", vec![u.clone()]), u.clone()),
                "ci" => bin(BinOp::Div, call("cos", vec![u.clone()]), u.clone()),
                "fresnels" => call(
                    "sin",
                    vec![bin(
                        BinOp::Mul,
                        bin(BinOp::Div, Expr::Constant(Constant::Pi), num(2)),
                        bin(BinOp::Pow, u.clone(), num(2)),
                    )],
                ),
                "fresnelc" => call(
                    "cos",
                    vec![bin(
                        BinOp::Mul,
                        bin(BinOp::Div, Expr::Constant(Constant::Pi), num(2)),
                        bin(BinOp::Pow, u.clone(), num(2)),
                    )],
                ),
                "gamma" => bin(
                    BinOp::Mul,
                    call("gamma", vec![u.clone()]),
                    call("digamma", vec![u.clone()]),
                ),
                "lambertw" => bin(
                    BinOp::Div,
                    call("lambertw", vec![u.clone()]),
                    bin(
                        BinOp::Mul,
                        u.clone(),
                        bin(BinOp::Add, num(1), call("lambertw", vec![u.clone()])),
                    ),
                ),
                "abs" => bin(BinOp::Div, u.clone(), call("abs", vec![u.clone()])),
                _ => {
                    return Err(CalcError::Unsupported(format!(
                        "differentiation of unknown function {name}"
                    )))
                }
            };
            let mut result = bin(BinOp::Mul, inner, du);
            // In Degrees mode, trig functions take degrees, so the
            // derivative picks up pi/180; inverse trig returns
            // degrees, so it picks up the reciprocal factor.
            if angle == AngleMode::Degrees {
                let factor = match name.as_str() {
                    "sin" | "cos" | "tan" | "sec" | "csc" | "cot" => {
                        Some(bin(BinOp::Div, Expr::Constant(Constant::Pi), num(180)))
                    }
                    "asin" | "acos" | "atan" | "arcsec" | "arccsc" | "arccot" => {
                        Some(bin(BinOp::Div, num(180), Expr::Constant(Constant::Pi)))
                    }
                    _ => None,
                };
                if let Some(factor) = factor {
                    result = bin(BinOp::Mul, result, factor);
                }
            }
            Ok(result)
        }
        Expr::Text(_) | Expr::Matrix(_) | Expr::Unit(..) => Err(CalcError::Unsupported(
            "differentiation of non-scalar expression".to_string(),
        )),
    }
}

// ---------- integration ----------

#[cfg(test)]
mod tests {
    use super::super::common::test_support::{deep_add_chain, eval_num, p};
    use super::*;
    use crate::eval::eval_f64;
    use std::collections::HashMap;

    #[test]
    fn long_flat_chain_differentiate_is_error() {
        assert!(
            differentiate(&deep_add_chain(), "x").is_err(),
            "differentiate must reject deep chain"
        );
    }

    #[test]
    fn differentiate_power_and_product() {
        assert_eq!(
            differentiate(&p("x ^ 3"), "x").unwrap().to_string(),
            "3 * x ^ 2"
        );
        let d = differentiate(&p("sin(x) * x"), "x").unwrap();
        assert!((eval_num(&d, "x", 0.7) - (0.7f64.cos() * 0.7 + 0.7f64.sin())).abs() < 1e-12);
        assert_eq!(
            differentiate(&p("ln(x)"), "x").unwrap().to_string(),
            "1 / x"
        );
        assert_eq!(differentiate(&p("5"), "x").unwrap().to_string(), "0");
    }

    #[test]
    fn differentiate_degrees_and_abs() {
        // In Degrees mode, d/dx sin(x) = cos(x) * pi/180.
        let d = differentiate_with_angle(&p("sin(x)"), "x", AngleMode::Degrees).unwrap();
        let mut b = HashMap::new();
        b.insert("x".to_string(), 30.0);
        let v = eval_f64(&d, &b, AngleMode::Degrees).unwrap();
        assert!((v - (3.0f64).sqrt() / 2.0 * std::f64::consts::PI / 180.0).abs() < 1e-12);
        // Inverse trig in Degrees mode scales by 180/pi.
        let d = differentiate_with_angle(&p("asin(x)"), "x", AngleMode::Degrees).unwrap();
        let mut b = HashMap::new();
        b.insert("x".to_string(), 0.5);
        let v = eval_f64(&d, &b, AngleMode::Radians).unwrap();
        assert!((v - (180.0 / std::f64::consts::PI) / (0.75f64).sqrt()).abs() < 1e-12);
        // Radians mode is unchanged.
        assert_eq!(
            differentiate_with_angle(&p("sin(x)"), "x", AngleMode::Radians)
                .unwrap()
                .to_string(),
            "cos(x)"
        );
        // abs differentiates to u/abs(u) * du.
        assert_eq!(
            differentiate(&p("abs(x)"), "x").unwrap().to_string(),
            "x / abs(x)"
        );
        let d = differentiate(&p("abs(2 * x - 1)"), "x").unwrap();
        assert!((eval_num(&d, "x", 2.0) - 2.0).abs() < 1e-12);
        let d = differentiate(&p("abs(x ^ 2)"), "x").unwrap();
        assert!((eval_num(&d, "x", 2.0) - 4.0).abs() < 1e-12);
        // tan derivative is 1 + tan^2 (not 2 + tan^2).
        let d = differentiate(&p("tan(x)"), "x").unwrap();
        assert!((eval_num(&d, "x", 0.7) - 1.0 / 0.7f64.cos().powi(2)).abs() < 1e-12);
    }

    #[test]
    fn differentiate_reciprocal_inverse_trig() {
        // d/dx arcsec(x) = 1 / (|x| * sqrt(x^2 - 1))
        let d = differentiate(&p("arcsec(x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 2.0) - 1.0 / (2.0 * 3.0f64.sqrt())).abs() < 1e-12,
            "arcsec derivative at 2: {d}"
        );
        // d/dx arccsc(x) = -1 / (|x| * sqrt(x^2 - 1))
        let d = differentiate(&p("arccsc(x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 2.0) + 1.0 / (2.0 * 3.0f64.sqrt())).abs() < 1e-12,
            "arccsc derivative at 2: {d}"
        );
        // d/dx arccot(x) = -1 / (1 + x^2)
        let d = differentiate(&p("arccot(x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 1.0) + 0.5).abs() < 1e-12,
            "arccot derivative at 1: {d}"
        );
        // Chain rule: d/dx arcsec(2*x) at x=1 is 2 / (2 * sqrt(3)).
        let d = differentiate(&p("arcsec(2 * x)"), "x").unwrap();
        assert!((eval_num(&d, "x", 1.0) - 1.0 / 3.0f64.sqrt()).abs() < 1e-12);
    }

    #[test]
    fn differentiate_log_via_ln_normalization() {
        // The parser rewrites log(x) to ln(x), so the CAS sees ln.
        assert_eq!(
            differentiate(&p("log(x)"), "x").unwrap().to_string(),
            "1 / x"
        );
        let d = differentiate(&p("log(x, 2)"), "x").unwrap();
        assert!((eval_num(&d, "x", 2.0) - 1.0 / (2.0 * 2f64.ln())).abs() < 1e-12);
    }

    #[test]
    fn differentiate_constant_base_power_requires_positive_base() {
        assert!(differentiate(&p("(-2) ^ x"), "x").is_err());
        assert!(differentiate(&p("0 ^ x"), "x").is_err());
        assert!(differentiate(&p("2 ^ x"), "x").is_ok());
    }

    #[test]
    fn differentiate_quotient_rule() {
        // d/dx [x^2 / (x + 1)] = (2x(x+1) - x^2) / (x+1)^2 = (x^2 + 2x) / (x+1)^2.
        let d = differentiate(&p("x ^ 2 / (x + 1)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 1.0) - 3.0 / 4.0).abs() < 1e-12,
            "quotient at 1: {d}"
        );
        assert!(
            (eval_num(&d, "x", 2.0) - 8.0 / 9.0).abs() < 1e-12,
            "quotient at 2: {d}"
        );
        // d/dx [1 / x] = -1 / x^2.
        let d = differentiate(&p("1 / x"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 2.0) + 0.25).abs() < 1e-12,
            "1/x at 2: {d}"
        );
        // d/dx [sin(x) / x] = (x cos x - sin x) / x^2.
        let d = differentiate(&p("sin(x) / x"), "x").unwrap();
        let expected = 1.0f64.cos() - 1.0f64.sin();
        assert!(
            (eval_num(&d, "x", 1.0) - expected).abs() < 1e-12,
            "sin/x at 1: {d}"
        );
    }

    #[test]
    fn differentiate_chain_rule_composites() {
        // d/dx exp(2x) = 2 exp(2x).
        let d = differentiate(&p("exp(2 * x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 0.5) - 2.0 * (1.0f64).exp()).abs() < 1e-12,
            "exp(2x) at 0.5: {d}"
        );
        // d/dx ln(3x) = 1/x.
        let d = differentiate(&p("ln(3 * x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 2.0) - 0.5).abs() < 1e-12,
            "ln(3x) at 2: {d}"
        );
        // d/dx sin(2x) = 2 cos(2x).
        let d = differentiate(&p("sin(2 * x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 0.3) - 2.0 * (0.6f64).cos()).abs() < 1e-12,
            "sin(2x) at 0.3: {d}"
        );
        // d/dx cos(x^2) = -2x sin(x^2).
        let d = differentiate(&p("cos(x ^ 2)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 1.5) - (-3.0 * (2.25f64).sin())).abs() < 1e-12,
            "cos(x^2) at 1.5: {d}"
        );
        // d/dx (x^2 + 1)^3 = 6x (x^2 + 1)^2.
        let d = differentiate(&p("(x ^ 2 + 1) ^ 3"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 2.0) - 12.0 * 25.0).abs() < 1e-12,
            "(x^2+1)^3 at 2: {d}"
        );
        // d/dx sqrt(2x + 1) = 1 / sqrt(2x + 1).
        let d = differentiate(&p("sqrt(2 * x + 1)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 4.0) - 1.0 / 3.0).abs() < 1e-12,
            "sqrt(2x+1) at 4: {d}"
        );
    }

    #[test]
    fn differentiate_reciprocal_and_hyperbolic_chain() {
        // d/dx sec(x) = sec(x) tan(x).
        let d = differentiate(&p("sec(x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 0.5) - (0.5f64.cos().recip() * 0.5f64.tan())).abs() < 1e-12,
            "sec at 0.5: {d}"
        );
        // d/dx csc(x) = -csc(x) cot(x).
        let d = differentiate(&p("csc(x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 0.5) + (0.5f64.sin().recip() / 0.5f64.tan())).abs() < 1e-12,
            "csc at 0.5: {d}"
        );
        // d/dx cot(x) = -csc^2(x).
        let d = differentiate(&p("cot(x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 0.5) + 1.0 / 0.5f64.sin().powi(2)).abs() < 1e-12,
            "cot at 0.5: {d}"
        );
        // d/dx sinh(2x) = 2 cosh(2x).
        let d = differentiate(&p("sinh(2 * x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 0.4) - 2.0 * (0.8f64).cosh()).abs() < 1e-12,
            "sinh(2x) at 0.4: {d}"
        );
        // d/dx tanh(x) = 1 - tanh^2(x).
        let d = differentiate(&p("tanh(x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 0.7) - (1.0 - 0.7f64.tanh().powi(2))).abs() < 1e-12,
            "tanh at 0.7: {d}"
        );
    }
}
