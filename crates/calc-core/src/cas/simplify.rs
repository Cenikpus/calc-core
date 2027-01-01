//! Symbolic simplification (`simplify` and its helpers).

use super::common::{
    bin, call, const_value, is_number, is_one, is_zero, neg, num, rat, rational_is_one,
    rational_is_zero, rational_parts, vexpr, MAX_CAS_DEPTH,
};
use super::poly::{
    expand, find_rational_roots, poly_div_simplify, poly_divmod, poly_from_expr, poly_to_expr, Poly,
};
use crate::error::CalcError;
use crate::expr::{BinOp, Constant, Expr};
use crate::number::Rational;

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
pub(crate) fn split_term(e: &Expr) -> (Rational, Option<Expr>) {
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
                && matches!(rhs.as_ref(), Expr::Number(r) if r.as_i64() == Some(2))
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
pub(crate) fn sqrt_rational(n: &Rational) -> Option<(Rational, Rational)> {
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
        common = common.mul(d)?;
    }
    let mut total = Poly {
        var: common.var.clone(),
        coeffs: vec![Rational::from_i64(0, 1).unwrap()],
    };
    for (num, den) in &parts {
        // factor = common / den (exact, since common is a product
        // of all denominators).
        let factor = poly_div_exact(&common, den)?;
        total = total.add(&num.mul(&factor)?)?;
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
    let minus_one = |e: &Expr| is_number(e).is_some_and(|r| r.as_i64() == Some(-1));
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
pub(crate) fn partial_fractions(
    numerator: &Expr,
    denominator: &Expr,
) -> Result<Option<Expr>, CalcError> {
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
        } if const_value(rhs).is_some_and(|r| r.as_i64() == Some(2)) => Some((**lhs).clone()),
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
            if const_value(e).is_some_and(|r| r.as_i64() == Some(2)) {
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
                            && matches!(r, Expr::Number(ref n) if n.as_i64() == Some(2))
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

#[cfg(test)]
mod tests {
    use super::super::common::test_support::{deep_add_chain, eval_num, p};
    use super::super::diff::differentiate;
    use super::super::integrate::integrate;
    use super::*;

    #[test]
    fn long_flat_chain_simplify() {
        // simplify flattens Add chains via split_add, so it folds
        // the constants without deep recursion.
        assert_eq!(simplify(&deep_add_chain()).unwrap().to_string(), "1000");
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
    fn simplify_cancels_common_factors() {
        let s = simplify(&p("(x ^ 2 - 9) / (x ^ 2 + 5 * x + 6)")).unwrap();
        assert_eq!(s.to_string(), "(x - 3) / (x + 2)");
        // Fully cancelling quotient reduces to a constant.
        let s = simplify(&p("(x - 1) / (x - 1)")).unwrap();
        assert_eq!(s.to_string(), "1");
    }
}
