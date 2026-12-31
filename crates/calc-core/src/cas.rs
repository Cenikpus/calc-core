//! Computer algebra system: symbolic simplification, differentiation,
//! integration, solving, limits, series, and polynomial factorization.
//!
//! Works on the shared `Expr` AST. Polynomial arithmetic is exact over
//! `Rational`. Operations outside the supported table return
//! `CalcError::Unsupported` rather than a silently wrong answer.

use crate::error::CalcError;
use crate::eval::{eval_f64, AngleMode, Context, Env, Value};
use crate::expr::{BinOp, Constant, Expr};

use crate::number::{Precision, Rational, Real};
use std::collections::HashMap;

/// Cap on recursive CAS traversal depth (`simplify`,
/// `differentiate_inner`, `integrate_inner_d`). Flat chains build
/// left-deep trees, so depth must be incremented on every descent.
const MAX_CAS_DEPTH: usize = 32;

// ---------- small expression constructors ----------

fn num(n: i64) -> Expr {
    Expr::Number(Rational::from_i64(n, 1).unwrap())
}

fn rat(r: Rational) -> Expr {
    Expr::Number(r)
}

fn vexpr(name: &str) -> Expr {
    Expr::Variable(name.to_string())
}

fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::BinOp {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}

fn neg(e: Expr) -> Expr {
    Expr::Neg(Box::new(e))
}

fn is_number(e: &Expr) -> Option<Rational> {
    match e {
        Expr::Number(r) => Some(r.clone()),
        _ => None,
    }
}

fn is_zero(e: &Expr) -> bool {
    is_number(e).map(|r| r.to_string() == "0").unwrap_or(false)
}

fn is_one(e: &Expr) -> bool {
    is_number(e).map(|r| r.to_string() == "1").unwrap_or(false)
}

/// Parse a `Rational`'s Display ("n" or "n/d") back into integer parts.
fn rational_parts(r: &Rational) -> Option<(i64, i64)> {
    let s = r.to_string();
    match s.split_once('/') {
        Some((n, d)) => Some((n.parse().ok()?, d.parse().ok()?)),
        None => Some((s.parse().ok()?, 1)),
    }
}

fn rational_is_zero(r: &Rational) -> bool {
    r.to_string() == "0"
}

fn rational_is_one(r: &Rational) -> bool {
    r.to_string() == "1"
}

/// Extract a rational exponent from `Number`, `-Number`, `p / q`,
/// or `-(p / q)` forms.
fn exponent_rational(e: &Expr) -> Option<(i64, i64)> {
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
fn rationalize(v: f64) -> Option<Rational> {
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

// ---------- polynomials ----------

/// Single-variable polynomial with exact rational coefficients,
/// ascending powers: `coeffs[i]` multiplies `var^i`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Poly {
    pub var: String,
    pub coeffs: Vec<Rational>,
}

impl Poly {
    fn degree(&self) -> usize {
        let mut d = self.coeffs.len().saturating_sub(1);
        while d > 0 && rational_is_zero(&self.coeffs[d]) {
            d -= 1;
        }
        d
    }

    fn trim(&mut self) {
        while self.coeffs.len() > 1 && rational_is_zero(self.coeffs.last().unwrap()) {
            self.coeffs.pop();
        }
        if self.coeffs.is_empty() {
            self.coeffs.push(Rational::from_i64(0, 1).unwrap());
        }
    }

    fn eval_at(&self, x: &Rational) -> Rational {
        // Horner.
        let mut acc = Rational::from_i64(0, 1).unwrap();
        for c in self.coeffs.iter().rev() {
            acc = acc.mul(x).unwrap().add(c).unwrap();
        }
        acc
    }

    fn mul(&self, other: &Poly) -> Poly {
        assert_eq!(self.var, other.var);
        let mut coeffs =
            vec![Rational::from_i64(0, 1).unwrap(); self.coeffs.len() + other.coeffs.len() - 1];
        for (i, a) in self.coeffs.iter().enumerate() {
            for (j, b) in other.coeffs.iter().enumerate() {
                coeffs[i + j] = coeffs[i + j].add(&a.mul(b).unwrap()).unwrap();
            }
        }
        let mut p = Poly {
            var: self.var.clone(),
            coeffs,
        };
        p.trim();
        p
    }

    fn add(&self, other: &Poly) -> Poly {
        assert_eq!(self.var, other.var);
        let n = self.coeffs.len().max(other.coeffs.len());
        let mut coeffs = Vec::with_capacity(n);
        for i in 0..n {
            let a = self
                .coeffs
                .get(i)
                .cloned()
                .unwrap_or_else(|| Rational::from_i64(0, 1).unwrap());
            let b = other
                .coeffs
                .get(i)
                .cloned()
                .unwrap_or_else(|| Rational::from_i64(0, 1).unwrap());
            coeffs.push(a.add(&b).unwrap());
        }
        let mut p = Poly {
            var: self.var.clone(),
            coeffs,
        };
        p.trim();
        p
    }

    /// Divide by `(var - root)`; returns the quotient when `root` is a
    /// root, otherwise `None`.
    fn divide_by_root(&self, root: &Rational) -> Option<Poly> {
        let d = self.degree();
        if d == 0 {
            return None;
        }
        if !rational_is_zero(&self.eval_at(root)) {
            return None;
        }
        let mut quotient = vec![Rational::from_i64(0, 1).unwrap(); d];
        let mut remainder = self.coeffs[d].clone();
        for i in (0..d).rev() {
            quotient[i] = remainder.clone();
            remainder = self.coeffs[i]
                .clone()
                .add(&remainder.mul(root).unwrap())
                .unwrap();
        }
        let mut p = Poly {
            var: self.var.clone(),
            coeffs: quotient,
        };
        p.trim();
        Some(p)
    }
}

/// Convert an expression to a single-variable polynomial, or `None` if
/// it is not one.
pub fn poly_from_expr(expr: &Expr) -> Result<Option<Poly>, CalcError> {
    match expr {
        Expr::Number(r) => Ok(Some(Poly {
            var: String::new(),
            coeffs: vec![r.clone()],
        })),
        Expr::Variable(name) => {
            // A bare variable: caller fixes the var name; mark with its own.
            Ok(Some(Poly {
                var: name.clone(),
                coeffs: vec![
                    Rational::from_i64(0, 1).unwrap(),
                    Rational::from_i64(1, 1).unwrap(),
                ],
            }))
        }
        Expr::Neg(inner) => Ok(poly_from_expr(inner)?.map(|mut p| {
            for c in p.coeffs.iter_mut() {
                *c = c.neg();
            }
            p
        })),
        Expr::BinOp { op, lhs, rhs } => {
            let a = poly_from_expr(lhs)?;
            let b = poly_from_expr(rhs)?;
            match (op, a, b) {
                (BinOp::Add, Some(a), Some(b)) => {
                    if !a.var.is_empty() && !b.var.is_empty() && a.var != b.var {
                        return Ok(None);
                    }
                    let v = if a.var.is_empty() {
                        b.var.clone()
                    } else {
                        a.var.clone()
                    };
                    let mut a = a;
                    let mut b = b;
                    if a.var.is_empty() {
                        a.var = v.clone();
                    }
                    if b.var.is_empty() {
                        b.var = v.clone();
                    }
                    Ok(Some(a.add(&b)))
                }
                (BinOp::Sub, Some(a), Some(b)) => {
                    let neg_b = Poly {
                        coeffs: b.coeffs.iter().map(|c| c.neg()).collect(),
                        var: b.var,
                    };
                    poly_from_expr(&Expr::BinOp {
                        op: BinOp::Add,
                        lhs: Box::new(poly_to_expr(&a)),
                        rhs: Box::new(poly_to_expr(&neg_b)),
                    })
                }
                (BinOp::Mul, Some(a), Some(b)) => {
                    if !a.var.is_empty() && !b.var.is_empty() && a.var != b.var {
                        return Ok(None);
                    }
                    let v = if a.var.is_empty() {
                        b.var.clone()
                    } else {
                        a.var.clone()
                    };
                    let mut a = a;
                    let mut b = b;
                    if a.var.is_empty() {
                        a.var = v.clone();
                    }
                    if b.var.is_empty() {
                        b.var = v.clone();
                    }
                    Ok(Some(a.mul(&b)))
                }
                (BinOp::Pow, Some(base), Some(exp)) => {
                    if exp.coeffs.len() > 1 || !exp.coeffs[0].is_integer() {
                        return Ok(None);
                    }
                    let (e, den) = match rational_parts(&exp.coeffs[0]) {
                        Some(v) => v,
                        None => return Ok(None),
                    };
                    if den != 1 || !(0..=64).contains(&e) {
                        return Ok(None);
                    }
                    let mut result = Poly {
                        var: base.var.clone(),
                        coeffs: vec![Rational::from_i64(1, 1).unwrap()],
                    };
                    for _ in 0..e {
                        result = result.mul(&base);
                    }
                    Ok(Some(result))
                }
                (BinOp::Div, Some(a), Some(b)) => {
                    // Division by a nonzero constant scales coefficients.
                    if b.var.is_empty() && b.coeffs.len() == 1 && !rational_is_zero(&b.coeffs[0]) {
                        Ok(Some(a.scaled_by(&b.coeffs[0])?))
                    } else {
                        Ok(None)
                    }
                }
                _ => Ok(None),
            }
        }
        _ => Ok(None),
    }
}

impl Poly {
    /// Divide every coefficient by a nonzero constant.
    fn scaled_by(&self, d: &Rational) -> Result<Poly, CalcError> {
        let mut coeffs = Vec::with_capacity(self.coeffs.len());
        for c in &self.coeffs {
            coeffs.push(c.div(d)?);
        }
        Ok(Poly {
            var: self.var.clone(),
            coeffs,
        })
    }
}

fn poly_term(coeff: &Rational, var_name: &str, power: usize) -> Option<Expr> {
    if rational_is_zero(coeff) {
        return None;
    }
    let var_pow: Expr = match power {
        0 => return Some(rat(coeff.clone())),
        1 => vexpr(var_name),
        _ => bin(BinOp::Pow, vexpr(var_name), num(power as i64)),
    };
    if rational_is_one(coeff) {
        Some(var_pow)
    } else {
        Some(bin(BinOp::Mul, rat(coeff.clone()), var_pow))
    }
}

pub fn poly_to_expr(p: &Poly) -> Expr {
    let mut terms: Vec<Expr> = Vec::new();
    for (power, coeff) in p.coeffs.iter().enumerate() {
        if let Some(t) = poly_term(coeff, &p.var, power) {
            terms.push(t);
        }
    }
    if terms.is_empty() {
        return num(0);
    }
    // Descending powers for readability.
    terms.reverse();
    let mut result = terms.remove(0);
    for t in terms {
        // Negative constant terms display as subtraction.
        if let Some(r) = is_number(&t) {
            if r.to_string().starts_with('-') {
                result = bin(BinOp::Sub, result, rat(r.neg()));
                continue;
            }
        }
        result = bin(BinOp::Add, result, t);
    }
    result
}

/// Extract `a` from a linear argument `a*var + b` (or `a*var`,
/// `var`, or a constant multiple of the variable).
fn linear_argument(arg: &Expr, var: &str) -> Option<(Rational, Expr)> {
    match arg {
        Expr::Variable(n) if n == var => Some((Rational::from_i64(1, 1).unwrap(), num(0))),
        Expr::BinOp {
            op: BinOp::Mul,
            lhs,
            rhs,
        } => {
            if let Some(a) = is_number(lhs) {
                if matches!(rhs.as_ref(), Expr::Variable(n) if n == var) {
                    return Some((a, num(0)));
                }
            }
            if let Some(a) = is_number(rhs) {
                if matches!(lhs.as_ref(), Expr::Variable(n) if n == var) {
                    return Some((a, num(0)));
                }
            }
            None
        }
        Expr::BinOp {
            op: BinOp::Add,
            lhs,
            rhs,
        } => {
            if let Some((a, _)) = linear_argument(lhs, var) {
                if is_number(rhs).is_some() {
                    return Some((a, (**rhs).clone()));
                }
            }
            if let Some((a, _)) = linear_argument(rhs, var) {
                if is_number(lhs).is_some() {
                    return Some((a, (**lhs).clone()));
                }
            }
            None
        }
        Expr::BinOp {
            op: BinOp::Sub,
            lhs,
            rhs,
        } => {
            if let Some((a, b)) = linear_argument(lhs, var) {
                if is_number(rhs).is_some() {
                    return Some((a, bin(BinOp::Sub, b, (**rhs).clone())));
                }
            }
            None
        }
        Expr::Neg(inner) => linear_argument(inner, var).map(|(a, b)| (a.neg(), neg(b))),
        _ => None,
    }
}

/// Replace every occurrence of `Variable(var)` with `replacement`.
fn substitute_var(expr: &Expr, var: &str, replacement: &Expr) -> Expr {
    match expr {
        Expr::Variable(n) if n == var => replacement.clone(),
        Expr::Neg(inner) => neg(substitute_var(inner, var, replacement)),
        Expr::BinOp { op, lhs, rhs } => bin(
            *op,
            substitute_var(lhs, var, replacement),
            substitute_var(rhs, var, replacement),
        ),
        Expr::Call { name, args } => call(
            name,
            args.iter()
                .map(|a| substitute_var(a, var, replacement))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn gcd_i64(mut a: i64, mut b: i64) -> i64 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a
}

fn divisors(n: i64) -> Vec<i64> {
    let mut out = Vec::new();
    if n == 0 {
        return out;
    }
    let mut d = 1i64;
    while d * d <= n.abs() {
        if n.abs() % d == 0 {
            out.push(d);
            if d * d != n.abs() {
                out.push(n.abs() / d);
            }
        }
        d += 1;
    }
    out
}

fn rational_root_candidates(p: &Poly) -> Vec<Rational> {
    let d = p.degree();
    if d == 0 {
        return Vec::new();
    }
    // Clear denominators first: scale every coefficient by the lcm
    // of their denominators so the rational-root theorem applies
    // to an integer polynomial (candidates p/q with p | constant,
    // q | leading coefficient of the *cleared* polynomial).
    let mut denom_lcm: i64 = 1;
    let mut parts: Vec<(i64, i64)> = Vec::new();
    for c in &p.coeffs {
        match rational_parts(c) {
            Some((n, den)) => {
                parts.push((n, den));
                denom_lcm = denom_lcm / gcd_i64(denom_lcm, den) * den;
            }
            None => return Vec::new(),
        }
    }
    let cleared: Vec<i64> = parts.iter().map(|(n, den)| n * (denom_lcm / den)).collect();
    let c_num = cleared[0];
    let a_num = cleared[d];
    if c_num == 0 || a_num == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for nd in divisors(c_num) {
        for dd in divisors(a_num) {
            for sign in [1i64, -1] {
                if let Ok(r) = Rational::from_i64(sign * nd, dd) {
                    if !out.contains(&r) {
                        out.push(r);
                    }
                }
            }
        }
    }
    out
}

fn find_rational_roots(p: &Poly) -> (Vec<Rational>, Poly) {
    let mut roots = Vec::new();
    let mut current = p.clone();
    while current.degree() >= 1 {
        let mut found: Option<Rational> = None;
        for cand in rational_root_candidates(&current) {
            if rational_is_zero(&current.eval_at(&cand)) {
                found = Some(cand);
                break;
            }
        }
        match found {
            Some(r) => {
                if let Some(q) = current.divide_by_root(&r) {
                    roots.push(r);
                    current = q;
                } else {
                    break;
                }
            }
            None => break,
        }
    }
    (roots, current)
}

/// Expand products of sums and powers of polynomials.
pub fn expand(expr: &Expr) -> Result<Expr, CalcError> {
    if let Some(p) = poly_from_expr(expr)? {
        if !p.var.is_empty() || p.degree() <= 1 {
            return Ok(poly_to_expr(&p));
        }
        return Ok(poly_to_expr(&p));
    }
    match expr {
        Expr::BinOp {
            op: BinOp::Mul,
            lhs,
            rhs,
        } => {
            let l = expand(lhs)?;
            let r = expand(rhs)?;
            expand_mul(&l, &r)
        }
        Expr::BinOp {
            op: BinOp::Pow,
            lhs,
            rhs,
        } => {
            if let Some(e) = is_number(rhs) {
                if e.is_integer() {
                    if let Some((exp, _)) = rational_parts(&e) {
                        if (0..=128).contains(&exp) {
                            let base = expand(lhs)?;
                            // Expand algebraic sums/products by repeated
                            // multiplication; powers of functions stay
                            // factored (as on HP).
                            if matches!(
                                base,
                                Expr::BinOp {
                                    op: BinOp::Add | BinOp::Sub | BinOp::Mul,
                                    ..
                                }
                            ) {
                                let mut result = num(1);
                                for _ in 0..exp {
                                    result = expand_mul(&result, &base)?;
                                }
                                return Ok(result);
                            }
                            return Ok(bin(BinOp::Pow, base, expand(rhs)?));
                        }
                    }
                }
            }
            Ok(bin(BinOp::Pow, expand(lhs)?, expand(rhs)?))
        }
        Expr::BinOp { op, lhs, rhs } => Ok(bin(*op, expand(lhs)?, expand(rhs)?)),
        Expr::Neg(inner) => Ok(neg(expand(inner)?)),
        Expr::Call { name, args } => {
            if args.len() == 1 {
                if let Expr::BinOp { op, lhs, rhs } = &args[0] {
                    let (a, b) = (expand(lhs)?, expand(rhs)?);
                    let s = |f: &str, e: Expr| call(f, vec![e]);
                    let expanded = match (name.as_str(), op) {
                        ("sin", BinOp::Add) => bin(
                            BinOp::Add,
                            bin(BinOp::Mul, s("sin", a.clone()), s("cos", b.clone())),
                            bin(BinOp::Mul, s("cos", a), s("sin", b)),
                        ),
                        ("sin", BinOp::Sub) => bin(
                            BinOp::Sub,
                            bin(BinOp::Mul, s("sin", a.clone()), s("cos", b.clone())),
                            bin(BinOp::Mul, s("cos", a), s("sin", b)),
                        ),
                        ("cos", BinOp::Add) => bin(
                            BinOp::Sub,
                            bin(BinOp::Mul, s("cos", a.clone()), s("cos", b.clone())),
                            bin(BinOp::Mul, s("sin", a), s("sin", b)),
                        ),
                        ("cos", BinOp::Sub) => bin(
                            BinOp::Add,
                            bin(BinOp::Mul, s("cos", a.clone()), s("cos", b.clone())),
                            bin(BinOp::Mul, s("sin", a), s("sin", b)),
                        ),
                        ("sinh", BinOp::Add) => bin(
                            BinOp::Add,
                            bin(BinOp::Mul, s("sinh", a.clone()), s("cosh", b.clone())),
                            bin(BinOp::Mul, s("cosh", a), s("sinh", b)),
                        ),
                        ("sinh", BinOp::Sub) => bin(
                            BinOp::Sub,
                            bin(BinOp::Mul, s("sinh", a.clone()), s("cosh", b.clone())),
                            bin(BinOp::Mul, s("cosh", a), s("sinh", b)),
                        ),
                        ("cosh", BinOp::Add) => bin(
                            BinOp::Add,
                            bin(BinOp::Mul, s("cosh", a.clone()), s("cosh", b.clone())),
                            bin(BinOp::Mul, s("sinh", a), s("sinh", b)),
                        ),
                        ("cosh", BinOp::Sub) => bin(
                            BinOp::Sub,
                            bin(BinOp::Mul, s("cosh", a.clone()), s("cosh", b.clone())),
                            bin(BinOp::Mul, s("sinh", a), s("sinh", b)),
                        ),
                        ("exp", BinOp::Add) => bin(BinOp::Mul, s("exp", a), s("exp", b)),
                        ("exp", BinOp::Sub) => bin(BinOp::Div, s("exp", a), s("exp", b)),
                        ("ln", BinOp::Mul) => bin(BinOp::Add, s("ln", a), s("ln", b)),
                        ("ln", BinOp::Div) => bin(BinOp::Sub, s("ln", a), s("ln", b)),
                        ("ln", BinOp::Pow) => {
                            if let Some(e) = is_number(rhs) {
                                return Ok(bin(BinOp::Mul, rat(e), call("ln", vec![expand(lhs)?])));
                            }
                            return Ok(call(
                                name,
                                args.iter().map(expand).collect::<Result<_, _>>()?,
                            ));
                        }
                        ("tan", BinOp::Add) => bin(
                            BinOp::Div,
                            bin(BinOp::Add, s("tan", a.clone()), s("tan", b.clone())),
                            bin(
                                BinOp::Sub,
                                num(1),
                                bin(BinOp::Mul, s("tan", a), s("tan", b)),
                            ),
                        ),
                        ("tan", BinOp::Sub) => bin(
                            BinOp::Div,
                            bin(BinOp::Sub, s("tan", a.clone()), s("tan", b.clone())),
                            bin(
                                BinOp::Add,
                                num(1),
                                bin(BinOp::Mul, s("tan", a), s("tan", b)),
                            ),
                        ),
                        ("tanh", BinOp::Add) => bin(
                            BinOp::Div,
                            bin(BinOp::Add, s("tanh", a.clone()), s("tanh", b.clone())),
                            bin(
                                BinOp::Add,
                                num(1),
                                bin(BinOp::Mul, s("tanh", a), s("tanh", b)),
                            ),
                        ),
                        ("tanh", BinOp::Sub) => bin(
                            BinOp::Div,
                            bin(BinOp::Sub, s("tanh", a.clone()), s("tanh", b.clone())),
                            bin(
                                BinOp::Add,
                                num(1),
                                bin(BinOp::Mul, s("tanh", a), s("tanh", b)),
                            ),
                        ),
                        _ => {
                            return Ok(call(
                                name,
                                args.iter().map(expand).collect::<Result<_, _>>()?,
                            ));
                        }
                    };
                    // Return directly: re-expanding would let
                    // simplify's exp-combining / tan-normalization
                    // rules undo the expansion. `a` and `b` are
                    // already expanded.
                    return Ok(expanded);
                }
            }
            Ok(call(
                name,
                args.iter().map(expand).collect::<Result<_, _>>()?,
            ))
        }
        other => Ok(other.clone()),
    }
}

fn expand_mul(a: &Expr, b: &Expr) -> Result<Expr, CalcError> {
    if let (Some(pa), Some(pb)) = (poly_from_expr(a)?, poly_from_expr(b)?) {
        if pa.var.is_empty() || pb.var.is_empty() || pa.var == pb.var {
            let mut pa = pa;
            let mut pb = pb;
            if pa.var.is_empty() {
                pa.var = pb.var.clone();
            }
            if pb.var.is_empty() {
                pb.var = pa.var.clone();
            }
            return Ok(poly_to_expr(&pa.mul(&pb)));
        }
    }
    fn sum_terms(e: &Expr) -> Vec<Expr> {
        match e {
            Expr::BinOp {
                op: BinOp::Add,
                lhs,
                rhs,
            } => {
                let mut t = sum_terms(lhs);
                t.extend(sum_terms(rhs));
                t
            }
            Expr::BinOp {
                op: BinOp::Sub,
                lhs,
                rhs,
            } => {
                let mut t = sum_terms(lhs);
                t.push(neg((**rhs).clone()));
                t
            }
            other => vec![other.clone()],
        }
    }
    let mut total: Option<Expr> = None;
    for ta in sum_terms(a) {
        for tb in sum_terms(b) {
            // Canonical factor order so x*y and y*x group together.
            let (lo, hi) = if ta.to_string() <= tb.to_string() {
                (ta.clone(), tb)
            } else {
                (tb, ta.clone())
            };
            let prod = bin(BinOp::Mul, lo, hi);
            total = Some(match total {
                None => prod,
                Some(acc) => bin(BinOp::Add, acc, prod),
            });
        }
    }
    let result = total.unwrap_or(num(1));
    simplify(&result)
}

/// Factor a polynomial over the integers into a content factor
/// times primitive linear factors `(n*x - m)` and an irreducible
/// remainder, e.g. `6x^2 + 9x + 3 -> 3 * (x + 1) * (2x + 1)`.
pub fn factor(expr: &Expr) -> Result<Expr, CalcError> {
    let p = match poly_from_expr(expr)? {
        Some(p) => p,
        None => {
            return Err(CalcError::Unsupported(format!(
                "factoring non-polynomial expression: {expr}"
            )))
        }
    };
    if p.degree() == 0 || p.var.is_empty() {
        return Ok(poly_to_expr(&p));
    }
    // Clear denominators to an integer polynomial.
    let mut lcm: i64 = 1;
    for c in &p.coeffs {
        if let Some((_, d)) = rational_parts(c) {
            lcm = lcm / gcd_i64(lcm, d) * d;
        }
    }
    let mut coeffs: Vec<Rational> = Vec::new();
    for c in &p.coeffs {
        coeffs.push(c.mul(&Rational::from_i64(lcm, 1).unwrap())?);
    }
    // Positive leading coefficient, then extract the content gcd.
    let mut sign: i64 = 1;
    if coeffs
        .last()
        .map(|c| c.to_string().starts_with('-'))
        .unwrap_or(false)
    {
        sign = -1;
        for c in coeffs.iter_mut() {
            *c = c.neg();
        }
    }
    let mut content: i64 = 0;
    for c in &coeffs {
        if let Some((n, _)) = rational_parts(c) {
            content = gcd_i64(content, n);
        }
    }
    let mut factors: Vec<Expr> = Vec::new();
    let scale = Rational::from_i64(sign * content, lcm).unwrap();
    if !rational_is_one(&scale) {
        factors.push(rat(scale));
    }
    if content != 0 {
        for c in coeffs.iter_mut() {
            *c = c.div(&Rational::from_i64(content, 1).unwrap())?;
        }
    }
    let mut current = Poly {
        var: p.var.clone(),
        coeffs,
    };
    // Factor out x^k when the constant term is zero.
    let mut leading_power = 0usize;
    while leading_power < current.coeffs.len() && rational_is_zero(&current.coeffs[leading_power]) {
        leading_power += 1;
    }
    if leading_power > 0 {
        factors.push(if leading_power == 1 {
            vexpr(&p.var)
        } else {
            bin(BinOp::Pow, vexpr(&p.var), num(leading_power as i64))
        });
        current = Poly {
            var: p.var.clone(),
            coeffs: current.coeffs[leading_power..].to_vec(),
        };
    }
    // Extract rational roots as primitive factors (n*x - m).
    loop {
        if current.degree() < 1 {
            break;
        }
        let mut found: Option<(i64, i64)> = None;
        for cand in rational_root_candidates(&current) {
            if rational_is_zero(&current.eval_at(&cand)) {
                if let Some((m, n)) = rational_parts(&cand) {
                    if n > 0 {
                        found = Some((m, n));
                        break;
                    }
                }
            }
        }
        let Some((m, n)) = found else { break };
        // (n*x - m), or (n*x + |m|) when m is negative.
        factors.push(if m > 0 {
            bin(
                BinOp::Sub,
                if n == 1 {
                    vexpr(&p.var)
                } else {
                    bin(
                        BinOp::Mul,
                        rat(Rational::from_i64(n, 1).unwrap()),
                        vexpr(&p.var),
                    )
                },
                rat(Rational::from_i64(m, 1).unwrap()),
            )
        } else if m < 0 {
            bin(
                BinOp::Add,
                if n == 1 {
                    vexpr(&p.var)
                } else {
                    bin(
                        BinOp::Mul,
                        rat(Rational::from_i64(n, 1).unwrap()),
                        vexpr(&p.var),
                    )
                },
                rat(Rational::from_i64(-m, 1).unwrap()),
            )
        } else {
            vexpr(&p.var)
        });
        let factor_poly = Poly {
            var: p.var.clone(),
            coeffs: vec![
                Rational::from_i64(-m, 1).unwrap(),
                Rational::from_i64(n, 1).unwrap(),
            ],
        };
        let (quotient, _) = poly_divmod(&current, &factor_poly)?;
        current = quotient;
    }
    if current.degree() >= 1 {
        factors.push(poly_to_expr(&current));
    } else if let Some(c) = current.coeffs.first() {
        if !rational_is_one(c) {
            factors.push(rat(c.clone()));
        }
    }
    if factors.is_empty() {
        return Ok(num(1));
    }
    let mut result = factors.remove(0);
    for f in factors {
        result = bin(BinOp::Mul, result, f);
    }
    Ok(result)
}

// ---------- simplify ----------

/// Polynomial division with remainder over the rationals.
fn poly_divmod(n: &Poly, d: &Poly) -> Result<(Poly, Poly), CalcError> {
    if d.coeffs.iter().all(rational_is_zero) {
        return Err(CalcError::DivisionByZero);
    }
    let mut rem = n.clone();
    let mut quotient = Poly {
        var: n.var.clone(),
        coeffs: vec![Rational::from_i64(0, 1).unwrap()],
    };
    let dd = d.degree();
    while rem.degree() >= dd && !rem.coeffs.iter().all(rational_is_zero) {
        let rd = rem.degree();
        let coeff = rem.coeffs[rd].div(&d.coeffs[dd])?;
        let shift = rd - dd;
        if quotient.coeffs.len() <= shift {
            quotient
                .coeffs
                .resize(shift + 1, Rational::from_i64(0, 1).unwrap());
        }
        quotient.coeffs[shift] = quotient.coeffs[shift].add(&coeff)?;
        let mut sub = Poly {
            var: n.var.clone(),
            coeffs: vec![Rational::from_i64(0, 1).unwrap(); shift + d.coeffs.len()],
        };
        for (i, c) in d.coeffs.iter().enumerate() {
            sub.coeffs[shift + i] = coeff.mul(c)?;
        }
        for i in 0..rem.coeffs.len().min(sub.coeffs.len()) {
            rem.coeffs[i] = rem.coeffs[i].sub(&sub.coeffs[i])?;
        }
        rem.trim();
    }
    quotient.trim();
    Ok((quotient, rem))
}

/// Monic polynomial GCD via the Euclidean algorithm.
fn poly_gcd(a: &Poly, b: &Poly) -> Result<Poly, CalcError> {
    let (mut a, mut b) = (a.clone(), b.clone());
    loop {
        if b.coeffs.iter().all(rational_is_zero) {
            break;
        }
        let (_, r) = poly_divmod(&a, &b)?;
        a = b;
        b = r;
    }
    let d = a.degree();
    if d == 0 {
        return Ok(Poly {
            var: a.var.clone(),
            coeffs: vec![Rational::from_i64(1, 1).unwrap()],
        });
    }
    let lead = a.coeffs[d].clone();
    let mut monic = a.clone();
    for c in monic.coeffs.iter_mut() {
        *c = c.div(&lead)?;
    }
    Ok(monic)
}

/// Simplify a quotient of two polynomials by cancelling common
/// rational linear factors: `(x^2 - 9) / (x^2 + 5x + 6)` becomes
/// `(x - 3) / (x + 2)`. Returns `None` when neither side is a
/// polynomial in the same variable.
fn poly_div_simplify(numerator: &Expr, denominator: &Expr) -> Result<Option<Expr>, CalcError> {
    let (Some(mut pa), Some(mut pb)) = (poly_from_expr(numerator)?, poly_from_expr(denominator)?)
    else {
        return Ok(None);
    };
    if !pa.var.is_empty() && !pb.var.is_empty() && pa.var != pb.var {
        return Ok(None);
    }
    let var = if pa.var.is_empty() {
        pb.var.clone()
    } else {
        pa.var.clone()
    };
    if var.is_empty() {
        return Ok(None);
    }
    pa.var = var.clone();
    pb.var = var.clone();
    // Extract powers of the variable from both sides and cancel
    // the smaller exponent (e.g. x^2 + x over x^3 -> (x+1)/x^2).
    let count_zero = |p: &Poly| p.coeffs.iter().take_while(|c| rational_is_zero(c)).count();
    let za = count_zero(&pa);
    let zb = count_zero(&pb);
    let cancel = za.min(zb);
    let shifted = |p: &Poly, shift: usize| Poly {
        var: p.var.clone(),
        coeffs: p.coeffs[shift..].to_vec(),
    };
    let mut pa = shifted(&pa, cancel);
    let mut pb = shifted(&pb, cancel);
    // Cancel the full polynomial GCD first, so irreducible common
    // factors (not just rational linear ones) are removed.
    if pa.degree() >= 1 && pb.degree() >= 1 {
        let g = poly_gcd(&pa, &pb)?;
        if g.degree() >= 1 {
            let (qa, _) = poly_divmod(&pa, &g)?;
            let (qb, _) = poly_divmod(&pb, &g)?;
            pa = qa;
            pb = qb;
        }
    }
    let (mut roots_a, rem_a) = find_rational_roots(&pa);
    let (mut roots_b, rem_b) = find_rational_roots(&pb);
    // Cancel common roots (one occurrence each).
    let mut i = 0;
    while i < roots_b.len() {
        if let Some(pos) = roots_a.iter().position(|r| r == &roots_b[i]) {
            roots_a.remove(pos);
            roots_b.remove(i);
        } else {
            i += 1;
        }
    }
    let mut num_parts: Vec<Expr> = Vec::new();
    let mut den_parts: Vec<Expr> = Vec::new();
    if rem_a.degree() == 0 {
        if let Some(c) = rem_a.coeffs.first() {
            if !rational_is_zero(c) && !rational_is_one(c) {
                num_parts.push(rat(c.clone()));
            }
        }
    } else {
        num_parts.push(poly_to_expr(&rem_a));
    }
    if rem_b.degree() == 0 {
        if let Some(c) = rem_b.coeffs.first() {
            if !rational_is_zero(c) && !rational_is_one(c) {
                den_parts.push(rat(c.clone()));
            }
        }
    } else {
        den_parts.push(poly_to_expr(&rem_b));
    }
    for r in &roots_a {
        num_parts.push(if r.to_string().starts_with('-') {
            bin(BinOp::Add, vexpr(&var), rat(r.neg()))
        } else {
            bin(BinOp::Sub, vexpr(&var), rat(r.clone()))
        });
    }
    for r in &roots_b {
        den_parts.push(if r.to_string().starts_with('-') {
            bin(BinOp::Add, vexpr(&var), rat(r.neg()))
        } else {
            bin(BinOp::Sub, vexpr(&var), rat(r.clone()))
        });
    }
    let product = |mut parts: Vec<Expr>| -> Option<Expr> {
        if parts.is_empty() {
            return None;
        }
        let mut result = parts.remove(0);
        for p in parts {
            result = bin(BinOp::Mul, result, p);
        }
        Some(result)
    };
    // A zero numerator (constant remainder 0) simplifies to 0
    // regardless of the denominator.
    if rem_a.degree() == 0 && rem_a.coeffs.first().map(rational_is_zero).unwrap_or(false) {
        return Ok(Some(num(0)));
    }
    match (product(num_parts), product(den_parts)) {
        (Some(n), Some(d)) => Ok(Some(bin(BinOp::Div, n, d))),
        (Some(n), None) => Ok(Some(n)),
        (None, Some(d)) => Ok(Some(bin(BinOp::Div, num(1), d))),
        (None, None) => {
            // Both sides fully cancelled to constants (or 1).
            let ca = rem_a
                .coeffs
                .first()
                .cloned()
                .unwrap_or_else(|| num_rational(0));
            let cb = rem_b
                .coeffs
                .first()
                .cloned()
                .unwrap_or_else(|| num_rational(1));
            if rational_is_zero(&ca) {
                return Ok(Some(num(0)));
            }
            if rational_is_zero(&cb) {
                return Err(CalcError::DivisionByZero);
            }
            Ok(Some(rat(ca.div(&cb)?)))
        }
    }
}

fn num_rational(n: i64) -> Rational {
    Rational::from_i64(n, 1).unwrap()
}

fn split_add(e: &Expr) -> Vec<Expr> {
    match e {
        Expr::BinOp {
            op: BinOp::Add,
            lhs,
            rhs,
        } => {
            let mut t = split_add(lhs);
            t.extend(split_add(rhs));
            t
        }
        Expr::BinOp {
            op: BinOp::Sub,
            lhs,
            rhs,
        } => {
            let mut t = split_add(lhs);
            t.push(neg((**rhs).clone()));
            t
        }
        other => vec![other.clone()],
    }
}

/// Decompose a term into (coefficient, base) where base is `None` for a
/// pure constant.
fn split_term(e: &Expr) -> (Rational, Option<Expr>) {
    match e {
        Expr::Number(r) => (r.clone(), None),
        Expr::Neg(inner) => {
            let (c, base) = split_term(inner);
            (c.neg(), base)
        }
        Expr::BinOp {
            op: BinOp::Mul,
            lhs,
            rhs,
        } => {
            let (cl, bl) = split_term(lhs);
            let (cr, br) = split_term(rhs);
            match (bl, br) {
                (None, None) => (cl.mul(&cr).unwrap(), None),
                (None, Some(b)) => (cl.mul(&cr).unwrap(), Some(b)),
                (Some(b), None) => (cl.mul(&cr).unwrap(), Some(b)),
                (Some(_), Some(_)) => (Rational::from_i64(1, 1).unwrap(), Some(e.clone())),
            }
        }
        other => (Rational::from_i64(1, 1).unwrap(), Some(other.clone())),
    }
}

/// `true` when `e` is `sin(u)^2` or `sin(u) * sin(u)` (likewise cos).
fn is_sq_call(e: &Expr, name: &str) -> bool {
    match e {
        Expr::BinOp {
            op: BinOp::Pow,
            lhs,
            rhs,
        } => {
            matches!(lhs.as_ref(), Expr::Call { name: n, args } if n == name && args.len() == 1)
                && matches!(rhs.as_ref(), Expr::Number(r) if r.to_string() == "2")
        }
        Expr::BinOp {
            op: BinOp::Mul,
            lhs,
            rhs,
        } => {
            matches!(lhs.as_ref(), Expr::Call { name: n1, args: a1 } if n1 == name && a1.len() == 1)
                && matches!(rhs.as_ref(), Expr::Call { name: n2, args: a2 } if n2 == name && a2.len() == 1)
                && lhs == rhs
        }
        _ => false,
    }
}

fn pow_base(e: &Expr) -> Option<Expr> {
    match e {
        Expr::BinOp {
            op: BinOp::Pow,
            lhs,
            ..
        } => Some((**lhs).clone()),
        _ => Some(e.clone()),
    }
}

fn pow_exp(e: &Expr) -> Option<Expr> {
    match e {
        Expr::BinOp {
            op: BinOp::Pow,
            rhs,
            ..
        } => Some((**rhs).clone()),
        _ => Some(num(1)),
    }
}

fn call_arg(e: &Expr) -> Option<&Expr> {
    match e {
        Expr::Call { args, .. } if args.len() == 1 => Some(&args[0]),
        _ => None,
    }
}

/// Argument of the function call inside a squared term.
fn sq_arg(e: &Expr) -> Option<&Expr> {
    match e {
        Expr::BinOp {
            op: BinOp::Pow,
            lhs,
            ..
        } => call_arg(lhs),
        Expr::BinOp {
            op: BinOp::Mul,
            lhs,
            ..
        } => call_arg(lhs),
        _ => None,
    }
}

/// Denest `sqrt(a + b*sqrt(c))` (and the `a - b*sqrt(c)` form) into
/// `sqrt(m) +/- sqrt(n)` when the discriminant is a perfect square.
/// Returns `None` when the form does not apply.
fn denest_sqrt(arg: &Expr) -> Result<Option<Expr>, CalcError> {
    // Two radicals with the same squarefree part combine first:
    // sqrt(b) + sqrt(c) = (kb + kc) * sqrt(d) when both reduce to
    // d, then the single-radical denesting below applies.
    if matches!(arg, Expr::BinOp { op: BinOp::Add, .. }) {
        let terms = split_add(arg);
        if terms.len() == 3 {
            let mut number: Option<Rational> = None;
            let mut radicands: Vec<Rational> = Vec::new();
            for t in &terms {
                if let Some(r) = is_number(t) {
                    number = Some(r);
                } else if let Expr::Call { name, args } = t {
                    if name == "sqrt" && args.len() == 1 {
                        if let Some(r) = is_number(&args[0]) {
                            radicands.push(r);
                        }
                    }
                }
            }
            if let (Some(a), [b, c]) = (number, radicands.as_slice()) {
                if let (Some((kb, mb)), Some((kc, mc))) = (sqrt_rational(b), sqrt_rational(c)) {
                    if mb == mc && !rational_is_one(&mb) {
                        let combined =
                            bin(BinOp::Mul, rat(kb.add(&kc)?), call("sqrt", vec![rat(mb)]));
                        return denest_sqrt(&bin(BinOp::Add, rat(a), combined));
                    }
                }
            }
        }
    }
    let (a, b, c, sign) = match arg {
        Expr::BinOp {
            op: BinOp::Add,
            lhs,
            rhs,
        } => {
            if let (Some(a), Some((b, c))) = (is_number(lhs), sqrt_term(rhs)) {
                (a, b, c, 1)
            } else if let (Some(a), Some((b, c))) = (is_number(rhs), sqrt_term(lhs)) {
                (a, b, c, 1)
            } else {
                return Ok(None);
            }
        }
        Expr::BinOp {
            op: BinOp::Sub,
            lhs,
            rhs,
        } => {
            if let (Some(a), Some((b, c))) = (is_number(lhs), sqrt_term(rhs)) {
                (a, b, c, -1)
            } else {
                return Ok(None);
            }
        }
        _ => return Ok(None),
    };
    // (sqrt(m) + sqrt(n))^2 = (m + n) + 2*sqrt(mn)
    // So m + n = a and m*n = b^2 * c / 4.
    let disc = a.mul(&a)?.sub(&b.mul(&b)?.mul(&c)?)?;
    let (sqrt_disc_num, sqrt_disc_den) = match rational_parts(&disc) {
        Some((dn, dd)) if dn >= 0 && dd > 0 => (dn, dd),
        _ => return Ok(None),
    };
    let d_num = isqrt(sqrt_disc_num);
    let d_den = isqrt(sqrt_disc_den);
    if d_num * d_num != sqrt_disc_num || d_den * d_den != sqrt_disc_den {
        return Ok(None);
    }
    // m, n are the roots of t^2 - a t + b^2*c/4 = 0.
    let four = Rational::from_i64(4, 1).unwrap();
    let prod_num = b.mul(&b)?.mul(&c)?.div(&four)?;
    let (pn, pd) = match rational_parts(&prod_num) {
        Some(v) => v,
        None => return Ok(None),
    };
    // m = (a + sqrt(disc))/2, n = (a - sqrt(disc))/2, as rationals
    // after clearing denominators: use integer arithmetic on the
    // scaled values a_num/a_den and d_num/d_den.
    let (a_num, a_den) = match rational_parts(&a) {
        Some(v) => v,
        None => return Ok(None),
    };
    // m = (a_num/a_den + d_num/d_den)/2 ; n = (a_num/a_den - d_num/d_den)/2
    let common = a_den * d_den;
    let m_num = a_num * d_den + d_num * a_den;
    let n_num = a_num * d_den - d_num * a_den;
    let m = Rational::from_i64(m_num, 2 * common)?;
    let n = Rational::from_i64(n_num, 2 * common)?;
    if m.to_string().starts_with('-') || n.to_string().starts_with('-') {
        return Ok(None);
    }
    let _ = pn;
    let _ = pd;
    let folded_sqrt = |r: &Rational| -> Expr {
        match sqrt_rational(r) {
            Some((k, rem)) if rational_is_one(&rem) => rat(k),
            Some((k, rem)) if rational_is_one(&k) => call("sqrt", vec![rat(rem)]),
            Some((k, rem)) => bin(BinOp::Mul, rat(k), call("sqrt", vec![rat(rem)])),
            None => call("sqrt", vec![rat(r.clone())]),
        }
    };
    let first = folded_sqrt(&m);
    let second = folded_sqrt(&n);
    Ok(Some(if sign > 0 {
        bin(BinOp::Add, first, second)
    } else {
        bin(BinOp::Sub, first, second)
    }))
}

/// Extract `(coeff, radicand)` from `coeff * sqrt(radicand)` or
/// a bare `sqrt(radicand)`.
fn sqrt_term(e: &Expr) -> Option<(Rational, Rational)> {
    match e {
        Expr::Call { name, args } if name == "sqrt" && args.len() == 1 => {
            is_number(&args[0]).map(|r| (Rational::from_i64(1, 1).unwrap(), r))
        }
        Expr::BinOp {
            op: BinOp::Mul,
            lhs,
            rhs,
        } => {
            if let Some(c) = is_number(lhs) {
                if let Some((_, r)) = sqrt_term(rhs) {
                    return Some((c, r));
                }
            }
            if let Some(c) = is_number(rhs) {
                if let Some((_, r)) = sqrt_term(lhs) {
                    return Some((c, r));
                }
            }
            None
        }
        _ => None,
    }
}

fn isqrt(v: i64) -> i64 {
    let mut r = (v as f64).sqrt() as i64;
    while (r + 1) * (r + 1) <= v {
        r += 1;
    }
    while r * r > v {
        r -= 1;
    }
    r
}

/// Simplify arithmetic on `complex(a, b)` values, symbolically:
/// components may be arbitrary expressions. A bare number counts
/// as `complex(n, 0)`. Returns `None` when neither side is complex.
fn complex_literal_op(op: BinOp, l: &Expr, r: &Expr) -> Result<Option<Expr>, CalcError> {
    let as_complex = |e: &Expr| -> Option<(Expr, Expr)> {
        match e {
            Expr::Call { name, args } if name == "complex" && args.len() == 2 => {
                Some((args[0].clone(), args[1].clone()))
            }
            Expr::Number(n) => Some((rat(n.clone()), num(0))),
            _ => None,
        }
    };
    if !matches!(l, Expr::Call { name, .. } if name == "complex")
        && !matches!(r, Expr::Call { name, .. } if name == "complex")
    {
        return Ok(None);
    }
    let (Some((a, b)), Some((c, d))) = (as_complex(l), as_complex(r)) else {
        return Ok(None);
    };
    let mk = |re: Expr, im: Expr| -> Result<Expr, CalcError> {
        let re = simplify(&re)?;
        let im = simplify(&im)?;
        if is_zero(&im) {
            return Ok(re);
        }
        if is_zero(&re) && is_zero(&im) {
            return Ok(num(0));
        }
        Ok(call("complex", vec![re, im]))
    };
    let bin2 = |op: BinOp, x: Expr, y: Expr| bin(op, x, y);
    match op {
        BinOp::Add => mk(bin2(BinOp::Add, a, c), bin2(BinOp::Add, b, d)).map(Some),
        BinOp::Sub => mk(bin2(BinOp::Sub, a, c), bin2(BinOp::Sub, b, d)).map(Some),
        BinOp::Mul => mk(
            bin2(
                BinOp::Sub,
                bin2(BinOp::Mul, a.clone(), c.clone()),
                bin2(BinOp::Mul, b.clone(), d.clone()),
            ),
            bin2(BinOp::Add, bin2(BinOp::Mul, a, d), bin2(BinOp::Mul, b, c)),
        )
        .map(Some),
        BinOp::Div => {
            let denom = bin2(
                BinOp::Add,
                bin2(BinOp::Pow, c.clone(), num(2)),
                bin2(BinOp::Pow, d.clone(), num(2)),
            );
            if is_zero(&denom) {
                return Err(CalcError::DivisionByZero);
            }
            mk(
                bin2(
                    BinOp::Div,
                    bin2(
                        BinOp::Add,
                        bin2(BinOp::Mul, a.clone(), c.clone()),
                        bin2(BinOp::Mul, b.clone(), d.clone()),
                    ),
                    denom.clone(),
                ),
                bin2(
                    BinOp::Div,
                    bin2(BinOp::Sub, bin2(BinOp::Mul, b, c), bin2(BinOp::Mul, a, d)),
                    denom,
                ),
            )
            .map(Some)
        }
        _ => Ok(None),
    }
}

/// `sqrt(n)` for a rational `n`: returns `(k, m)` with `sqrt(n) = k*sqrt(m)`
/// and `m` square-free (or `m = 1` when `n` is a perfect square).
fn sqrt_rational(n: &Rational) -> Option<(Rational, Rational)> {
    let (num, den) = rational_parts(n)?;
    if den <= 0 || num < 0 {
        return None;
    }
    let square_factor = |v: i64| -> (i64, i64) {
        let mut f: i64 = 1;
        let mut m = v;
        let mut p = 2i64;
        while p * p <= m {
            while m % (p * p) == 0 {
                m /= p * p;
                f *= p;
            }
            p += if p == 2 { 1 } else { 2 };
        }
        (f, m)
    };
    let (fn_, rn) = square_factor(num);
    let (fd, rd) = square_factor(den);
    // sqrt(num/den) = sqrt(num*den)/den.
    Some((
        Rational::from_i64(fn_ * fd, den).ok()?,
        Rational::from_i64(rn * rd, 1).ok()?,
    ))
}

/// Combine a sum of polynomial fractions over a common denominator
/// and cancel. Returns `None` when not all terms are polynomial
/// fractions in the same variable.
fn rational_sum_simplify(terms: &[Expr]) -> Result<Option<Expr>, CalcError> {
    let mut parts: Vec<(Poly, Poly)> = Vec::new();
    let mut var: Option<String> = None;
    let mut any_div = false;
    for term in terms {
        let (n, d) = match term {
            Expr::BinOp {
                op: BinOp::Div,
                lhs,
                rhs,
            } => {
                any_div = true;
                (poly_from_expr(lhs)?, poly_from_expr(rhs)?)
            }
            _ => (poly_from_expr(term)?, None),
        };
        let (Some(num), den) = (n, d) else {
            return Ok(None);
        };
        let den = match den {
            Some(d) => d,
            None => Poly {
                var: num.var.clone(),
                coeffs: vec![Rational::from_i64(1, 1).unwrap()],
            },
        };
        if den.degree() == 0 && rational_is_zero(&den.coeffs[0]) {
            return Err(CalcError::DivisionByZero);
        }
        if var.is_none() {
            var = Some(if num.var.is_empty() {
                den.var.clone()
            } else {
                num.var.clone()
            });
        }
        let v = var.clone().unwrap();
        if v.is_empty() {
            return Ok(None);
        }
        if !num.var.is_empty() && num.var != v {
            return Ok(None);
        }
        if !den.var.is_empty() && den.var != v {
            return Ok(None);
        }
        parts.push((
            Poly {
                var: v.clone(),
                coeffs: num.coeffs,
            },
            Poly {
                var: v,
                coeffs: den.coeffs,
            },
        ));
    }
    if parts.is_empty() {
        return Ok(None);
    }
    // Common denominator = product of all denominators.
    let mut common = parts[0].1.clone();
    for (_, d) in &parts[1..] {
        common = common.mul(d);
    }
    let mut total = Poly {
        var: common.var.clone(),
        coeffs: vec![Rational::from_i64(0, 1).unwrap()],
    };
    for (num, den) in &parts {
        // factor = common / den (exact, since common is a product
        // of all denominators).
        let factor = poly_div_exact(&common, den)?;
        total = total.add(&num.mul(&factor));
    }
    // A plain polynomial sum (no quotients) stays expanded, as on
    // the HP-48: factoring is FACTOR's job, not SIMP's.
    if !any_div {
        return Ok(Some(poly_to_expr(&total)));
    }
    let quotient = bin(BinOp::Div, poly_to_expr(&total), poly_to_expr(&common));
    match poly_div_simplify(&poly_to_expr(&total), &poly_to_expr(&common))? {
        Some(simplified) => Ok(Some(simplified)),
        None => Ok(Some(quotient)),
    }
}

/// Exact polynomial division (quotient only); errors if `d` does
/// not divide `n` exactly.
fn poly_div_exact(n: &Poly, d: &Poly) -> Result<Poly, CalcError> {
    let mut rem = n.clone();
    let mut quotient = Poly {
        var: n.var.clone(),
        coeffs: vec![Rational::from_i64(0, 1).unwrap()],
    };
    let dd = d.degree();
    while rem.degree() >= dd && !rem.coeffs.iter().all(rational_is_zero) {
        let rd = rem.degree();
        let coeff = rem.coeffs[rd]
            .div(&d.coeffs[dd])?
            .div(&Rational::from_i64(1, 1).unwrap())?;
        let shift = rd - dd;
        if quotient.coeffs.len() <= shift {
            quotient
                .coeffs
                .resize(shift + 1, Rational::from_i64(0, 1).unwrap());
        }
        quotient.coeffs[shift] = quotient.coeffs[shift].add(&coeff)?;
        let mut sub = Poly {
            var: n.var.clone(),
            coeffs: vec![Rational::from_i64(0, 1).unwrap(); shift + d.coeffs.len()],
        };
        for (i, c) in d.coeffs.iter().enumerate() {
            sub.coeffs[shift + i] = coeff.mul(c)?;
        }
        let mut new_rem = rem.clone();
        for i in 0..new_rem.coeffs.len().min(sub.coeffs.len()) {
            new_rem.coeffs[i] = new_rem.coeffs[i].sub(&sub.coeffs[i])?;
        }
        rem = new_rem;
        rem.trim();
    }
    if !rem.coeffs.iter().all(rational_is_zero) {
        return Err(CalcError::Unsupported(
            "inexact polynomial division".to_string(),
        ));
    }
    quotient.trim();
    Ok(quotient)
}

/// Normalize a unit object to SI base units: `5_km` -> `5000_m`,
/// `25_C` -> `298.15_K`, compound units have their factors applied
/// and exponents combined. Dimensionless results return the amount.
fn normalize_unit(amount: &Expr, unit: &str) -> Result<Expr, CalcError> {
    let Some(n) = is_number(amount) else {
        return Ok(Expr::Unit(Box::new(amount.clone()), unit.to_string()));
    };
    if let Some((_, _, _, true)) = crate::units::base_info(unit) {
        let kelvin = crate::units::temperature_to_kelvin(&n, unit)?;
        return Ok(Expr::Unit(Box::new(rat(kelvin)), "K".to_string()));
    }
    let Some((exponents, factor)) = crate::units::parse_compound(unit) else {
        return Err(CalcError::DomainError(format!("unknown unit {unit}")));
    };
    let scaled = n.mul(&factor)?;
    match crate::units::format_compound(&exponents) {
        Some(base) => Ok(Expr::Unit(Box::new(rat(scaled)), base)),
        None => Ok(rat(scaled)),
    }
}

/// Simplify arithmetic on unit expressions: add/subtract in SI
/// base units, multiply/divide by combining exponent maps.
fn simplify_unit_op(op: BinOp, l: &Expr, r: &Expr) -> Result<Option<Expr>, CalcError> {
    use std::collections::BTreeMap;
    let as_unit = |e: &Expr| -> Option<(Rational, String)> {
        match e {
            Expr::Unit(amount, unit) => is_number(amount).map(|n| (n, unit.clone())),
            _ => None,
        }
    };
    match op {
        BinOp::Add | BinOp::Sub => {
            let (Some((a, ua)), Some((b, ub))) = (as_unit(l), as_unit(r)) else {
                return Ok(None);
            };
            // Convert both to SI base (temperature via kelvin).
            let to_base = |amount: &Rational,
                           unit: &str|
             -> Result<(Rational, String), CalcError> {
                if let Some((_, _, _, true)) = crate::units::base_info(unit) {
                    Ok((
                        crate::units::temperature_to_kelvin(amount, unit)?,
                        "K".to_string(),
                    ))
                } else {
                    let (exponents, factor) = crate::units::parse_compound(unit)
                        .ok_or_else(|| CalcError::DomainError(format!("unknown unit {unit}")))?;
                    Ok((
                        amount.mul(&factor)?,
                        crate::units::format_compound(&exponents)
                            .unwrap_or_else(|| "1".to_string()),
                    ))
                }
            };
            let (a, unit_a) = to_base(&a, &ua)?;
            let (b, unit_b) = to_base(&b, &ub)?;
            if unit_a != unit_b {
                return Err(CalcError::DomainError(format!(
                    "cannot add {unit_a} and {unit_b}"
                )));
            }
            let result = if op == BinOp::Add {
                a.add(&b)?
            } else {
                a.sub(&b)?
            };
            Ok(Some(Expr::Unit(Box::new(rat(result)), unit_a)))
        }
        BinOp::Mul | BinOp::Div => {
            let amount = |e: &Expr| -> Result<Rational, CalcError> {
                match e {
                    Expr::Unit(amount, _) => is_number(amount).ok_or_else(|| {
                        CalcError::DomainError("unit amount must be a number".to_string())
                    }),
                    Expr::Number(n) => Ok(n.clone()),
                    _ => Err(CalcError::DomainError(
                        "unit operation requires numeric amounts".to_string(),
                    )),
                }
            };
            let exponents_of = |e: &Expr| -> Result<BTreeMap<String, i32>, CalcError> {
                match e {
                    Expr::Unit(_, unit) => crate::units::parse_compound(unit)
                        .map(|(exponents, _)| exponents)
                        .ok_or_else(|| CalcError::DomainError(format!("unknown unit {unit}"))),
                    _ => Ok(BTreeMap::new()),
                }
            };
            let mut exponents = exponents_of(l)?;
            for (k, e) in exponents_of(r)? {
                if op == BinOp::Mul {
                    *exponents.entry(k).or_insert(0) += e;
                } else {
                    *exponents.entry(k).or_insert(0) -= e;
                }
            }
            let factor = |e: &Expr| -> Result<Rational, CalcError> {
                match e {
                    Expr::Unit(_, unit) => crate::units::parse_compound(unit)
                        .map(|(_, f)| f)
                        .ok_or_else(|| CalcError::DomainError(format!("unknown unit {unit}"))),
                    _ => Ok(Rational::from_i64(1, 1).unwrap()),
                }
            };
            let combined = if op == BinOp::Mul {
                factor(l)?.mul(&factor(r)?)?
            } else {
                factor(l)?.div(&factor(r)?)?
            };
            let amount = if op == BinOp::Mul {
                amount(l)?.mul(&amount(r)?)?
            } else {
                amount(l)?.div(&amount(r)?)?
            };
            let amount = amount.mul(&combined)?;
            match crate::units::format_compound(&exponents) {
                Some(base) => Ok(Some(Expr::Unit(Box::new(rat(amount)), base))),
                None => Ok(Some(rat(amount))),
            }
        }
        BinOp::Pow => {
            if let (Expr::Unit(amount, unit), Expr::Number(e)) = (l, r) {
                if let Some((p, q)) = rational_parts(e) {
                    if q == 1 && (-32..=32).contains(&p) {
                        if let Some((exponents, factor)) = crate::units::parse_compound(unit) {
                            let amount = match amount.as_ref() {
                                Expr::Number(n) => {
                                    n.pow_int(p as i32)?.mul(&factor.pow_int(p as i32)?)?
                                }
                                _ => return Ok(None),
                            };
                            let mut scaled = exponents.clone();
                            for v in scaled.values_mut() {
                                *v *= p as i32;
                            }
                            return match crate::units::format_compound(&scaled) {
                                Some(base) => Ok(Some(Expr::Unit(Box::new(rat(amount)), base))),
                                None => Ok(Some(rat(amount))),
                            };
                        }
                    }
                }
            }
            Ok(None)
        }
    }
}

/// Fold transcendental calls at exact special values: `sin(0)`,
/// `cos(pi)`, `exp(0)`, `ln(1)`, `asin(1)`, ... Returns `None`
/// when no exact rule applies (irrational results are left alone).
fn fold_transcendental(name: &str, args: &[Expr]) -> Option<Expr> {
    if args.len() != 1 {
        return None;
    }
    let zero = |e: &Expr| is_number(e).is_some_and(|r| rational_is_zero(&r));
    let one = |e: &Expr| is_number(e).is_some_and(|r| rational_is_one(&r));
    let minus_one = |e: &Expr| is_number(e).is_some_and(|r| r.to_string() == "-1");
    let pi = matches!(args[0], Expr::Constant(Constant::Pi));
    let e_const = matches!(args[0], Expr::Constant(Constant::E));
    let pi_div = |d: i64| bin(BinOp::Div, Expr::Constant(Constant::Pi), num(d));
    Some(match name {
        "sin" if zero(&args[0]) || pi => num(0),
        "cos" if zero(&args[0]) => num(1),
        "cos" if pi => num(-1),
        "tan" if zero(&args[0]) || pi => num(0),
        "exp" if zero(&args[0]) => num(1),
        "ln" if one(&args[0]) => num(0),
        "ln" if e_const => num(1),
        "log10" if one(&args[0]) => num(0),
        "asin" if zero(&args[0]) => num(0),
        "asin" if one(&args[0]) => pi_div(2),
        "asin" if minus_one(&args[0]) => neg(pi_div(2)),
        "acos" if one(&args[0]) => num(0),
        "acos" if minus_one(&args[0]) => Expr::Constant(Constant::Pi),
        "atan" if zero(&args[0]) => num(0),
        "atan" if one(&args[0]) => pi_div(4),
        "atan" if minus_one(&args[0]) => neg(pi_div(4)),
        "sinh" if zero(&args[0]) => num(0),
        "cosh" if zero(&args[0]) => num(1),
        "tanh" if zero(&args[0]) => num(0),
        "abs" => rat(is_number(&args[0])?.abs()),
        _ => return None,
    })
}

/// Rationalize a denominator containing a square root:
/// `1/sqrt(2)` -> `sqrt(2)/2`, `1/sqrt(x)` -> `sqrt(x)/x`, and
/// `a/(v +/- sqrt(u))` -> `a*(v -/+ sqrt(u))/(v^2 - u)`.
/// Returns `None` when the denominator has no radical to remove.
fn rationalize_denominator(l: &Expr, r: &Expr) -> Option<Expr> {
    if let Expr::Call { name, args } = r {
        if name == "sqrt" && args.len() == 1 {
            if let Some(n) = is_number(&args[0]) {
                if let Some((k, m)) = sqrt_rational(&n) {
                    if rational_is_one(&m) {
                        return None; // Already an integer denominator.
                    }
                    // l / (k*sqrt(m)) = l*sqrt(m) / (k*m).
                    let denom = k.mul(&m).ok()?;
                    return Some(bin(
                        BinOp::Div,
                        bin(BinOp::Mul, l.clone(), call("sqrt", vec![rat(m)])),
                        rat(denom),
                    ));
                }
            }
            // Symbolic radicand: 1/sqrt(u) = sqrt(u)/u.
            return Some(bin(
                BinOp::Div,
                bin(BinOp::Mul, l.clone(), call("sqrt", vec![args[0].clone()])),
                args[0].clone(),
            ));
        }
    }
    if let Expr::BinOp { op, lhs, rhs } = r {
        if matches!(op, BinOp::Add | BinOp::Sub) {
            for (v, sqrt_arg) in [(lhs, rhs), (rhs, lhs)] {
                if let Expr::Call { name, args } = &**sqrt_arg {
                    if name == "sqrt" && args.len() == 1 {
                        // Conjugate: v +/- sqrt(u) -> v -/+ sqrt(u);
                        // denominator becomes v^2 - u.
                        let conj = if *op == BinOp::Add {
                            bin(
                                BinOp::Sub,
                                (**v).clone(),
                                call("sqrt", vec![args[0].clone()]),
                            )
                        } else {
                            bin(
                                BinOp::Add,
                                (**v).clone(),
                                call("sqrt", vec![args[0].clone()]),
                            )
                        };
                        let denom = bin(
                            BinOp::Sub,
                            bin(BinOp::Pow, (**v).clone(), num(2)),
                            args[0].clone(),
                        );
                        return Some(bin(BinOp::Div, bin(BinOp::Mul, l.clone(), conj), denom));
                    }
                }
            }
        }
    }
    None
}

/// Partial-fraction decomposition for `p(x)/q(x)` with
/// `deg p < deg q` and `q` splitting into distinct rational
/// linear factors. Returns `None` otherwise.
fn partial_fractions(numerator: &Expr, denominator: &Expr) -> Result<Option<Expr>, CalcError> {
    let (Some(p), Some(q)) = (poly_from_expr(numerator)?, poly_from_expr(denominator)?) else {
        return Ok(None);
    };
    if q.var.is_empty() || (!p.var.is_empty() && p.var != q.var) || p.degree() >= q.degree() {
        return Ok(None);
    }
    let (roots, remainder) = find_rational_roots(&q);
    if roots.len() != q.degree() {
        // One irreducible quadratic factor left over: solve for
        // A_i/(x - r_i) terms plus (D*x + E)/(monic quadratic).
        if remainder.degree() == 2
            && !roots
                .iter()
                .enumerate()
                .any(|(i, r)| roots[..i].contains(r))
        {
            return partial_fractions_with_quadratic(&p, &q, &roots, &remainder);
        }
        return Ok(None);
    }
    if roots
        .iter()
        .enumerate()
        .any(|(i, r)| roots[..i].contains(r))
    {
        return Ok(None); // Repeated roots need higher powers.
    }
    let leading = q.coeffs[q.degree()].clone();
    let mut terms: Vec<Expr> = Vec::new();
    for (i, ri) in roots.iter().enumerate() {
        // A_i = p(ri) / (leading * prod_{j != i} (ri - rj)).
        let mut denom = leading.clone();
        for (j, rj) in roots.iter().enumerate() {
            if i != j {
                denom = denom.mul(&ri.sub(rj)?)?;
            }
        }
        if rational_is_zero(&denom) {
            return Ok(None);
        }
        let coeff = p.eval_at(ri).div(&denom)?;
        if rational_is_zero(&coeff) {
            continue;
        }
        let factor = if ri.to_string().starts_with('-') {
            bin(BinOp::Add, vexpr(&q.var), rat(ri.neg()))
        } else {
            bin(BinOp::Sub, vexpr(&q.var), rat(ri.clone()))
        };
        terms.push(if rational_is_one(&coeff) {
            bin(BinOp::Div, num(1), factor)
        } else {
            bin(BinOp::Div, rat(coeff), factor)
        });
    }
    if terms.is_empty() {
        return Ok(Some(num(0)));
    }
    let mut result = terms.remove(0);
    for t in terms {
        if let Expr::BinOp {
            op: BinOp::Div,
            lhs,
            rhs,
        } = &t
        {
            if let Some(r) = is_number(lhs) {
                if r.to_string().starts_with('-') {
                    result = bin(
                        BinOp::Sub,
                        result,
                        bin(BinOp::Div, rat(r.neg()), (**rhs).clone()),
                    );
                    continue;
                }
            }
        }
        result = bin(BinOp::Add, result, t);
    }
    Ok(Some(result))
}

/// Solve a square linear system over the rationals by Gauss-Jordan
/// elimination. Returns `None` when the system is singular.
fn solve_rational_system(mat: Vec<Vec<Rational>>, rhs: Vec<Rational>) -> Option<Vec<Rational>> {
    let n = rhs.len();
    if mat.len() != n || mat.iter().any(|row| row.len() != n) {
        return None;
    }
    let mut aug: Vec<Vec<Rational>> = mat
        .into_iter()
        .zip(rhs)
        .map(|(mut row, b)| {
            row.push(b);
            row
        })
        .collect();
    for col in 0..n {
        let pivot = (col..n).find(|&r| !rational_is_zero(&aug[r][col]))?;
        aug.swap(col, pivot);
        let pv = aug[col][col].clone();
        for entry in aug[col].iter_mut().skip(col) {
            *entry = entry.div(&pv).ok()?;
        }
        for r in 0..n {
            if r != col && !rational_is_zero(&aug[r][col]) {
                let factor = aug[r][col].clone();
                for j in col..=n {
                    aug[r][j] = aug[r][j].sub(&factor.mul(&aug[col][j]).ok()?).ok()?;
                }
            }
        }
    }
    Some(aug.into_iter().map(|row| row[n].clone()).collect())
}

/// Partial fractions when the denominator splits into distinct
/// rational linear factors plus one irreducible quadratic.
fn partial_fractions_with_quadratic(
    p: &Poly,
    q: &Poly,
    roots: &[Rational],
    remainder: &Poly,
) -> Result<Option<Expr>, CalcError> {
    let lead = remainder.coeffs[remainder.degree()].clone();

    let q2 = Poly {
        var: remainder.var.clone(),
        coeffs: remainder
            .coeffs
            .iter()
            .map(|c| c.div(&lead))
            .collect::<Result<Vec<_>, _>>()?,
    };
    // Columns: q/(x - r_i) for each root, then x*q/q2 and q/q2.
    let mut columns: Vec<Poly> = Vec::new();
    for r in roots {
        let factor = Poly {
            var: q.var.clone(),
            coeffs: vec![r.neg(), Rational::from_i64(1, 1).unwrap()],
        };
        let (quot, _) = poly_divmod(q, &factor)?;
        columns.push(quot);
    }
    let (q_quot, _) = poly_divmod(q, &q2)?;
    let mut xq = Poly {
        var: q.var.clone(),
        coeffs: vec![Rational::from_i64(0, 1).unwrap()],
    };
    xq.coeffs.extend(q_quot.coeffs.iter().cloned());
    columns.push(xq);
    columns.push(q_quot);
    let n = q.degree();
    let mut mat: Vec<Vec<Rational>> = Vec::new();
    let mut rhs: Vec<Rational> = Vec::new();
    for k in 0..n {
        mat.push(
            columns
                .iter()
                .map(|col| {
                    col.coeffs
                        .get(k)
                        .cloned()
                        .unwrap_or_else(|| Rational::from_i64(0, 1).unwrap())
                })
                .collect(),
        );
        rhs.push(
            p.coeffs
                .get(k)
                .cloned()
                .unwrap_or_else(|| Rational::from_i64(0, 1).unwrap()),
        );
    }

    let Some(solution) = solve_rational_system(mat, rhs) else {
        return Ok(None);
    };

    let mut terms: Vec<Expr> = Vec::new();
    for (i, ri) in roots.iter().enumerate() {
        let coeff = &solution[i];
        if rational_is_zero(coeff) {
            continue;
        }
        let factor = if ri.to_string().starts_with('-') {
            bin(BinOp::Add, vexpr(&q.var), rat(ri.neg()))
        } else {
            bin(BinOp::Sub, vexpr(&q.var), rat(ri.clone()))
        };
        terms.push(if rational_is_one(coeff) {
            bin(BinOp::Div, num(1), factor)
        } else {
            bin(BinOp::Div, rat(coeff.clone()), factor)
        });
    }
    let (d, e) = (&solution[roots.len()], &solution[roots.len() + 1]);
    if !rational_is_zero(d) || !rational_is_zero(e) {
        let dx = if rational_is_one(d) {
            vexpr(&q.var)
        } else {
            bin(BinOp::Mul, rat(d.clone()), vexpr(&q.var))
        };
        let num_expr = if rational_is_zero(d) {
            rat(e.clone())
        } else if rational_is_zero(e) {
            dx
        } else if e.to_string().starts_with('-') {
            bin(BinOp::Sub, dx, rat(e.neg()))
        } else {
            bin(BinOp::Add, dx, rat(e.clone()))
        };
        terms.push(bin(BinOp::Div, num_expr, poly_to_expr(&q2)));
    }
    if terms.is_empty() {
        return Ok(Some(num(0)));
    }
    let mut result = terms.remove(0);
    for t in terms {
        if let Expr::BinOp {
            op: BinOp::Div,
            lhs,
            rhs,
        } = &t
        {
            if let Some(r) = is_number(lhs) {
                if r.to_string().starts_with('-') {
                    result = bin(
                        BinOp::Sub,
                        result,
                        bin(BinOp::Div, rat(r.neg()), (**rhs).clone()),
                    );
                    continue;
                }
            }
        }
        result = bin(BinOp::Add, result, t);
    }
    Ok(Some(result))
}

fn is_identity_matrix(m: &[Vec<Expr>]) -> bool {
    !m.is_empty()
        && m.iter().all(|row| row.len() == m.len())
        && m.iter().enumerate().all(|(i, row)| {
            row.iter().enumerate().all(
                |(j, cell)| {
                    if i == j {
                        is_one(cell)
                    } else {
                        is_zero(cell)
                    }
                },
            )
        })
}

fn is_zero_matrix(m: &[Vec<Expr>]) -> bool {
    !m.is_empty() && m.iter().all(|row| row.iter().all(is_zero))
}

fn div_parts(e: &Expr) -> Option<(&Expr, &Expr)> {
    if let Expr::BinOp {
        op: BinOp::Div,
        lhs,
        rhs,
    } = e
    {
        Some((&**lhs, &**rhs))
    } else {
        None
    }
}

/// Base of a square term: `e^2`, `k^2 * e^2` (base `k*e`), or a
/// perfect-square constant. Returns `None` for non-square terms.
fn square_base(t: &Expr) -> Option<Expr> {
    let perfect_square_base = |c: &Rational| -> Option<Rational> {
        if c.to_string().starts_with('-') {
            return None;
        }
        match sqrt_rational(c) {
            Some((k, rem)) if rational_is_one(&rem) => Some(k),
            _ => None,
        }
    };
    match t {
        Expr::Number(n) => perfect_square_base(n).map(rat),
        Expr::BinOp {
            op: BinOp::Pow,
            lhs,
            rhs,
        } if const_value(rhs).is_some_and(|r| r.to_string() == "2") => Some((**lhs).clone()),
        Expr::BinOp {
            op: BinOp::Mul,
            lhs,
            rhs,
        } => {
            let (coeff, inner) = if let Some(c) = const_value(lhs) {
                (c, &**rhs)
            } else {
                (const_value(rhs)?, &**lhs)
            };
            let Expr::BinOp {
                op: BinOp::Pow,
                lhs: base,
                rhs: e,
            } = inner
            else {
                return None;
            };
            if const_value(e).is_some_and(|r| r.to_string() == "2") {
                let k = perfect_square_base(&coeff)?;
                Some(if rational_is_one(&k) {
                    (**base).clone()
                } else {
                    bin(BinOp::Mul, rat(k), (**base).clone())
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Argument of `name(u)^2` when `e` is `-(name(u)^2)`.
fn neg_sq_arg<'a>(e: &'a Expr, name: &str) -> Option<&'a Expr> {
    if let Expr::Neg(inner) = e {
        if is_sq_call(inner, name) {
            return sq_arg(inner);
        }
    }
    None
}

fn mul_factors(e: &Expr, out: &mut Vec<Expr>) {
    match e {
        Expr::BinOp {
            op: BinOp::Mul,
            lhs,
            rhs,
        } => {
            mul_factors(lhs, out);
            mul_factors(rhs, out);
        }
        other => out.push(other.clone()),
    }
}

/// Factor `A^2 +/- 2*A*B + B^2` into `(A +/- B)^2` when the three
/// terms match. Returns `None` otherwise.
fn perfect_square_factor(terms: &[Expr]) -> Option<Expr> {
    if terms.len() != 3 {
        return None;
    }
    let mut squares: Vec<(usize, Expr)> = Vec::new();
    for (i, t) in terms.iter().enumerate() {
        if let Some(base) = square_base(t) {
            squares.push((i, base));
        }
    }
    if squares.len() != 2 {
        return None;
    }
    let (i1, a) = squares.remove(0);
    let (i2, b) = squares.remove(0);
    let cross_idx = [0, 1, 2].into_iter().find(|i| *i != i1 && *i != i2)?;
    let (sign, cross) = match &terms[cross_idx] {
        Expr::Neg(inner) => (-1, (**inner).clone()),
        other => (1, other.clone()),
    };
    // Compare as multisets of multiplicative factors, so the
    // association of the cross term does not matter.
    let mut expected_factors: Vec<Expr> = Vec::new();
    mul_factors(
        &bin(BinOp::Mul, num(2), bin(BinOp::Mul, a.clone(), b.clone())),
        &mut expected_factors,
    );
    let mut cross_factors: Vec<Expr> = Vec::new();
    mul_factors(&cross, &mut cross_factors);
    let normalize = |v: Vec<Expr>| -> (Rational, Vec<Expr>) {
        let mut coeff = Rational::from_i64(1, 1).unwrap();
        let mut rest: Vec<Expr> = Vec::new();
        for f in v {
            if let Some(c) = const_value(&f) {
                coeff = coeff.mul(&c).unwrap();
            } else {
                rest.push(f);
            }
        }
        rest.sort_by_key(|e| e.to_string());
        (coeff, rest)
    };
    if normalize(expected_factors) != normalize(cross_factors) {
        return None;
    }
    Some(bin(
        BinOp::Pow,
        if sign > 0 {
            bin(BinOp::Add, a, b)
        } else {
            bin(BinOp::Sub, a, b)
        },
        num(2),
    ))
}

pub fn simplify(expr: &Expr) -> Result<Expr, CalcError> {
    simplify_d(expr, 0)
}

fn simplify_d(expr: &Expr, depth: usize) -> Result<Expr, CalcError> {
    if depth > MAX_CAS_DEPTH {
        return Err(CalcError::RecursionLimit);
    }
    match expr {
        Expr::BinOp {
            op: BinOp::Add | BinOp::Sub,
            lhs,
            rhs,
        } => {
            // Complex addition/subtraction is componentwise.
            if matches!(lhs.as_ref(), Expr::Call { name, .. } if name == "complex")
                || matches!(rhs.as_ref(), Expr::Call { name, .. } if name == "complex")
            {
                let l = simplify_d(lhs, depth + 1)?;
                let r = simplify_d(rhs, depth + 1)?;
                let op = match expr {
                    Expr::BinOp { op, .. } => *op,
                    _ => unreachable!(),
                };
                if let Some(simplified) = complex_literal_op(op, &l, &r)? {
                    return Ok(simplified);
                }
            }
            // sin^2 + cos^2 = 1, and 1 + tan^2 = 1/cos^2.
            let raw_terms = split_add(expr);
            if raw_terms.len() == 2 {
                let (a, b) = (&raw_terms[0], &raw_terms[1]);
                if (is_sq_call(a, "sin") && is_sq_call(b, "cos"))
                    || (is_sq_call(a, "cos") && is_sq_call(b, "sin"))
                {
                    if let (Some(u), Some(v)) = (sq_arg(a), sq_arg(b)) {
                        if u == v {
                            return Ok(num(1));
                        }
                    }
                }
                if is_one(a) && is_sq_call(b, "tan") {
                    if let Some(u) = sq_arg(b) {
                        return Ok(bin(
                            BinOp::Div,
                            num(1),
                            bin(BinOp::Pow, call("cos", vec![u.clone()]), num(2)),
                        ));
                    }
                }
            }
            // Hyperbolic identities: cosh^2 - sinh^2 = 1 and
            // 1 - tanh^2 = 1/cosh^2.
            if raw_terms.len() == 2 {
                let (a, b) = (&raw_terms[0], &raw_terms[1]);
                if let (Some(u), Some(v)) = (sq_arg(a), neg_sq_arg(b, "sinh")) {
                    if u == v && is_sq_call(a, "cosh") {
                        return Ok(num(1));
                    }
                }
                if let (Some(u), Some(v)) = (sq_arg(a), neg_sq_arg(b, "cosh")) {
                    if u == v && is_sq_call(a, "sinh") {
                        return Ok(num(-1));
                    }
                }
                if is_one(a) {
                    if let Some(u) = neg_sq_arg(b, "tanh") {
                        return Ok(bin(
                            BinOp::Div,
                            num(1),
                            bin(BinOp::Pow, call("cosh", vec![u.clone()]), num(2)),
                        ));
                    }
                }
                if is_sq_call(a, "tanh") {
                    if let Expr::Neg(inner) = b {
                        if is_one(inner) {
                            if let Some(u) = sq_arg(a) {
                                return Ok(neg(bin(
                                    BinOp::Div,
                                    num(1),
                                    bin(BinOp::Pow, call("cosh", vec![u.clone()]), num(2)),
                                )));
                            }
                        }
                    }
                }
            }
            // Perfect squares: A^2 +/- 2*A*B + B^2 -> (A +/- B)^2.
            if let Some(factored) = perfect_square_factor(&raw_terms) {
                return Ok(factored);
            }
            // Sum-to-product for two distinct trig terms:
            // sin(a)+sin(b) = 2 sin((a+b)/2) cos((a-b)/2), and
            // cos(a)+cos(b) = 2 cos((a+b)/2) cos((a-b)/2).
            // Returned directly to avoid looping with product-to-sum.
            if matches!(expr, Expr::BinOp { op: BinOp::Add, .. }) && raw_terms.len() == 2 {
                if let (Expr::Call { name: n1, args: a1 }, Expr::Call { name: n2, args: a2 }) =
                    (&raw_terms[0], &raw_terms[1])
                {
                    if a1.len() == 1
                        && a2.len() == 1
                        && a1[0] != a2[0]
                        && n1 == n2
                        && matches!(n1.as_str(), "sin" | "cos")
                    {
                        let mid = simplify_d(
                            &bin(
                                BinOp::Div,
                                bin(BinOp::Add, a1[0].clone(), a2[0].clone()),
                                num(2),
                            ),
                            depth + 1,
                        )?;
                        let half_diff = simplify_d(
                            &bin(
                                BinOp::Div,
                                bin(BinOp::Sub, a1[0].clone(), a2[0].clone()),
                                num(2),
                            ),
                            depth + 1,
                        )?;
                        return Ok(bin(
                            BinOp::Mul,
                            num(2),
                            bin(
                                BinOp::Mul,
                                call(n1, vec![mid]),
                                call("cos", vec![half_diff]),
                            ),
                        ));
                    }
                }
            }
            if let Some(simplified) = rational_sum_simplify(&raw_terms)? {
                return Ok(simplified);
            }
            let mut terms = split_add(expr);
            terms = terms
                .iter()
                .map(|t| simplify_d(t, depth + 1))
                .collect::<Result<_, _>>()?;
            // Combine like terms by base display.
            let mut groups: Vec<(Rational, Option<Expr>)> = Vec::new();
            for t in &terms {
                let (c, base) = split_term(t);
                if let Some((gc, _gb)) = groups.iter_mut().find(|(_, gb)| gb == &base) {
                    *gc = gc.add(&c).unwrap();
                } else {
                    groups.push((c, base));
                }
            }
            let mut parts: Vec<Expr> = Vec::new();
            for (c, base) in groups {
                if rational_is_zero(&c) {
                    continue;
                }
                parts.push(match base {
                    None => rat(c),
                    Some(b) if rational_is_one(&c) => b,
                    Some(b) if rational_is_one(&c.neg()) => neg(b),
                    Some(b) => bin(BinOp::Mul, rat(c), b),
                });
            }
            if parts.is_empty() {
                return Ok(num(0));
            }
            let mut result = parts.remove(0);
            for p in parts {
                // Negative constants become subtraction, so `x - 1`
                // does not display as `x + -1`.
                if let Some(r) = is_number(&p) {
                    if r.to_string().starts_with('-') {
                        result = bin(BinOp::Sub, result, rat(r.neg()));
                        continue;
                    }
                }
                if let Expr::Neg(inner) = p {
                    result = bin(BinOp::Sub, result, *inner);
                    continue;
                }
                if let Expr::BinOp {
                    op: BinOp::Mul,
                    lhs,
                    rhs,
                } = &p
                {
                    if let Some(r) = is_number(lhs) {
                        if r.to_string().starts_with('-') {
                            result = bin(
                                BinOp::Sub,
                                result,
                                bin(BinOp::Mul, rat(r.neg()), (**rhs).clone()),
                            );
                            continue;
                        }
                    }
                }
                if let Expr::BinOp {
                    op: BinOp::Div,
                    lhs,
                    rhs,
                } = &p
                {
                    if let Some(r) = is_number(lhs) {
                        if r.to_string().starts_with('-') {
                            result = bin(
                                BinOp::Sub,
                                result,
                                bin(BinOp::Div, rat(r.neg()), (**rhs).clone()),
                            );
                            continue;
                        }
                    }
                }
                result = bin(BinOp::Add, result, p);
            }
            Ok(result)
        }
        Expr::BinOp { op, lhs, rhs } => {
            let l = simplify_d(lhs, depth + 1)?;
            let r = simplify_d(rhs, depth + 1)?;
            if let Some(simplified) = complex_literal_op(*op, &l, &r)? {
                return Ok(simplified);
            }
            if matches!(l, Expr::Unit(..)) || matches!(r, Expr::Unit(..)) {
                if let Some(simplified) = simplify_unit_op(*op, &l, &r)? {
                    return Ok(simplified);
                }
            }
            if *op == BinOp::Div {
                // a / (b / c) -> (a * c) / b.
                if let Expr::BinOp {
                    op: BinOp::Div,
                    lhs: b,
                    rhs: c,
                } = &r
                {
                    return simplify_d(
                        &bin(
                            BinOp::Div,
                            bin(BinOp::Mul, l.clone(), (**c).clone()),
                            (**b).clone(),
                        ),
                        depth + 1,
                    );
                }
                if let Some(simplified) = partial_fractions(&l, &r)? {
                    return Ok(simplified);
                }
                if let Some(simplified) = poly_div_simplify(&l, &r)? {
                    return Ok(simplified);
                }
                if is_zero(&l) {
                    return Ok(num(0));
                }
                if let Some(rationalized) = rationalize_denominator(&l, &r) {
                    return simplify_d(&rationalized, depth + 1);
                }
                // exp(a) / exp(b) -> exp(a - b). (Returned directly,
                // like the product case, to avoid re-splitting.)
                if let (Expr::Call { name: n1, args: a1 }, Expr::Call { name: n2, args: a2 }) =
                    (&l, &r)
                {
                    if n1 == "exp" && n2 == "exp" && a1.len() == 1 && a2.len() == 1 {
                        let arg =
                            simplify_d(&bin(BinOp::Sub, a1[0].clone(), a2[0].clone()), depth + 1)?;
                        return Ok(if const_value(&arg).is_some_and(|r| rational_is_zero(&r)) {
                            num(1)
                        } else {
                            call("exp", vec![arg])
                        });
                    }
                }
            }
            // Constant folding.
            if let (Some(a), Some(b)) = (is_number(&l), is_number(&r)) {
                if *op == BinOp::Pow {
                    if b.is_integer() {
                        if let Some((e, _)) = rational_parts(&b) {
                            if (-32..=32).contains(&e) {
                                return a.pow_int(e as i32).map(rat);
                            }
                        }
                    }
                } else {
                    let folded = match op {
                        BinOp::Add => a.add(&b),
                        BinOp::Sub => a.sub(&b),
                        BinOp::Mul => a.mul(&b),
                        BinOp::Div => a.div(&b),
                        BinOp::Pow => unreachable!(),
                    };
                    return Ok(rat(folded?));
                }
            }
            match op {
                BinOp::Mul if is_zero(&l) || is_zero(&r) => Ok(num(0)),
                BinOp::Mul if is_one(&l) => Ok(r),
                BinOp::Mul if is_one(&r) => Ok(l),
                BinOp::Mul => {
                    // Matrix identity: I * A = A * I = A.
                    if let (Expr::Matrix(m), other) = (&l, &r) {
                        if is_identity_matrix(m) {
                            return Ok(other.clone());
                        }
                    }
                    if let (Expr::Matrix(m), other) = (&r, &l) {
                        if is_identity_matrix(m) {
                            return Ok(other.clone());
                        }
                    }
                    // Combine products involving quotients:
                    // (a/b)*(c/d) -> (a*c)/(b*d), (a/b)*c -> (a*c)/b.
                    // (numerator, denominator) when `e` is a quotient.
                    if let (Some((a, b)), Some((c, d))) = (div_parts(&l), div_parts(&r)) {
                        return simplify_d(
                            &bin(
                                BinOp::Div,
                                bin(BinOp::Mul, a.clone(), c.clone()),
                                bin(BinOp::Mul, b.clone(), d.clone()),
                            ),
                            depth + 1,
                        );
                    }
                    if let Some((a, b)) = div_parts(&l) {
                        return simplify_d(
                            &bin(BinOp::Div, bin(BinOp::Mul, a.clone(), r.clone()), b.clone()),
                            depth + 1,
                        );
                    }
                    if let Some((a, b)) = div_parts(&r) {
                        return simplify_d(
                            &bin(BinOp::Div, bin(BinOp::Mul, l.clone(), a.clone()), b.clone()),
                            depth + 1,
                        );
                    }
                    // exp(a) * exp(b) -> exp(a + b). Returned directly
                    // so the exp(a + b) split in the Call arm cannot
                    // turn it back into a product and loop.
                    if let (Expr::Call { name: n1, args: a1 }, Expr::Call { name: n2, args: a2 }) =
                        (&l, &r)
                    {
                        if n1 == "exp" && n2 == "exp" && a1.len() == 1 && a2.len() == 1 {
                            let arg = simplify_d(
                                &bin(BinOp::Add, a1[0].clone(), a2[0].clone()),
                                depth + 1,
                            )?;
                            return Ok(
                                if const_value(&arg).is_some_and(|r| rational_is_zero(&r)) {
                                    num(1)
                                } else {
                                    call("exp", vec![arg])
                                },
                            );
                        }
                    }
                    // Product-to-sum for trig functions. The result is
                    // returned directly (not re-simplified) so the
                    // addition formulas in the Call arm cannot turn it
                    // back into a product and loop.
                    if let (Expr::Call { name: n1, args: a1 }, Expr::Call { name: n2, args: a2 }) =
                        (&l, &r)
                    {
                        // Only same-argument (double-angle) or compound
                        // arguments: bare-variable products are the
                        // canonical form produced by expanding
                        // sin(a +/- b), so converting them back would
                        // fight the addition formulas.
                        if a1.len() == 1
                            && a2.len() == 1
                            && (a1[0] == a2[0]
                                || matches!(a1[0], Expr::BinOp { .. })
                                || matches!(a2[0], Expr::BinOp { .. }))
                        {
                            let (a, b) = (a1[0].clone(), a2[0].clone());
                            let result = match (n1.as_str(), n2.as_str()) {
                                ("sin", "sin") | ("cos", "cos") if a == b => {
                                    // Double-angle form, avoiding cos(0).
                                    let two = bin(BinOp::Mul, num(2), a);
                                    bin(
                                        BinOp::Div,
                                        if n1 == "sin" {
                                            bin(BinOp::Sub, num(1), call("cos", vec![two]))
                                        } else {
                                            bin(BinOp::Add, num(1), call("cos", vec![two]))
                                        },
                                        num(2),
                                    )
                                }
                                ("sin", "sin") => {
                                    let sum = simplify_d(
                                        &bin(BinOp::Add, a.clone(), b.clone()),
                                        depth + 1,
                                    )?;
                                    let diff = simplify_d(&bin(BinOp::Sub, a, b), depth + 1)?;
                                    bin(
                                        BinOp::Div,
                                        bin(
                                            BinOp::Sub,
                                            call("cos", vec![diff]),
                                            call("cos", vec![sum]),
                                        ),
                                        num(2),
                                    )
                                }
                                ("cos", "cos") => {
                                    let sum = simplify_d(
                                        &bin(BinOp::Add, a.clone(), b.clone()),
                                        depth + 1,
                                    )?;
                                    let diff = simplify_d(&bin(BinOp::Sub, a, b), depth + 1)?;
                                    bin(
                                        BinOp::Div,
                                        bin(
                                            BinOp::Add,
                                            call("cos", vec![diff]),
                                            call("cos", vec![sum]),
                                        ),
                                        num(2),
                                    )
                                }
                                ("sin", "cos") | ("cos", "sin") => {
                                    if a == b {
                                        bin(
                                            BinOp::Div,
                                            call("sin", vec![bin(BinOp::Mul, num(2), a)]),
                                            num(2),
                                        )
                                    } else {
                                        let sum = simplify_d(
                                            &bin(BinOp::Add, a.clone(), b.clone()),
                                            depth + 1,
                                        )?;
                                        let diff = simplify_d(&bin(BinOp::Sub, a, b), depth + 1)?;
                                        bin(
                                            BinOp::Div,
                                            bin(
                                                BinOp::Add,
                                                call("sin", vec![sum]),
                                                call("sin", vec![diff]),
                                            ),
                                            num(2),
                                        )
                                    }
                                }
                                _ => return Ok(bin(BinOp::Mul, l, r)),
                            };
                            return Ok(result);
                        }
                    }
                    // sqrt(u) * sqrt(u) -> u.
                    if let (Expr::Call { name: n1, args: a1 }, Expr::Call { name: n2, args: a2 }) =
                        (&l, &r)
                    {
                        if n1 == "sqrt" && n2 == "sqrt" && a1.len() == 1 && a1 == a2 {
                            return Ok(a1[0].clone());
                        }
                    }
                    // Power combining for any exponents: x^a * x^b
                    // -> x^(a+b), and x * x^a -> x^(a+1).
                    if let (Some(base), Some(e1), Some(base2), Some(e2)) =
                        (pow_base(&l), pow_exp(&l), pow_base(&r), pow_exp(&r))
                    {
                        if base == base2 {
                            let combined = simplify_d(&bin(BinOp::Add, e1, e2), depth + 1)?;
                            return Ok(bin(BinOp::Pow, base.clone(), combined));
                        }
                    }
                    Ok(bin(BinOp::Mul, l, r))
                }
                BinOp::Add
                    if matches!(&l, Expr::Matrix(m) if is_zero_matrix(m))
                        && matches!(r, Expr::Matrix(_)) =>
                {
                    Ok(r)
                }
                BinOp::Add
                    if matches!(&r, Expr::Matrix(m) if is_zero_matrix(m))
                        && matches!(l, Expr::Matrix(_)) =>
                {
                    Ok(l)
                }
                BinOp::Add if is_zero(&l) => Ok(r),
                BinOp::Add if is_zero(&r) => Ok(l),
                BinOp::Sub if is_zero(&r) => Ok(l),
                BinOp::Sub if is_zero(&l) => Ok(neg(r)),
                BinOp::Pow if is_one(&r) => Ok(l),
                BinOp::Pow if is_zero(&r) => Ok(num(1)),
                BinOp::Pow => {
                    // Double-angle: sin^2(u) -> (1 - cos(2u))/2,
                    // cos^2(u) -> (1 + cos(2u))/2.
                    if let Expr::Call { name, args } = &**lhs {
                        if args.len() == 1
                            && matches!(r, Expr::Number(ref n) if n.to_string() == "2")
                            && matches!(name.as_str(), "sin" | "cos")
                        {
                            let two_u = bin(BinOp::Mul, num(2), args[0].clone());
                            let cos2 = call("cos", vec![two_u]);
                            return Ok(if name == "sin" {
                                bin(BinOp::Div, bin(BinOp::Sub, num(1), cos2), num(2))
                            } else {
                                bin(BinOp::Div, bin(BinOp::Add, num(1), cos2), num(2))
                            });
                        }
                    }
                    // e^(ln(x)) -> x and ln(e^x) -> x.
                    if matches!(l, Expr::Constant(Constant::E))
                        && matches!(r, Expr::Call { ref name, ref args } if name == "ln" && args.len() == 1)
                    {
                        if let Expr::Call { args, .. } = &r {
                            return Ok(args[0].clone());
                        }
                    }
                    // (x^a)^b -> x^(a*b); (a+b)^n expands for
                    // small integer n. (The power law assumes a
                    // positive base / principal branch.)
                    if matches!(l, Expr::BinOp { op: BinOp::Pow, .. }) {
                        if let (Some(base), Some(e1)) = (pow_base(&l), pow_exp(&l)) {
                            return Ok(bin(
                                BinOp::Pow,
                                base.clone(),
                                simplify_d(&bin(BinOp::Mul, e1, r.clone()), depth + 1)?,
                            ));
                        }
                    }
                    if matches!(
                        l,
                        Expr::BinOp {
                            op: BinOp::Add | BinOp::Sub,
                            ..
                        }
                    ) {
                        if let Some(e) = is_number(&r) {
                            if let Some((n, _)) = rational_parts(&e) {
                                if (0..=8).contains(&n) {
                                    return expand(&bin(BinOp::Pow, l, r));
                                }
                            }
                        }
                    }
                    Ok(bin(BinOp::Pow, l, r))
                }
                _ => Ok(bin(*op, l, r)),
            }
        }
        Expr::Neg(inner) => {
            let inner = simplify_d(inner, depth + 1)?;
            if let Some(r) = is_number(&inner) {
                return Ok(rat(r.neg()));
            }
            if let Expr::Neg(inner2) = inner {
                return Ok(*inner2);
            }
            Ok(neg(inner))
        }
        Expr::Matrix(rows) => Ok(Expr::Matrix(
            rows.iter()
                .map(|row| {
                    row.iter()
                        .map(|t| simplify_d(t, depth + 1))
                        .collect::<Result<_, _>>()
                })
                .collect::<Result<_, _>>()?,
        )),
        Expr::Unit(amount, unit) => {
            let amount = simplify_d(amount, depth + 1)?;
            Ok(normalize_unit(&amount, unit)?)
        }
        Expr::Call { name, args } => {
            let args: Vec<Expr> = args
                .iter()
                .map(|t| simplify_d(t, depth + 1))
                .collect::<Result<_, _>>()?;
            if let Some(folded) = fold_transcendental(name, &args) {
                return Ok(folded);
            }
            // Inverse-function cancellation: f(f^-1(x)) -> x.
            // (The reverse direction is branch-dependent and is
            // deliberately not simplified.)
            if args.len() == 1 {
                if let Expr::Call {
                    name: inner_name,
                    args: inner_args,
                } = &args[0]
                {
                    if inner_args.len() == 1
                        && matches!(
                            (name.as_str(), inner_name.as_str()),
                            ("sin", "asin")
                                | ("cos", "acos")
                                | ("tan", "atan")
                                | ("exp", "ln")
                                | ("ln", "exp")
                                | ("sinh", "asinh")
                                | ("cosh", "acosh")
                                | ("tanh", "atanh")
                        )
                    {
                        return Ok(inner_args[0].clone());
                    }
                }
            }
            // Normalize tan to sin/cos.
            if name == "tan" && args.len() == 1 {
                return simplify_d(
                    &bin(
                        BinOp::Div,
                        call("sin", vec![args[0].clone()]),
                        call("cos", vec![args[0].clone()]),
                    ),
                    depth + 1,
                );
            }
            // Complex helpers on complex(a, b) literals.
            if args.len() == 1 {
                if let Expr::Call {
                    name: inner_name,
                    args: inner_args,
                } = &args[0]
                {
                    if inner_name == "complex" && inner_args.len() == 2 {
                        return match name.as_str() {
                            "re" => Ok(inner_args[0].clone()),
                            "im" => Ok(inner_args[1].clone()),
                            "conj" => Ok(call(
                                "complex",
                                vec![inner_args[0].clone(), neg(inner_args[1].clone())],
                            )),
                            "abs" => Ok(call(
                                "sqrt",
                                vec![bin(
                                    BinOp::Add,
                                    bin(BinOp::Pow, inner_args[0].clone(), num(2)),
                                    bin(BinOp::Pow, inner_args[1].clone(), num(2)),
                                )],
                            )),
                            _ => Ok(call(name, args)),
                        };
                    }
                }
            }
            if name == "complex" && args.len() == 2 && is_zero(&args[1]) {
                return Ok(args[0].clone());
            }
            // Normalize reciprocal trig to sin/cos forms.
            if args.len() == 1 {
                let rewritten = match name.as_str() {
                    "sec" => Some(bin(BinOp::Div, num(1), call("cos", vec![args[0].clone()]))),
                    "csc" => Some(bin(BinOp::Div, num(1), call("sin", vec![args[0].clone()]))),
                    "cot" => Some(bin(
                        BinOp::Div,
                        call("cos", vec![args[0].clone()]),
                        call("sin", vec![args[0].clone()]),
                    )),
                    _ => None,
                };
                if let Some(rewritten) = rewritten {
                    return simplify_d(&rewritten, depth + 1);
                }
            }
            // Trig addition formulas: sin(a +/- b), cos(a +/- b).
            if matches!(name.as_str(), "sin" | "cos") && args.len() == 1 {
                if let Expr::BinOp { op, lhs, rhs } = &args[0] {
                    if matches!(op, BinOp::Add | BinOp::Sub) {
                        let (a, b) = ((**lhs).clone(), (**rhs).clone());
                        let s = |f: &str, e: Expr| call(f, vec![e]);
                        let expanded = match (name.as_str(), op) {
                            ("sin", BinOp::Add) => bin(
                                BinOp::Add,
                                bin(BinOp::Mul, s("sin", a.clone()), s("cos", b.clone())),
                                bin(BinOp::Mul, s("cos", a), s("sin", b)),
                            ),
                            ("sin", BinOp::Sub) => bin(
                                BinOp::Sub,
                                bin(BinOp::Mul, s("sin", a.clone()), s("cos", b.clone())),
                                bin(BinOp::Mul, s("cos", a), s("sin", b)),
                            ),
                            ("cos", BinOp::Add) => bin(
                                BinOp::Sub,
                                bin(BinOp::Mul, s("cos", a.clone()), s("cos", b.clone())),
                                bin(BinOp::Mul, s("sin", a), s("sin", b)),
                            ),
                            ("cos", BinOp::Sub) => bin(
                                BinOp::Add,
                                bin(BinOp::Mul, s("cos", a.clone()), s("cos", b.clone())),
                                bin(BinOp::Mul, s("sin", a), s("sin", b)),
                            ),
                            _ => unreachable!(),
                        };
                        return simplify_d(&expanded, depth + 1);
                    }
                }
            }
            // exp(a +/- b), ln(x * y), ln(x / y), ln(x^a).
            match name.as_str() {
                "exp" if args.len() == 1 => {
                    if let Expr::BinOp { op, lhs, rhs } = &args[0] {
                        if matches!(op, BinOp::Add | BinOp::Sub) {
                            return Ok(if *op == BinOp::Add {
                                bin(
                                    BinOp::Mul,
                                    call("exp", vec![(**lhs).clone()]),
                                    call("exp", vec![(**rhs).clone()]),
                                )
                            } else {
                                bin(
                                    BinOp::Div,
                                    call("exp", vec![(**lhs).clone()]),
                                    call("exp", vec![(**rhs).clone()]),
                                )
                            });
                        }
                    }
                }
                "ln" if args.len() == 1 => match &args[0] {
                    Expr::Call { name, args: inner } if name == "exp" && inner.len() == 1 => {
                        return Ok(inner[0].clone());
                    }
                    Expr::BinOp {
                        op: BinOp::Mul,
                        lhs,
                        rhs,
                    } => {
                        return Ok(bin(
                            BinOp::Add,
                            call("ln", vec![(**lhs).clone()]),
                            call("ln", vec![(**rhs).clone()]),
                        ));
                    }
                    Expr::BinOp {
                        op: BinOp::Div,
                        lhs,
                        rhs,
                    } => {
                        return Ok(bin(
                            BinOp::Sub,
                            call("ln", vec![(**lhs).clone()]),
                            call("ln", vec![(**rhs).clone()]),
                        ));
                    }
                    Expr::BinOp {
                        op: BinOp::Pow,
                        lhs,
                        rhs,
                    } if is_number(rhs).is_some() => {
                        return Ok(bin(
                            BinOp::Mul,
                            (**rhs).clone(),
                            call("ln", vec![(**lhs).clone()]),
                        ));
                    }
                    _ => {}
                },
                "sqrt" if args.len() == 1 => {
                    // Denest sqrt(a +/- b*sqrt(c)) into sqrt(m) +/- sqrt(n).
                    if let Some(denested) = denest_sqrt(&args[0])? {
                        return Ok(denested);
                    }
                    if let Some(n) = is_number(&args[0]) {
                        if let Some((k, m)) = sqrt_rational(&n) {
                            if rational_is_one(&m) {
                                return Ok(rat(k));
                            }
                            if rational_is_one(&k) {
                                return Ok(call("sqrt", vec![rat(m)]));
                            }
                            return Ok(bin(BinOp::Mul, rat(k), call("sqrt", vec![rat(m)])));
                        }
                    }
                    if let Expr::BinOp {
                        op: BinOp::Pow,
                        lhs,
                        rhs,
                    } = &args[0]
                    {
                        if let Some(e) = is_number(rhs) {
                            if let Some((p, q)) = rational_parts(&e) {
                                if q == 1 && p % 2 == 0 && p > 0 {
                                    return Ok(call(
                                        "abs",
                                        vec![bin(BinOp::Pow, (**lhs).clone(), num(p / 2))],
                                    ));
                                }
                                if q == 1 && p % 2 != 0 {
                                    // sqrt(x^(2k+1)) = |x|^k * sqrt(x)
                                    let _ = p;
                                }
                            }
                        }
                    }
                }
                "abs" if args.len() == 1 => match &args[0] {
                    Expr::Neg(inner) => return Ok(call("abs", vec![(**inner).clone()])),
                    Expr::BinOp {
                        op: BinOp::Pow,
                        lhs,
                        rhs,
                    } => {
                        if let Some((p, q)) = const_value(rhs).and_then(|r| rational_parts(&r)) {
                            if q == 1 && p % 2 == 0 {
                                return Ok(bin(BinOp::Pow, (**lhs).clone(), (**rhs).clone()));
                            }
                        }
                        return Ok(call(name, args));
                    }
                    Expr::BinOp {
                        op: BinOp::Mul,
                        lhs,
                        rhs,
                    } => {
                        return Ok(bin(
                            BinOp::Mul,
                            call("abs", vec![(**lhs).clone()]),
                            call("abs", vec![(**rhs).clone()]),
                        ));
                    }
                    Expr::BinOp {
                        op: BinOp::Div,
                        lhs,
                        rhs,
                    } => {
                        return Ok(bin(
                            BinOp::Div,
                            call("abs", vec![(**lhs).clone()]),
                            call("abs", vec![(**rhs).clone()]),
                        ));
                    }
                    _ => return Ok(call(name, args)),
                },
                _ => {}
            }
            Ok(call(name, args))
        }
        other => Ok(other.clone()),
    }
}

// ---------- differentiation ----------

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

fn differentiate_inner(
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
                // Constant base a^x: a^x * ln(a) * dx
                if let Some(a) = is_number(lhs) {
                    let _ = a;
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
                    "asin" | "acos" | "atan" => {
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
                    && const_value(rhs).is_some_and(|r| r.to_string() == "2")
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
                                && matches!(rhs.as_ref(), Expr::Number(r) if r.to_string() == "2")
                        ) {
                            (true, e, if *op == BinOp::Add { "atan" } else { "atanh" })
                        } else if matches!(
                            e.as_ref(),
                            Expr::BinOp {
                                op: BinOp::Pow,
                                lhs,
                                rhs,
                            } if matches!(lhs.as_ref(), Expr::Variable(n) if n == var)
                                && matches!(rhs.as_ref(), Expr::Number(r) if r.to_string() == "2")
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

// ---------- solving ----------

fn poly_value_to_value(r: &Rational) -> Value {
    Value::Rational(r.clone())
}

fn rational_to_f64(r: &Rational) -> f64 {
    r.to_real(Precision::Double).to_f64_lossy()
}

/// Numeric constant value of a `Number`, `-Number`, or `p / q`
/// expression, as an exact rational.
fn const_value(e: &Expr) -> Option<Rational> {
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
                && matches!(rhs.as_ref(), Expr::Number(r) if r.to_string() == "2"))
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
fn durand_kerner(coeffs: &[Rational]) -> Option<Vec<Cpx>> {
    let n = coeffs.len() - 1;
    if n < 1 || coeffs[n].to_string() == "0" {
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
                if matches!(rhs.as_ref(), Expr::Number(r) if r.to_string() == "1") {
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
                && matches!(rhs.as_ref(), Expr::Number(r) if r.to_string() == "2")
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

fn value_to_f64(v: &Value) -> f64 {
    match v {
        Value::Real(r) => r.to_f64_lossy(),
        Value::Rational(r) => r.to_real(Precision::Double).to_f64_lossy(),
        _ => f64::NAN,
    }
}

// ---------- limits and series ----------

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

fn value_to_real_local(v: &Value, ctx: &Context) -> Result<Real, CalcError> {
    match v {
        Value::Real(r) => Ok(r.clone()),
        Value::Rational(r) => Ok(Real::from_rational(r, ctx.precision)),
        _ => Err(CalcError::DomainError(
            "non-numeric series term".to_string(),
        )),
    }
}

/// Evaluate `expr` with `var` bound to integer `n`, in a child of `env`.
fn eval_with_int(
    expr: &Expr,
    var: &str,
    n: i64,
    env: &Env,
    ctx: &Context,
) -> Result<Value, CalcError> {
    let mut child = env.clone();
    child.define_variable(var, Value::Rational(Rational::from_i64(n, 1).unwrap()));
    crate::eval::eval(expr, &child, ctx)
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
    if steps == 0 {
        return Err(CalcError::DomainError(
            "solve_ode needs at least 1 step".to_string(),
        ));
    }
    let f = |x: f64, y: f64| -> Result<f64, CalcError> {
        let mut bindings = HashMap::new();
        bindings.insert(x_var.to_string(), x);
        bindings.insert(y_var.to_string(), y);
        eval_f64(dy_dx, &bindings, ctx.angle_mode)
    };
    let h = (x1 - x0) / steps as f64;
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
        out.push((x, y));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    fn p(s: &str) -> Expr {
        parse(s).unwrap()
    }

    fn eval_num(e: &Expr, var: &str, x: f64) -> f64 {
        let mut b = HashMap::new();
        b.insert(var.to_string(), x);
        eval_f64(e, &b, AngleMode::Radians).unwrap()
    }

    fn deep_add_chain() -> Expr {
        let mut expr = num(1);
        for _ in 1..1000 {
            expr = bin(BinOp::Add, expr, num(1));
        }
        expr
    }

    #[test]
    fn long_flat_chain_simplify() {
        // simplify flattens Add chains via split_add, so it folds
        // the constants without deep recursion.
        assert_eq!(simplify(&deep_add_chain()).unwrap().to_string(), "1000");
    }

    #[test]
    fn long_flat_chain_differentiate_is_error() {
        assert!(
            differentiate(&deep_add_chain(), "x").is_err(),
            "differentiate must reject deep chain"
        );
    }

    #[test]
    fn long_flat_chain_integrate_is_error() {
        assert!(
            integrate(&deep_add_chain(), "x").is_err(),
            "integrate must reject deep chain"
        );
    }

    #[test]
    fn expand_product_of_sums() {
        let e = expand(&p("(x + 1) * (x + 2)")).unwrap();
        assert_eq!(e.to_string(), "x ^ 2 + 3 * x + 2");
    }

    #[test]
    fn expand_functions_and_large_powers() {
        assert_eq!(
            expand(&p("sin(x + y)")).unwrap().to_string(),
            "sin(x) * cos(y) + cos(x) * sin(y)"
        );
        assert_eq!(
            expand(&p("sin(x - y)")).unwrap().to_string(),
            "sin(x) * cos(y) - cos(x) * sin(y)"
        );
        assert_eq!(
            expand(&p("cos(x + y)")).unwrap().to_string(),
            "cos(x) * cos(y) - sin(x) * sin(y)"
        );
        assert_eq!(
            expand(&p("cos(x - y)")).unwrap().to_string(),
            "cos(x) * cos(y) + sin(x) * sin(y)"
        );
        assert_eq!(
            expand(&p("exp(x + y)")).unwrap().to_string(),
            "exp(x) * exp(y)"
        );
        assert_eq!(
            expand(&p("exp(x - y)")).unwrap().to_string(),
            "exp(x) / exp(y)"
        );
        assert_eq!(
            expand(&p("ln(x * y)")).unwrap().to_string(),
            "ln(x) + ln(y)"
        );
        assert_eq!(
            expand(&p("ln(x / y)")).unwrap().to_string(),
            "ln(x) - ln(y)"
        );
        assert_eq!(expand(&p("ln(x ^ 3)")).unwrap().to_string(), "3 * ln(x)");
        assert_eq!(
            expand(&p("tan(x + y)")).unwrap().to_string(),
            "(tan(x) + tan(y)) / (1 - tan(x) * tan(y))"
        );
        assert_eq!(
            expand(&p("sinh(x + y)")).unwrap().to_string(),
            "sinh(x) * cosh(y) + cosh(x) * sinh(y)"
        );
        assert_eq!(
            expand(&p("cosh(x - y)")).unwrap().to_string(),
            "cosh(x) * cosh(y) - sinh(x) * sinh(y)"
        );
        // Powers of functions stay factored; algebraic powers expand
        // beyond the old cap of 32.
        assert_eq!(expand(&p("sin(x) ^ 2")).unwrap().to_string(), "sin(x) ^ 2");
        let e = expand(&p("(x + 1) ^ 40")).unwrap();
        assert!(e.to_string().starts_with("x ^ 40 + 40 * x ^ 39"));
        let e = expand(&p("(x + y) ^ 2")).unwrap();
        assert_eq!(e.to_string(), "x ^ 2 + 2 * (x * y) + y ^ 2");
    }

    #[test]
    fn factor_difference_of_squares() {
        let f = factor(&p("x ^ 2 - 4")).unwrap();
        assert_eq!(f.to_string(), "(x - 2) * (x + 2)");
        // Round-trip: expanding the factorization gives the original.
        assert_eq!(expand(&f).unwrap().to_string(), "x ^ 2 - 4");
    }

    #[test]
    fn factor_irreducible_unchanged() {
        let f = factor(&p("x ^ 2 + 1")).unwrap();
        assert_eq!(f.to_string(), "x ^ 2 + 1");
    }

    #[test]
    fn simplify_combines_like_terms() {
        assert_eq!(simplify(&p("2 * x + 3 * x")).unwrap().to_string(), "5 * x");
        assert_eq!(simplify(&p("(1 + 2) * x")).unwrap().to_string(), "3 * x");
        assert_eq!(simplify(&p("x + 0")).unwrap().to_string(), "x");
    }

    #[test]
    fn simplify_trig_and_power_identities() {
        assert_eq!(
            simplify(&p("sin(x) ^ 2 + cos(x) ^ 2")).unwrap().to_string(),
            "1"
        );
        assert_eq!(simplify(&p("x ^ 2 * x ^ 3")).unwrap().to_string(), "x ^ 5");
        assert_eq!(simplify(&p("(x ^ 2) ^ 3")).unwrap().to_string(), "x ^ 6");
        assert_eq!(
            simplify(&p("exp(x + y)")).unwrap().to_string(),
            "exp(x) * exp(y)"
        );
        assert_eq!(
            simplify(&p("ln(x * y)")).unwrap().to_string(),
            "ln(x) + ln(y)"
        );
        assert_eq!(simplify(&p("sqrt(8)")).unwrap().to_string(), "2 * sqrt(2)");
        assert_eq!(simplify(&p("sqrt(9)")).unwrap().to_string(), "3");
        assert_eq!(
            simplify(&p("1 / x + 1 / x ^ 2")).unwrap().to_string(),
            "(x + 1) / x ^ 2"
        );
        assert_eq!(
            simplify(&p("(x + 1) ^ 2")).unwrap().to_string(),
            "x ^ 2 + 2 * x + 1"
        );
        assert_eq!(
            simplify(&p("sin(x + y)")).unwrap().to_string(),
            "sin(x) * cos(y) + cos(x) * sin(y)"
        );
    }

    #[test]
    fn simplify_two_radical_denesting() {
        // sqrt(6) + sqrt(54) = 4*sqrt(6), and sqrt(10 + 4*sqrt(6))
        // denests to sqrt(6) + 2.
        assert_eq!(
            simplify(&p("sqrt(10 + sqrt(6) + sqrt(54))"))
                .unwrap()
                .to_string(),
            "sqrt(6) + 2"
        );
    }

    #[test]
    fn simplify_double_angle_and_denesting() {
        assert_eq!(
            simplify(&p("sin(x) * cos(x)")).unwrap().to_string(),
            "sin(2 * x) / 2"
        );
        assert_eq!(
            simplify(&p("sin(x) ^ 2")).unwrap().to_string(),
            "(1 - cos(2 * x)) / 2"
        );
        assert_eq!(
            simplify(&p("cos(x) ^ 2")).unwrap().to_string(),
            "(1 + cos(2 * x)) / 2"
        );
        assert_eq!(
            simplify(&p("sqrt(5 + 2 * sqrt(6))")).unwrap().to_string(),
            "sqrt(3) + sqrt(2)"
        );
        assert_eq!(
            simplify(&p("complex(1, 2) * complex(3, 4)"))
                .unwrap()
                .to_string(),
            "complex(-5, 10)"
        );
        assert_eq!(
            simplify(&p("(x ^ 2 + 1) / (x ^ 2 + 1)"))
                .unwrap()
                .to_string(),
            "1"
        );
    }

    #[test]
    fn simplify_normalizes_units() {
        assert_eq!(simplify(&p("5_km")).unwrap().to_string(), "5000_m");
        assert_eq!(simplify(&p("25_C")).unwrap().to_string(), "5963/20_K");
        assert_eq!(simplify(&p("2_cm")).unwrap().to_string(), "1/50_m");
        assert_eq!(simplify(&p("1_km / 1_h")).unwrap().to_string(), "5/18_m/s");
    }

    #[test]
    fn simplify_new_gap_behaviours() {
        // Constant folding for transcendental calls.
        assert_eq!(simplify(&p("sin(0)")).unwrap().to_string(), "0");
        assert_eq!(simplify(&p("cos(pi)")).unwrap().to_string(), "-1");
        assert_eq!(simplify(&p("exp(0)")).unwrap().to_string(), "1");
        assert_eq!(simplify(&p("ln(1)")).unwrap().to_string(), "0");
        assert_eq!(simplify(&p("asin(1)")).unwrap().to_string(), "pi / 2");
        assert_eq!(simplify(&p("abs(0 - 3)")).unwrap().to_string(), "3");
        // Rationalizing denominators.
        assert_eq!(
            simplify(&p("1 / sqrt(2)")).unwrap().to_string(),
            "sqrt(2) / 2"
        );
        assert_eq!(
            simplify(&p("1 / sqrt(x)")).unwrap().to_string(),
            "sqrt(x) / x"
        );
        assert_eq!(
            simplify(&p("1 / (1 + sqrt(2))")).unwrap().to_string(),
            "(1 - sqrt(2)) / -1"
        );
        // Product-to-sum and sum-to-product.
        assert_eq!(
            simplify(&p("sin(2 * x) * sin(3 * x)")).unwrap().to_string(),
            "(cos(-1 * x) - cos(5 * x)) / 2"
        );
        assert_eq!(
            simplify(&p("cos(2 * x) * cos(3 * x)")).unwrap().to_string(),
            "(cos(-1 * x) + cos(5 * x)) / 2"
        );
        assert_eq!(
            simplify(&p("sin(2 * x) * cos(3 * x)")).unwrap().to_string(),
            "(sin(5 * x) + sin(-1 * x)) / 2"
        );
        assert_eq!(
            simplify(&p("sin(x) + sin(y)")).unwrap().to_string(),
            "2 * (sin((x + y) / 2) * cos((x - y) / 2))"
        );
        assert_eq!(
            simplify(&p("cos(x) + cos(y)")).unwrap().to_string(),
            "2 * (cos((x + y) / 2) * cos((x - y) / 2))"
        );
        // General power combining.
        assert_eq!(
            simplify(&p("x ^ a * x ^ b")).unwrap().to_string(),
            "x ^ (a + b)"
        );
        // Partial fractions.
        assert_eq!(
            simplify(&p("1 / (x ^ 2 - 1)")).unwrap().to_string(),
            "1/2 / (x - 1) - 1/2 / (x + 1)"
        );
        // Symbolic complex arithmetic.
        assert_eq!(
            simplify(&p("complex(x, y) + complex(1, 2)"))
                .unwrap()
                .to_string(),
            "complex(x + 1, y + 2)"
        );
        assert_eq!(
            simplify(&p("complex(1, 2) * complex(x, y)"))
                .unwrap()
                .to_string(),
            "complex(x - 2 * y, y + 2 * x)"
        );
        assert_eq!(simplify(&p("complex(x, 0)")).unwrap().to_string(), "x");
        // Matrix identity.
        assert_eq!(
            simplify(&p("[[1, 0], [0, 1]] * [[1, 2], [3, 4]]"))
                .unwrap()
                .to_string(),
            "[[1, 2], [3, 4]]"
        );
    }

    #[test]
    fn simplify_inverse_cancellation() {
        assert_eq!(simplify(&p("sin(asin(x))")).unwrap().to_string(), "x");
        assert_eq!(simplify(&p("cos(acos(x))")).unwrap().to_string(), "x");
        assert_eq!(simplify(&p("tan(atan(x))")).unwrap().to_string(), "x");
        assert_eq!(simplify(&p("exp(ln(x))")).unwrap().to_string(), "x");
        assert_eq!(simplify(&p("ln(exp(x))")).unwrap().to_string(), "x");
        assert_eq!(simplify(&p("sinh(asinh(x))")).unwrap().to_string(), "x");
        assert_eq!(simplify(&p("cosh(acosh(x))")).unwrap().to_string(), "x");
        assert_eq!(simplify(&p("tanh(atanh(x))")).unwrap().to_string(), "x");
    }

    #[test]
    fn simplify_hyperbolic_identities() {
        assert_eq!(
            simplify(&p("cosh(x) ^ 2 - sinh(x) ^ 2"))
                .unwrap()
                .to_string(),
            "1"
        );
        assert_eq!(
            simplify(&p("sinh(x) ^ 2 - cosh(x) ^ 2"))
                .unwrap()
                .to_string(),
            "-1"
        );
        assert_eq!(
            simplify(&p("1 - tanh(x) ^ 2")).unwrap().to_string(),
            "1 / cosh(x) ^ 2"
        );
        assert_eq!(
            simplify(&p("tanh(x) ^ 2 - 1")).unwrap().to_string(),
            "-(1 / cosh(x) ^ 2)"
        );
    }

    #[test]
    fn simplify_abs_rules() {
        assert_eq!(simplify(&p("abs(-x)")).unwrap().to_string(), "abs(x)");
        assert_eq!(simplify(&p("abs(x ^ 2)")).unwrap().to_string(), "x ^ 2");
        assert_eq!(
            simplify(&p("abs(x * y)")).unwrap().to_string(),
            "abs(x) * abs(y)"
        );
        assert_eq!(
            simplify(&p("abs(x / y)")).unwrap().to_string(),
            "abs(x) / abs(y)"
        );
        assert_eq!(
            simplify(&p("abs(x ^ 3)")).unwrap().to_string(),
            "abs(x ^ 3)"
        );
    }

    #[test]
    fn simplify_perfect_squares() {
        assert_eq!(
            simplify(&p("x ^ 2 + 2 * x * y + y ^ 2"))
                .unwrap()
                .to_string(),
            "(x + y) ^ 2"
        );
        assert_eq!(
            simplify(&p("x ^ 2 - 2 * x * y + y ^ 2"))
                .unwrap()
                .to_string(),
            "(x - y) ^ 2"
        );
        assert_eq!(
            simplify(&p("x ^ 2 + 2 * x + 1")).unwrap().to_string(),
            "(x + 1) ^ 2"
        );
        assert_eq!(
            simplify(&p("4 * x ^ 2 + 4 * x * y + y ^ 2"))
                .unwrap()
                .to_string(),
            "(2 * x + y) ^ 2"
        );
        // Not a perfect square: unchanged apart from ordering.
        assert_eq!(
            simplify(&p("x ^ 2 + 2 * x * y + 2 * y ^ 2"))
                .unwrap()
                .to_string(),
            "x ^ 2 + 2 * x * y + 2 * y ^ 2"
        );
    }

    #[test]
    fn simplify_exp_log_and_power_laws() {
        assert_eq!(
            simplify(&p("exp(x) * exp(y)")).unwrap().to_string(),
            "exp(x + y)"
        );
        assert_eq!(
            simplify(&p("exp(x) / exp(y)")).unwrap().to_string(),
            "exp(x - y)"
        );
        assert_eq!(simplify(&p("exp(x) * exp(-x)")).unwrap().to_string(), "1");
        assert_eq!(
            simplify(&p("(x ^ a) ^ b")).unwrap().to_string(),
            "x ^ (a * b)"
        );
        assert_eq!(
            simplify(&p("(2 ^ x) ^ y")).unwrap().to_string(),
            "2 ^ (x * y)"
        );
        assert_eq!(simplify(&p("(x ^ 2) ^ 3")).unwrap().to_string(), "x ^ 6");
    }

    #[test]
    fn simplify_tan_normalization_and_integral() {
        assert_eq!(
            simplify(&p("tan(x)")).unwrap().to_string(),
            "sin(x) / cos(x)"
        );
        let i = integrate(&p("tan(x)"), "x").unwrap();
        assert!((eval_num(&i, "x", 1.0) - 1.0f64.sin().ln()).abs() < 1e-12);
    }

    #[test]
    fn simplify_complex_helpers() {
        assert_eq!(
            simplify(&p("abs(complex(x, y))")).unwrap().to_string(),
            "sqrt(x ^ 2 + y ^ 2)"
        );
        assert_eq!(
            simplify(&p("conj(complex(x, y))")).unwrap().to_string(),
            "complex(x, -y)"
        );
        assert_eq!(simplify(&p("re(complex(x, y))")).unwrap().to_string(), "x");
        assert_eq!(simplify(&p("im(complex(x, y))")).unwrap().to_string(), "y");
        assert_eq!(
            simplify(&p("conj(complex(1, 2))")).unwrap().to_string(),
            "complex(1, -2)"
        );
    }

    #[test]
    fn simplify_keeps_polynomial_sums_expanded() {
        // Like HP SIMP: plain polynomial sums are not factored.
        assert_eq!(simplify(&p("6 * x + 4")).unwrap().to_string(), "6 * x + 4");
        assert_eq!(
            differentiate(&p("3 * x ^ 2 + 4 * x"), "x")
                .unwrap()
                .to_string(),
            "6 * x + 4"
        );
        // Genuine quotients still cancel and factor.
        assert_eq!(
            simplify(&p("(x ^ 2 - 9) / (x ^ 2 + 5 * x + 6)"))
                .unwrap()
                .to_string(),
            "(x - 3) / (x + 2)"
        );
    }

    #[test]
    fn simplify_zero_over_anything_is_zero() {
        assert_eq!(simplify(&p("0 / 2")).unwrap().to_string(), "0");
        assert_eq!(simplify(&p("0 / (x - 1)")).unwrap().to_string(), "0");
    }

    #[test]
    fn factor_keeps_leading_coefficient() {
        assert_eq!(
            factor(&p("2 * x ^ 2 - 8")).unwrap().to_string(),
            "2 * (x - 2) * (x + 2)"
        );
        // Primitive linear polynomials stay as-is.
        assert_eq!(factor(&p("2 * x - 1")).unwrap().to_string(), "2 * x - 1");
    }

    #[test]
    fn factor_integer_content_canonical() {
        // Content 3 extracted; roots give primitive factors.
        assert_eq!(
            factor(&p("6 * x ^ 2 + 9 * x + 3")).unwrap().to_string(),
            "3 * (x + 1) * (2 * x + 1)"
        );
        assert_eq!(
            factor(&p("4 * x ^ 2 - 4")).unwrap().to_string(),
            "4 * (x - 1) * (x + 1)"
        );
        // Rational coefficients clear denominators first.
        assert_eq!(
            factor(&p("(1 / 2) * x ^ 2 - (1 / 2)")).unwrap().to_string(),
            "1/2 * (x - 1) * (x + 1)"
        );
    }

    #[test]
    fn factor_constants() {
        assert_eq!(factor(&p("5")).unwrap().to_string(), "5");
        assert_eq!(factor(&p("0")).unwrap().to_string(), "0");
        assert_eq!(factor(&p("-3")).unwrap().to_string(), "-3");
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
    fn simplify_cancels_common_factors() {
        let s = simplify(&p("(x ^ 2 - 9) / (x ^ 2 + 5 * x + 6)")).unwrap();
        assert_eq!(s.to_string(), "(x - 3) / (x + 2)");
        // Fully cancelling quotient reduces to a constant.
        let s = simplify(&p("(x - 1) / (x - 1)")).unwrap();
        assert_eq!(s.to_string(), "1");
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
        let roots = solve_symbolic(&p("a * x ^ 2 + b * x + c"), "x").unwrap();
        assert_eq!(roots.len(), 2);
        let mut b = HashMap::new();
        b.insert("a".to_string(), 1.0);
        b.insert("b".to_string(), 0.0);
        b.insert("c".to_string(), -4.0);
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
        assert!(matches!(&roots[1], Value::Rational(r) if r.to_string() == "2"));
        let roots = solve(&p("sin(x)"), "x").unwrap();
        assert!(roots.iter().any(|r| value_to_f64(r).abs() < 1e-9));
    }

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
}
