//! Polynomial arithmetic over exact rationals, plus `expand` and `factor`.

use super::common::{
    bin, call, is_number, neg, num, rat, rational_is_one, rational_is_zero, rational_parts, vexpr,
};
use super::simplify::simplify;
use crate::error::CalcError;
use crate::expr::{BinOp, Expr};
use crate::number::Rational;

/// Single-variable polynomial with exact rational coefficients,
/// ascending powers: `coeffs[i]` multiplies `var^i`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Poly {
    pub var: String,
    pub coeffs: Vec<Rational>,
}

impl Poly {
    pub(crate) fn degree(&self) -> usize {
        let mut d = self.coeffs.len().saturating_sub(1);
        while d > 0 && rational_is_zero(&self.coeffs[d]) {
            d -= 1;
        }
        d
    }

    pub(crate) fn trim(&mut self) {
        while self.coeffs.len() > 1 && rational_is_zero(self.coeffs.last().unwrap()) {
            self.coeffs.pop();
        }
        if self.coeffs.is_empty() {
            self.coeffs.push(Rational::from_i64(0, 1).unwrap());
        }
    }

    pub(crate) fn eval_at(&self, x: &Rational) -> Rational {
        // Horner.
        let mut acc = Rational::from_i64(0, 1).unwrap();
        for c in self.coeffs.iter().rev() {
            acc = acc.mul(x).unwrap().add(c).unwrap();
        }
        acc
    }

    /// Resolve the common variable for combining two polys. An
    /// empty var denotes a constant, which adopts the other side's
    /// variable; two different non-empty vars are an error.
    fn common_var(&self, other: &Poly) -> Result<String, CalcError> {
        if !self.var.is_empty() && !other.var.is_empty() && self.var != other.var {
            return Err(CalcError::DomainError(format!(
                "polynomial variable mismatch: {} vs {}",
                self.var, other.var
            )));
        }
        Ok(if self.var.is_empty() {
            other.var.clone()
        } else {
            self.var.clone()
        })
    }

    pub(crate) fn mul(&self, other: &Poly) -> Result<Poly, CalcError> {
        let var = self.common_var(other)?;
        let mut coeffs =
            vec![Rational::from_i64(0, 1).unwrap(); self.coeffs.len() + other.coeffs.len() - 1];
        for (i, a) in self.coeffs.iter().enumerate() {
            for (j, b) in other.coeffs.iter().enumerate() {
                coeffs[i + j] = coeffs[i + j].add(&a.mul(b)?)?;
            }
        }
        let mut p = Poly { var, coeffs };
        p.trim();
        Ok(p)
    }

    pub(crate) fn add(&self, other: &Poly) -> Result<Poly, CalcError> {
        let var = self.common_var(other)?;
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
            coeffs.push(a.add(&b)?);
        }
        let mut p = Poly { var, coeffs };
        p.trim();
        Ok(p)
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
                    Ok(Some(a.add(&b)?))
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
                    Ok(Some(a.mul(&b)?))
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
                        result = result.mul(&base)?;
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
pub(crate) fn linear_argument(arg: &Expr, var: &str) -> Option<(Rational, Expr)> {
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
pub(crate) fn substitute_var(expr: &Expr, var: &str, replacement: &Expr) -> Expr {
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

pub(crate) fn find_rational_roots(p: &Poly) -> (Vec<Rational>, Poly) {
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
            return Ok(poly_to_expr(&pa.mul(&pb)?));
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
pub(crate) fn poly_divmod(n: &Poly, d: &Poly) -> Result<(Poly, Poly), CalcError> {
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
fn num_rational(n: i64) -> Rational {
    Rational::from_i64(n, 1).unwrap()
}

pub(crate) fn poly_div_simplify(
    numerator: &Expr,
    denominator: &Expr,
) -> Result<Option<Expr>, CalcError> {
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

#[cfg(test)]
mod tests {
    use super::super::common::test_support::p;
    use super::*;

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
    fn poly_mul_add_mismatched_and_empty_vars_do_not_panic() {
        let x = Poly {
            var: "x".to_string(),
            coeffs: vec![
                Rational::from_i64(1, 1).unwrap(),
                Rational::from_i64(1, 1).unwrap(),
            ],
        };
        let y = Poly {
            var: "y".to_string(),
            coeffs: vec![Rational::from_i64(1, 1).unwrap()],
        };
        assert!(x.mul(&y).is_err());
        assert!(x.add(&y).is_err());
        let constant = Poly {
            var: String::new(),
            coeffs: vec![Rational::from_i64(2, 1).unwrap()],
        };
        let product = constant.mul(&x).unwrap();
        assert_eq!(product.var, "x");
        assert_eq!(product.coeffs.len(), 2);
        let sum = constant.add(&x).unwrap();
        assert_eq!(sum.var, "x");
        assert_eq!(sum.coeffs[0].to_string(), "3");
    }
}
