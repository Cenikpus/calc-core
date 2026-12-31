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
            if term.to_f64_lossy().abs() < 1e-28 {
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
            if term.to_f64_lossy().abs() < 1e-28 {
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
            if term.to_f64_lossy().abs() < 1e-28 {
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
            if term.to_f64_lossy().abs() < 1e-28 {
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
        if mag < 1e-28 {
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
        if term.to_f64_lossy().abs() < 1e-28 {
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
        if term.to_f64_lossy().abs() < 1e-28 {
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
            if term.to_f64_lossy().abs() < 1e-28 {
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
        if mag < 1e-28 {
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
        if term.to_f64_lossy().abs() < 1e-28 {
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
        if term.to_f64_lossy().abs() < 1e-28 {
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
        if delta.to_f64_lossy().abs() < 1e-28 {
            break;
        }
    }
    Ok(w)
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
        let denom = gamma_real(&one_minus, prec)?.mul(
            &pi_real(prec)?
                .mul(&x.mul(&pi_real(prec)?, prec)?, prec)?
                .sin(prec)?,
            prec,
        )?;
        return pi_real(prec)?.div(&denom, prec);
    }
    let z = x.sub(&int_real(1, prec), prec)?;
    let mut a = Real::from_f64(LANCZOS[0], prec)?;
    for (k, c) in LANCZOS.iter().enumerate().skip(1) {
        let term = Real::from_f64(*c, prec)?.div(&z.add(&int_real(k as i64, prec), prec)?, prec)?;
        a = a.add(&term, prec)?;
    }
    let t = z.add(&int_real(15, prec).div(&int_real(2, prec), prec)?, prec)?;
    let two_pi_sqrt = Real::from_integer(2, prec)
        .mul(&pi_real(prec)?, prec)?
        .sqrt(prec)?;
    two_pi_sqrt
        .mul(
            &t.pow(&z.add(&Real::from_f64(0.5, prec)?, prec)?, prec)?,
            prec,
        )?
        .mul(&t.neg(prec)?.exp(prec)?, prec)?
        .mul(&a, prec)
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
    let mut acc = int_real(0, prec);
    let mut xx = x.clone();
    while xx.to_f64_lossy() < 10.0 {
        acc = acc.sub(&int_real(1, prec).div(&xx, prec)?, prec)?;
        xx = xx.add(&int_real(1, prec), prec)?;
    }
    let x2 = xx.mul(&xx, prec)?;
    let term = xx
        .ln(prec)?
        .sub(
            &int_real(1, prec).div(&xx.mul(&int_real(2, prec), prec)?, prec)?,
            prec,
        )?
        .sub(
            &int_real(1, prec).div(&x2.mul(&int_real(12, prec), prec)?, prec)?,
            prec,
        )?
        .add(
            &int_real(1, prec).div(
                &x2.pow(&int_real(2, prec), prec)?
                    .mul(&int_real(120, prec), prec)?,
                prec,
            )?,
            prec,
        )?
        .sub(
            &int_real(1, prec).div(
                &x2.pow(&int_real(3, prec), prec)?
                    .mul(&int_real(252, prec), prec)?,
                prec,
            )?,
            prec,
        )?
        .add(
            &int_real(1, prec).div(
                &x2.pow(&int_real(4, prec), prec)?
                    .mul(&int_real(240, prec), prec)?,
                prec,
            )?,
            prec,
        )?
        .sub(
            &int_real(1, prec).div(
                &x2.pow(&int_real(5, prec), prec)?
                    .mul(&int_real(132, prec), prec)?,
                prec,
            )?,
            prec,
        )?;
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
