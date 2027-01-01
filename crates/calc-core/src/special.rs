//! Special functions: error functions, Fresnel integrals, the
//! exponential integral, sine/cosine integrals, the Gamma function
//! and the digamma function.
//!
//! `*_f64` variants use the `f64` series/asymptotic expansions for
//! graphing and fast evaluation; `*_real` variants repeat the same
//! expansions in `Real` precision for the main evaluator.

use crate::error::CalcError;
use crate::number::{Precision, Rational, Real};

const PI_DECIMAL: &str =
    "3.1415926535897932384626433832795028841971693993751058209749445923078164062862089986280348253421170679821480865132823066470938446095505822317253594081284811174502841027019385211055596446229489549303819644288109756659334461";
const EULER_GAMMA_DECIMAL: &str = "0.57721566490153286060651209008240243104215933593992";

fn pi_real(prec: Precision) -> Result<Real, CalcError> {
    Ok(Rational::from_decimal_str(PI_DECIMAL)?.to_real(prec))
}

fn euler_gamma_real(prec: Precision) -> Result<Real, CalcError> {
    Ok(Rational::from_decimal_str(EULER_GAMMA_DECIMAL)?.to_real(prec))
}

fn int_real(n: i64, prec: Precision) -> Real {
    Real::from_integer(n, prec)
}

fn precision_digits(prec: Precision) -> u32 {
    match prec {
        Precision::Double => 17,
        Precision::Digits(d) => d,
    }
}

/// Termination threshold for `*_real` series: well below the
/// requested precision instead of a fixed 1e-28 cap, which would
/// limit every series to ~28 digits regardless of `Precision`.
fn series_eps(prec: Precision) -> f64 {
    match prec {
        Precision::Double => 1e-17,
        Precision::Digits(d) => 10f64.powi(-((d + 10).min(300) as i32)),
    }
}

/// Shift target for Stirling / digamma asymptotics: large enough
/// that the optimal-truncation error `exp(-2*pi*z)` is below the
/// requested precision.
fn asymptotic_shift(prec: Precision) -> i64 {
    let digits = precision_digits(prec) as i64;
    ((digits + 15) * 3665 / 10000 + 5).max(25)
}

/// Bernoulli numbers `B_0..=n` as exact rationals (Akiyama–Tanigawa).
fn bernoulli_numbers(n: usize) -> Vec<Rational> {
    let mut a: Vec<Rational> = vec![Rational::from_i64(0, 1).unwrap(); n + 1];
    let mut result: Vec<Rational> = Vec::with_capacity(n + 1);
    for m in 0..=n {
        a[m] = Rational::from_i64(1, (m + 1) as i64).unwrap();
        for j in (1..=m).rev() {
            let diff = a[j - 1].sub(&a[j]).unwrap();
            a[j - 1] = diff.mul(&Rational::from_i64(j as i64, 1).unwrap()).unwrap();
        }
        result.push(a[0].clone());
    }
    result
}

// ---------- erf / erfi (f64) ----------

pub fn erf_f64(x: f64) -> f64 {
    if x.abs() <= 3.5 {
        let mut sum = x;
        let mut term = x;
        for n in 1..200 {
            term *= -x * x * ((2 * n) as f64 - 1.0) / ((n as f64) * ((2 * n) as f64 + 1.0));
            sum += term;
            if term.abs() < 1e-17 * sum.abs().max(1.0) {
                break;
            }
        }
        2.0 / std::f64::consts::PI.sqrt() * sum
    } else {
        // erfc(x) ~ e^{-x^2} / (x sqrt(pi)) * S, optimal truncation.
        let ax = x.abs();
        let mut s = 1.0;
        let mut term = 1.0;
        for n in 1..100 {
            let next = term * (-((2 * n) as f64 - 1.0) / (2.0 * ax * ax));
            if next.abs() > term.abs() {
                break;
            }
            term = next;
            s += term;
            if term.abs() < 1e-17 {
                break;
            }
        }
        let erfc = (-ax * ax).exp() / (ax * std::f64::consts::PI.sqrt()) * s;
        x.signum() * (1.0 - erfc)
    }
}

pub fn erfi_f64(x: f64) -> f64 {
    if x.abs() <= 3.5 {
        let mut sum = x;
        let mut term = x;
        for n in 1..200 {
            term *= x * x * ((2 * n) as f64 - 1.0) / ((n as f64) * ((2 * n) as f64 + 1.0));
            sum += term;
            if term.abs() < 1e-17 * sum.abs().max(1.0) {
                break;
            }
        }
        2.0 / std::f64::consts::PI.sqrt() * sum
    } else {
        let ax = x.abs();
        let mut s = 1.0;
        let mut term = 1.0;
        for n in 1..100 {
            let next = term * (((2 * n) as f64 - 1.0) / (2.0 * ax * ax));
            if next.abs() > term.abs() {
                break;
            }
            term = next;
            s += term;
            if term.abs() < 1e-17 {
                break;
            }
        }
        x.signum() * (ax * ax).exp() / (ax * std::f64::consts::PI.sqrt()) * s
    }
}

// ---------- erf / erfi (Real) ----------

pub fn erf_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    let ax = x.abs();
    let two_over_sqrt_pi = Real::from_integer(2, prec).div(&pi_real(prec)?.sqrt(prec)?, prec)?;
    if ax.to_f64_lossy() <= 3.5 {
        let mut sum = x.clone();
        let mut term = x.clone();
        let x2 = x.mul(x, prec)?;
        for n in 1..400 {
            term = term
                .mul(&x2.neg(prec)?, prec)?
                .mul(&int_real(2 * n - 1, prec), prec)?
                .div(
                    &int_real(n, prec).mul(&int_real(2 * n + 1, prec), prec)?,
                    prec,
                )?;
            sum = sum.add(&term, prec)?;
            if term.to_f64_lossy().abs() < series_eps(prec) {
                break;
            }
        }
        two_over_sqrt_pi.mul(&sum, prec)
    } else {
        let mut s = int_real(1, prec);
        let mut term = int_real(1, prec);
        let denom = Real::from_integer(2, prec).mul(&ax.mul(&ax, prec)?, prec)?;
        for n in 1..200 {
            let next = term
                .mul(&int_real(-(2 * n - 1), prec), prec)?
                .div(&denom, prec)?;
            if next.to_f64_lossy().abs() > term.to_f64_lossy().abs() {
                break;
            }
            term = next;
            s = s.add(&term, prec)?;
            if term.to_f64_lossy().abs() < series_eps(prec) {
                break;
            }
        }
        let erfc = ax
            .mul(&ax, prec)?
            .neg(prec)?
            .exp(prec)?
            .div(&ax.mul(&pi_real(prec)?.sqrt(prec)?, prec)?, prec)?
            .mul(&s, prec)?;
        let one_minus = int_real(1, prec).sub(&erfc, prec)?;
        if x.to_f64_lossy() < 0.0 {
            one_minus.neg(prec)
        } else {
            Ok(one_minus)
        }
    }
}

pub fn erfi_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    let two_over_sqrt_pi = Real::from_integer(2, prec).div(&pi_real(prec)?.sqrt(prec)?, prec)?;
    if x.abs().to_f64_lossy() <= 3.5 {
        let mut sum = x.clone();
        let mut term = x.clone();
        let x2 = x.mul(x, prec)?;
        for n in 1..400 {
            term = term
                .mul(&x2, prec)?
                .mul(&int_real(2 * n - 1, prec), prec)?
                .div(
                    &int_real(n, prec).mul(&int_real(2 * n + 1, prec), prec)?,
                    prec,
                )?;
            sum = sum.add(&term, prec)?;
            if term.to_f64_lossy().abs() < series_eps(prec) {
                break;
            }
        }

        two_over_sqrt_pi.mul(&sum, prec)
    } else {
        let ax = x.abs();
        let mut s = int_real(1, prec);
        let mut term = int_real(1, prec);
        let denom = Real::from_integer(2, prec).mul(&ax.mul(&ax, prec)?, prec)?;
        for n in 1..200 {
            let next = term
                .mul(&int_real(2 * n - 1, prec), prec)?
                .div(&denom, prec)?;
            if next.to_f64_lossy().abs() > term.to_f64_lossy().abs() {
                break;
            }
            term = next;
            s = s.add(&term, prec)?;
            if term.to_f64_lossy().abs() < series_eps(prec) {
                break;
            }
        }
        let value = ax
            .mul(&ax, prec)?
            .exp(prec)?
            .div(&ax.mul(&pi_real(prec)?.sqrt(prec)?, prec)?, prec)?
            .mul(&s, prec)?;
        if x.to_f64_lossy() < 0.0 {
            value.neg(prec)
        } else {
            Ok(value)
        }
    }
}

// ---------- Fresnel integrals ----------
// C(x) = int_0^x cos(pi t^2 / 2) dt, S(x) = int_0^x sin(pi t^2 / 2) dt.

/// Asymptotic expansion for `x > 0`: with `z = pi x^2 / 2`,
/// `C(x) = 1/2 - Re(I)/sqrt(2 pi)` and `S(x) = 1/2 - Im(I)/sqrt(2 pi)`
/// where `I = int_z^inf e^{iu} u^{-1/2} du` expands as
/// `e^{iz} sum_n c_n z^{-n-1/2}`, `c_0 = i`, `c_{n+1} = -i (2n+1)/2 c_n`.
/// Terms eventually grow (divergent series), so stop at optimal
/// truncation (first increase in term magnitude).
fn fresnel_asymptotic_f64(ax: f64) -> (f64, f64) {
    let z = std::f64::consts::PI * ax * ax / 2.0;
    let (sin_z, cos_z) = z.sin_cos();
    let mut cre = 0.0f64;
    let mut cim = 1.0f64;
    let mut pow_z = 1.0 / z.sqrt();
    let mut re = 0.0f64;
    let mut im = 0.0f64;
    let mut prev_mag: Option<f64> = None;
    for n in 0..100 {
        let mag = cre.abs().max(cim.abs()) * pow_z;
        if let Some(prev) = prev_mag {
            if mag > prev {
                break;
            }
        }
        re += (cre * cos_z - cim * sin_z) * pow_z;
        im += (cre * sin_z + cim * cos_z) * pow_z;
        if mag < 1e-17 {
            break;
        }
        prev_mag = Some(mag);
        let factor = (2 * n + 1) as f64 / 2.0;
        let next_cre = cim * factor;
        let next_cim = -cre * factor;
        cre = next_cre;
        cim = next_cim;
        pow_z /= z;
    }
    let scale = 1.0 / (2.0 * std::f64::consts::PI).sqrt();
    (0.5 - scale * re, 0.5 - scale * im)
}

pub fn fresnelc_f64(x: f64) -> f64 {
    if x.abs() >= 3.0 {
        return x.signum() * fresnel_asymptotic_f64(x.abs()).0;
    }
    let mut sum = x;
    let mut term = x;
    let factor = -(std::f64::consts::PI / 2.0).powi(2) * x.powi(4);
    for n in 1..300 {
        term *= factor * ((4 * n) as f64 - 3.0)
            / (((2 * n) as f64) * ((2 * n) as f64 - 1.0) * ((4 * n) as f64 + 1.0));
        sum += term;
        if term.abs() < 1e-17 * sum.abs().max(1.0) {
            break;
        }
    }
    sum
}

pub fn fresnels_f64(x: f64) -> f64 {
    if x.abs() >= 3.0 {
        return x.signum() * fresnel_asymptotic_f64(x.abs()).1;
    }
    let mut term = std::f64::consts::PI / 2.0 * x.powi(3) / 3.0;
    let mut sum = term;
    let factor = -(std::f64::consts::PI / 2.0).powi(2) * x.powi(4);
    for n in 1..300 {
        term *= factor * ((4 * n) as f64 - 1.0)
            / (((2 * n) as f64) * ((2 * n) as f64 + 1.0) * ((4 * n) as f64 + 3.0));
        sum += term;
        if term.abs() < 1e-17 * sum.abs().max(1.0) {
            break;
        }
    }
    sum
}

fn fresnel_asymptotic_real(ax: &Real, prec: Precision) -> Result<(Real, Real), CalcError> {
    let z = pi_real(prec)?
        .mul(&ax.mul(ax, prec)?, prec)?
        .div(&int_real(2, prec), prec)?;
    let cos_z = z.cos(prec)?;
    let sin_z = z.sin(prec)?;
    let mut cre = int_real(0, prec);
    let mut cim = int_real(1, prec);
    let mut pow_z = int_real(1, prec).div(&z.sqrt(prec)?, prec)?;
    let mut re = int_real(0, prec);
    let mut im = int_real(0, prec);
    let mut prev_mag: Option<f64> = None;
    for n in 0..100 {
        let mag = cre.to_f64_lossy().abs().max(cim.to_f64_lossy().abs()) * pow_z.to_f64_lossy();
        if let Some(prev) = prev_mag {
            if mag > prev {
                break;
            }
        }
        let term_re = cre.mul(&cos_z, prec)?.sub(&cim.mul(&sin_z, prec)?, prec)?;
        let term_im = cre.mul(&sin_z, prec)?.add(&cim.mul(&cos_z, prec)?, prec)?;
        re = re.add(&term_re.mul(&pow_z, prec)?, prec)?;
        im = im.add(&term_im.mul(&pow_z, prec)?, prec)?;
        if mag < series_eps(prec) {
            break;
        }
        prev_mag = Some(mag);
        let factor = int_real(2 * n + 1, prec).div(&int_real(2, prec), prec)?;
        let next_cre = cim.mul(&factor, prec)?;
        let next_cim = cre.neg(prec)?.mul(&factor, prec)?;
        cre = next_cre;
        cim = next_cim;
        pow_z = pow_z.div(&z, prec)?;
    }
    let scale = int_real(1, prec).div(
        &pi_real(prec)?.mul(&int_real(2, prec), prec)?.sqrt(prec)?,
        prec,
    )?;
    let half = int_real(1, prec).div(&int_real(2, prec), prec)?;
    Ok((
        half.sub(&scale.mul(&re, prec)?, prec)?,
        half.sub(&scale.mul(&im, prec)?, prec)?,
    ))
}

pub fn fresnelc_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    if x.to_f64_lossy().abs() >= 3.0 {
        let (c, _) = fresnel_asymptotic_real(&x.abs(), prec)?;
        return if x.to_f64_lossy() < 0.0 {
            c.neg(prec)
        } else {
            Ok(c)
        };
    }
    let half_pi = pi_real(prec)?.div(&int_real(2, prec), prec)?;
    let factor = half_pi
        .mul(&half_pi, prec)?
        .neg(prec)?
        .mul(&x.pow(&int_real(4, prec), prec)?, prec)?;
    let mut sum = x.clone();
    let mut term = x.clone();
    for n in 1..400 {
        term = term
            .mul(&factor, prec)?
            .mul(&int_real(4 * n - 3, prec), prec)?
            .div(
                &int_real(2 * n, prec)
                    .mul(&int_real(2 * n - 1, prec), prec)?
                    .mul(&int_real(4 * n + 1, prec), prec)?,
                prec,
            )?;
        sum = sum.add(&term, prec)?;
        if term.to_f64_lossy().abs() < series_eps(prec) {
            break;
        }
    }
    Ok(sum)
}

pub fn fresnels_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    if x.to_f64_lossy().abs() >= 3.0 {
        let (_, s) = fresnel_asymptotic_real(&x.abs(), prec)?;
        return if x.to_f64_lossy() < 0.0 {
            s.neg(prec)
        } else {
            Ok(s)
        };
    }
    let half_pi = pi_real(prec)?.div(&int_real(2, prec), prec)?;
    let mut term = half_pi
        .mul(&x.pow(&int_real(3, prec), prec)?, prec)?
        .div(&int_real(3, prec), prec)?;
    let mut sum = term.clone();
    let factor = half_pi
        .mul(&half_pi, prec)?
        .neg(prec)?
        .mul(&x.pow(&int_real(4, prec), prec)?, prec)?;
    for n in 1..400 {
        term = term
            .mul(&factor, prec)?
            .mul(&int_real(4 * n - 1, prec), prec)?
            .div(
                &int_real(2 * n, prec)
                    .mul(&int_real(2 * n + 1, prec), prec)?
                    .mul(&int_real(4 * n + 3, prec), prec)?,
                prec,
            )?;
        sum = sum.add(&term, prec)?;
        if term.to_f64_lossy().abs() < series_eps(prec) {
            break;
        }
    }
    Ok(sum)
}

// ---------- Ei ----------

pub fn ei_f64(x: f64) -> f64 {
    if x.abs() <= 8.0 {
        let mut sum = std::f64::consts::EULER_GAMMA + x.abs().ln();
        let mut term = x;
        sum += term;
        for k in 2..200 {
            term *= x / (k as f64);
            sum += term / (k as f64);
            if term.abs() < 1e-17 {
                break;
            }
        }
        sum
    } else if x > 0.0 {
        let mut s = 1.0;
        let mut term = 1.0;
        for n in 1..100 {
            let next = term * (n as f64) / x;
            if next.abs() > term.abs() {
                break;
            }
            term = next;
            s += term;
        }
        x.exp() / x * s
    } else {
        let y = -x;
        let mut s = 1.0;
        let mut term = 1.0;
        for n in 1..100 {
            let next = term * (-(n as f64) / y);
            if next.abs() > term.abs() {
                break;
            }
            term = next;
            s += term;
        }
        -((-y).exp() / y * s)
    }
}

pub fn ei_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    if x.abs().to_f64_lossy() <= 8.0 {
        let mut sum = euler_gamma_real(prec)?.add(&x.abs().ln(prec)?, prec)?;
        let mut term = x.clone();
        sum = sum.add(&term, prec)?;
        for k in 2..400 {
            term = term.mul(x, prec)?.div(&int_real(k, prec), prec)?;
            sum = sum.add(&term.div(&int_real(k, prec), prec)?, prec)?;
            if term.to_f64_lossy().abs() < series_eps(prec) {
                break;
            }
        }
        Ok(sum)
    } else if x.to_f64_lossy() > 0.0 {
        let mut s = int_real(1, prec);
        let mut term = int_real(1, prec);
        for n in 1..200 {
            let next = term.mul(&int_real(n, prec), prec)?.div(x, prec)?;
            if next.to_f64_lossy().abs() > term.to_f64_lossy().abs() {
                break;
            }
            term = next;
            s = s.add(&term, prec)?;
        }
        x.exp(prec)?.div(x, prec)?.mul(&s, prec)
    } else {
        let y = x.neg(prec)?;
        let mut s = int_real(1, prec);
        let mut term = int_real(1, prec);
        for n in 1..200 {
            let next = term.mul(&int_real(-n, prec), prec)?.div(&y, prec)?;
            if next.to_f64_lossy().abs() > term.to_f64_lossy().abs() {
                break;
            }
            term = next;
            s = s.add(&term, prec)?;
        }
        y.neg(prec)?
            .exp(prec)?
            .div(&y, prec)?
            .mul(&s, prec)?
            .neg(prec)
    }
}

// ---------- Si / Ci ----------

/// Asymptotic expansion for `x > 0`: `Si(x) = pi/2 - Im(I)`,
/// `Ci(x) = -Re(I)` where `I = int_x^inf e^{it} t^{-1} dt` expands as
/// `e^{ix} sum_n c_n x^{-1-n}`, `c_0 = i`, `c_{n+1} = -i (n+1) c_n`.
/// Optimal truncation as in the Fresnel case.
fn si_ci_asymptotic_f64(ax: f64) -> (f64, f64) {
    let (sin_x, cos_x) = ax.sin_cos();
    let mut cre = 0.0f64;
    let mut cim = 1.0f64;
    let mut pow_x = 1.0 / ax;
    let mut re = 0.0f64;
    let mut im = 0.0f64;
    let mut prev_mag: Option<f64> = None;
    for n in 0..100 {
        let mag = cre.abs().max(cim.abs()) * pow_x;
        if let Some(prev) = prev_mag {
            if mag > prev {
                break;
            }
        }
        re += (cre * cos_x - cim * sin_x) * pow_x;
        im += (cre * sin_x + cim * cos_x) * pow_x;
        if mag < 1e-17 {
            break;
        }
        prev_mag = Some(mag);
        let factor = (n + 1) as f64;
        let next_cre = cim * factor;
        let next_cim = -cre * factor;
        cre = next_cre;
        cim = next_cim;
        pow_x /= ax;
    }
    (std::f64::consts::PI / 2.0 - im, -re)
}

pub fn si_f64(x: f64) -> f64 {
    if x == 0.0 {
        return 0.0;
    }
    if x.abs() >= 10.0 {
        return x.signum() * si_ci_asymptotic_f64(x.abs()).0;
    }
    let mut sum = x;
    let mut term = x;
    for n in 1..300 {
        term *=
            -x * x * ((2 * n) as f64 - 1.0) / (((2 * n) as f64) * ((2 * n) as f64 + 1.0).powi(2));
        sum += term;
        if term.abs() < 1e-17 * sum.abs().max(1.0) {
            break;
        }
    }
    sum
}

pub fn ci_f64(x: f64) -> Result<f64, CalcError> {
    if x <= 0.0 {
        return Err(CalcError::DomainError(
            "Ci of non-positive value".to_string(),
        ));
    }
    if x >= 10.0 {
        return Ok(si_ci_asymptotic_f64(x).1);
    }
    let mut sum = std::f64::consts::EULER_GAMMA + x.ln();
    let mut term = -x * x / 4.0;
    sum += term;
    for n in 2..300 {
        term *=
            -x * x * (n as f64 - 1.0) / ((n as f64) * ((2 * n) as f64) * ((2 * n) as f64 - 1.0));
        sum += term;
        if term.abs() < 1e-17 {
            break;
        }
    }
    Ok(sum)
}

fn si_ci_asymptotic_real(ax: &Real, prec: Precision) -> Result<(Real, Real), CalcError> {
    let cos_x = ax.cos(prec)?;
    let sin_x = ax.sin(prec)?;
    let mut cre = int_real(0, prec);
    let mut cim = int_real(1, prec);
    let mut pow_x = int_real(1, prec).div(ax, prec)?;
    let mut re = int_real(0, prec);
    let mut im = int_real(0, prec);
    let mut prev_mag: Option<f64> = None;
    for n in 0..100 {
        let mag = cre.to_f64_lossy().abs().max(cim.to_f64_lossy().abs()) * pow_x.to_f64_lossy();
        if let Some(prev) = prev_mag {
            if mag > prev {
                break;
            }
        }
        let term_re = cre.mul(&cos_x, prec)?.sub(&cim.mul(&sin_x, prec)?, prec)?;
        let term_im = cre.mul(&sin_x, prec)?.add(&cim.mul(&cos_x, prec)?, prec)?;
        re = re.add(&term_re.mul(&pow_x, prec)?, prec)?;
        im = im.add(&term_im.mul(&pow_x, prec)?, prec)?;
        if mag < series_eps(prec) {
            break;
        }
        prev_mag = Some(mag);
        let factor = int_real(n + 1, prec);
        let next_cre = cim.mul(&factor, prec)?;
        let next_cim = cre.neg(prec)?.mul(&factor, prec)?;
        cre = next_cre;
        cim = next_cim;
        pow_x = pow_x.div(ax, prec)?;
    }
    Ok((
        pi_real(prec)?
            .div(&int_real(2, prec), prec)?
            .sub(&im, prec)?,
        re.neg(prec)?,
    ))
}

pub fn si_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    if x.to_f64_lossy().abs() >= 10.0 {
        let (si, _) = si_ci_asymptotic_real(&x.abs(), prec)?;
        return if x.to_f64_lossy() < 0.0 {
            si.neg(prec)
        } else {
            Ok(si)
        };
    }
    let mut sum = x.clone();
    let mut term = x.clone();
    let x2 = x.mul(x, prec)?;
    for n in 1..400 {
        term = term
            .mul(&x2.neg(prec)?, prec)?
            .mul(&int_real(2 * n - 1, prec), prec)?
            .div(
                &int_real(2 * n, prec).mul(
                    &int_real(2 * n + 1, prec).pow(&int_real(2, prec), prec)?,
                    prec,
                )?,
                prec,
            )?;
        sum = sum.add(&term, prec)?;
        if term.to_f64_lossy().abs() < series_eps(prec) {
            break;
        }
    }
    Ok(sum)
}

pub fn ci_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    if x.to_f64_lossy() <= 0.0 {
        return Err(CalcError::DomainError(
            "Ci of non-positive value".to_string(),
        ));
    }
    if x.to_f64_lossy() >= 10.0 {
        return Ok(si_ci_asymptotic_real(x, prec)?.1);
    }
    let mut sum = euler_gamma_real(prec)?.add(&x.ln(prec)?, prec)?;
    let mut term = x.mul(x, prec)?.neg(prec)?.div(&int_real(4, prec), prec)?;
    sum = sum.add(&term, prec)?;
    let x2 = x.mul(x, prec)?;
    for n in 2..400 {
        term = term
            .mul(&x2.neg(prec)?, prec)?
            .mul(&int_real(n - 1, prec), prec)?
            .div(
                &int_real(n, prec)
                    .mul(&int_real(2 * n, prec), prec)?
                    .mul(&int_real(2 * n - 1, prec), prec)?,
                prec,
            )?;
        sum = sum.add(&term, prec)?;
        if term.to_f64_lossy().abs() < series_eps(prec) {
            break;
        }
    }
    Ok(sum)
}

// ---------- Lambert W (principal branch) ----------
// W(x) satisfies W * exp(W) = x, for x >= -1/e.

pub fn lambertw_f64(x: f64) -> Result<f64, CalcError> {
    if x < -1.0 / std::f64::consts::E - 1e-12 {
        return Err(CalcError::DomainError(
            "lambertw argument below -1/e".to_string(),
        ));
    }
    if x == 0.0 {
        return Ok(0.0);
    }
    let mut w = if x > 1.0 {
        x.ln() - x.ln().ln()
    } else if x < 0.0 {
        // Branch-point expansion: W(x) ~ -1 + sqrt(2(e*x + 1)).
        -1.0 + (2.0 * (std::f64::consts::E * x + 1.0)).sqrt()
    } else {
        x
    };
    if w == -1.0 {
        // Exactly at the branch point: Newton would divide 0/0
        // (f = fp = 0 at w = -1), so return the known root.
        return Ok(-1.0);
    }
    for _ in 0..50 {
        let ew = w.exp();
        let f = w * ew - x;
        let fp = ew * (w + 1.0);
        let fpp = ew * (w + 2.0);
        let delta = 2.0 * f * fp / (2.0 * fp * fp - f * fpp);
        w -= delta;
        if delta.abs() < 1e-16 * w.abs().max(1.0) {
            break;
        }
    }
    Ok(w)
}

pub fn lambertw_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    let xf = x.to_f64_lossy();
    if xf < -1.0 / std::f64::consts::E - 1e-12 {
        return Err(CalcError::DomainError(
            "lambertw argument below -1/e".to_string(),
        ));
    }
    if xf == 0.0 {
        return Ok(int_real(0, prec));
    }
    let mut w = if xf > 1.0 {
        x.ln(prec)?.sub(&x.ln(prec)?.ln(prec)?, prec)?
    } else if xf < 0.0 {
        // Branch-point expansion: W(x) ~ -1 + sqrt(2(e*x + 1)).
        let e = Real::from_f64(std::f64::consts::E, prec)?;
        let inside = e.mul(x, prec)?.add(&int_real(1, prec), prec)?;
        int_real(-1, prec).add(&inside.mul(&int_real(2, prec), prec)?.sqrt(prec)?, prec)?
    } else {
        x.clone()
    };
    for _ in 0..50 {
        let ew = w.exp(prec)?;
        let f = w.mul(&ew, prec)?.sub(x, prec)?;
        let fp = ew.mul(&w.add(&int_real(1, prec), prec)?, prec)?;
        let fpp = ew.mul(&w.add(&int_real(2, prec), prec)?, prec)?;
        let denom = fp
            .mul(&fp, prec)?
            .mul(&int_real(2, prec), prec)?
            .sub(&f.mul(&fpp, prec)?, prec)?;
        let delta = f
            .mul(&fp, prec)?
            .mul(&int_real(2, prec), prec)?
            .div(&denom, prec)?;
        w = w.sub(&delta, prec)?;
        if delta.to_f64_lossy().abs() < series_eps(prec) {
            break;
        }
    }
    Ok(w)
}

// ---------- Incomplete gamma / beta and inverse normal ----------

/// Log-gamma via the same Lanczos approximation as `gamma_f64`.
pub fn lgamma_f64(x: f64) -> Result<f64, CalcError> {
    if x == x.trunc() && x <= 0.0 {
        return Err(CalcError::DomainError(
            "lgamma of non-positive integer".to_string(),
        ));
    }
    if x < 0.5 {
        // Reflection: Gamma(x) Gamma(1 - x) = pi / sin(pi x).
        return Ok(std::f64::consts::PI.ln()
            - (std::f64::consts::PI * x).sin().ln()
            - lgamma_f64(1.0 - x)?);
    }
    let z = x - 1.0;
    let mut a = LANCZOS[0];
    for (k, c) in LANCZOS.iter().enumerate().skip(1) {
        a += c / (z + k as f64);
    }
    let t = z + 7.5;
    Ok((2.0 * std::f64::consts::PI).sqrt().ln() + (z + 0.5) * t.ln() - t + a.ln())
}

/// Regularized lower incomplete gamma P(a, x).
pub fn incomplete_gamma_p(a: f64, x: f64) -> Result<f64, CalcError> {
    if a <= 0.0 || x < 0.0 {
        return Err(CalcError::DomainError(
            "incomplete_gamma_p requires a > 0 and x >= 0".to_string(),
        ));
    }
    if x == 0.0 {
        return Ok(0.0);
    }
    if x < a + 1.0 {
        // Series expansion.
        let mut term = 1.0 / a;
        let mut sum = term;
        let mut ap = a;
        for _ in 0..1000 {
            ap += 1.0;
            term *= x / ap;
            sum += term;
            if term.abs() < sum.abs() * 1e-15 {
                break;
            }
        }
        Ok(sum * (-x + a * x.ln() - lgamma_f64(a)?).exp())
    } else {
        // Continued fraction for Q(a, x); P = 1 - Q.
        let mut b = x + 1.0 - a;
        let mut c = 1.0 / 1e-300;
        let mut d = 1.0 / b;
        let mut h = d;
        for i in 1..1000 {
            let an = -(i as f64) * (i as f64 - a);
            b += 2.0;
            d = an * d + b;
            if d.abs() < 1e-300 {
                d = 1e-300;
            }
            c = b + an / c;
            if c.abs() < 1e-300 {
                c = 1e-300;
            }
            d = 1.0 / d;
            let del = d * c;
            h *= del;
            if (del - 1.0).abs() < 1e-15 {
                break;
            }
        }
        Ok(1.0 - (-x + a * x.ln() - lgamma_f64(a)?).exp() * h)
    }
}

/// Continued fraction for the incomplete beta (Numerical Recipes
/// betacf). Converges rapidly only on the fast side of the
/// symmetry threshold; callers must use the symmetry relation
/// when `x` is on the slow side.
fn betacf(a: f64, b: f64, x: f64) -> f64 {
    let qab = a + b;
    let qap = a + 1.0;
    let qam = a - 1.0;
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < 1e-300 {
        d = 1e-300;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..1000 {
        let m2 = 2 * m;
        let mut aa = m as f64 * (b - m as f64) * x / ((qam + m2 as f64) * (a + m2 as f64));
        d = 1.0 + aa * d;
        if d.abs() < 1e-300 {
            d = 1e-300;
        }
        c = 1.0 + aa / c;
        if c.abs() < 1e-300 {
            c = 1e-300;
        }
        d = 1.0 / d;
        h *= d * c;
        aa = -(a + m as f64) * (qab + m as f64) * x / ((a + m2 as f64) * (qap + m2 as f64));
        d = 1.0 + aa * d;
        if d.abs() < 1e-300 {
            d = 1e-300;
        }
        c = 1.0 + aa / c;
        if c.abs() < 1e-300 {
            c = 1e-300;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-15 {
            break;
        }
    }
    h
}

/// Regularized incomplete beta I(x; a, b) via continued fraction.
pub fn incomplete_beta_p(x: f64, a: f64, b: f64) -> Result<f64, CalcError> {
    if a <= 0.0 || b <= 0.0 || !(0.0..=1.0).contains(&x) {
        return Err(CalcError::DomainError(
            "incomplete_beta_p requires a, b > 0 and 0 <= x <= 1".to_string(),
        ));
    }
    if x == 0.0 {
        return Ok(0.0);
    }
    if x == 1.0 {
        return Ok(1.0);
    }
    let front =
        (lgamma_f64(a + b)? - lgamma_f64(a)? - lgamma_f64(b)? + a * x.ln() + b * (1.0 - x).ln())
            .exp();
    if x < (a + 1.0) / (a + b + 2.0) {
        Ok(front / a * betacf(a, b, x))
    } else {
        // Symmetry: I(x; a, b) = 1 - I(1-x; b, a).
        Ok(1.0 - front / b * betacf(b, a, 1.0 - x))
    }
}

/// Inverse standard normal CDF (Acklam's approximation, refined by
/// Newton steps against `erf_f64`).
#[allow(clippy::excessive_precision)]
pub fn inv_norm_f64(p: f64) -> Result<f64, CalcError> {
    if !(0.0..1.0).contains(&p) {
        return Err(CalcError::DomainError(
            "invNorm requires 0 < p < 1".to_string(),
        ));
    }
    // Acklam's coefficients.
    const A: [f64; 6] = [
        -3.969683028665376e+01,
        2.209460984245205e+02,
        -2.759285104469687e+02,
        1.383577518672690e+02,
        -3.066479806614716e+01,
        2.506628277459239e+00,
    ];
    const B: [f64; 5] = [
        -5.447609879822406e+01,
        1.615858368580409e+02,
        -1.556989798598866e+02,
        6.680131188771972e+01,
        -1.328068155288572e+01,
    ];
    const C: [f64; 6] = [
        -7.784894002430293e-03,
        -3.223964580411365e-01,
        -2.400758277161838e+00,
        -2.549732539343734e+00,
        4.374664141464968e+00,
        2.938163982698783e+00,
    ];
    const D: [f64; 4] = [
        7.784695709041462e-03,
        3.224671290700398e-01,
        2.445134137142996e+00,
        3.754408661907416e+00,
    ];
    let plow = 0.02425;
    let phigh = 1.0 - plow;
    let mut x = if p < plow {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= phigh {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    };
    // Newton refinement: Phi(x) = 0.5 * (1 + erf(x / sqrt(2))).
    for _ in 0..3 {
        let cdf = 0.5 * (1.0 + erf_f64(x / std::f64::consts::SQRT_2));
        let pdf = (-x * x / 2.0).exp() / (2.0 * std::f64::consts::PI).sqrt();
        x -= (cdf - p) / pdf;
    }
    Ok(x)
}

// ---------- Bessel functions of the first and second kind ----------

/// Hankel asymptotic coefficients P and Q for order `nu` at `x > 0`:
/// P = Σ (-1)^k Π_{j≤k}(4ν²−(2j−1)²) / (k! (8x)^{2k}),
/// Q = Σ (-1)^{k−1} Π_{j≤k}(4ν²−(2j−1)²) / (k! (8x)^{2k−1}).
fn hankel_pq_f64(nu: f64, x: f64) -> (f64, f64) {
    let mu = 4.0 * nu * nu;
    let inv_8x = 1.0 / (8.0 * x);
    let mut p = 1.0;
    let mut q = 0.0;
    let mut prod = 1.0;
    let mut fact = 1.0;
    for k in 1..=10 {
        prod *= mu - ((2 * k - 1) as f64).powi(2);
        fact *= k as f64;
        p += if k % 2 == 1 { -1.0 } else { 1.0 } * prod / fact * inv_8x.powi(2 * k);
        q += if k % 2 == 1 { 1.0 } else { -1.0 } * prod / fact * inv_8x.powi(2 * k - 1);
    }
    (p, q)
}

fn bessel_j_f64(nu: f64, x: f64) -> f64 {
    if x.abs() > 20.0 {
        let (p, q) = hankel_pq_f64(nu, x.abs());
        let chi = x.abs() - nu * std::f64::consts::FRAC_PI_2 - std::f64::consts::FRAC_PI_4;
        let amp = (2.0 / (std::f64::consts::PI * x.abs())).sqrt();
        let v = amp * (p * chi.cos() - q * chi.sin());
        if x < 0.0 && nu == 1.0 {
            -v
        } else {
            v
        }
    } else {
        let half_x_sq = -(x * x / 4.0);
        let mut term = if nu == 0.0 { 1.0 } else { x / 2.0 };
        let mut sum = term;
        for k in 1..1000 {
            term *= half_x_sq / (k as f64 * (k as f64 + nu));
            sum += term;
            if term.abs() < sum.abs() * 1e-16 {
                break;
            }
        }
        sum
    }
}

fn bessel_y_f64(nu: f64, x: f64) -> Result<f64, CalcError> {
    if x <= 0.0 {
        return Err(CalcError::DomainError(
            "Bessel Y of non-positive argument".to_string(),
        ));
    }
    if x > 20.0 {
        let (p, q) = hankel_pq_f64(nu, x);
        let chi = x - nu * std::f64::consts::FRAC_PI_2 - std::f64::consts::FRAC_PI_4;
        let amp = (2.0 / (std::f64::consts::PI * x)).sqrt();
        return Ok(amp * (p * chi.sin() + q * chi.cos()));
    }
    // Series with harmonic numbers; gamma is Euler's constant.
    let gamma = std::f64::consts::EULER_GAMMA;
    let log_term = (2.0 / std::f64::consts::PI) * ((x / 2.0).ln() + gamma);
    let j = bessel_j_f64(nu, x);
    if nu == 0.0 {
        let mut sum = 0.0;
        let mut term = 1.0; // (-1)^k (x^2/4)^k / (k!)^2
        let mut harmonic = 0.0;
        for k in 1..1000 {
            harmonic += 1.0 / k as f64;
            term *= -(x * x / 4.0) / (k as f64 * k as f64);
            sum += harmonic * term;
            if term.abs() < sum.abs() * 1e-16 && k > 2 {
                break;
            }
        }
        Ok(log_term * j - (2.0 / std::f64::consts::PI) * sum)
    } else {
        // Y1 = -Y0'(x), differentiated term-by-term from the Y0
        // series: -(2/pi)(1/x) J0 + (2/pi)(ln(x/2)+gamma) J1
        //       + (2/pi) * sum_{k>=1} (-1)^k H_k (x/2)^(2k-1)
        //                        / ((k-1)! k!)
        let j0 = bessel_j_f64(0.0, x);
        let mut sum = 0.0;
        let mut term = -x / 2.0; // k = 1 term, H_1 folded in
        let mut harmonic = 1.0;
        for k in 1..1000 {
            sum += term;
            let next_harmonic = harmonic + 1.0 / (k as f64 + 1.0);
            term *= -(x * x / 4.0) * (next_harmonic / harmonic) / ((k as f64) * (k as f64 + 1.0));
            harmonic = next_harmonic;
            if term.abs() < sum.abs() * 1e-16 && k > 2 {
                break;
            }
        }
        Ok(log_term * j - (2.0 / std::f64::consts::PI) * j0 / x
            + (2.0 / std::f64::consts::PI) * sum)
    }
}

pub fn bessel_j0_f64(x: f64) -> f64 {
    bessel_j_f64(0.0, x)
}
pub fn bessel_j1_f64(x: f64) -> f64 {
    bessel_j_f64(1.0, x)
}
pub fn bessel_y0_f64(x: f64) -> Result<f64, CalcError> {
    bessel_y_f64(0.0, x)
}
pub fn bessel_y1_f64(x: f64) -> Result<f64, CalcError> {
    bessel_y_f64(1.0, x)
}

/// Hankel asymptotic coefficients P and Q in `Real` precision.
fn hankel_pq_real(nu: i64, x: &Real, prec: Precision) -> Result<(Real, Real), CalcError> {
    let mu = Real::from_integer(4 * nu * nu, prec);
    let inv_8x =
        Real::from_integer(1, prec).div(&x.mul(&Real::from_integer(8, prec), prec)?, prec)?;
    let mut p = Real::from_integer(1, prec);
    let mut q = Real::from_integer(0, prec);
    let mut prod = Real::from_integer(1, prec);
    let mut fact = Real::from_integer(1, prec);
    for k in 1..=10 {
        prod = prod.mul(
            &mu.sub(&Real::from_integer((2 * k - 1) * (2 * k - 1), prec), prec)?,
            prec,
        )?;
        fact = fact.mul(&Real::from_integer(k, prec), prec)?;
        let power_p = inv_8x.pow(&Real::from_integer(2 * k, prec), prec)?;
        let power_q = inv_8x.pow(&Real::from_integer(2 * k - 1, prec), prec)?;
        let term_p = prod.div(&fact, prec)?.mul(&power_p, prec)?;
        let term_q = prod.div(&fact, prec)?.mul(&power_q, prec)?;
        if k % 2 == 1 {
            p = p.sub(&term_p, prec)?;
            q = q.add(&term_q, prec)?;
        } else {
            p = p.add(&term_p, prec)?;
            q = q.sub(&term_q, prec)?;
        }
    }
    Ok((p, q))
}

fn bessel_j_real(nu: i64, x: &Real, prec: Precision) -> Result<Real, CalcError> {
    let xf = x.to_f64_lossy();
    if xf.abs() > 20.0 {
        let (p, q) = hankel_pq_real(nu, &x.abs(), prec)?;
        let chi = x
            .abs()
            .sub(
                &Real::from_integer(nu, prec)
                    .mul(&Real::from_f64(std::f64::consts::FRAC_PI_2, prec)?, prec)?,
                prec,
            )?
            .sub(&Real::from_f64(std::f64::consts::FRAC_PI_4, prec)?, prec)?;
        let amp = Real::from_integer(2, prec)
            .div(&pi_real(prec)?.mul(&x.abs(), prec)?, prec)?
            .sqrt(prec)?;
        let v = amp.mul(
            &p.mul(&chi.cos(prec)?, prec)?
                .sub(&q.mul(&chi.sin(prec)?, prec)?, prec)?,
            prec,
        )?;
        return Ok(if x.is_negative() && nu == 1 {
            v.neg(prec)?
        } else {
            v
        });
    }
    let half_x_sq = x
        .mul(x, prec)?
        .neg(prec)?
        .div(&Real::from_integer(4, prec), prec)?;
    let mut term = if nu == 0 {
        Real::from_integer(1, prec)
    } else {
        x.div(&Real::from_integer(2, prec), prec)?
    };
    let mut sum = term.clone();
    for k in 1..1000 {
        let denom = Real::from_integer(k * (k + nu), prec);
        term = term.mul(&half_x_sq, prec)?.div(&denom, prec)?;
        sum = sum.add(&term, prec)?;
        if term.to_f64_lossy().abs() < series_eps(prec) {
            break;
        }
    }
    Ok(sum)
}

fn bessel_y_real(nu: i64, x: &Real, prec: Precision) -> Result<Real, CalcError> {
    if x.is_negative() || x.is_zero() {
        return Err(CalcError::DomainError(
            "Bessel Y of non-positive argument".to_string(),
        ));
    }
    if x.to_f64_lossy() > 20.0 {
        let (p, q) = hankel_pq_real(nu, x, prec)?;
        let chi = x
            .sub(
                &Real::from_integer(nu, prec)
                    .mul(&Real::from_f64(std::f64::consts::FRAC_PI_2, prec)?, prec)?,
                prec,
            )?
            .sub(&Real::from_f64(std::f64::consts::FRAC_PI_4, prec)?, prec)?;
        let amp = Real::from_integer(2, prec)
            .div(&pi_real(prec)?.mul(x, prec)?, prec)?
            .sqrt(prec)?;
        return amp.mul(
            &p.mul(&chi.sin(prec)?, prec)?
                .add(&q.mul(&chi.cos(prec)?, prec)?, prec)?,
            prec,
        );
    }
    let log_term = Real::from_integer(2, prec)
        .div(&pi_real(prec)?, prec)?
        .mul(
            &x.div(&Real::from_integer(2, prec), prec)?
                .ln(prec)?
                .add(&euler_gamma_real(prec)?, prec)?,
            prec,
        )?;
    let j = bessel_j_real(nu, x, prec)?;
    if nu == 0 {
        let mut sum = Real::from_integer(0, prec);
        let mut term = Real::from_integer(1, prec);
        let mut harmonic = Real::from_integer(0, prec);
        for k in 1..1000 {
            harmonic = harmonic.add(
                &Real::from_integer(1, prec).div(&Real::from_integer(k, prec), prec)?,
                prec,
            )?;
            term = term
                .mul(
                    &x.mul(x, prec)?
                        .neg(prec)?
                        .div(&Real::from_integer(4, prec), prec)?,
                    prec,
                )?
                .div(&Real::from_integer(k * k, prec), prec)?;
            sum = sum.add(&harmonic.mul(&term, prec)?, prec)?;
            if term.to_f64_lossy().abs() < series_eps(prec) && k > 2 {
                break;
            }
        }
        return log_term.mul(&j, prec)?.sub(
            &Real::from_integer(2, prec)
                .div(&pi_real(prec)?, prec)?
                .mul(&sum, prec)?,
            prec,
        );
    }
    // Y1 = -Y0'(x): -(2/pi)(1/x) J0 + (2/pi)(ln(x/2)+gamma) J1
    //       + (2/pi) * sum_{k>=1} (-1)^k H_k (x/2)^(2k-1)
    //                        / ((k-1)! k!)
    let j0 = bessel_j_real(0, x, prec)?;
    let mut sum = Real::from_integer(0, prec);
    let mut term = x.div(&Real::from_integer(2, prec), prec)?.neg(prec)?;
    let mut harmonic = Real::from_integer(1, prec); // H_1
    for k in 1..1000 {
        sum = sum.add(&term, prec)?;
        let next_harmonic = harmonic.add(
            &Real::from_integer(1, prec).div(&Real::from_integer(k + 1, prec), prec)?,
            prec,
        )?;
        term = term
            .mul(
                &x.mul(x, prec)?
                    .neg(prec)?
                    .div(&Real::from_integer(4, prec), prec)?,
                prec,
            )?
            .mul(&next_harmonic.div(&harmonic, prec)?, prec)?
            .div(&Real::from_integer(k * (k + 1), prec), prec)?;
        harmonic = next_harmonic;
        if term.to_f64_lossy().abs() < series_eps(prec) && k > 2 {
            break;
        }
    }
    let two_over_pi = Real::from_integer(2, prec).div(&pi_real(prec)?, prec)?;
    log_term
        .mul(&j, prec)?
        .sub(&two_over_pi.div(x, prec)?.mul(&j0, prec)?, prec)?
        .add(&two_over_pi.mul(&sum, prec)?, prec)
}

pub fn bessel_j0_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    bessel_j_real(0, x, prec)
}
pub fn bessel_j1_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    bessel_j_real(1, x, prec)
}
pub fn bessel_y0_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    bessel_y_real(0, x, prec)
}
pub fn bessel_y1_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    bessel_y_real(1, x, prec)
}

// ---------- Gamma / digamma (Lanczos) ----------

#[allow(clippy::excessive_precision)]
const LANCZOS: [f64; 9] = [
    0.99999999999980993,
    676.5203681218851,
    -1259.1392167224028,
    771.32342877765313,
    -176.61502916214059,
    12.507343278686905,
    -0.13857109526572012,
    9.9843695780195716e-6,
    1.5056327351493116e-7,
];

pub fn gamma_f64(x: f64) -> Result<f64, CalcError> {
    if x == x.trunc() && x <= 0.0 {
        return Err(CalcError::DomainError(
            "Gamma of non-positive integer".to_string(),
        ));
    }
    if x < 0.5 {
        // Reflection: Gamma(x) Gamma(1 - x) = pi / sin(pi x).
        return Ok(std::f64::consts::PI / (std::f64::consts::PI * x).sin() / gamma_f64(1.0 - x)?);
    }
    let z = x - 1.0;
    let mut a = LANCZOS[0];
    for (k, c) in LANCZOS.iter().enumerate().skip(1) {
        a += c / (z + k as f64);
    }
    let t = z + 7.5;
    Ok((2.0 * std::f64::consts::PI).sqrt() * t.powf(z + 0.5) * (-t).exp() * a)
}

pub fn gamma_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    let xf = x.to_f64_lossy();
    if xf == xf.trunc() && xf <= 0.0 {
        return Err(CalcError::DomainError(
            "Gamma of non-positive integer".to_string(),
        ));
    }
    if xf < 0.5 {
        let one_minus = int_real(1, prec).sub(x, prec)?;
        let denom =
            gamma_real(&one_minus, prec)?.mul(&x.mul(&pi_real(prec)?, prec)?.sin(prec)?, prec)?;
        return pi_real(prec)?.div(&denom, prec);
    }
    // Stirling series at z = x + shift, with exact-rational
    // Bernoulli coefficients. The old f64 Lanczos coefficients
    // capped accuracy at ~15 digits regardless of `prec`.
    let shift = asymptotic_shift(prec);
    let z = x.add(&int_real(shift, prec), prec)?;
    let half = int_real(1, prec).div(&int_real(2, prec), prec)?;
    let mut log_gamma = z
        .sub(&half, prec)?
        .mul(&z.ln(prec)?, prec)?
        .sub(&z, prec)?
        .add(
            &half.mul(
                &pi_real(prec)?.mul(&int_real(2, prec), prec)?.ln(prec)?,
                prec,
            )?,
            prec,
        )?;
    // Terms B_{2k} / (2k(2k-1) z^{2k-1}); z_pow tracks z^{2k-1}.
    let max_k = ((std::f64::consts::PI * shift as f64) as usize + 10).max(12);
    let bernoulli = bernoulli_numbers(2 * max_k);
    let mut z_pow = z.clone();
    let z2 = z.mul(&z, prec)?;
    for k in 1..=max_k {
        let coeff =
            bernoulli[2 * k].div(&Rational::from_i64((2 * k * (2 * k - 1)) as i64, 1).unwrap())?;
        let term = coeff.to_real(prec).div(&z_pow, prec)?;
        log_gamma = log_gamma.add(&term, prec)?;
        if term.to_f64_lossy().abs() < series_eps(prec) {
            break;
        }
        z_pow = z_pow.mul(&z2, prec)?;
    }
    let mut gamma_z = log_gamma.exp(prec)?;
    // Gamma(x + shift) = Gamma(x) * x (x+1) ... (x+shift-1).
    for i in 0..shift {
        gamma_z = gamma_z.div(&x.add(&int_real(i, prec), prec)?, prec)?;
    }
    Ok(gamma_z)
}

pub fn digamma_f64(x: f64) -> Result<f64, CalcError> {
    if x == x.trunc() && x <= 0.0 {
        return Err(CalcError::DomainError(
            "digamma of non-positive integer".to_string(),
        ));
    }
    if x < 0.0 {
        // Reflection: psi(1 - x) - psi(x) = pi cot(pi x).
        return Ok(digamma_f64(1.0 - x)? - std::f64::consts::PI / (std::f64::consts::PI * x).tan());
    }
    let mut acc = 0.0;
    let mut xx = x;
    while xx < 10.0 {
        acc -= 1.0 / xx;
        xx += 1.0;
    }
    Ok(
        acc + xx.ln() - 1.0 / (2.0 * xx) - 1.0 / (12.0 * xx * xx) + 1.0 / (120.0 * xx.powi(4))
            - 1.0 / (252.0 * xx.powi(6))
            + 1.0 / (240.0 * xx.powi(8))
            - 1.0 / (132.0 * xx.powi(10)),
    )
}

pub fn digamma_real(x: &Real, prec: Precision) -> Result<Real, CalcError> {
    let xf = x.to_f64_lossy();
    if xf == xf.trunc() && xf <= 0.0 {
        return Err(CalcError::DomainError(
            "digamma of non-positive integer".to_string(),
        ));
    }
    if xf < 0.0 {
        let one_minus = int_real(1, prec).sub(x, prec)?;
        let pi_x = pi_real(prec)?.mul(x, prec)?;
        return digamma_real(&one_minus, prec)?
            .sub(&pi_real(prec)?.div(&pi_x.tan(prec)?, prec)?, prec);
    }
    let shift = asymptotic_shift(prec) as f64;
    let mut acc = int_real(0, prec);
    let mut xx = x.clone();
    while xx.to_f64_lossy() < shift {
        acc = acc.sub(&int_real(1, prec).div(&xx, prec)?, prec)?;
        xx = xx.add(&int_real(1, prec), prec)?;
    }
    // psi(z) ~ ln z - 1/(2z) - sum_k B_{2k} / (2k z^{2k})
    let mut term = xx.ln(prec)?.sub(
        &int_real(1, prec).div(&xx.mul(&int_real(2, prec), prec)?, prec)?,
        prec,
    )?;
    let max_k = ((std::f64::consts::PI * shift) as usize + 10).max(12);
    let bernoulli = bernoulli_numbers(2 * max_k);
    let mut x_pow = xx.mul(&xx, prec)?; // z^2
    let x2 = x_pow.clone();
    for k in 1..=max_k {
        let coeff = bernoulli[2 * k].div(&Rational::from_i64((2 * k) as i64, 1).unwrap())?;
        let addend = coeff.to_real(prec).div(&x_pow, prec)?;
        term = term.sub(&addend, prec)?;
        if addend.to_f64_lossy().abs() < series_eps(prec) {
            break;
        }
        x_pow = x_pow.mul(&x2, prec)?;
    }
    acc.add(&term, prec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresnel_large_argument_f64() {
        assert!((fresnelc_f64(10.0) - 0.49989869420551575).abs() < 1e-9);
        assert!((fresnels_f64(10.0) - 0.46816997858488224).abs() < 1e-9);
        assert!((fresnelc_f64(-10.0) + 0.49989869420551575).abs() < 1e-9);
        assert!((fresnels_f64(-10.0) + 0.46816997858488224).abs() < 1e-9);
    }

    #[test]
    fn si_ci_large_argument_f64() {
        assert!((si_f64(100.0) - 1.5622254668890563).abs() < 1e-9);
        assert!((ci_f64(100.0).unwrap() + 0.005148825142610492).abs() < 1e-9);
        assert!((si_f64(-100.0) + 1.5622254668890563).abs() < 1e-9);
    }

    #[test]
    fn gamma_real_high_precision() {
        let prec = Precision::DEFAULT;
        let five = Real::from_integer(5, prec);
        let g = gamma_real(&five, prec).unwrap();
        assert!(
            g.approx_eq(&Real::from_integer(24, prec), 30),
            "gamma(5) = {g}, expected 24 to 30 digits"
        );
        let half = Real::from_integer(1, prec)
            .div(&Real::from_integer(2, prec), prec)
            .unwrap();
        let sqrt_pi = pi_real(prec).unwrap().sqrt(prec).unwrap();
        assert!(
            gamma_real(&half, prec).unwrap().approx_eq(&sqrt_pi, 30),
            "gamma(1/2) should equal sqrt(pi) to 30 digits"
        );
        let one = Real::from_integer(1, prec);
        assert!(
            gamma_real(&one, prec).unwrap().approx_eq(&one, 30),
            "gamma(1) should equal 1 to 30 digits"
        );
    }

    #[test]
    fn digamma_real_high_precision() {
        let prec = Precision::DEFAULT;
        let one = Real::from_integer(1, prec);
        let d = digamma_real(&one, prec).unwrap();
        let expected =
            Rational::from_decimal_str("-0.57721566490153286060651209008240243104215933593992")
                .unwrap()
                .to_real(prec);
        assert!(
            d.approx_eq(&expected, 30),
            "digamma(1) = {d}, expected {expected} to 30 digits"
        );
    }

    #[test]
    fn gamma_digamma_at_digits_60() {
        let prec = Precision::Digits(60);
        let five = Real::from_integer(5, prec);
        assert!(gamma_real(&five, prec)
            .unwrap()
            .approx_eq(&Real::from_integer(24, prec), 50));
        let one = Real::from_integer(1, prec);
        let expected =
            Rational::from_decimal_str("-0.57721566490153286060651209008240243104215933593992")
                .unwrap()
                .to_real(prec);
        assert!(digamma_real(&one, prec).unwrap().approx_eq(&expected, 45));
    }

    #[test]
    fn gamma_negative_non_integers_match_closed_forms() {
        // Hand-derived from Gamma(1/2) = sqrt(pi) and Gamma(z+1) = z*Gamma(z):
        //   Gamma(-1/2) = -2*sqrt(pi), Gamma(-3/2) = 4*sqrt(pi)/3,
        //   Gamma(-5/2) = -8*sqrt(pi)/15.
        let prec = Precision::Digits(34);
        let close = |x: f64, expected: f64| {
            let got = gamma_real(&Real::from_f64(x, prec).unwrap(), prec)
                .unwrap()
                .to_f64_lossy();
            assert!(
                (got - expected).abs() < 1e-12,
                "gamma({x}) = {got}, expected {expected}"
            );
        };
        close(-0.5, -3.5449077018110318);
        close(-1.5, 2.363271801207354);
        close(-2.5, -0.9453087204829419);
        assert!((gamma_f64(-0.5).unwrap() + 3.5449077018110318).abs() < 1e-12);
        assert!((gamma_f64(-1.5).unwrap() - 2.363271801207354).abs() < 1e-12);
    }

    #[test]
    fn special_function_poles_are_domain_errors() {
        let prec = Precision::Digits(34);
        let at = |x: f64| Real::from_f64(x, prec).unwrap();
        assert!(gamma_real(&at(0.0), prec).is_err());
        assert!(gamma_real(&at(-1.0), prec).is_err());
        assert!(gamma_real(&at(-2.0), prec).is_err());
        assert!(gamma_f64(0.0).is_err());
        assert!(gamma_f64(-3.0).is_err());
        assert!(digamma_real(&at(0.0), prec).is_err());
        assert!(digamma_real(&at(-1.0), prec).is_err());
        assert!(digamma_f64(-2.0).is_err());
        assert!(lambertw_f64(-1.0).is_err());
        assert!(lambertw_real(&at(-1.0), prec).is_err());
        assert!(ei_real(&at(0.0), prec).is_err());
        assert!(ci_real(&at(0.0), prec).is_err());
        assert!(ci_f64(0.0).is_err());
        // Branch point: W(-1/e) = -1.
        assert!((lambertw_f64(-1.0 / std::f64::consts::E).unwrap() + 1.0).abs() < 1e-6);
        assert!(
            (lambertw_real(&at(-1.0 / std::f64::consts::E), prec)
                .unwrap()
                .to_f64_lossy()
                + 1.0)
                .abs()
                < 1e-6
        );
        // Si(0) = 0 and erf saturates at +-1 for large arguments.
        assert!((si_real(&at(0.0), prec).unwrap().to_f64_lossy()).abs() < 1e-12);
        assert!((erf_real(&at(10.0), prec).unwrap().to_f64_lossy() - 1.0).abs() < 1e-12);
        assert!((erf_real(&at(-10.0), prec).unwrap().to_f64_lossy() + 1.0).abs() < 1e-12);
    }

    #[test]
    fn fresnel_si_ci_large_argument_real() {
        let prec = Precision::DEFAULT;
        let ten = Real::from_integer(10, prec);
        let hundred = Real::from_integer(100, prec);
        assert!(fresnelc_real(&ten, prec)
            .unwrap()
            .approx_eq(&Real::from_f64(0.49989869420551575, prec).unwrap(), 9));
        assert!(si_real(&hundred, prec)
            .unwrap()
            .approx_eq(&Real::from_f64(1.5622254668890563, prec).unwrap(), 9));
        assert!(ci_real(&hundred, prec)
            .unwrap()
            .approx_eq(&Real::from_f64(-0.005148825142610492, prec).unwrap(), 9));
    }
}
