//! Solving equations/inequalities, plus advanced numeric helpers
//! (`sum_series`, `product_series`, `eigenvalues`, `solve_ode`).

use super::common::{
    bin, call, const_value, is_number, is_zero, neg, num, rational_is_zero, rational_parts,
    rational_to_f64,
};
use super::diff::differentiate;
use super::integrate::durand_kerner;
use super::limits::{eval_with_int, value_to_real_local};
use super::poly::{find_rational_roots, linear_argument, poly_from_expr, poly_to_expr};
use super::simplify::simplify;
use crate::error::CalcError;
use crate::eval::{eval_f64, AngleMode, Context, Env, Value};
use crate::expr::{BinOp, Expr};
use crate::number::{Precision, Rational, Real};
use std::collections::HashMap;

/// Closed-form solutions of `f(a*var + b) = c` for trig/exp/ln
/// functions, restricted to the principal range ([0, 2π) for
/// sin/cos, [0, π) for tan). Returns `Some` (possibly empty) when
/// the equation matches the pattern, `None` otherwise.
fn solve_trig_exp(expr: &Expr, var: &str, angle: AngleMode) -> Option<Vec<Value>> {
    let (name, arg, c) = match expr {
        Expr::Call { name, args } if args.len() == 1 => (name.clone(), args[0].clone(), 0.0),
        Expr::Neg(inner) => match &**inner {
            Expr::Call { name, args } if args.len() == 1 => (name.clone(), args[0].clone(), 0.0),
            _ => return None,
        },
        Expr::BinOp { op, lhs, rhs } => {
            let (call_side, number_side, sign) = match op {
                BinOp::Sub if matches!(lhs.as_ref(), Expr::Call { .. }) => (lhs, rhs, 1.0),
                BinOp::Sub if matches!(rhs.as_ref(), Expr::Call { .. }) => (rhs, lhs, 1.0),
                BinOp::Add if matches!(lhs.as_ref(), Expr::Call { .. }) => (lhs, rhs, -1.0),
                BinOp::Add if matches!(rhs.as_ref(), Expr::Call { .. }) => (rhs, lhs, -1.0),
                _ => return None,
            };
            let Expr::Call { name, args } = &**call_side else {
                return None;
            };
            if args.len() != 1 {
                return None;
            }
            let c = rational_to_f64(&const_value(number_side)?) * sign;
            (name.clone(), args[0].clone(), c)
        }
        _ => return None,
    };
    if !matches!(name.as_str(), "sin" | "cos" | "tan" | "exp" | "ln") {
        return None;
    }
    let (a, b_expr) = linear_argument(&arg, var)?;
    let b = rational_to_f64(&is_number(&b_expr)?);
    let a = rational_to_f64(&a);
    if a == 0.0 {
        return None;
    }
    let pi = std::f64::consts::PI;
    // |c| > 1 for sin/cos has only complex solutions:
    // sin(x) = c -> pi/2 +/- i*acosh(c) (c > 1) or
    // -pi/2 +/- i*acosh(-c) (c < -1); cos(x) = c -> +/- i*acosh(c)
    // (c > 1) or pi +/- i*acosh(-c) (c < -1).
    if matches!(name.as_str(), "sin" | "cos") && c.abs() > 1.0 {
        let (base, imag) = if c > 1.0 {
            if name == "sin" {
                (pi / 2.0, c.acosh())
            } else {
                (0.0, c.acosh())
            }
        } else if name == "sin" {
            (-pi / 2.0, (-c).acosh())
        } else {
            (pi, (-c).acosh())
        };
        let base = if angle == AngleMode::Degrees {
            base * 180.0 / pi
        } else {
            base
        };
        let mut roots: Vec<Value> = Vec::new();
        for s in [1.0, -1.0] {
            let u = ((base - b) / a, s * imag / a);
            if let (Ok(re_r), Ok(im_r)) = (
                Real::from_f64(u.0, Precision::DEFAULT),
                Real::from_f64(u.1, Precision::DEFAULT),
            ) {
                roots.push(Value::Complex(re_r, im_r));
            }
        }
        roots.sort_by(|x, y| {
            let key = |v: &Value| match v {
                Value::Complex(re, im) => (re.to_f64_lossy(), im.to_f64_lossy()),
                _ => (0.0, 0.0),
            };
            key(x)
                .partial_cmp(&key(y))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        return Some(roots);
    }
    let mut u_solutions: Vec<f64> = match name.as_str() {
        "sin" => {
            let alpha = c.asin();
            vec![alpha, pi - alpha]
        }
        "cos" => {
            let alpha = c.acos();
            let mut v = vec![alpha];
            if alpha != 0.0 && alpha != pi {
                v.push(2.0 * pi - alpha);
            }
            v
        }
        "tan" => {
            let mut v = c.atan();
            if v < 0.0 {
                v += pi;
            }
            vec![v]
        }
        "exp" => {
            if c <= 0.0 {
                return Some(Vec::new());
            }
            vec![c.ln()]
        }
        "ln" => vec![c.exp()],
        _ => unreachable!(),
    };
    // Normalize sin solutions into [0, 2π).
    if name == "sin" {
        u_solutions.retain_mut(|u| {
            if *u < 0.0 {
                *u += 2.0 * pi;
            }
            *u < 2.0 * pi
        });
    }
    // In Degrees mode, trig solutions are reported in degrees.
    if angle == AngleMode::Degrees && matches!(name.as_str(), "sin" | "cos" | "tan") {
        let deg = 180.0 / pi;
        for u in u_solutions.iter_mut() {
            *u *= deg;
        }
    }
    let mut roots: Vec<Value> = u_solutions
        .into_iter()
        .filter_map(|u| Real::from_f64((u - b) / a, Precision::DEFAULT).ok())
        .map(Value::Real)
        .collect();
    roots.sort_by(|x, y| {
        value_to_f64(x)
            .partial_cmp(&value_to_f64(y))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Some(roots)
}

/// Parse `expr` as a polynomial in `var` whose coefficients are
/// arbitrary expressions in other variables.
fn poly_expr_from_expr(expr: &Expr, var: &str) -> Option<Vec<Expr>> {
    match expr {
        Expr::Number(_) | Expr::Constant(_) => Some(vec![expr.clone()]),
        Expr::Variable(n) if n == var => Some(vec![num(0), num(1)]),
        Expr::Variable(_) => Some(vec![expr.clone()]),
        Expr::Neg(inner) => {
            poly_expr_from_expr(inner, var).map(|cs| cs.into_iter().map(neg).collect())
        }
        Expr::BinOp { op, lhs, rhs } => match op {
            BinOp::Add => {
                let (mut a, mut b) = (
                    poly_expr_from_expr(lhs, var)?,
                    poly_expr_from_expr(rhs, var)?,
                );
                while a.len() < b.len() {
                    a.push(num(0));
                }
                while b.len() < a.len() {
                    b.push(num(0));
                }
                Some(
                    a.into_iter()
                        .zip(b)
                        .map(|(x, y)| bin(BinOp::Add, x, y))
                        .collect(),
                )
            }
            BinOp::Sub => {
                let (mut a, mut b) = (
                    poly_expr_from_expr(lhs, var)?,
                    poly_expr_from_expr(rhs, var)?,
                );
                while a.len() < b.len() {
                    a.push(num(0));
                }
                while b.len() < a.len() {
                    b.push(num(0));
                }
                Some(
                    a.into_iter()
                        .zip(b)
                        .map(|(x, y)| bin(BinOp::Sub, x, y))
                        .collect(),
                )
            }
            BinOp::Mul => {
                let (a, b) = (
                    poly_expr_from_expr(lhs, var)?,
                    poly_expr_from_expr(rhs, var)?,
                );
                let mut out: Vec<Expr> = vec![num(0); a.len() + b.len() - 1];
                for (i, x) in a.iter().enumerate() {
                    for (j, y) in b.iter().enumerate() {
                        let term = bin(BinOp::Mul, x.clone(), y.clone());
                        out[i + j] = if i == 0 && j == 0 {
                            term
                        } else {
                            bin(BinOp::Add, out[i + j].clone(), term)
                        };
                    }
                }
                Some(out)
            }
            BinOp::Div => {
                let a = poly_expr_from_expr(lhs, var)?;
                let b = poly_expr_from_expr(rhs, var)?;
                if b.len() == 1 {
                    Some(
                        a.into_iter()
                            .map(|c| bin(BinOp::Div, c, b[0].clone()))
                            .collect(),
                    )
                } else {
                    None
                }
            }
            BinOp::Pow => {
                let (p, q) = rational_parts(&const_value(rhs)?)?;
                if q != 1 || !(0..=64).contains(&p) {
                    return None;
                }
                let base = poly_expr_from_expr(lhs, var)?;
                let mut result: Vec<Expr> = vec![num(1)];
                for _ in 0..p {
                    let mut out: Vec<Expr> = vec![num(0); result.len() + base.len() - 1];
                    for (i, x) in result.iter().enumerate() {
                        for (j, y) in base.iter().enumerate() {
                            let term = bin(BinOp::Mul, x.clone(), y.clone());
                            out[i + j] = if i == 0 && j == 0 {
                                term
                            } else {
                                bin(BinOp::Add, out[i + j].clone(), term)
                            };
                        }
                    }
                    result = out;
                }
                Some(result)
            }
        },
        _ => None,
    }
}

/// Solve a linear or quadratic equation in `var` symbolically,
/// returning roots as expressions in the other variables
/// (e.g. `a*x + b -> -b/a`). Errors for higher degrees or
/// non-polynomial expressions.
pub fn solve_symbolic(expr: &Expr, var: &str) -> Result<Vec<Expr>, CalcError> {
    let mut coeffs = poly_expr_from_expr(expr, var).ok_or_else(|| {
        CalcError::Unsupported(format!("symbolic solving of non-polynomial: {expr}"))
    })?;
    for c in coeffs.iter_mut() {
        *c = simplify(c)?;
    }
    while coeffs.len() > 1 && is_zero(coeffs.last().unwrap()) {
        coeffs.pop();
    }
    match coeffs.len() {
        2 => {
            let root = simplify(&bin(BinOp::Div, neg(coeffs[0].clone()), coeffs[1].clone()))?;
            Ok(vec![root])
        }
        3 => {
            let (c0, c1, c2) = (coeffs[0].clone(), coeffs[1].clone(), coeffs[2].clone());
            let disc = simplify(&bin(
                BinOp::Sub,
                bin(BinOp::Pow, c1.clone(), num(2)),
                bin(BinOp::Mul, num(4), bin(BinOp::Mul, c2.clone(), c0.clone())),
            ))?;
            let denom = bin(BinOp::Mul, num(2), c2.clone());
            let plus = simplify(&bin(
                BinOp::Div,
                bin(
                    BinOp::Add,
                    neg(c1.clone()),
                    call("sqrt", vec![disc.clone()]),
                ),
                denom.clone(),
            ))?;
            let minus = simplify(&bin(
                BinOp::Div,
                bin(BinOp::Sub, neg(c1), call("sqrt", vec![disc])),
                denom,
            ))?;
            Ok(vec![plus, minus])
        }
        _ => Err(CalcError::Unsupported(format!(
            "symbolic solving only supports linear and quadratic equations: {expr}"
        ))),
    }
}

/// Solve `var * exp(a*var + c) = k` and `exp(a*var) = b*var` forms
// Solve `var * exp(a*var + c) = k` and `exp(a*var + c) = b*var` forms
// via the Lambert W function. Returns `None` when the pattern
// does not match; `Some(vec![])` when there are no real solutions.
fn solve_lambertw(expr: &Expr, var: &str) -> Option<Vec<Value>> {
    // Decompose `var * exp(a*var + c)` in either factor order.
    let var_exp = |e: &Expr| -> Option<(Rational, Rational)> {
        let prod = match e {
            Expr::BinOp {
                op: BinOp::Mul,
                lhs,
                rhs,
            } if matches!(lhs.as_ref(), Expr::Variable(n) if n == var) => rhs,
            Expr::BinOp {
                op: BinOp::Mul,
                lhs,
                rhs,
            } if matches!(rhs.as_ref(), Expr::Variable(n) if n == var) => lhs,
            _ => return None,
        };
        if let Expr::Call { name, args } = &**prod {
            if name == "exp" && args.len() == 1 {
                if let Some((a, b)) = linear_argument(&args[0], var) {
                    if let Some(bv) = const_value(&b) {
                        if !rational_is_zero(&a) {
                            return Some((a, bv));
                        }
                    }
                }
            }
        }
        None
    };
    let exp_parts = |e: &Expr| -> Option<(Rational, Rational)> {
        if let Expr::Call { name, args } = e {
            if name == "exp" && args.len() == 1 {
                if let Some((a, b)) = linear_argument(&args[0], var) {
                    if let Some(bv) = const_value(&b) {
                        if !rational_is_zero(&a) {
                            return Some((a, bv));
                        }
                    }
                }
            }
        }
        None
    };
    let coeff_of_var = |e: &Expr| -> Option<Rational> {
        match e {
            Expr::Variable(n) if n == var => Some(Rational::from_i64(1, 1).unwrap()),
            Expr::BinOp {
                op: BinOp::Mul,
                lhs,
                rhs,
            } if matches!(lhs.as_ref(), Expr::Variable(n) if n == var) => const_value(rhs),
            Expr::BinOp {
                op: BinOp::Mul,
                lhs,
                rhs,
            } if matches!(rhs.as_ref(), Expr::Variable(n) if n == var) => const_value(lhs),
            _ => None,
        }
    };
    let root_from_w = |w_arg: f64, a: f64, sign: f64| -> Option<Vec<Value>> {
        if w_arg < -1.0 / std::f64::consts::E - 1e-12 {
            return Some(Vec::new());
        }
        let w = crate::special::lambertw_f64(w_arg).ok()?;
        Real::from_f64(sign * w / a, Precision::DEFAULT)
            .ok()
            .map(|v| vec![Value::Real(v)])
    };
    if let Expr::BinOp { op, lhs, rhs } = expr {
        if matches!(op, BinOp::Add | BinOp::Sub) {
            let sgn: f64 = if *op == BinOp::Add { 1.0 } else { -1.0 };
            // var*exp(a*var + c) +/- k = 0  =>  var*exp(a*var+c) = -sgn*k
            for prod_side in [lhs, rhs] {
                if let Some((a, c0)) = var_exp(prod_side) {
                    let const_side = if prod_side == lhs { rhs } else { lhs };
                    if let Some(k) = const_value(const_side) {
                        let rhs_val = -sgn * rational_to_f64(&k);
                        let arg = rational_to_f64(&a) * (-rational_to_f64(&c0)).exp() * rhs_val;
                        return root_from_w(arg, rational_to_f64(&a), 1.0);
                    }
                }
            }
            // exp(a*var + c) +/- b*var = 0  =>  exp(a*var+c) = -sgn*b*var
            for exp_side_e in [lhs, rhs] {
                if let Some((a, c0)) = exp_parts(exp_side_e) {
                    let var_side = if exp_side_e == lhs { rhs } else { lhs };
                    if let Some(b) = coeff_of_var(var_side) {
                        if !rational_is_zero(&b) {
                            // (-a*var) * exp(-a*var) = sgn * a * exp(-c0) / b
                            let arg = sgn * rational_to_f64(&a) * (-rational_to_f64(&c0)).exp()
                                / rational_to_f64(&b);
                            return root_from_w(arg, rational_to_f64(&a), -1.0);
                        }
                    }
                }
            }
        }
    }
    // Bare var * exp(a*var + c) = 0 has the single root var = 0.
    if var_exp(expr).is_some() {
        return Some(vec![Value::Real(Real::from_integer(0, Precision::DEFAULT))]);
    }
    None
}
pub fn solve(expr: &Expr, var: &str) -> Result<Vec<Value>, CalcError> {
    solve_with_angle(expr, var, AngleMode::Radians)
}

/// Solve `lhs = rhs` for `var` by solving `lhs - rhs = 0`.
pub fn solve_eq(
    lhs: &Expr,
    rhs: &Expr,
    var: &str,
    angle: AngleMode,
) -> Result<Vec<Value>, CalcError> {
    solve_with_angle(&bin(BinOp::Sub, lhs.clone(), rhs.clone()), var, angle)
}

pub fn solve_with_angle(expr: &Expr, var: &str, angle: AngleMode) -> Result<Vec<Value>, CalcError> {
    // A constant expression has either no solutions or infinitely many.
    if let Some(r) = is_number(expr) {
        if rational_is_zero(&r) {
            return Err(CalcError::DomainError(
                "infinitely many solutions (expression is identically zero)".to_string(),
            ));
        }
        return Ok(Vec::new());
    }
    if let Some(p) = poly_from_expr(expr)? {
        if !p.var.is_empty() && p.degree() >= 1 {
            // Quadratics with a negative discriminant have complex
            // conjugate roots from the quadratic formula.
            if p.degree() == 2 && p.coeffs.len() == 3 {
                let (c0, c1, c2) = (
                    p.coeffs[0].clone(),
                    p.coeffs[1].clone(),
                    p.coeffs[2].clone(),
                );
                if let Ok(disc) = c1
                    .mul(&c1)?
                    .sub(&c2.mul(&c0)?.mul(&Rational::from_i64(4, 1).unwrap())?)
                {
                    if disc.to_string().starts_with('-') {
                        let re = -rational_to_f64(&c1) / (2.0 * rational_to_f64(&c2));
                        let im =
                            (-rational_to_f64(&disc)).sqrt() / (2.0 * rational_to_f64(&c2).abs());
                        if let (Ok(re_r), Ok(im_r)) = (
                            Real::from_f64(re, Precision::DEFAULT),
                            Real::from_f64(im, Precision::DEFAULT),
                        ) {
                            return Ok(vec![
                                Value::Complex(re_r.clone(), im_r.clone()),
                                Value::Complex(re_r, im_r.neg(Precision::DEFAULT)?),
                            ]);
                        }
                    }
                }
            }
            // Degree >= 3: Durand-Kerner finds all roots,
            // including complex ones the real scan cannot.
            if p.degree() >= 3 {
                if let Some(cpx_roots) = durand_kerner(&p.coeffs) {
                    let mut out: Vec<Value> = Vec::new();
                    for (re, im) in cpx_roots {
                        if im.abs() < 1e-9 {
                            if let Ok(v) = Real::from_f64(re, Precision::DEFAULT) {
                                out.push(Value::Real(v));
                            }
                        } else if let (Ok(re_r), Ok(im_r)) = (
                            Real::from_f64(re, Precision::DEFAULT),
                            Real::from_f64(im, Precision::DEFAULT),
                        ) {
                            out.push(Value::Complex(re_r, im_r));
                        }
                    }
                    let real_part = |v: &Value| match v {
                        Value::Real(r) => r.to_f64_lossy(),
                        Value::Complex(re, _) => re.to_f64_lossy(),
                        Value::Rational(r) => rational_to_f64(r),
                        _ => 0.0,
                    };
                    out.sort_by(|a, b| {
                        let ka = (
                            real_part(a),
                            match a {
                                Value::Complex(_, im) => im.to_f64_lossy(),
                                _ => 0.0,
                            },
                        );
                        let kb = (
                            real_part(b),
                            match b {
                                Value::Complex(_, im) => im.to_f64_lossy(),
                                _ => 0.0,
                            },
                        );
                        ka.partial_cmp(&kb).unwrap_or(std::cmp::Ordering::Equal)
                    });
                    if out.len() == p.degree() {
                        return Ok(out);
                    }
                }
            }
            let (roots, remainder) = find_rational_roots(&p);
            let mut out: Vec<Value> = roots.iter().map(poly_value_to_value).collect();
            if remainder.degree() >= 1 {
                let rem_expr = poly_to_expr(&remainder);
                for r in numeric_roots(&rem_expr, var, angle)? {
                    if let Ok(v) = Real::from_f64(r, Precision::DEFAULT) {
                        out.push(Value::Real(v));
                    }
                }
            }
            // Sort by numeric value.
            out.sort_by(|a, b| {
                let fa = value_to_f64(a);
                let fb = value_to_f64(b);
                fa.partial_cmp(&fb).unwrap_or(std::cmp::Ordering::Equal)
            });
            return Ok(out);
        }
    }
    if let Some(roots) = solve_trig_exp(expr, var, angle) {
        return Ok(roots);
    }
    if let Some(roots) = solve_lambertw(expr, var) {
        return Ok(roots);
    }
    let mut out = Vec::new();
    for r in numeric_roots(expr, var, angle)? {
        if let Ok(v) = Real::from_f64(r, Precision::DEFAULT) {
            out.push(Value::Real(v));
        }
    }
    Ok(out)
}

/// Numeric real-root search over [-1000, 1000]: sign changes are
/// refined by bisection, and tangent (even-multiplicity) roots are
/// found via sign changes of the derivative with a near-zero check.
///
/// Known limitation: the scan only covers [-1000, 1000] at step
/// 0.1, so roots outside that range, or roots closer together
/// than the 0.1 step (or with no sign change between samples),
/// may be missed.
fn numeric_roots(expr: &Expr, var: &str, angle: AngleMode) -> Result<Vec<f64>, CalcError> {
    let eval = |x: f64| -> Option<f64> {
        let mut b = HashMap::new();
        b.insert(var.to_string(), x);
        eval_f64(expr, &b, angle).ok()
    };
    let mut roots: Vec<f64> = Vec::new();
    let step = 0.1;
    let mut prev_x = -1000.0;
    let mut prev_y = eval(prev_x);
    if prev_y == Some(0.0) {
        roots.push(prev_x);
    }
    let mut x = prev_x + step;
    while x <= 1000.0 + 1e-9 {
        let y = eval(x);
        if let (Some(a), Some(b)) = (prev_y, y) {
            if a.is_finite() && b.is_finite() && a != 0.0 && (a < 0.0) != (b < 0.0) {
                let mut lo = prev_x;
                let mut hi = x;
                let mut flo = a;
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    match eval(mid) {
                        Some(fm) if fm.is_finite() => {
                            if fm == 0.0 {
                                lo = mid;
                                hi = mid;
                                break;
                            }
                            if (flo < 0.0) != (fm < 0.0) {
                                hi = mid;
                            } else {
                                lo = mid;
                                flo = fm;
                            }
                        }
                        _ => break,
                    }
                }
                roots.push(0.5 * (lo + hi));
            }
        }
        if y == Some(0.0) {
            roots.push(x);
        }
        prev_x = x;
        prev_y = y;
        x += step;
    }
    // Tangent roots: extrema of f where f is (nearly) zero.
    if let Ok(deriv) = differentiate(expr, var) {
        let eval_d = |x: f64| -> Option<f64> {
            let mut b = HashMap::new();
            b.insert(var.to_string(), x);
            eval_f64(&deriv, &b, angle).ok()
        };
        let mut prev_x = -1000.0;
        let mut prev_y = eval_d(prev_x);
        let mut x = prev_x + step;
        while x <= 1000.0 + 1e-9 {
            let y = eval_d(x);
            if let (Some(a), Some(b)) = (prev_y, y) {
                if a.is_finite() && b.is_finite() && a != 0.0 && (a < 0.0) != (b < 0.0) {
                    let mut lo = prev_x;
                    let mut hi = x;
                    let mut flo = a;
                    for _ in 0..60 {
                        let mid = 0.5 * (lo + hi);
                        match eval_d(mid) {
                            Some(fm) if fm.is_finite() => {
                                if fm == 0.0 {
                                    lo = mid;
                                    hi = mid;
                                    break;
                                }
                                if (flo < 0.0) != (fm < 0.0) {
                                    hi = mid;
                                } else {
                                    lo = mid;
                                    flo = fm;
                                }
                            }
                            _ => break,
                        }
                    }
                    let extremum = 0.5 * (lo + hi);
                    if let Some(fv) = eval(extremum) {
                        if fv.is_finite() && fv.abs() < 1e-7 {
                            roots.push(extremum);
                        }
                    }
                }
            }
            prev_x = x;
            prev_y = y;
            x += step;
        }
    }
    roots.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    roots.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    Ok(roots)
}

/// An inequality relation for `solve_inequality`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ineq {
    Lt,
    Le,
    Gt,
    Ge,
}

impl Ineq {
    fn is_strict(self) -> bool {
        matches!(self, Ineq::Lt | Ineq::Gt)
    }
    fn holds(self, v: f64) -> bool {
        match self {
            Ineq::Lt => v < 0.0,
            Ineq::Le => v <= 0.0,
            Ineq::Gt => v > 0.0,
            Ineq::Ge => v >= 0.0,
        }
    }
}

/// One interval of an inequality solution set. `None` bounds are
/// unbounded (−∞ for `lo`, +∞ for `hi`).
#[derive(Debug, Clone, PartialEq)]
pub struct SolutionInterval {
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    pub lo_closed: bool,
    pub hi_closed: bool,
}

impl std::fmt::Display for SolutionInterval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let open = if self.lo_closed && self.lo.is_some() {
            "["
        } else {
            "("
        };
        let close = if self.hi_closed && self.hi.is_some() {
            "]"
        } else {
            ")"
        };
        let lo = match self.lo {
            Some(v) => format!("{v}"),
            None => "-inf".to_string(),
        };
        let hi = match self.hi {
            Some(v) => format!("{v}"),
            None => "inf".to_string(),
        };
        write!(f, "{open}{lo}, {hi}{close}")
    }
}

/// Solve `expr <rel> 0` over the reals, returning solution intervals.
/// Roots (and poles) are located by the numeric scan; each segment
/// between consecutive boundaries is classified by its midpoint sign.
pub fn solve_inequality(
    expr: &Expr,
    rel: Ineq,
    var: &str,
    angle: AngleMode,
) -> Result<Vec<SolutionInterval>, CalcError> {
    if let Some(c) = is_number(expr) {
        return Ok(if rel.holds(rational_to_f64(&c)) {
            vec![SolutionInterval {
                lo: None,
                hi: None,
                lo_closed: true,
                hi_closed: true,
            }]
        } else {
            Vec::new()
        });
    }
    let eval = |x: f64| -> Option<f64> {
        let mut b = HashMap::new();
        b.insert(var.to_string(), x);
        eval_f64(expr, &b, angle).ok()
    };
    let candidates = numeric_roots(expr, var, angle)?;

    // Classify candidates as true roots (|f| small) or poles/gaps.
    let mut bounds: Vec<(f64, bool)> = Vec::new();
    for x in candidates {
        let is_root = matches!(eval(x), Some(v) if v.is_finite() && v.abs() < 1e-6);
        bounds.push((x, is_root));
    }
    bounds.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    bounds.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
    // Segment boundaries: window edges plus the candidates.
    let mut points: Vec<(f64, bool)> = vec![(-1000.0, false)];
    points.extend(bounds.iter().cloned());
    if points.last().map(|p| p.0).unwrap_or(0.0) < 1000.0 - 1e-9 {
        points.push((1000.0, false));
    }
    let mut out: Vec<SolutionInterval> = Vec::new();
    let mut current: Option<SolutionInterval> = None;
    for w in points.windows(2) {
        let (lo, lo_is_root) = w[0];
        let (hi, _hi_is_root) = w[1];
        if hi - lo < 1e-12 {
            continue;
        }
        let mid = 0.5 * (lo + hi);
        let Some(v) = eval(mid) else {
            if let Some(done) = current.take() {
                out.push(done);
            }
            continue;
        };
        if !rel.holds(v) {
            if let Some(mut done) = current.take() {
                // The interval ends at this segment's start (`lo`),
                // which is already recorded in `done.hi`.
                done.hi_closed = lo_is_root && !rel.is_strict();
                out.push(done);
            }
            continue;
        }
        match current {
            None => {
                current = Some(SolutionInterval {
                    lo: if lo <= -1000.0 + 1e-9 { None } else { Some(lo) },
                    hi: Some(hi),
                    lo_closed: lo_is_root && !rel.is_strict() && lo > -1000.0 + 1e-9,
                    hi_closed: false,
                });
            }
            Some(mut iv) => {
                // Merge across the shared boundary only when it is
                // a true root and the relation is non-strict.
                if lo_is_root && !rel.is_strict() && iv.hi == Some(lo) {
                    iv.hi = Some(hi);
                    current = Some(iv);
                } else {
                    iv.hi_closed = lo_is_root && !rel.is_strict();
                    out.push(iv);
                    current = Some(SolutionInterval {
                        lo: Some(lo),
                        hi: Some(hi),
                        lo_closed: lo_is_root && !rel.is_strict(),
                        hi_closed: false,
                    });
                }
            }
        }
    }
    if let Some(mut iv) = current.take() {
        if iv.hi == Some(1000.0) {
            iv.hi = None;
            iv.hi_closed = false;
        } else if let Some((_, is_root)) = bounds
            .iter()
            .find(|(x, _)| (x - iv.hi.unwrap()).abs() < 1e-9)
        {
            iv.hi_closed = *is_root && !rel.is_strict();
        }
        out.push(iv);
    }
    // Root points that are isolated solutions (non-strict only)
    // between two non-satisfying segments still belong.
    if !rel.is_strict() {
        for (x, is_root) in &bounds {
            if !is_root {
                continue;
            }
            let covered = out.iter().any(|iv| match (iv.lo, iv.hi) {
                (Some(l), Some(h)) => *x >= l - 1e-9 && *x <= h + 1e-9,
                (Some(l), None) => *x >= l - 1e-9,
                (None, Some(h)) => *x <= h + 1e-9,
                (None, None) => true,
            });
            if !covered {
                out.push(SolutionInterval {
                    lo: Some(*x),
                    hi: Some(*x),
                    lo_closed: true,
                    hi_closed: true,
                });
            }
        }
        out.sort_by(|a, b| {
            let ka = a.lo.unwrap_or(f64::NEG_INFINITY);
            let kb = b.lo.unwrap_or(f64::NEG_INFINITY);
            ka.partial_cmp(&kb).unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    Ok(out)
}

pub(crate) fn value_to_f64(v: &Value) -> f64 {
    match v {
        Value::Real(r) => r.to_f64_lossy(),
        Value::Rational(r) => r.to_real(Precision::Double).to_f64_lossy(),
        _ => f64::NAN,
    }
}

pub fn sum_series(
    expr: &Expr,
    var: &str,
    lo: i64,
    hi: i64,
    env: &Env,
    ctx: &Context,
) -> Result<Value, CalcError> {
    if lo > hi {
        return Ok(Value::Rational(Rational::from_i64(0, 1).unwrap()));
    }
    if hi.checked_sub(lo).map(|d| d > 1_000_000).unwrap_or(true) {
        return Err(CalcError::DomainError(
            "series range exceeds 1,000,000 terms".to_string(),
        ));
    }
    let mut acc: Option<Value> = None;
    for n in lo..=hi {
        let term = eval_with_int(expr, var, n, env, ctx)?;
        acc = Some(match (acc, term) {
            (None, t) => t,
            (Some(Value::Rational(a)), Value::Rational(b)) => Value::Rational(a.add(&b)?),
            (Some(a), b) => Value::Real(
                value_to_real_local(&a, ctx)?.add(&value_to_real_local(&b, ctx)?, ctx.precision)?,
            ),
        });
    }
    Ok(acc.unwrap())
}

pub fn product_series(
    expr: &Expr,
    var: &str,
    lo: i64,
    hi: i64,
    env: &Env,
    ctx: &Context,
) -> Result<Value, CalcError> {
    if lo > hi {
        return Ok(Value::Rational(Rational::from_i64(1, 1).unwrap()));
    }
    if hi.checked_sub(lo).map(|d| d > 1_000_000).unwrap_or(true) {
        return Err(CalcError::DomainError(
            "series range exceeds 1,000,000 terms".to_string(),
        ));
    }
    let mut acc: Option<Value> = None;
    for n in lo..=hi {
        let term = eval_with_int(expr, var, n, env, ctx)?;
        acc = Some(match (acc, term) {
            (None, t) => t,
            (Some(Value::Rational(a)), Value::Rational(b)) => Value::Rational(a.mul(&b)?),
            (Some(a), b) => Value::Real(
                value_to_real_local(&a, ctx)?.mul(&value_to_real_local(&b, ctx)?, ctx.precision)?,
            ),
        });
    }
    Ok(acc.unwrap())
}

/// Minimal complex number for eigenvalue computation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct C64 {
    pub re: f64,
    pub im: f64,
}

impl C64 {
    fn new(re: f64, im: f64) -> Self {
        C64 { re, im }
    }
    fn add(self, other: C64) -> C64 {
        C64::new(self.re + other.re, self.im + other.im)
    }
    fn sub(self, other: C64) -> C64 {
        C64::new(self.re - other.re, self.im - other.im)
    }
    fn mul(self, other: C64) -> C64 {
        C64::new(
            self.re * other.re - self.im * other.im,
            self.re * other.im + self.im * other.re,
        )
    }
    fn div(self, other: C64) -> C64 {
        let d = other.re * other.re + other.im * other.im;
        C64::new(
            (self.re * other.re + self.im * other.im) / d,
            (self.im * other.re - self.re * other.im) / d,
        )
    }
    fn norm2(self) -> f64 {
        self.re * self.re + self.im * self.im
    }
}

/// Eigenvalues of a square matrix (numeric, via the characteristic
/// polynomial and Durand–Kerner iteration). Works for any size, with
/// the tests covering 2×2 real and complex cases.
///
/// Known limitation: a Durand–Kerner step whose denominator is
/// zero (duplicate iterates, e.g. for a repeated eigenvalue) is
/// skipped, and if every step in an iteration is skipped the
/// iteration is treated as converged (`max_delta` stays 0), so
/// unconverged roots may be returned instead of an error.
pub fn eigenvalues(matrix: &[Vec<f64>]) -> Result<Vec<C64>, CalcError> {
    let n = matrix.len();
    if n == 0 || matrix.iter().any(|r| r.len() != n) {
        return Err(CalcError::DomainError(
            "eigenvalues requires a non-empty square matrix".to_string(),
        ));
    }
    if n == 1 {
        return Ok(vec![C64::new(matrix[0][0], 0.0)]);
    }
    // Faddeev–LeVerrier: coefficients c1..cn of λ^n + c1 λ^(n-1) + ... + cn.
    let mut b = vec![vec![0.0f64; n]; n];
    let mut coeffs: Vec<f64> = vec![1.0]; // c0
    for k in 1..=n {
        let mut m = b.clone();
        for (i, row) in m.iter_mut().enumerate() {
            row[i] += coeffs[k - 1];
        }
        // b = A * m
        let mut new_b = vec![vec![0.0f64; n]; n];
        for i in 0..n {
            for j in 0..n {
                new_b[i][j] = (0..n).map(|t| matrix[i][t] * m[t][j]).sum();
            }
        }
        let trace: f64 = (0..n).map(|i| new_b[i][i]).sum();
        let ck = -trace / k as f64;
        coeffs.push(ck);
        b = new_b;
    }
    // Polynomial coefficients descending: coeffs[0..=n]
    let mut roots: Vec<C64> = Vec::with_capacity(n);
    let seed = C64::new(0.4, 0.9);
    let mut r = C64::new(1.0, 0.0);
    for _ in 0..n {
        r = r.mul(seed);
        roots.push(r);
    }
    let eval_poly = |z: C64, coeffs: &[f64]| -> C64 {
        let mut acc = C64::new(coeffs[0], 0.0);
        for &c in &coeffs[1..] {
            acc = acc.mul(z).add(C64::new(c, 0.0));
        }
        acc
    };
    let mut converged = false;
    for _ in 0..200 {
        let mut max_delta = 0.0f64;
        for i in 0..n {
            let mut denom = C64::new(1.0, 0.0);
            for j in 0..n {
                if i != j {
                    denom = denom.mul(roots[i].sub(roots[j]));
                }
            }
            if denom.norm2() == 0.0 {
                continue;
            }
            let delta = eval_poly(roots[i], &coeffs).div(denom);
            roots[i] = roots[i].sub(delta);
            max_delta = max_delta.max(delta.norm2().sqrt());
        }
        if max_delta < 1e-12 {
            converged = true;
            break;
        }
    }
    if !converged {
        return Err(CalcError::DomainError(
            "eigenvalue iteration did not converge".to_string(),
        ));
    }
    roots.sort_by(|a, b| {
        a.re.partial_cmp(&b.re)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.im.partial_cmp(&b.im).unwrap_or(std::cmp::Ordering::Equal))
    });
    Ok(roots)
}

/// Solve `dy/dx = expr(x, y)` numerically (RK4) from `(x0, y0)` to `x1`.
#[allow(clippy::too_many_arguments)]
pub fn solve_ode(
    dy_dx: &Expr,
    x_var: &str,
    y_var: &str,
    x0: f64,
    y0: f64,
    x1: f64,
    steps: usize,
    ctx: &Context,
) -> Result<Vec<(f64, f64)>, CalcError> {
    const MAX_ODE_STEPS: usize = 100_000;
    if steps == 0 {
        return Err(CalcError::DomainError(
            "solve_ode needs at least 1 step".to_string(),
        ));
    }
    if steps > MAX_ODE_STEPS {
        return Err(CalcError::DomainError(format!(
            "solve_ode step count {steps} exceeds cap {MAX_ODE_STEPS}"
        )));
    }
    if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() {
        return Err(CalcError::NonFiniteNumber);
    }
    let f = |x: f64, y: f64| -> Result<f64, CalcError> {
        if !x.is_finite() || !y.is_finite() {
            return Err(CalcError::NonFiniteNumber);
        }
        let mut bindings = HashMap::new();
        bindings.insert(x_var.to_string(), x);
        bindings.insert(y_var.to_string(), y);
        let v = eval_f64(dy_dx, &bindings, ctx.angle_mode)?;
        if !v.is_finite() {
            return Err(CalcError::NonFiniteNumber);
        }
        Ok(v)
    };
    let h = (x1 - x0) / steps as f64;
    if !h.is_finite() {
        return Err(CalcError::NonFiniteNumber);
    }
    let mut x = x0;
    let mut y = y0;
    let mut out = vec![(x, y)];
    for _ in 0..steps {
        let k1 = f(x, y)?;
        let k2 = f(x + h / 2.0, y + h * k1 / 2.0)?;
        let k3 = f(x + h / 2.0, y + h * k2 / 2.0)?;
        let k4 = f(x + h, y + h * k3)?;
        y += h * (k1 + 2.0 * k2 + 2.0 * k3 + k4) / 6.0;
        x += h;
        if !x.is_finite() || !y.is_finite() {
            return Err(CalcError::NonFiniteNumber);
        }
        out.push((x, y));
    }
    Ok(out)
}

fn poly_value_to_value(r: &Rational) -> Value {
    Value::Rational(r.clone())
}

#[cfg(test)]
mod tests {
    use super::super::common::test_support::{eval_num, p};
    use super::super::diff::differentiate;
    use super::*;

    #[test]
    fn solve_closed_form_trig_exp() {
        // Closed form returns the principal solutions only (the
        // numeric scan would return every root in [-10, 10]).
        let roots = solve(&p("sin(x) - 1 / 2"), "x").unwrap();
        assert_eq!(roots.len(), 2);
        assert!((value_to_f64(&roots[0]) - std::f64::consts::FRAC_PI_6).abs() < 1e-9);
        assert!(
            (value_to_f64(&roots[1]) - (std::f64::consts::PI - std::f64::consts::FRAC_PI_6)).abs()
                < 1e-9
        );
        let roots = solve(&p("cos(x)"), "x").unwrap();
        assert_eq!(roots.len(), 2);
        assert!((value_to_f64(&roots[0]) - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        assert!((value_to_f64(&roots[1]) - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        let roots = solve(&p("tan(x) - 1"), "x").unwrap();
        assert_eq!(roots.len(), 1);
        assert!((value_to_f64(&roots[0]) - std::f64::consts::FRAC_PI_4).abs() < 1e-9);
        // exp(x) = 2 -> ln(2); ln(x) = 1 -> e.
        let roots = solve(&p("exp(x) - 2"), "x").unwrap();
        assert_eq!(roots.len(), 1);
        assert!((value_to_f64(&roots[0]) - 2.0f64.ln()).abs() < 1e-9);
        let roots = solve(&p("ln(x) - 1"), "x").unwrap();
        assert_eq!(roots.len(), 1);
        assert!((value_to_f64(&roots[0]) - std::f64::consts::E).abs() < 1e-9);
        // Linear argument: sin(2x) = 1/2 -> x = pi/12 and 5pi/12.
        let roots = solve(&p("sin(2 * x) - 1 / 2"), "x").unwrap();
        assert_eq!(roots.len(), 2);
        assert!((value_to_f64(&roots[0]) - std::f64::consts::PI / 12.0).abs() < 1e-9);
        assert!((value_to_f64(&roots[1]) - 5.0 * std::f64::consts::PI / 12.0).abs() < 1e-9);
    }

    #[test]
    fn solve_trig_complex_values() {
        // sin(x) = 2 -> pi/2 +/- i*acosh(2).
        let roots = solve(&p("sin(x) - 2"), "x").unwrap();
        assert_eq!(roots.len(), 2);
        let im = 2.0f64.acosh();
        assert!(roots.iter().any(|r| match r {
            Value::Complex(re, i) =>
                (re.to_f64_lossy() - std::f64::consts::FRAC_PI_2).abs() < 1e-9
                    && (i.to_f64_lossy() - im).abs() < 1e-9,
            _ => false,
        }));
        assert!(roots.iter().any(|r| match r {
            Value::Complex(re, i) =>
                (re.to_f64_lossy() - std::f64::consts::FRAC_PI_2).abs() < 1e-9
                    && (i.to_f64_lossy() + im).abs() < 1e-9,
            _ => false,
        }));
        // cos(x) = 2 -> +/- i*acosh(2).
        let roots = solve(&p("cos(x) - 2"), "x").unwrap();
        assert_eq!(roots.len(), 2);
        assert!(roots.iter().any(|r| match r {
            Value::Complex(re, i) =>
                re.to_f64_lossy().abs() < 1e-9 && (i.to_f64_lossy() - im).abs() < 1e-9,
            _ => false,
        }));
        // sin(x) = -2 -> -pi/2 +/- i*acosh(2).
        let roots = solve(&p("sin(x) + 2"), "x").unwrap();
        assert_eq!(roots.len(), 2);
        assert!(roots.iter().any(|r| match r {
            Value::Complex(re, i) =>
                (re.to_f64_lossy() + std::f64::consts::FRAC_PI_2).abs() < 1e-9
                    && (i.to_f64_lossy() - im).abs() < 1e-9,
            _ => false,
        }));
    }

    #[test]
    fn solve_quadratic_complex_roots() {
        let roots = solve(&p("x ^ 2 + 1"), "x").unwrap();
        assert_eq!(roots.len(), 2);
        match &roots[0] {
            Value::Complex(re, im) => {
                assert!((re.to_f64_lossy()).abs() < 1e-12);
                assert!((im.to_f64_lossy() - 1.0).abs() < 1e-12);
            }
            other => panic!("expected complex root, got {other:?}"),
        }
        match &roots[1] {
            Value::Complex(re, im) => {
                assert!((re.to_f64_lossy()).abs() < 1e-12);
                assert!((im.to_f64_lossy() + 1.0).abs() < 1e-12);
            }
            other => panic!("expected complex root, got {other:?}"),
        }
        // x^2 + 2x + 5 -> -1 +/- 2i.
        let roots = solve(&p("x ^ 2 + 2 * x + 5"), "x").unwrap();
        assert_eq!(roots.len(), 2);
        match &roots[0] {
            Value::Complex(re, im) => {
                assert!((re.to_f64_lossy() + 1.0).abs() < 1e-12);
                assert!((im.to_f64_lossy() - 2.0).abs() < 1e-12);
            }
            other => panic!("expected complex root, got {other:?}"),
        }
        // Real quadratics still return rational roots.
        let roots = solve(&p("x ^ 2 - 4"), "x").unwrap();
        assert_eq!(roots.len(), 2);
        assert!(matches!(&roots[0], Value::Rational(r) if r.to_string() == "-2"));
    }

    #[test]
    fn solve_cubic_quartic_complex_roots() {
        // x^3 - 1 -> 1, -1/2 +/- i*sqrt(3)/2.
        let roots = solve(&p("x ^ 3 - 1"), "x").unwrap();
        assert_eq!(roots.len(), 3);
        assert!(roots
            .iter()
            .any(|r| matches!(r, Value::Real(v) if (v.to_f64_lossy() - 1.0).abs() < 1e-8)));
        assert!(roots.iter().any(|r| match r {
            Value::Complex(re, im) =>
                (re.to_f64_lossy() + 0.5).abs() < 1e-8
                    && (im.to_f64_lossy() - (3.0f64).sqrt() / 2.0).abs() < 1e-8,
            _ => false,
        }));
        // x^3 + x -> 0, +/- i.
        let roots = solve(&p("x ^ 3 + x"), "x").unwrap();
        assert_eq!(roots.len(), 3);
        assert!(roots
            .iter()
            .any(|r| matches!(r, Value::Real(v) if v.to_f64_lossy().abs() < 1e-8)));
        assert!(roots.iter().any(|r| matches!(r, Value::Complex(re, im) if re.to_f64_lossy().abs() < 1e-8 && (im.to_f64_lossy() - 1.0).abs() < 1e-8)));
        // x^4 - 1 -> 1, -1, i, -i.
        let roots = solve(&p("x ^ 4 - 1"), "x").unwrap();
        assert_eq!(roots.len(), 4);
        assert!(roots.iter().any(|r| matches!(r, Value::Complex(re, im) if re.to_f64_lossy().abs() < 1e-8 && (im.to_f64_lossy() - 1.0).abs() < 1e-8)));
        // x^4 + 1 -> exp(i*pi/4) family: re = +/- sqrt(2)/2, im = +/- sqrt(2)/2.
        let roots = solve(&p("x ^ 4 + 1"), "x").unwrap();
        assert_eq!(roots.len(), 4);
        let s = (2.0f64).sqrt() / 2.0;
        assert!(roots.iter().any(|r| match r {
            Value::Complex(re, im) =>
                (re.to_f64_lossy() - s).abs() < 1e-8 && (im.to_f64_lossy() - s).abs() < 1e-8,
            _ => false,
        }));
    }

    #[test]
    fn solve_wide_window_and_degree_five() {
        // Root outside the old [-10, 10] window.
        let roots = solve(&p("sin(x) - sin(50)"), "x").unwrap();
        assert!(roots.iter().any(|r| (value_to_f64(r) - 50.0).abs() < 1e-6));
        // Degree 5: x^5 - 1 has one real and two complex pairs.
        let roots = solve(&p("x ^ 5 - 1"), "x").unwrap();
        assert_eq!(roots.len(), 5);
        assert!(roots
            .iter()
            .any(|r| matches!(r, Value::Real(v) if (v.to_f64_lossy() - 1.0).abs() < 1e-8)));
        assert_eq!(
            roots
                .iter()
                .filter(|r| matches!(r, Value::Complex(..)))
                .count(),
            4
        );
    }

    #[test]
    fn solve_equation_form_and_angle_mode() {
        // f(x) = g(x) form.
        let roots = solve_eq(&p("x ^ 2"), &p("4"), "x", AngleMode::Radians).unwrap();
        assert_eq!(roots.len(), 2);
        assert!(matches!(&roots[0], Value::Rational(r) if r.to_string() == "-2"));
        // Degrees mode: sin(x) = 0 has root 180.
        let roots = solve_with_angle(&p("sin(x)"), "x", AngleMode::Degrees).unwrap();
        assert!(roots.iter().any(|r| (value_to_f64(r) - 180.0).abs() < 1e-6));
        // Radians mode keeps pi.
        let roots = solve_with_angle(&p("sin(x)"), "x", AngleMode::Radians).unwrap();
        assert!(roots
            .iter()
            .any(|r| (value_to_f64(r) - std::f64::consts::PI).abs() < 1e-6));
    }

    #[test]
    fn solve_tangent_root() {
        // (x - 1)^2 * sin(x) has a double root at 1 (no sign change).
        let roots = solve(&p("(x - 1) ^ 2 * sin(x)"), "x").unwrap();
        assert!(roots.iter().any(|r| (value_to_f64(r) - 1.0).abs() < 1e-6));
    }

    #[test]
    fn solve_symbolic_coefficients() {
        // Linear with symbolic coefficients: x = -b/a.
        let roots = solve_symbolic(&p("a * x + b"), "x").unwrap();
        assert_eq!(roots.len(), 1);
        let mut b = HashMap::new();
        b.insert("a".to_string(), 3.0);
        b.insert("b".to_string(), 6.0);
        assert!((eval_f64(&roots[0], &b, AngleMode::Radians).unwrap() + 2.0).abs() < 1e-12);
        // Quadratic with symbolic coefficients: the quadratic formula.
        // (`c` is the speed-of-light constant, so use `d` for the
        // constant term here.)
        let roots = solve_symbolic(&p("a * x ^ 2 + b * x + d"), "x").unwrap();
        assert_eq!(roots.len(), 2);
        let mut b = HashMap::new();
        b.insert("a".to_string(), 1.0);
        b.insert("b".to_string(), 0.0);
        b.insert("d".to_string(), -4.0);
        let mut vals: Vec<f64> = roots
            .iter()
            .map(|r| eval_f64(r, &b, AngleMode::Radians).unwrap())
            .collect();
        vals.sort_by(|x, y| x.partial_cmp(y).unwrap());
        assert!((vals[0] + 2.0).abs() < 1e-12);
        assert!((vals[1] - 2.0).abs() < 1e-12);
        // Non-polynomial and high-degree inputs are not symbolic.
        assert!(solve_symbolic(&p("sin(x)"), "x").is_err());
        assert!(solve_symbolic(&p("x ^ 3 - 1"), "x").is_err());
    }

    #[test]
    fn solve_lambert_w() {
        // x * exp(x) = 1 -> W(1).
        let roots = solve(&p("x * exp(x) - 1"), "x").unwrap();
        assert_eq!(roots.len(), 1);
        assert!((value_to_f64(&roots[0]) - 0.567_143_290_409_784).abs() < 1e-9);
        // exp(x) = 3x -> principal branch root.
        let roots = solve(&p("exp(x) - 3 * x"), "x").unwrap();
        assert_eq!(roots.len(), 1);
        let r = value_to_f64(&roots[0]);
        assert!((r.exp() - 3.0 * r).abs() < 1e-9);
        // No real solutions when the W argument is below -1/e.
        assert!(solve(&p("x * exp(x) + 1"), "x").unwrap().is_empty());
        // Lambert W builtin values.
        let close = |s: &str, expected: f64| {
            let v = crate::eval::eval_str(s, &Env::new(), &Context::default()).unwrap();
            assert!(
                (v.to_string().parse::<f64>().unwrap() - expected).abs() < 1e-12,
                "{s} = {v}, expected {expected}"
            );
        };
        close("lambertw(0)", 0.0);
        close("lambertw(1)", 0.567_143_290_409_784);
        close("lambertw(-0.1)", -0.11183255915896297);
        // d/dx W(x) = W(x) / (x * (1 + W(x))).
        let d = differentiate(&p("lambertw(x)"), "x").unwrap();
        let w = 0.567_143_290_409_784;
        assert!((eval_num(&d, "x", 1.0) - w / (1.0 + w)).abs() < 1e-12);
    }

    #[test]
    fn solve_inequalities() {
        let iv = |expr: &str, rel: Ineq| {
            solve_inequality(&p(expr), rel, "x", AngleMode::Radians).unwrap()
        };
        // x^2 - 4 > 0 -> (-inf, -2), (2, inf)
        let r = iv("x ^ 2 - 4", Ineq::Gt);

        assert_eq!(r.len(), 2);
        assert_eq!(r[0].lo, None);
        assert!((r[0].hi.unwrap() + 2.0).abs() < 1e-9);
        assert!(!r[0].hi_closed);
        assert!((r[1].lo.unwrap() - 2.0).abs() < 1e-9);
        assert_eq!(r[1].hi, None);
        // x^2 - 4 >= 0 -> endpoints included.
        let r = iv("x ^ 2 - 4", Ineq::Ge);
        assert_eq!(r.len(), 2);
        assert!(r[0].hi_closed);
        assert!(r[1].lo_closed);
        // x^2 - 4 < 0 -> (-2, 2); <= 0 -> [-2, 2].
        let r = iv("x ^ 2 - 4", Ineq::Lt);
        assert_eq!(r.len(), 1);
        assert!((r[0].lo.unwrap() + 2.0).abs() < 1e-9);
        assert!((r[0].hi.unwrap() - 2.0).abs() < 1e-9);
        assert!(!r[0].lo_closed && !r[0].hi_closed);
        let r = iv("x ^ 2 - 4", Ineq::Le);
        assert!(r[0].lo_closed && r[0].hi_closed);
        // Tangent root: (x-1)^2 > 0 excludes 1; >= 0 is the whole line.
        let r = iv("(x - 1) ^ 2", Ineq::Gt);
        assert_eq!(r.len(), 2);
        assert!((r[0].hi.unwrap() - 1.0).abs() < 1e-6);
        assert!((r[1].lo.unwrap() - 1.0).abs() < 1e-6);
        let r = iv("(x - 1) ^ 2", Ineq::Ge);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].lo, None);
        assert_eq!(r[0].hi, None);
        // Pole: 1/(x-1) > 0 -> (1, inf), pole excluded.
        let r = iv("1 / (x - 1)", Ineq::Gt);
        assert_eq!(r.len(), 1);
        assert!((r[0].lo.unwrap() - 1.0).abs() < 1e-9);
        assert!(!r[0].lo_closed);
        assert_eq!(r[0].hi, None);
        // sin(x) > 0 has intervals (0, pi), (2pi, 3pi), ...
        let r = iv("sin(x)", Ineq::Gt);
        assert!(r.iter().any(|i| {
            (i.lo.unwrap() - 0.0).abs() < 1e-6
                && (i.hi.unwrap() - std::f64::consts::PI).abs() < 1e-6
        }));
        assert!(r.iter().any(|i| {
            (i.lo.unwrap() - 2.0 * std::f64::consts::PI).abs() < 1e-6
                && (i.hi.unwrap() - 3.0 * std::f64::consts::PI).abs() < 1e-6
        }));
        // Constants.
        assert_eq!(iv("1", Ineq::Gt).len(), 1);
        assert!(iv("1", Ineq::Lt).is_empty());
        assert!(iv("-1", Ineq::Gt).is_empty());
    }

    #[test]
    fn solve_polynomial_and_trig() {
        let roots = solve(&p("x ^ 2 - 4"), "x").unwrap();
        assert_eq!(roots.len(), 2);
        assert!(matches!(&roots[0], Value::Rational(r) if r.to_string() == "-2"));
        assert!(matches!(&roots[1], Value::Rational(r) if r.as_i64() == Some(2)));
        let roots = solve(&p("sin(x)"), "x").unwrap();
        assert!(roots.iter().any(|r| value_to_f64(r).abs() < 1e-9));
    }

    #[test]
    fn sums_and_products() {
        let s = sum_series(&p("k"), "k", 1, 10, &Env::new(), &Context::default()).unwrap();
        assert_eq!(s.to_string(), "55");
        let pr = product_series(&p("k"), "k", 1, 5, &Env::new(), &Context::default()).unwrap();
        assert_eq!(pr.to_string(), "120");
    }

    #[test]
    fn eigenvalues_diagonal_and_rotation() {
        let mut ev = eigenvalues(&[vec![2.0, 0.0], vec![0.0, 3.0]]).unwrap();
        ev.sort_by(|a, b| a.re.partial_cmp(&b.re).unwrap());
        assert!((ev[0].re - 2.0).abs() < 1e-8 && ev[0].im.abs() < 1e-8);
        assert!((ev[1].re - 3.0).abs() < 1e-8 && ev[1].im.abs() < 1e-8);
        let ev = eigenvalues(&[vec![0.0, -1.0], vec![1.0, 0.0]]).unwrap();
        assert!(ev
            .iter()
            .any(|e| e.re.abs() < 1e-8 && (e.im - 1.0).abs() < 1e-8));
        assert!(ev
            .iter()
            .any(|e| e.re.abs() < 1e-8 && (e.im + 1.0).abs() < 1e-8));
    }

    #[test]
    fn ode_rk4() {
        // dy/dx = x, y(0)=0  =>  y(1) = 0.5
        let pts = solve_ode(&p("x"), "x", "y", 0.0, 0.0, 1.0, 100, &Context::default()).unwrap();
        assert!((pts.last().unwrap().1 - 0.5).abs() < 1e-9);
        // dy/dx = y, y(0)=1  =>  y(1) = e
        let pts = solve_ode(&p("y"), "x", "y", 0.0, 1.0, 1.0, 200, &Context::default()).unwrap();
        assert!((pts.last().unwrap().1 - std::f64::consts::E).abs() < 1e-6);
    }

    #[test]
    fn ode_step_cap_and_nonfinite() {
        assert!(solve_ode(
            &p("x"),
            "x",
            "y",
            0.0,
            0.0,
            1.0,
            100_001,
            &Context::default()
        )
        .is_err());
        assert!(solve_ode(
            &p("x"),
            "x",
            "y",
            0.0,
            f64::INFINITY,
            1.0,
            10,
            &Context::default()
        )
        .is_err());
        assert!(solve_ode(
            &p("x"),
            "x",
            "y",
            0.0,
            0.0,
            f64::NAN,
            10,
            &Context::default()
        )
        .is_err());
        // y' = y^2 blows up in finite time; the integrator must
        // report an error rather than return infinite values.
        assert!(solve_ode(
            &p("y ^ 2"),
            "x",
            "y",
            0.0,
            1.0,
            10.0,
            1000,
            &Context::default()
        )
        .is_err());
    }
}
