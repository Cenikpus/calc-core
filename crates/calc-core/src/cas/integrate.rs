//! Integration (`integrate` and its antiderivative helpers).

use super::common::{
    bin, call, const_value, exponent_rational, is_number, is_one, neg, num, rat, rational_is_one,
    rational_is_zero, rational_parts, rational_to_f64, vexpr, MAX_CAS_DEPTH,
};
use super::diff::differentiate_inner;
use super::poly::{linear_argument, poly_divmod, poly_from_expr, poly_to_expr, substitute_var};
use super::simplify::{partial_fractions, simplify, split_term, sqrt_rational};
use crate::error::CalcError;
use crate::eval::AngleMode;
use crate::expr::{BinOp, Constant, Expr};
use crate::number::Rational;

pub fn integrate(expr: &Expr, var: &str) -> Result<Expr, CalcError> {
    let result = integrate_inner(expr, var)?;
    simplify(&result)
}

/// General substitution for `f(u) * du/dx`: when one factor is a
/// function of an inner expression `u` and the other factor is a
/// constant multiple of `du/dx`, integrate `f` with respect to `u`
/// and substitute back.
fn try_substitution(
    l: &Expr,
    r: &Expr,
    var: &str,
    depth: usize,
) -> Result<Option<Expr>, CalcError> {
    for (outer, other) in [(l, r), (r, l)] {
        let (inner, base) = match outer {
            Expr::Call { name, args } if args.len() == 1 => {
                (args[0].clone(), call(name, vec![vexpr(var)]))
            }
            Expr::BinOp {
                op: BinOp::Pow,
                lhs,
                rhs,
            } => {
                if let Some((p, q)) = is_number(rhs).and_then(|r| rational_parts(&r)) {
                    if q == 1 && (1..=64).contains(&p) {
                        (
                            (**lhs).clone(),
                            bin(BinOp::Pow, vexpr(var), (**rhs).clone()),
                        )
                    } else {
                        continue;
                    }
                } else {
                    continue;
                }
            }
            _ => continue,
        };
        let du = simplify(&differentiate_inner(&inner, var, AngleMode::Radians, 0)?)?;
        // other == c * du, comparing (coefficient, base) pairs.
        let (dc, dbase) = split_term(&du);
        if rational_is_zero(&dc) {
            continue;
        }
        let (oc, obase) = split_term(other);
        if dbase != obase {
            continue;
        }
        let c = oc.div(&dc)?;
        if rational_is_zero(&c) {
            continue;
        }
        let antiderivative = integrate_inner_d(&base, var, depth + 1)?;
        let substituted = substitute_var(&antiderivative, var, &inner);
        return Ok(Some(if rational_is_one(&c) {
            substituted
        } else {
            bin(BinOp::Div, substituted, rat(c))
        }));
    }
    Ok(None)
}

/// Integration by parts for `u * dv` where `u` is a polynomial in
/// `var` and `dv` is a single-argument call: `u*V - int(V * du)`.
/// The derivative lowers the polynomial degree, so recursion ends.
fn try_by_parts(l: &Expr, r: &Expr, var: &str, depth: usize) -> Result<Option<Expr>, CalcError> {
    if depth >= 6 {
        return Ok(None);
    }
    for (u, dv) in [(l, r), (r, l)] {
        // One side must be a polynomial in var (its antiderivative
        // or derivative is then straightforward); the other may be
        // any integrable expression.
        let u_poly = matches!(poly_from_expr(u), Ok(Some(p)) if p.var == var && p.degree() >= 1);
        let dv_poly = matches!(poly_from_expr(dv), Ok(Some(p)) if p.var == var && p.degree() >= 1);
        if !u_poly && !dv_poly {
            continue;
        }
        if !u_poly && !matches!(u, Expr::Call { .. } | Expr::Neg(_)) {
            continue;
        }
        let (dv, dv_sign) = match dv {
            Expr::Neg(inner) if matches!(inner.as_ref(), Expr::Call { args, .. } if args.len() == 1) => {
                (&**inner, -1.0)
            }
            Expr::Call { args, .. } if args.len() == 1 => (dv, 1.0),
            _ => (dv, 1.0),
        };
        let Ok(mut v) = integrate_inner_d(dv, var, depth + 1) else {
            continue;
        };
        if dv_sign < 0.0 {
            v = neg(v);
        }
        let Ok(du) = differentiate_inner(u, var, AngleMode::Radians, 0).and_then(|d| simplify(&d))
        else {
            continue;
        };
        // Simplify V*du first: e.g. (x^2/2) * (1/x) becomes x/2.
        let inner_expr = simplify(&bin(BinOp::Mul, v.clone(), du.clone()))
            .unwrap_or_else(|_| bin(BinOp::Mul, v.clone(), du.clone()));
        let Ok(inner) = integrate_inner_d(&inner_expr, var, depth + 1) else {
            continue;
        };
        return Ok(Some(bin(BinOp::Sub, bin(BinOp::Mul, u.clone(), v), inner)));
    }
    Ok(None)
}

/// Antiderivative of a product of two trig/hyperbolic functions of
/// the same argument `u` (possibly a linear expression in `var`).
fn try_trig_product(l: &Expr, r: &Expr, var: &str) -> Result<Option<Expr>, CalcError> {
    let (Expr::Call { name: n1, args: a1 }, Expr::Call { name: n2, args: a2 }) = (l, r) else {
        return Ok(None);
    };
    if a1.len() != 1 || a2.len() != 1 || a1[0] != a2[0] {
        return Ok(None);
    }
    let u = vexpr(var);
    let two_u = bin(BinOp::Mul, num(2), u.clone());
    let pair = |a: &str, b: &str| {
        (n1.as_str() == a && n2.as_str() == b) || (n1.as_str() == b && n2.as_str() == a)
    };
    let bare: Option<Expr> = if pair("sin", "cos") {
        Some(bin(BinOp::Div, neg(call("cos", vec![two_u])), num(4)))
    } else if pair("sin", "sin") {
        Some(bin(
            BinOp::Sub,
            bin(BinOp::Div, u.clone(), num(2)),
            bin(BinOp::Div, call("sin", vec![two_u]), num(4)),
        ))
    } else if pair("cos", "cos") {
        Some(bin(
            BinOp::Add,
            bin(BinOp::Div, u.clone(), num(2)),
            bin(BinOp::Div, call("sin", vec![two_u]), num(4)),
        ))
    } else if pair("sin", "tan") {
        Some(neg(call(
            "ln",
            vec![call("abs", vec![call("cos", vec![u])])],
        )))
    } else if pair("cos", "tan") || pair("sin", "cot") {
        Some(call("sin", vec![u]))
    } else if pair("tan", "cot") || pair("sec", "cos") || pair("csc", "sin") {
        Some(u)
    } else if pair("sec", "tan") {
        Some(call(
            "ln",
            vec![call(
                "abs",
                vec![bin(
                    BinOp::Add,
                    call("sec", vec![u.clone()]),
                    call("tan", vec![u]),
                )],
            )],
        ))
    } else if pair("csc", "cot") {
        Some(neg(call(
            "ln",
            vec![call(
                "abs",
                vec![bin(
                    BinOp::Sub,
                    call("csc", vec![u.clone()]),
                    call("cot", vec![u]),
                )],
            )],
        )))
    } else if pair("sinh", "cosh") {
        Some(bin(BinOp::Div, call("cosh", vec![two_u]), num(4)))
    } else if pair("sinh", "sinh") {
        Some(bin(
            BinOp::Sub,
            bin(BinOp::Div, call("cosh", vec![two_u]), num(4)),
            bin(BinOp::Div, u.clone(), num(2)),
        ))
    } else if pair("cosh", "cosh") {
        Some(bin(
            BinOp::Add,
            bin(BinOp::Div, call("cosh", vec![two_u]), num(4)),
            bin(BinOp::Div, u.clone(), num(2)),
        ))
    } else if pair("tanh", "cosh") {
        Some(call("sinh", vec![u]))
    } else {
        None
    };
    let Some(bare) = bare else {
        return Ok(None);
    };
    if matches!(a1[0], Expr::Variable(ref n) if n == var) {
        return Ok(Some(bare));
    }
    if let Some((a, _)) = linear_argument(&a1[0], var) {
        if !rational_is_zero(&a) {
            return Ok(Some(bin(
                BinOp::Div,
                substitute_var(&bare, var, &a1[0]),
                rat(a),
            )));
        }
    }
    Ok(None)
}

/// Antiderivative of `exp(a*var + c) * trig(b*var + d)` for sin/cos
/// and of `exp(a*var + c) * exp(b*var + d)`, using the standard
/// formulas. `a` and `b` must be nonzero rationals.
/// Decompose a call `name(a*var + c)` into `(name, a, c)`.
fn linear_call_parts<'a>(e: &'a Expr, var: &str) -> Option<(&'a str, Rational, Rational)> {
    if let Expr::Call { name, args } = e {
        if args.len() == 1 {
            if let Some((a, b)) = linear_argument(&args[0], var) {
                if let Some(bv) = const_value(&b) {
                    if !rational_is_zero(&a) {
                        return Some((name.as_str(), a, bv));
                    }
                }
            }
        }
    }
    None
}

fn try_exp_trig_product(l: &Expr, r: &Expr, var: &str) -> Result<Option<Expr>, CalcError> {
    let (Some((n1, a1, c1)), Some((n2, a2, c2))) =
        (linear_call_parts(l, var), linear_call_parts(r, var))
    else {
        return Ok(None);
    };
    let linear = |coeff: &Rational, constant: &Rational| -> Expr {
        bin(
            BinOp::Add,
            bin(BinOp::Mul, rat(coeff.clone()), vexpr(var)),
            rat(constant.clone()),
        )
    };
    if n1 == "exp" && n2 == "exp" {
        let total = a1.add(&a2)?;
        let arg = linear(&total, &c1.add(&c2)?);
        return Ok(Some(if rational_is_zero(&total) {
            bin(BinOp::Mul, rat(c1.add(&c2)?), vexpr(var))
        } else {
            bin(BinOp::Div, call("exp", vec![arg]), rat(total))
        }));
    }
    let (a, c0, trig_name, b, d0) = if n1 == "exp" && matches!(n2, "sin" | "cos") {
        (a1, c1, n2, a2, c2)
    } else if n2 == "exp" && matches!(n1, "sin" | "cos") {
        (a2, c2, n1, a1, c1)
    } else {
        return Ok(None);
    };
    let exp_arg = linear(&a, &c0);
    let trig_arg = linear(&b, &d0);
    let denom = a.mul(&a)?.add(&b.mul(&b)?)?;
    let numerator = if trig_name == "sin" {
        bin(
            BinOp::Sub,
            bin(
                BinOp::Mul,
                rat(a.clone()),
                call("sin", vec![trig_arg.clone()]),
            ),
            bin(BinOp::Mul, rat(b.clone()), call("cos", vec![trig_arg])),
        )
    } else {
        bin(
            BinOp::Add,
            bin(
                BinOp::Mul,
                rat(a.clone()),
                call("cos", vec![trig_arg.clone()]),
            ),
            bin(BinOp::Mul, rat(b.clone()), call("sin", vec![trig_arg])),
        )
    };
    Ok(Some(bin(
        BinOp::Div,
        bin(BinOp::Mul, call("exp", vec![exp_arg]), numerator),
        rat(denom),
    )))
}

fn integrate_inner(expr: &Expr, var: &str) -> Result<Expr, CalcError> {
    integrate_inner_d(expr, var, 0)
}

fn integrate_inner_d(expr: &Expr, var: &str, depth: usize) -> Result<Expr, CalcError> {
    if depth > MAX_CAS_DEPTH {
        return Err(CalcError::RecursionLimit);
    }
    match expr {
        Expr::Number(_) => Ok(bin(BinOp::Mul, expr.clone(), vexpr(var))),
        Expr::Variable(name) => {
            if name == var {
                Ok(bin(BinOp::Div, bin(BinOp::Pow, vexpr(var), num(2)), num(2)))
            } else {
                Ok(bin(BinOp::Mul, expr.clone(), vexpr(var)))
            }
        }
        Expr::Constant(_) => Ok(bin(BinOp::Mul, expr.clone(), vexpr(var))),
        Expr::Neg(inner) => Ok(neg(integrate_inner_d(inner, var, depth + 1)?)),
        Expr::BinOp {
            op: BinOp::Add,
            lhs,
            rhs,
        } => Ok(bin(
            BinOp::Add,
            integrate_inner_d(lhs, var, depth + 1)?,
            integrate_inner_d(rhs, var, depth + 1)?,
        )),
        Expr::BinOp {
            op: BinOp::Sub,
            lhs,
            rhs,
        } => Ok(bin(
            BinOp::Sub,
            integrate_inner_d(lhs, var, depth + 1)?,
            integrate_inner_d(rhs, var, depth + 1)?,
        )),
        Expr::BinOp {
            op: BinOp::Mul,
            lhs,
            rhs,
        } => {
            // Constant multiple: integrate one side, keep the constant.
            if const_value(lhs).is_some() {
                return Ok(bin(
                    BinOp::Mul,
                    (**lhs).clone(),
                    integrate_inner_d(rhs, var, depth + 1)?,
                ));
            }
            if const_value(rhs).is_some() {
                return Ok(bin(
                    BinOp::Mul,
                    (**rhs).clone(),
                    integrate_inner_d(lhs, var, depth + 1)?,
                ));
            }
            if let Some(simplified) = try_substitution(lhs, rhs, var, depth)? {
                return Ok(simplified);
            }
            if let Some(simplified) = try_by_parts(lhs, rhs, var, depth)? {
                return Ok(simplified);
            }
            if let Some(simplified) = try_trig_product(lhs, rhs, var)? {
                return Ok(simplified);
            }
            if let Some(simplified) = try_exp_trig_product(lhs, rhs, var)? {
                return Ok(simplified);
            }
            Err(CalcError::Unsupported(format!(
                "integration of product: {expr}"
            )))
        }
        Expr::BinOp {
            op: BinOp::Pow,
            lhs,
            rhs,
        } => {
            // x^(p/q): q/(p+q) * x^((p+q)/q), or ln(x) when p/q = -1.
            // The exponent may be a literal or a `p / q` division.
            if matches!(lhs.as_ref(), Expr::Variable(n) if n == var) {
                let exponent = exponent_rational(rhs);
                if let Some((p, q)) = exponent {
                    if q > 0 && (-64..=64).contains(&p) && q <= 64 {
                        if p == -q {
                            return Ok(call("ln", vec![vexpr(var)]));
                        }
                        return Ok(bin(
                            BinOp::Mul,
                            rat(Rational::from_i64(q, p + q)?),
                            bin(BinOp::Pow, vexpr(var), rat(Rational::from_i64(p + q, q)?)),
                        ));
                    }
                }
            }
            // (a*var + b)^n: (a*var + b)^(n+1) / (a*(n+1)),
            // or ln(a*var + b)/a when n = -1.
            if let Some((a, b)) = linear_argument(lhs, var) {
                if !rational_is_zero(&a)
                    && const_value(&b).is_some()
                    && matches!(lhs.as_ref(), Expr::BinOp { .. } | Expr::Variable(_))
                {
                    if let Some((p, q)) = const_value(rhs).and_then(|r| rational_parts(&r)) {
                        if q == 1 && (-32..=32).contains(&p) && p != 0 {
                            if p == -1 {
                                return Ok(bin(
                                    BinOp::Div,
                                    call("ln", vec![(**lhs).clone()]),
                                    rat(a),
                                ));
                            }
                            let np1 = Rational::from_i64(p + 1, 1).unwrap();
                            return Ok(bin(
                                BinOp::Div,
                                bin(BinOp::Pow, (**lhs).clone(), rat(np1.clone())),
                                bin(BinOp::Mul, rat(a), rat(np1)),
                            ));
                        }
                    }
                }
            }
            // Trig/hyperbolic squares: sin^2, cos^2, tan^2, sec^2,
            // csc^2, cot^2, sinh^2, cosh^2, tanh^2 (linear args too).
            if let Expr::Call { name, args } = &**lhs {
                if args.len() == 1
                    && const_value(rhs).is_some_and(|r| r.as_i64() == Some(2))
                    && matches!(
                        name.as_str(),
                        "sin" | "cos" | "tan" | "sec" | "csc" | "cot" | "sinh" | "cosh" | "tanh"
                    )
                {
                    let two_x = bin(BinOp::Mul, num(2), vexpr(var));
                    let bare = match name.as_str() {
                        "sin" => bin(
                            BinOp::Sub,
                            bin(BinOp::Div, vexpr(var), num(2)),
                            bin(BinOp::Div, call("sin", vec![two_x]), num(4)),
                        ),
                        "cos" => bin(
                            BinOp::Add,
                            bin(BinOp::Div, vexpr(var), num(2)),
                            bin(BinOp::Div, call("sin", vec![two_x]), num(4)),
                        ),
                        "tan" => bin(BinOp::Sub, call("tan", vec![vexpr(var)]), vexpr(var)),
                        "sec" => call("tan", vec![vexpr(var)]),
                        "csc" => neg(call("cot", vec![vexpr(var)])),
                        "cot" => bin(BinOp::Sub, neg(call("cot", vec![vexpr(var)])), vexpr(var)),
                        "sinh" => bin(
                            BinOp::Sub,
                            bin(BinOp::Div, call("sinh", vec![two_x]), num(4)),
                            bin(BinOp::Div, vexpr(var), num(2)),
                        ),
                        "cosh" => bin(
                            BinOp::Add,
                            bin(BinOp::Div, call("sinh", vec![two_x]), num(4)),
                            bin(BinOp::Div, vexpr(var), num(2)),
                        ),
                        "tanh" => bin(BinOp::Sub, vexpr(var), call("tanh", vec![vexpr(var)])),
                        _ => unreachable!(),
                    };
                    if matches!(args[0], Expr::Variable(ref n) if n == var) {
                        return Ok(bare);
                    }
                    if let Some((a, _)) = linear_argument(&args[0], var) {
                        if !rational_is_zero(&a) {
                            return Ok(bin(
                                BinOp::Div,
                                substitute_var(&bare, var, &args[0]),
                                rat(a),
                            ));
                        }
                    }
                }
            }
            // a^x
            if is_number(lhs).is_some() && matches!(rhs.as_ref(), Expr::Variable(n) if n == var) {
                return Ok(bin(
                    BinOp::Div,
                    bin(BinOp::Pow, (**lhs).clone(), vexpr(var)),
                    call("ln", vec![(**lhs).clone()]),
                ));
            }
            // sqrt(x) = x^(1/2)
            if matches!(lhs.as_ref(), Expr::Variable(n) if n == var)
                && matches!(rhs.as_ref(), Expr::Number(r) if r.to_string() == "1/2")
            {
                return Ok(bin(
                    BinOp::Mul,
                    rat(Rational::from_i64(2, 3).unwrap()),
                    bin(
                        BinOp::Pow,
                        vexpr(var),
                        rat(Rational::from_i64(3, 2).unwrap()),
                    ),
                ));
            }
            // (quadratic radicand)^(1/2): trig substitution.
            if const_value(rhs).is_some_and(|r| r.to_string() == "1/2") {
                if let Some(f) = trig_sub_antiderivative(lhs, var, None)? {
                    return Ok(f);
                }
            }
            // (quadratic radicand)^(-1/2): reciprocal trig substitution.
            if const_value(rhs).is_some_and(|r| r.to_string() == "-1/2") {
                if let Some(f) =
                    trig_sub_antiderivative(lhs, var, Some(&Rational::from_i64(1, 1).unwrap()))?
                {
                    return Ok(f);
                }
                if let Some(f) = quadratic_sqrt_antiderivative(lhs, var, true)? {
                    return Ok(f);
                }
            }
            Err(CalcError::Unsupported(format!(
                "integration of power: {expr}"
            )))
        }
        Expr::BinOp {
            op: BinOp::Div,
            lhs,
            rhs,
        } => {
            // 1 / x
            if is_one(lhs) && matches!(rhs.as_ref(), Expr::Variable(n) if n == var) {
                return Ok(call("ln", vec![vexpr(var)]));
            }
            // exp(x)/x, sin(x)/x, cos(x)/x.
            if matches!(rhs.as_ref(), Expr::Variable(n) if n == var) {
                if let Expr::Call { name, args } = &**lhs {
                    if args.len() == 1 && matches!(args[0], Expr::Variable(ref n) if n == var) {
                        match name.as_str() {
                            "exp" => return Ok(call("ei", vec![vexpr(var)])),
                            "sin" => return Ok(call("si", vec![vexpr(var)])),
                            "cos" => return Ok(call("ci", vec![vexpr(var)])),
                            _ => {}
                        }
                    }
                }
            }
            // const / (x^2 + a^2): (c/a) * atan(x/a);
            // const / (x^2 - a^2) and const / (a^2 - x^2):
            // (c/a) * atanh(x/a).
            if let Some(c) = const_value(lhs) {
                if let Expr::BinOp { op, lhs: d, rhs: e } = &**rhs {
                    if matches!(op, BinOp::Add | BinOp::Sub) {
                        let (var_sq, other, fname) = if matches!(
                            d.as_ref(),
                            Expr::BinOp {
                                op: BinOp::Pow,
                                lhs,
                                rhs,
                            } if matches!(lhs.as_ref(), Expr::Variable(n) if n == var)
                                && matches!(rhs.as_ref(), Expr::Number(r) if r.as_i64() == Some(2))
                        ) {
                            (true, e, if *op == BinOp::Add { "atan" } else { "atanh" })
                        } else if matches!(
                            e.as_ref(),
                            Expr::BinOp {
                                op: BinOp::Pow,
                                lhs,
                                rhs,
                            } if matches!(lhs.as_ref(), Expr::Variable(n) if n == var)
                                && matches!(rhs.as_ref(), Expr::Number(r) if r.as_i64() == Some(2))
                        ) {
                            (true, d, if *op == BinOp::Add { "atan" } else { "atanh" })
                        } else {
                            (false, d, "")
                        };
                        if var_sq {
                            if let Some(a2) = const_value(other) {
                                if !a2.to_string().starts_with('-') && !rational_is_zero(&a2) {
                                    if let Some(a) = a_expr_from_a2(&a2) {
                                        if fname == "atan" {
                                            return Ok(bin(
                                                BinOp::Mul,
                                                bin(BinOp::Div, rat(c), a.clone()),
                                                call("atan", vec![bin(BinOp::Div, vexpr(var), a)]),
                                            ));
                                        }
                                        // Subtraction form: (c/2a) *
                                        // ln|(x - a)/(x + a)| (valid
                                        // for all x != +/-a).
                                        let ratio = if matches!(
                                            d.as_ref(),
                                            Expr::BinOp { op: BinOp::Pow, .. }
                                        ) {
                                            bin(
                                                BinOp::Div,
                                                bin(BinOp::Sub, vexpr(var), a.clone()),
                                                bin(BinOp::Add, vexpr(var), a.clone()),
                                            )
                                        } else {
                                            bin(
                                                BinOp::Div,
                                                bin(BinOp::Add, vexpr(var), a.clone()),
                                                bin(BinOp::Sub, a.clone(), vexpr(var)),
                                            )
                                        };
                                        return Ok(bin(
                                            BinOp::Mul,
                                            bin(BinOp::Div, rat(c), bin(BinOp::Mul, num(2), a)),
                                            call("ln", vec![call("abs", vec![ratio])]),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // Numerator over sqrt(quadratic radicand): trig substitution.
            {
                let inner = match &**rhs {
                    Expr::Call { name, args } if name == "sqrt" && args.len() == 1 => {
                        Some(args[0].clone())
                    }
                    Expr::BinOp {
                        op: BinOp::Pow,
                        lhs: base,
                        rhs: e,
                    } => {
                        if const_value(e).is_some_and(|r| r.to_string() == "1/2") {
                            Some((**base).clone())
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(inner) = inner {
                    if let Some(c) = const_value(lhs) {
                        if let Some(f) = trig_sub_antiderivative(&inner, var, Some(&c))? {
                            return Ok(f);
                        }
                        if let Some(f) = quadratic_sqrt_antiderivative(&inner, var, true)? {
                            return Ok(f);
                        }
                    }
                    // x / sqrt(radicand) and x^2 / sqrt(radicand)
                    // for the three standard radicand shapes.
                    if let Some((coeff, power)) = poly_numerator_degree(lhs, var) {
                        if let Some((kind, a2)) = radicand_pattern(&inner, var) {
                            if let Some(a) = a_expr_from_a2(&a2) {
                                let sqrt_inner = call("sqrt", vec![inner.clone()]);
                                let fname = match kind {
                                    RadKind::Minus => "asin",
                                    RadKind::Plus => "asinh",
                                    RadKind::Diff => "acosh",
                                };
                                let f = call(fname, vec![bin(BinOp::Div, vexpr(var), a)]);
                                let result = match (kind, power) {
                                    (RadKind::Minus, 1) => {
                                        bin(BinOp::Mul, rat(coeff.clone().neg()), sqrt_inner)
                                    }
                                    (RadKind::Minus, 2) => bin(
                                        BinOp::Div,
                                        bin(
                                            BinOp::Sub,
                                            bin(BinOp::Mul, rat(a2), f),
                                            bin(BinOp::Mul, vexpr(var), sqrt_inner),
                                        ),
                                        num(2),
                                    ),
                                    (RadKind::Plus, 1) => {
                                        bin(BinOp::Mul, rat(coeff.clone()), sqrt_inner)
                                    }
                                    (RadKind::Plus, 2) => bin(
                                        BinOp::Div,
                                        bin(
                                            BinOp::Sub,
                                            bin(BinOp::Mul, vexpr(var), sqrt_inner),
                                            bin(BinOp::Mul, rat(a2), f),
                                        ),
                                        num(2),
                                    ),
                                    (RadKind::Diff, 1) => {
                                        bin(BinOp::Mul, rat(coeff.clone()), sqrt_inner)
                                    }
                                    (RadKind::Diff, 2) => bin(
                                        BinOp::Div,
                                        bin(
                                            BinOp::Add,
                                            bin(BinOp::Mul, vexpr(var), sqrt_inner),
                                            bin(BinOp::Mul, rat(a2), f),
                                        ),
                                        num(2),
                                    ),
                                    _ => unreachable!(),
                                };
                                let result = if power == 2 && !rational_is_one(&coeff) {
                                    bin(BinOp::Mul, rat(coeff), result)
                                } else {
                                    result
                                };
                                return Ok(result);
                            }
                        }
                    }
                }
            }
            // numerator / numeric constant: integrate the numerator, then divide.
            if let Some(c) = const_value(rhs) {
                return Ok(bin(
                    BinOp::Div,
                    integrate_inner_d(lhs, var, depth + 1)?,
                    rat(c),
                ));
            }
            // const / (a*var + b): (c/a) * ln(a*var + b).
            if let Some(c) = const_value(lhs) {
                if let Some((a, b)) = linear_argument(rhs, var) {
                    if const_value(&b).is_some() && !rational_is_zero(&a) {
                        let coeff = c.div(&a)?;
                        return Ok(if rational_is_one(&coeff) {
                            call("ln", vec![(**rhs).clone()])
                        } else {
                            bin(BinOp::Mul, rat(coeff), call("ln", vec![(**rhs).clone()]))
                        });
                    }
                }
            }
            // Partial fractions: decompose p(x)/q(x) (deg q >= 2),
            // then integrate each linear term. Improper quotients
            // get polynomial division first.
            if let (Ok(Some(p)), Ok(Some(q))) = (poly_from_expr(lhs), poly_from_expr(rhs)) {
                if q.var == var && !p.var.is_empty() && p.var == q.var && q.degree() >= 1 {
                    if q.degree() >= 2 && p.degree() < q.degree() {
                        if let Ok(Some(decomposed)) = partial_fractions(lhs, rhs) {
                            // A decomposition identical to the input
                            // (single irreducible-quadratic term) would
                            // recurse forever; fall through instead.
                            if decomposed != bin(BinOp::Div, (**lhs).clone(), (**rhs).clone()) {
                                return integrate_inner_d(&decomposed, var, depth + 1);
                            }
                        }
                    }
                    if p.degree() >= q.degree() {
                        if let Ok((quot, rem)) = poly_divmod(&p, &q) {
                            let mut result =
                                integrate_inner_d(&poly_to_expr(&quot), var, depth + 1)?;
                            if !rem.coeffs.iter().all(rational_is_zero) {
                                let rem_integral = integrate_inner_d(
                                    &bin(BinOp::Div, poly_to_expr(&rem), poly_to_expr(&q)),
                                    var,
                                    depth + 1,
                                )?;
                                result = bin(BinOp::Add, result, rem_integral);
                            }
                            return Ok(result);
                        }
                    }
                }
            }
            // Linear numerator over a quadratic denominator:
            // write p(x) = A * q'(x) + B, then integrate
            // A * ln(q(x)) + B * (antiderivative of 1/q(x)).
            if let (Ok(Some(p)), Ok(Some(q))) = (poly_from_expr(lhs), poly_from_expr(rhs)) {
                if q.var == var && p.var == q.var && q.degree() == 2 && p.degree() <= 1 {
                    let (q1, q2) = (
                        q.coeffs
                            .get(1)
                            .cloned()
                            .unwrap_or_else(|| Rational::from_i64(0, 1).unwrap()),
                        q.coeffs
                            .get(2)
                            .cloned()
                            .unwrap_or_else(|| Rational::from_i64(0, 1).unwrap()),
                    );
                    let (p0, p1) = (
                        p.coeffs
                            .first()
                            .cloned()
                            .unwrap_or_else(|| Rational::from_i64(0, 1).unwrap()),
                        p.coeffs
                            .get(1)
                            .cloned()
                            .unwrap_or_else(|| Rational::from_i64(0, 1).unwrap()),
                    );
                    if !rational_is_zero(&q2) {
                        let a_coeff = p1.div(&q2.mul(&Rational::from_i64(2, 1).unwrap())?)?;
                        let b_coeff = p0.sub(&a_coeff.mul(&q1)?)?;
                        let mut result: Option<Expr> = None;
                        if !rational_is_zero(&a_coeff) {
                            let term = if rational_is_one(&a_coeff) {
                                call("ln", vec![(**rhs).clone()])
                            } else {
                                bin(BinOp::Mul, rat(a_coeff), call("ln", vec![(**rhs).clone()]))
                            };
                            result = Some(term);
                        }
                        if !rational_is_zero(&b_coeff) {
                            let inv = quadratic_denominator_antiderivative(
                                rhs,
                                var,
                                &Rational::from_i64(1, 1).unwrap(),
                            )?;
                            if let Some(inv) = inv {
                                let term = if rational_is_one(&b_coeff) {
                                    inv
                                } else {
                                    bin(BinOp::Mul, rat(b_coeff), inv)
                                };
                                result = Some(match result {
                                    None => term,
                                    Some(prev) => bin(BinOp::Add, prev, term),
                                });
                            }
                        }
                        if let Some(result) = result {
                            return Ok(result);
                        }
                    }
                }
            }
            // General quadratic denominator: complete the square.
            if let Some(c) = const_value(lhs) {
                if let Some(f) = quadratic_denominator_antiderivative(rhs, var, &c)? {
                    return Ok(f);
                }
            }
            Err(CalcError::Unsupported(format!(
                "integration of quotient: {expr}"
            )))
        }
        Expr::Call { name, args } => {
            if args.len() != 1 {
                return Err(CalcError::Unsupported(format!(
                    "integration of {name}: {expr}"
                )));
            }
            // Gaussian / Fresnel integrals of quadratic arguments.
            if let Some(c) = quadratic_coeff(&args[0], var) {
                if name == "exp" && !rational_is_zero(&c) {
                    let ac = c.abs();
                    let factor = bin(
                        BinOp::Div,
                        call("sqrt", vec![Expr::Constant(Constant::Pi)]),
                        bin(BinOp::Mul, num(2), call("sqrt", vec![rat(ac.clone())])),
                    );
                    let arg = bin(BinOp::Mul, call("sqrt", vec![rat(ac)]), vexpr(var));
                    let f = if c.to_string().starts_with('-') {
                        call("erf", vec![arg])
                    } else {
                        call("erfi", vec![arg])
                    };
                    return Ok(bin(BinOp::Mul, factor, f));
                }
                if matches!(name.as_str(), "sin" | "cos") && !rational_is_zero(&c) {
                    let ac = c.abs();
                    let factor = call(
                        "sqrt",
                        vec![bin(
                            BinOp::Div,
                            Expr::Constant(Constant::Pi),
                            bin(BinOp::Mul, num(2), rat(ac.clone())),
                        )],
                    );
                    let arg = bin(
                        BinOp::Mul,
                        call(
                            "sqrt",
                            vec![bin(
                                BinOp::Div,
                                bin(BinOp::Mul, num(2), rat(ac)),
                                Expr::Constant(Constant::Pi),
                            )],
                        ),
                        vexpr(var),
                    );
                    let f = call(
                        if name == "sin" {
                            "fresnels"
                        } else {
                            "fresnelc"
                        },
                        vec![arg],
                    );
                    return Ok(if name == "sin" && c.to_string().starts_with('-') {
                        neg(bin(BinOp::Mul, factor, f))
                    } else {
                        bin(BinOp::Mul, factor, f)
                    });
                }
            }
            // Linear substitution: f(a*var + b) integrates to
            // (1/a) * F(a*var + b) for the table functions.
            if !matches!(args[0], Expr::Variable(ref n) if n == var) {
                // int |a*var + b| dx = (a*var + b) * |a*var + b| / (2a).
                if name == "abs" {
                    if let Some((a, _)) = linear_argument(&args[0], var) {
                        if !rational_is_zero(&a) {
                            return Ok(bin(
                                BinOp::Div,
                                bin(
                                    BinOp::Mul,
                                    args[0].clone(),
                                    call("abs", vec![args[0].clone()]),
                                ),
                                bin(BinOp::Mul, num(2), rat(a)),
                            ));
                        }
                    }
                    return Err(CalcError::Unsupported(format!(
                        "integration of {name}: {expr}"
                    )));
                }
                if name == "sqrt" {
                    if let Some(f) = trig_sub_antiderivative(&args[0], var, None)? {
                        return Ok(f);
                    }
                    if let Some(f) = quadratic_sqrt_antiderivative(&args[0], var, false)? {
                        return Ok(f);
                    }
                }
                if let Some((a, _b)) = linear_argument(&args[0], var) {
                    if matches!(
                        name.as_str(),
                        "sin"
                            | "cos"
                            | "exp"
                            | "sinh"
                            | "cosh"
                            | "tanh"
                            | "sec"
                            | "csc"
                            | "cot"
                            | "ln"
                            | "asin"
                            | "acos"
                            | "atan"
                            | "arcsec"
                            | "arccsc"
                            | "arccot"
                            | "sqrt"
                    ) {
                        let inner =
                            integrate_inner_d(&call(name, vec![vexpr(var)]), var, depth + 1)?;
                        // Substitute u = a*var + b into F(u), then
                        // divide by a.
                        let substituted = substitute_var(&inner, var, &args[0]);
                        return Ok(bin(BinOp::Div, substituted, rat(a)));
                    }
                    return Err(CalcError::Unsupported(format!(
                        "integration of {name}: {expr}"
                    )));
                }
                return Err(CalcError::Unsupported(format!(
                    "integration of {name}: {expr}"
                )));
            }
            match name.as_str() {
                "sin" => Ok(neg(call("cos", vec![vexpr(var)]))),
                "cos" => Ok(call("sin", vec![vexpr(var)])),
                "tan" => Ok(call(
                    "ln",
                    vec![call("abs", vec![call("sin", vec![vexpr(var)])])],
                )),
                "exp" => Ok(call("exp", vec![vexpr(var)])),
                "ln" => Ok(bin(
                    BinOp::Sub,
                    bin(BinOp::Mul, vexpr(var), call("ln", vec![vexpr(var)])),
                    vexpr(var),
                )),
                "sqrt" => Ok(bin(
                    BinOp::Mul,
                    rat(Rational::from_i64(2, 3).unwrap()),
                    bin(
                        BinOp::Pow,
                        vexpr(var),
                        rat(Rational::from_i64(3, 2).unwrap()),
                    ),
                )),
                "asin" => Ok(bin(
                    BinOp::Sub,
                    bin(BinOp::Mul, vexpr(var), call("asin", vec![vexpr(var)])),
                    call(
                        "sqrt",
                        vec![bin(BinOp::Sub, num(1), bin(BinOp::Pow, vexpr(var), num(2)))],
                    ),
                )),
                "acos" => Ok(bin(
                    BinOp::Sub,
                    bin(BinOp::Mul, vexpr(var), call("acos", vec![vexpr(var)])),
                    call(
                        "sqrt",
                        vec![bin(BinOp::Sub, num(1), bin(BinOp::Pow, vexpr(var), num(2)))],
                    ),
                )),
                "atan" => Ok(bin(
                    BinOp::Sub,
                    bin(BinOp::Mul, vexpr(var), call("atan", vec![vexpr(var)])),
                    bin(
                        BinOp::Mul,
                        rat(Rational::from_i64(1, 2).unwrap()),
                        call(
                            "ln",
                            vec![bin(BinOp::Add, num(1), bin(BinOp::Pow, vexpr(var), num(2)))],
                        ),
                    ),
                )),
                "arcsec" => Ok(bin(
                    BinOp::Sub,
                    bin(BinOp::Mul, vexpr(var), call("arcsec", vec![vexpr(var)])),
                    call(
                        "ln",
                        vec![call(
                            "abs",
                            vec![bin(
                                BinOp::Add,
                                vexpr(var),
                                call(
                                    "sqrt",
                                    vec![bin(
                                        BinOp::Sub,
                                        bin(BinOp::Pow, vexpr(var), num(2)),
                                        num(1),
                                    )],
                                ),
                            )],
                        )],
                    ),
                )),
                "arccsc" => Ok(bin(
                    BinOp::Add,
                    bin(BinOp::Mul, vexpr(var), call("arccsc", vec![vexpr(var)])),
                    call(
                        "ln",
                        vec![call(
                            "abs",
                            vec![bin(
                                BinOp::Add,
                                vexpr(var),
                                call(
                                    "sqrt",
                                    vec![bin(
                                        BinOp::Sub,
                                        bin(BinOp::Pow, vexpr(var), num(2)),
                                        num(1),
                                    )],
                                ),
                            )],
                        )],
                    ),
                )),
                "arccot" => Ok(bin(
                    BinOp::Add,
                    bin(BinOp::Mul, vexpr(var), call("arccot", vec![vexpr(var)])),
                    bin(
                        BinOp::Mul,
                        rat(Rational::from_i64(1, 2).unwrap()),
                        call(
                            "ln",
                            vec![bin(BinOp::Add, num(1), bin(BinOp::Pow, vexpr(var), num(2)))],
                        ),
                    ),
                )),
                "abs" => Ok(bin(
                    BinOp::Div,
                    bin(BinOp::Mul, vexpr(var), call("abs", vec![vexpr(var)])),
                    num(2),
                )),
                "sinh" => Ok(call("cosh", vec![vexpr(var)])),
                "cosh" => Ok(call("sinh", vec![vexpr(var)])),
                "tanh" => Ok(call("ln", vec![call("cosh", vec![vexpr(var)])])),
                "asinh" => Ok(bin(
                    BinOp::Sub,
                    bin(BinOp::Mul, vexpr(var), call("asinh", vec![vexpr(var)])),
                    call(
                        "sqrt",
                        vec![bin(BinOp::Add, bin(BinOp::Pow, vexpr(var), num(2)), num(1))],
                    ),
                )),
                "acosh" => Ok(bin(
                    BinOp::Sub,
                    bin(BinOp::Mul, vexpr(var), call("acosh", vec![vexpr(var)])),
                    call(
                        "sqrt",
                        vec![bin(BinOp::Sub, bin(BinOp::Pow, vexpr(var), num(2)), num(1))],
                    ),
                )),
                "atanh" => Ok(bin(
                    BinOp::Add,
                    bin(BinOp::Mul, vexpr(var), call("atanh", vec![vexpr(var)])),
                    bin(
                        BinOp::Mul,
                        rat(Rational::from_i64(1, 2).unwrap()),
                        call(
                            "ln",
                            vec![bin(BinOp::Sub, num(1), bin(BinOp::Pow, vexpr(var), num(2)))],
                        ),
                    ),
                )),
                "sec" => Ok(call(
                    "ln",
                    vec![call(
                        "abs",
                        vec![bin(
                            BinOp::Add,
                            call("sec", vec![vexpr(var)]),
                            call("tan", vec![vexpr(var)]),
                        )],
                    )],
                )),
                "csc" => Ok(call(
                    "ln",
                    vec![call(
                        "abs",
                        vec![bin(
                            BinOp::Sub,
                            call("csc", vec![vexpr(var)]),
                            call("cot", vec![vexpr(var)]),
                        )],
                    )],
                )),
                "cot" => Ok(call(
                    "ln",
                    vec![call("abs", vec![call("sin", vec![vexpr(var)])])],
                )),
                _ => Err(CalcError::Unsupported(format!(
                    "integration of {name}: {expr}"
                ))),
            }
        }
        Expr::Text(_) | Expr::Matrix(_) | Expr::Unit(..) => Err(CalcError::Unsupported(
            "integration of non-scalar expression".to_string(),
        )),
    }
}

/// Shape of a quadratic radicand in `var`: `a^2 - x^2`, `x^2 + a^2`,
/// or `x^2 - a^2`, returning the kind and the positive `a^2`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RadKind {
    Minus,
    Plus,
    Diff,
}

fn radicand_pattern(inner: &Expr, var: &str) -> Option<(RadKind, Rational)> {
    let (op, lhs, rhs) = match inner {
        Expr::BinOp { op, lhs, rhs } => (*op, lhs, rhs),
        _ => return None,
    };
    if !matches!(op, BinOp::Add | BinOp::Sub) {
        return None;
    }
    let is_var_sq = |e: &Expr| {
        matches!(e, Expr::BinOp { op: BinOp::Pow, lhs, rhs }
            if matches!(lhs.as_ref(), Expr::Variable(n) if n == var)
                && matches!(rhs.as_ref(), Expr::Number(r) if r.as_i64() == Some(2)))
    };
    if is_var_sq(lhs) {
        let a2 = const_value(rhs)?;
        if a2.to_string().starts_with('-') {
            return None;
        }
        return Some(match op {
            BinOp::Add => (RadKind::Plus, a2),
            BinOp::Sub => (RadKind::Diff, a2),
            _ => unreachable!(),
        });
    }
    if is_var_sq(rhs) {
        let a2 = const_value(lhs)?;
        if a2.to_string().starts_with('-') {
            return None;
        }
        return Some(match op {
            BinOp::Add => (RadKind::Plus, a2),
            BinOp::Sub => (RadKind::Minus, a2),
            _ => unreachable!(),
        });
    }
    None
}

fn a_expr_from_a2(a2: &Rational) -> Option<Expr> {
    let (k, m) = sqrt_rational(a2)?;
    Some(if rational_is_one(&m) {
        rat(k)
    } else {
        bin(BinOp::Mul, rat(k), call("sqrt", vec![rat(m)]))
    })
}

/// Antiderivative of `1/sqrt(radicand)` (times constant `c`) and of
/// `sqrt(radicand)`, for the three quadratic radicand shapes.
fn trig_sub_antiderivative(
    inner: &Expr,
    var: &str,
    c: Option<&Rational>,
) -> Result<Option<Expr>, CalcError> {
    let Some((kind, a2)) = radicand_pattern(inner, var) else {
        return Ok(None);
    };
    let a = a_expr_from_a2(&a2)
        .ok_or_else(|| CalcError::Unsupported(format!("trig substitution for {inner}")))?;
    let fname = match kind {
        RadKind::Minus => "asin",
        RadKind::Plus => "asinh",
        RadKind::Diff => "acosh",
    };
    let inner_integral = if let Some(c) = c {
        let f = call(fname, vec![bin(BinOp::Div, vexpr(var), a)]);
        if rational_is_one(c) {
            f
        } else {
            bin(BinOp::Mul, rat(c.clone()), f)
        }
    } else {
        let f = call(fname, vec![bin(BinOp::Div, vexpr(var), a)]);
        let term = bin(BinOp::Mul, vexpr(var), call("sqrt", vec![inner.clone()]));
        let a2_term = bin(BinOp::Mul, rat(a2), f);
        bin(
            BinOp::Div,
            match kind {
                RadKind::Diff => bin(BinOp::Sub, term, a2_term),
                _ => bin(BinOp::Add, term, a2_term),
            },
            num(2),
        )
    };
    Ok(Some(inner_integral))
}

type Cpx = (f64, f64);

fn cpx_mul(a: Cpx, b: Cpx) -> Cpx {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

fn cpx_div(a: Cpx, b: Cpx) -> Cpx {
    let d = b.0 * b.0 + b.1 * b.1;
    ((a.0 * b.0 + a.1 * b.1) / d, (a.1 * b.0 - a.0 * b.1) / d)
}

fn cpx_abs(a: Cpx) -> f64 {
    (a.0 * a.0 + a.1 * a.1).sqrt()
}

/// Evaluate a polynomial (ascending rational coefficients) at a
/// complex point.
fn poly_eval_cpx(coeffs: &[Rational], z: Cpx) -> Cpx {
    let mut acc: Cpx = (0.0, 0.0);
    for c in coeffs.iter().rev() {
        acc = cpx_mul(acc, z);
        acc.0 += rational_to_f64(c);
    }
    acc
}

/// Durand-Kerner iteration for all roots of a polynomial with
/// rational coefficients. Returns `None` when it does not converge
/// (e.g. repeated roots), so callers can fall back.
pub(crate) fn durand_kerner(coeffs: &[Rational]) -> Option<Vec<Cpx>> {
    let n = coeffs.len() - 1;
    if n < 1 || coeffs[n].is_zero() {
        return None;
    }
    let lead = rational_to_f64(&coeffs[n]);
    let radius = 1.0
        + coeffs[..n]
            .iter()
            .map(|c| rational_to_f64(c).abs() / lead.abs())
            .fold(0.0, f64::max);
    let mut roots: Vec<Cpx> = (0..n)
        .map(|k| {
            let theta = 2.0 * std::f64::consts::PI * k as f64 / n as f64 + 0.4;
            (radius * theta.cos(), radius * theta.sin())
        })
        .collect();
    for _ in 0..500 {
        let mut max_delta: f64 = 0.0;
        for k in 0..n {
            let mut denom: Cpx = (1.0, 0.0);
            for j in 0..n {
                if j != k {
                    denom = cpx_mul(denom, (roots[k].0 - roots[j].0, roots[k].1 - roots[j].1));
                }
            }
            if cpx_abs(denom) < 1e-14 {
                roots[k].1 += 1e-6;
                continue;
            }
            let delta = cpx_div(poly_eval_cpx(coeffs, roots[k]), denom);
            roots[k].0 -= delta.0;
            roots[k].1 -= delta.1;
            max_delta = max_delta.max(cpx_abs(delta));
        }
        if max_delta < 1e-13 {
            break;
        }
    }
    if roots
        .iter()
        .any(|&z| cpx_abs(poly_eval_cpx(coeffs, z)) > 1e-8)
    {
        return None;
    }
    Some(roots)
}

/// Parse a numerator of the form `c * var^p` (p = 1 or 2) into
/// `(c, p)`, or `None` for other shapes.
fn poly_numerator_degree(e: &Expr, var: &str) -> Option<(Rational, u32)> {
    let one = Rational::from_i64(1, 1).unwrap();
    match e {
        Expr::Variable(n) if n == var => Some((one, 1)),
        Expr::BinOp {
            op: BinOp::Pow,
            lhs,
            rhs,
        } if matches!(lhs.as_ref(), Expr::Variable(n) if n == var)
            && matches!(rhs.as_ref(), Expr::Number(r) if matches!(r.to_string().as_str(), "1" | "2")) =>
        {
            Some((
                one,
                if matches!(rhs.as_ref(), Expr::Number(r) if r.as_i64() == Some(1)) {
                    1
                } else {
                    2
                },
            ))
        }
        Expr::BinOp {
            op: BinOp::Mul,
            lhs,
            rhs,
        } => {
            if let Some(c) = const_value(lhs) {
                if let Some((c2, p)) = poly_numerator_degree(rhs, var) {
                    if rational_is_one(&c2) {
                        return Some((c, p));
                    }
                }
            }
            if let Some(c) = const_value(rhs) {
                if let Some((c2, p)) = poly_numerator_degree(lhs, var) {
                    if rational_is_one(&c2) {
                        return Some((c, p));
                    }
                }
            }
            None
        }
        _ => None,
    }
}

/// Antiderivative of `c / (a*x^2 + b*x + c0)` by completing the
/// square: the denominator is `a * ((x + h)^2 + k)`.
fn quadratic_denominator_antiderivative(
    den: &Expr,
    var: &str,
    c: &Rational,
) -> Result<Option<Expr>, CalcError> {
    let Ok(Some(p)) = poly_from_expr(den) else {
        return Ok(None);
    };
    if p.var != var || p.degree() != 2 || p.coeffs.len() != 3 {
        return Ok(None);
    }
    let (c0, c1, c2) = (
        p.coeffs[0].clone(),
        p.coeffs[1].clone(),
        p.coeffs[2].clone(),
    );
    if rational_is_zero(&c2) {
        return Ok(None);
    }
    let two = Rational::from_i64(2, 1).unwrap();
    let four = Rational::from_i64(4, 1).unwrap();
    let h = c1.div(&c2.mul(&two)?)?;
    let k = c0
        .mul(&four)?
        .mul(&c2)?
        .sub(&c1.mul(&c1)?)?
        .div(&c2.mul(&c2)?.mul(&four)?)?;
    let u_expr = if rational_is_zero(&h) {
        vexpr(var)
    } else {
        bin(BinOp::Add, vexpr(var), rat(h))
    };
    let one_over_a = Rational::from_i64(1, 1).unwrap().div(&c2)?;
    if rational_is_zero(&k) {
        // c / (a * u^2) -> -c / (a * u).
        return Ok(Some(bin(
            BinOp::Mul,
            bin(BinOp::Div, rat(c.mul(&one_over_a)?), u_expr),
            num(-1),
        )));
    }
    if !k.to_string().starts_with('-') {
        let root_k = a_expr_from_a2(&k)
            .ok_or_else(|| CalcError::Unsupported(format!("quadratic denominator {den}")))?;
        // (c/a) * (1/sqrt(k)) * atan(u/sqrt(k))
        return Ok(Some(bin(
            BinOp::Mul,
            bin(BinOp::Div, rat(c.mul(&one_over_a)?), root_k.clone()),
            call("atan", vec![bin(BinOp::Div, u_expr, root_k)]),
        )));
    }
    // k < 0: (c/(2*a*sqrt(-k))) * ln|(u - sqrt(-k))/(u + sqrt(-k))|
    let root_mk = a_expr_from_a2(&k.neg())
        .ok_or_else(|| CalcError::Unsupported(format!("quadratic denominator {den}")))?;
    let factor = one_over_a.div(&Rational::from_i64(2, 1).unwrap())?;
    let ratio = bin(
        BinOp::Div,
        bin(BinOp::Sub, u_expr.clone(), root_mk.clone()),
        bin(BinOp::Add, u_expr, root_mk.clone()),
    );
    Ok(Some(bin(
        BinOp::Mul,
        bin(BinOp::Div, rat(c.mul(&factor)?), root_mk),
        call("ln", vec![call("abs", vec![ratio])]),
    )))
}

/// Coefficient `c` when `arg` is `c * var^2` (including the bare
/// `var^2` and negated forms).
fn quadratic_coeff(arg: &Expr, var: &str) -> Option<Rational> {
    let is_var_sq = |e: &Expr| {
        matches!(
            e,
            Expr::BinOp {
                op: BinOp::Pow,
                lhs,
                rhs,
            } if matches!(lhs.as_ref(), Expr::Variable(n) if n == var)
                && matches!(rhs.as_ref(), Expr::Number(r) if r.as_i64() == Some(2))
        )
    };
    match arg {
        Expr::Neg(inner) if is_var_sq(inner) => Some(Rational::from_i64(-1, 1).unwrap()),
        _ if is_var_sq(arg) => Some(Rational::from_i64(1, 1).unwrap()),
        Expr::BinOp {
            op: BinOp::Mul,
            lhs,
            rhs,
        } => {
            if let Some(c) = const_value(lhs) {
                if is_var_sq(rhs) {
                    return Some(c);
                }
            }
            if let Some(c) = const_value(rhs) {
                if is_var_sq(lhs) {
                    return Some(c);
                }
            }
            None
        }
        _ => None,
    }
}

/// Antiderivative of `sqrt(a*x^2 + b*x + c)` (reciprocal=false) or
/// `1/sqrt(a*x^2 + b*x + c)` (reciprocal=true) by completing the
/// square: the radicand is `A * ((x + h)^2 + k)`.
fn quadratic_sqrt_antiderivative(
    inner: &Expr,
    var: &str,
    reciprocal: bool,
) -> Result<Option<Expr>, CalcError> {
    let Ok(Some(p)) = poly_from_expr(inner) else {
        return Ok(None);
    };
    if p.var != var || p.degree() != 2 || p.coeffs.len() != 3 {
        return Ok(None);
    }
    let (c0, c1, c2) = (
        p.coeffs[0].clone(),
        p.coeffs[1].clone(),
        p.coeffs[2].clone(),
    );
    if rational_is_zero(&c2) {
        return Ok(None);
    }
    let two = Rational::from_i64(2, 1).unwrap();
    let four = Rational::from_i64(4, 1).unwrap();
    let h = c1.div(&c2.mul(&two)?)?;
    let k = c0
        .mul(&four)?
        .mul(&c2)?
        .sub(&c1.mul(&c1)?)?
        .div(&c2.mul(&c2)?.mul(&four)?)?;
    let u_expr = if rational_is_zero(&h) {
        vexpr(var)
    } else {
        bin(BinOp::Add, vexpr(var), rat(h))
    };
    let sqrt_of = |r: &Rational| -> Expr {
        match sqrt_rational(r) {
            Some((kk, rem)) if rational_is_one(&rem) => rat(kk),
            Some((kk, rem)) if rational_is_one(&kk) => call("sqrt", vec![rat(rem)]),
            Some((kk, rem)) => bin(BinOp::Mul, rat(kk), call("sqrt", vec![rat(rem)])),
            None => call("sqrt", vec![rat(r.clone())]),
        }
    };
    // Normalize to A > 0 times (u^2 + k), or A times (m^2 - u^2).
    let (a_pos, minus_form) = if c2.to_string().starts_with('-') {
        if !k.to_string().starts_with('-') {
            return Ok(None);
        }
        (c2.neg(), true)
    } else {
        (c2.clone(), false)
    };
    let sqrt_a = sqrt_of(&a_pos);
    let scaled = |body: Expr| -> Expr {
        if rational_is_one(&a_pos) {
            bin(BinOp::Div, body, num(2))
        } else {
            bin(BinOp::Div, bin(BinOp::Mul, sqrt_a.clone(), body), num(2))
        }
    };
    if minus_form {
        let m2 = k.neg();
        let m = sqrt_of(&m2);
        let radicand = bin(
            BinOp::Sub,
            rat(m2.clone()),
            bin(BinOp::Pow, u_expr.clone(), num(2)),
        );
        if reciprocal {
            let f = call("asin", vec![bin(BinOp::Div, u_expr, m)]);
            return Ok(Some(if rational_is_one(&a_pos) {
                f
            } else {
                bin(BinOp::Div, f, sqrt_a)
            }));
        }
        let body = bin(
            BinOp::Add,
            bin(BinOp::Mul, u_expr.clone(), call("sqrt", vec![radicand])),
            bin(
                BinOp::Mul,
                rat(m2),
                call("asin", vec![bin(BinOp::Div, u_expr, m)]),
            ),
        );
        return Ok(Some(scaled(body)));
    }
    if rational_is_zero(&k) {
        if reciprocal {
            let f = call("ln", vec![call("abs", vec![u_expr])]);
            return Ok(Some(if rational_is_one(&a_pos) {
                f
            } else {
                bin(BinOp::Div, f, sqrt_a)
            }));
        }
        let body = bin(BinOp::Mul, u_expr.clone(), call("abs", vec![u_expr]));
        return Ok(Some(scaled(body)));
    }
    let root_k = sqrt_of(&k.abs());
    if reciprocal {
        let fname = if k.to_string().starts_with('-') {
            "acosh"
        } else {
            "asinh"
        };
        let f = call(fname, vec![bin(BinOp::Div, u_expr, root_k)]);
        return Ok(Some(if rational_is_one(&a_pos) {
            f
        } else {
            bin(BinOp::Div, f, sqrt_a)
        }));
    }
    let radicand = bin(
        BinOp::Add,
        bin(BinOp::Pow, u_expr.clone(), num(2)),
        rat(k.clone()),
    );
    let body = if k.to_string().starts_with('-') {
        bin(
            BinOp::Sub,
            bin(BinOp::Mul, u_expr.clone(), call("sqrt", vec![radicand])),
            bin(
                BinOp::Mul,
                rat(k.neg()),
                call("acosh", vec![bin(BinOp::Div, u_expr, root_k)]),
            ),
        )
    } else {
        bin(
            BinOp::Add,
            bin(BinOp::Mul, u_expr.clone(), call("sqrt", vec![radicand])),
            bin(
                BinOp::Mul,
                rat(k.clone()),
                call("asinh", vec![bin(BinOp::Div, u_expr, root_k)]),
            ),
        )
    };
    Ok(Some(scaled(body)))
}

#[cfg(test)]
mod tests {
    use super::super::common::test_support::{deep_add_chain, eval_num, p};
    use super::super::diff::differentiate;
    use super::super::simplify::simplify;
    use super::*;

    #[test]
    fn long_flat_chain_integrate_is_error() {
        assert!(
            integrate(&deep_add_chain(), "x").is_err(),
            "integrate must reject deep chain"
        );
    }

    #[test]
    fn rational_power_derivative_and_integral() {
        let d = differentiate(&p("x ^ (1/2)"), "x").unwrap();
        assert!((eval_num(&d, "x", 4.0) - 0.25).abs() < 1e-12);
        let i = integrate(&p("x ^ (1/2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 8.0) - (2.0 / 3.0) * 8.0f64.powf(1.5)).abs() < 1e-12);
        let i = integrate(&p("x ^ (-1/2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 4.0) - 4.0).abs() < 1e-12);
    }

    #[test]
    fn integrate_linear_and_inverse_trig_gaps() {
        // 1/(a*x + b).
        let i = integrate(&p("1 / (2 * x + 1)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 0.5 * (3.0f64).ln()).abs() < 1e-12);
        let i = integrate(&p("1 / (2 * x - 1)"), "x").unwrap();
        assert!((eval_num(&i, "x", 2.0) - 0.5 * (3.0f64).ln()).abs() < 1e-12);
        // 1/(x^2 + a^2) and 1/(x^2 - a^2).
        let i = integrate(&p("1 / (x ^ 2 + 4)"), "x").unwrap();
        assert!((eval_num(&i, "x", 2.0) - 0.5 * (1.0f64).atan()).abs() < 1e-12);
        let i = integrate(&p("1 / (x ^ 2 - 4)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (-(3.0f64).ln() / 4.0)).abs() < 1e-12);
        // Powers of linear expressions.
        let i = integrate(&p("(2 * x + 1) ^ 2"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 27.0 / 6.0).abs() < 1e-12);
        let i = integrate(&p("(2 * x + 1) ^ -1"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 0.5 * (3.0f64).ln()).abs() < 1e-12);
        // Linear substitution for ln, sqrt, asin, acos, atan.
        let i = integrate(&p("ln(2 * x + 1)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (1.5 * (3.0f64).ln() - 1.5)).abs() < 1e-12);
        let i = integrate(&p("sqrt(2 * x + 1)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (2.0 / 3.0) * (3.0f64).powf(1.5) / 2.0).abs() < 1e-12);
        let i = integrate(&p("asin(2 * x)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 0.25) - (0.5 * (0.5f64).asin() - (0.75f64).sqrt()) / 2.0).abs()
                < 1e-12
        );
        // Inverse-trig integrals.
        let i = integrate(&p("asin(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 0.5) - (0.5 * 0.5f64.asin() - (0.75f64).sqrt())).abs() < 1e-12);
        let i = integrate(&p("acos(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 0.5) - (0.5 * 0.5f64.acos() - (0.75f64).sqrt())).abs() < 1e-12);
        let i = integrate(&p("atan(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - ((1.0f64).atan() - 0.5 * (2.0f64).ln())).abs() < 1e-12);
        // Reciprocal inverse-trig integrals.
        let i = integrate(&p("arcsec(x)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 2.0)
                - (2.0 * std::f64::consts::PI / 3.0 - (2.0 + 3.0f64.sqrt()).ln()))
            .abs()
                < 1e-12,
            "arcsec integral: {i}"
        );
        let i = integrate(&p("arccsc(x)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 2.0)
                - (2.0 * std::f64::consts::PI / 6.0 + (2.0 + 3.0f64.sqrt()).ln()))
            .abs()
                < 1e-12,
            "arccsc integral: {i}"
        );
        let i = integrate(&p("arccot(x)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - (std::f64::consts::PI / 4.0 + 0.5 * (2.0f64).ln())).abs()
                < 1e-12,
            "arccot integral: {i}"
        );
        // Linear substitution for the reciprocal inverse-trig functions.
        let i = integrate(&p("arcsec(2 * x)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0)
                - (2.0 * std::f64::consts::PI / 3.0 - (2.0 + 3.0f64.sqrt()).ln()) / 2.0)
                .abs()
                < 1e-12,
            "arcsec(2x) integral: {i}"
        );
        // Trig powers.
        let i = integrate(&p("sin(x) ^ 2"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - (0.5 - (1.0f64.sin() * 1.0f64.cos()) / 2.0)).abs() < 1e-12
        );
        let i = integrate(&p("cos(x) ^ 2"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - (0.5 + (1.0f64.sin() * 1.0f64.cos()) / 2.0)).abs() < 1e-12
        );
        let i = integrate(&p("tan(x) ^ 2"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (1.0f64.tan() - 1.0)).abs() < 1e-12);
        let i = integrate(&p("sec(x) ^ 2"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 1.0f64.tan()).abs() < 1e-12);
        let i = integrate(&p("csc(x) ^ 2"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (-1.0f64.cos() / 1.0f64.sin())).abs() < 1e-12);
        let i = integrate(&p("cot(x) ^ 2"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (-1.0f64.cos() / 1.0f64.sin() - 1.0)).abs() < 1e-12);
        let i = integrate(&p("sinh(x) ^ 2"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - (0.5 * 1.0f64.sinh() * 1.0f64.cosh() - 0.5)).abs() < 1e-12
        );
        let i = integrate(&p("cosh(x) ^ 2"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - (0.5 * 1.0f64.sinh() * 1.0f64.cosh() + 0.5)).abs() < 1e-12
        );
        let i = integrate(&p("tanh(x) ^ 2"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (1.0 - 1.0f64.tanh())).abs() < 1e-12);
        // Trig power with linear argument.
        let i = integrate(&p("sin(2 * x) ^ 2"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (0.5 - (4.0f64).sin() / 8.0)).abs() < 1e-12);
    }

    #[test]
    fn partial_fractions_irreducible_quadratic() {
        // (x + 1)/(x^2 + 1) stays as a quadratic partial fraction.

        let s = simplify(&p("(x + 1) / (x ^ 2 + 1)")).unwrap().to_string();
        assert_eq!(s, "(x + 1) / (x ^ 2 + 1)");

        // (x^2 + 1)/((x - 1)(x^2 + 1)) decomposes to 1/(x - 1) + 0.
        let s = simplify(&p("(x ^ 2 + 1) / ((x - 1) * (x ^ 2 + 1))"))
            .unwrap()
            .to_string();
        assert_eq!(s, "1 / (x - 1)");
        // Integral of a quadratic partial fraction.
        let i = integrate(&p("(x + 1) / (x ^ 2 + 1)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (0.5 * (2.0f64).ln() + (1.0f64).atan())).abs() < 1e-12);
    }

    #[test]
    fn integrate_exp_trig_products() {
        // int e^x sin(x) = e^x (sin x - cos x)/2.
        let i = integrate(&p("exp(x) * sin(x)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - (1.0f64.exp() * (1.0f64.sin() - 1.0f64.cos())) / 2.0).abs()
                < 1e-12
        );
        // int e^x cos(x) = e^x (cos x + sin x)/2.
        let i = integrate(&p("exp(x) * cos(x)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - (1.0f64.exp() * (1.0f64.cos() + 1.0f64.sin())) / 2.0).abs()
                < 1e-12
        );
        // int e^(2x) sin(3x) = e^(2x) (2 sin 3x - 3 cos 3x)/13.
        let i = integrate(&p("exp(2 * x) * sin(3 * x)"), "x").unwrap();
        let expected = (2.0f64.exp() * (2.0 * (3.0f64).sin() - 3.0 * (3.0f64).cos())) / 13.0;
        assert!((eval_num(&i, "x", 1.0) - expected).abs() < 1e-12);
        // int e^x * e^(2x) = e^(3x)/3.
        let i = integrate(&p("exp(x) * exp(2 * x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (3.0f64).exp() / 3.0).abs() < 1e-12);
    }

    #[test]
    fn integrate_remaining_gaps() {
        // General quadratic denominator: 1/(2x^2 + 1).
        let i = integrate(&p("1 / (2 * x ^ 2 + 1)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - (1.0 / (2.0f64).sqrt()) * (1.0 * (2.0f64).sqrt()).atan())
                .abs()
                < 1e-12
        );
        // 1/(x^2 + 2x + 2) = atan(x + 1).
        let i = integrate(&p("1 / (x ^ 2 + 2 * x + 2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 2.0f64.atan()).abs() < 1e-12);
        // 1/(2x^2 - 2x - 1) via completed square (log form).
        let i = integrate(&p("1 / (2 * x ^ 2 - 2 * x - 1)"), "x").unwrap();
        let v = eval_num(&i, "x", 2.0);
        // Antiderivative: (1/(2*sqrt(3))) * ln|(2x - 1 - sqrt(3))/(2x - 1 + sqrt(3))|
        let s3 = (3.0f64).sqrt();
        let expected = (1.0 / (2.0 * s3)) * ((3.0 - s3) / (3.0 + s3)).ln();
        assert!((v - expected).abs() < 1e-12);
        // Improper rational: (x^2 + 1)/(x^2 + 4) = 1 - 3/(x^2 + 4).
        let i = integrate(&p("(x ^ 2 + 1) / (x ^ 2 + 4)"), "x").unwrap();
        assert!((eval_num(&i, "x", 2.0) - (2.0 - 1.5 * (1.0f64).atan())).abs() < 1e-12);
        // Same-argument trig products.
        let i = integrate(&p("sin(x) * cos(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (-(2.0f64).cos() / 4.0)).abs() < 1e-12);
        let i = integrate(&p("sin(2 * x) * cos(2 * x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (-(4.0f64).cos() / 8.0)).abs() < 1e-12);
        let i = integrate(&p("sin(x) * tan(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (-1.0f64.cos().ln())).abs() < 1e-12);
        let i = integrate(&p("cos(x) * tan(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 1.0f64.sin()).abs() < 1e-12);
        let i = integrate(&p("sinh(x) * cosh(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (2.0f64).cosh() / 4.0).abs() < 1e-12);
        let i = integrate(&p("sec(x) * tan(x)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - ((1.0 / 1.0f64.cos()) + 1.0f64.tan()).ln()).abs() < 1e-12
        );
        // abs integral.
        let i = integrate(&p("abs(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 2.0) - 2.0).abs() < 1e-12);
        assert!((eval_num(&i, "x", -2.0) - (-2.0)).abs() < 1e-12);
        let i = integrate(&p("abs(2 * x - 1)"), "x").unwrap();
        assert!((eval_num(&i, "x", 2.0) - (3.0f64).powi(2) / 4.0).abs() < 1e-12);
        // Negative half-powers.
        let i = integrate(&p("(1 + x ^ 2) ^ (-1/2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 1.0f64.asinh()).abs() < 1e-12);
        let i = integrate(&p("(1 - x ^ 2) ^ (-1/2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 0.5) - 0.5f64.asin()).abs() < 1e-12);
        let i = integrate(&p("(x ^ 2 - 1) ^ (-1/2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 2.0) - 2.0f64.acosh()).abs() < 1e-12);
    }

    #[test]
    fn special_function_cas_rules() {
        // Derivatives (numeric checks).
        let d = differentiate(&p("erf(x)"), "x").unwrap();
        assert!((eval_num(&d, "x", 0.0) - 2.0 / std::f64::consts::PI.sqrt()).abs() < 1e-12);
        let d = differentiate(&p("erfi(x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 1.0) - 2.0 / std::f64::consts::PI.sqrt() * (1.0f64).exp()).abs()
                < 1e-12
        );
        let d = differentiate(&p("ei(x)"), "x").unwrap();
        assert!((eval_num(&d, "x", 2.0) - (2.0f64).exp() / 2.0).abs() < 1e-12);
        let d = differentiate(&p("si(x)"), "x").unwrap();
        assert!((eval_num(&d, "x", 1.0) - 1.0f64.sin()).abs() < 1e-12);
        let d = differentiate(&p("ci(x)"), "x").unwrap();
        assert!((eval_num(&d, "x", 1.0) - 1.0f64.cos()).abs() < 1e-12);
        let d = differentiate(&p("fresnels(x)"), "x").unwrap();
        assert!((eval_num(&d, "x", 1.0) - (std::f64::consts::PI / 2.0).sin()).abs() < 1e-12);
        let d = differentiate(&p("fresnelc(x)"), "x").unwrap();
        assert!((eval_num(&d, "x", 1.0) - (std::f64::consts::PI / 2.0).cos()).abs() < 1e-12);
        // Integrals.
        let i = integrate(&p("exp(-x ^ 2)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - std::f64::consts::PI.sqrt() / 2.0 * 0.8427007929497149).abs()
                < 1e-12
        );
        let i = integrate(&p("exp(x ^ 2)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - std::f64::consts::PI.sqrt() / 2.0 * 1.6504257587975428).abs()
                < 1e-12
        );
        let i = integrate(&p("sin(x ^ 2)"), "x").unwrap();
        // sqrt(pi/2) * S(sqrt(2/pi)) evaluated numerically via the
        // integral itself: derivative check at x = 1.
        let d = differentiate(&i, "x").unwrap();
        assert!((eval_num(&d, "x", 1.0) - 1.0f64.sin()).abs() < 1e-12);
        let i = integrate(&p("cos(x ^ 2)"), "x").unwrap();
        let d = differentiate(&i, "x").unwrap();
        assert!((eval_num(&d, "x", 1.0) - 1.0f64.cos()).abs() < 1e-12);
        let i = integrate(&p("exp(x) / x"), "x").unwrap();
        assert_eq!(i.to_string(), "ei(x)");
        let i = integrate(&p("sin(x) / x"), "x").unwrap();
        assert_eq!(i.to_string(), "si(x)");
        let i = integrate(&p("cos(x) / x"), "x").unwrap();
        assert_eq!(i.to_string(), "ci(x)");
    }

    #[test]
    fn integrate_table() {
        let i = integrate(&p("x ^ 2"), "x").unwrap();
        assert!((eval_num(&i, "x", 2.0) - 8.0 / 3.0).abs() < 1e-12);
        let i = integrate(&p("sin(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (-1.0f64.cos())).abs() < 1e-12);
        let i = integrate(&p("1 / x"), "x").unwrap();
        assert_eq!(i.to_string(), "ln(x)");
        let i = integrate(&p("x * sin(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (-1.0f64.cos() + 1.0f64.sin())).abs() < 1e-12);
    }

    #[test]
    fn integrate_hyperbolic_and_reciprocal_trig() {
        let i = integrate(&p("sinh(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 1.0f64.cosh()).abs() < 1e-12);
        let i = integrate(&p("cosh(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 1.0f64.sinh()).abs() < 1e-12);
        let i = integrate(&p("tanh(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 1.0f64.cosh().ln()).abs() < 1e-12);
        let i = integrate(&p("asinh(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (1.0f64.asinh() - (2.0f64).sqrt())).abs() < 1e-12);
        let i = integrate(&p("acosh(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 2.0) - (2.0 * 2.0f64.acosh() - (3.0f64).sqrt())).abs() < 1e-12);
        let i = integrate(&p("atanh(x)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 0.5) - (0.5 * 0.5f64.atanh() + 0.5 * (0.75f64).ln())).abs() < 1e-12
        );
        // Reciprocal trig integrals.
        let i = integrate(&p("sec(x)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 0.5) - ((1.0f64 / 0.5f64.cos()) + 0.5f64.tan()).ln()).abs() < 1e-12
        );
        let i = integrate(&p("csc(x)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - ((1.0f64 / 1.0f64.sin()) - 1.0f64.cos() / 1.0f64.sin()).ln())
                .abs()
                < 1e-12
        );
        let i = integrate(&p("cot(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 1.0f64.sin().ln()).abs() < 1e-12);
        // simplify rewrites sec/csc/cot to sin/cos forms.
        assert_eq!(simplify(&p("sec(x)")).unwrap().to_string(), "1 / cos(x)");
        assert_eq!(simplify(&p("csc(x)")).unwrap().to_string(), "1 / sin(x)");
        assert_eq!(
            simplify(&p("cot(x)")).unwrap().to_string(),
            "cos(x) / sin(x)"
        );
        // Derivatives of the reciprocal functions.
        let d = differentiate(&p("sec(x)"), "x").unwrap();
        assert!((eval_num(&d, "x", 0.5) - (1.0f64 / 0.5f64.cos()) * 0.5f64.tan()).abs() < 1e-12);
        let d = differentiate(&p("csc(x)"), "x").unwrap();
        assert!(
            (eval_num(&d, "x", 1.0) - (-(1.0f64 / 1.0f64.sin()) * (1.0f64.cos() / 1.0f64.sin())))
                .abs()
                < 1e-12
        );
        let d = differentiate(&p("cot(x)"), "x").unwrap();
        assert!((eval_num(&d, "x", 1.0) - (-(1.0f64 / 1.0f64.sin()).powi(2))).abs() < 1e-12);
    }

    #[test]
    fn integrate_second_degree_and_general_quadratic() {
        // int x^2/sqrt(1 - x^2) = (asin(x) - x*sqrt(1 - x^2)) / 2.
        let i = integrate(&p("x ^ 2 / sqrt(1 - x ^ 2)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 0.5) - (0.5f64.asin() - 0.5 * (0.75f64).sqrt()) / 2.0).abs() < 1e-12
        );
        // int x^2/sqrt(1 + x^2) = (x*sqrt(1 + x^2) - asinh(x)) / 2.
        let i = integrate(&p("x ^ 2 / sqrt(1 + x ^ 2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - ((2.0f64).sqrt() - 1.0f64.asinh()) / 2.0).abs() < 1e-12);
        // int x^2/sqrt(x^2 - 1) = (x*sqrt(x^2 - 1) + acosh(x)) / 2.
        let i = integrate(&p("x ^ 2 / sqrt(x ^ 2 - 1)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 2.0) - (2.0 * (3.0f64).sqrt() + 2.0f64.acosh()) / 2.0).abs() < 1e-12
        );
        // int x/sqrt(1 - x^2) = -sqrt(1 - x^2).
        let i = integrate(&p("x / sqrt(1 - x ^ 2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 0.5) - (-(0.75f64).sqrt())).abs() < 1e-12);
        // General quadratic: int sqrt(x^2 + 2x + 2) dx, u = x + 1.
        let i = integrate(&p("sqrt(x ^ 2 + 2 * x + 2)"), "x").unwrap();
        let u = 2.0f64;
        assert!(
            (eval_num(&i, "x", 1.0) - (u * (u * u + 1.0).sqrt() + u.asinh()) / 2.0).abs() < 1e-12
        );
        // int sqrt(2x^2 + 1) dx = sqrt(2) * (x*sqrt(x^2 + 1/2) + (1/2)*asinh(x*sqrt(2))) / 2.
        let i = integrate(&p("sqrt(2 * x ^ 2 + 1)"), "x").unwrap();
        let expected =
            (2.0f64).sqrt() * (1.0 * (1.5f64).sqrt() + 0.5 * (2.0f64).sqrt().asinh()) / 2.0;
        assert!((eval_num(&i, "x", 1.0) - expected).abs() < 1e-12);
        // int dx/sqrt(x^2 + 2x + 2) = asinh(x + 1).
        let i = integrate(&p("1 / sqrt(x ^ 2 + 2 * x + 2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 2.0f64.asinh()).abs() < 1e-12);
        // int sqrt(x^2 - 2x) dx, u = x - 1, k = -1: (u*sqrt(u^2 - 1) - acosh(u)) / 2.
        let i = integrate(&p("sqrt(x ^ 2 - 2 * x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 2.0) - (1.0f64 * 0.0f64 - 1.0f64.acosh()) / 2.0).abs() < 1e-12);
    }

    #[test]
    fn integrate_trig_substitution() {
        // int dx/sqrt(1 - x^2) = asin(x).
        let i = integrate(&p("1 / sqrt(1 - x ^ 2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 0.5) - 0.5f64.asin()).abs() < 1e-12);
        // int dx/sqrt(1 + x^2) = asinh(x).
        let i = integrate(&p("1 / sqrt(1 + x ^ 2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 1.0f64.asinh()).abs() < 1e-12);
        // int dx/sqrt(x^2 - 1) = acosh(x).
        let i = integrate(&p("1 / sqrt(x ^ 2 - 1)"), "x").unwrap();
        assert!((eval_num(&i, "x", 2.0) - 2.0f64.acosh()).abs() < 1e-12);
        // int dx/sqrt(4 - x^2) = asin(x/2).
        let i = integrate(&p("1 / sqrt(4 - x ^ 2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (0.5f64).asin()).abs() < 1e-12);
        // int sqrt(1 - x^2) dx = (x*sqrt(1 - x^2) + asin(x)) / 2.
        let i = integrate(&p("sqrt(1 - x ^ 2)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 0.5) - (0.5 * (0.75f64).sqrt() + 0.5f64.asin()) / 2.0).abs() < 1e-12
        );
        // int sqrt(1 + x^2) dx = (x*sqrt(1 + x^2) + asinh(x)) / 2.
        let i = integrate(&p("sqrt(1 + x ^ 2)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 1.0) - (1.0 * (2.0f64).sqrt() + 1.0f64.asinh()) / 2.0).abs() < 1e-12
        );
        // int sqrt(x^2 - 1) dx = (x*sqrt(x^2 - 1) - acosh(x)) / 2.
        let i = integrate(&p("sqrt(x ^ 2 - 1)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 2.0) - (2.0 * (3.0f64).sqrt() - 2.0f64.acosh()) / 2.0).abs() < 1e-12
        );
    }

    #[test]
    fn integrate_substitution_and_by_parts() {
        // Substitution: d/dx(x^2) = 2x.
        let i = integrate(&p("2 * x * cos(x ^ 2)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 1.0f64.sin()).abs() < 1e-12);
        let i = integrate(&p("2 * x * (x ^ 2 + 1) ^ 3"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 4.0).abs() < 1e-12);
        // By parts: int x sin(x) = -x cos(x) + sin(x).
        let i = integrate(&p("x * sin(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (-1.0f64.cos() + 1.0f64.sin())).abs() < 1e-12);
        let i = integrate(&p("x ^ 2 * sin(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - (1.0f64.cos() + 2.0 * 1.0f64.sin())).abs() < 1e-12);
        let i = integrate(&p("x * ln(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 2.0) - (2.0 * 2.0f64.ln() - 1.0)).abs() < 1e-12);
        // Partial fractions: int dx/(x^2 - 1) = 1/2 ln|x-1| - 1/2 ln|x+1|.
        let i = integrate(&p("1 / (x ^ 2 - 1)"), "x").unwrap();
        assert!(
            (eval_num(&i, "x", 2.0) - (0.5 * (1.0f64.ln()) - 0.5 * (3.0f64.ln()))).abs() < 1e-12
        );
    }
}
