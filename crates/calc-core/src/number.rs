use crate::error::CalcError;
use malachite::base::num::arithmetic::traits::{Abs, Ceiling, Floor, Pow};
use malachite::base::num::basic::traits::{One, Zero};
use malachite::base::num::conversion::traits::RoundingFrom;
use malachite::base::rounding_modes::RoundingMode;
use malachite::{Float, Integer, Natural};
use std::fmt;
use std::str::FromStr;

/// Selectable arithmetic precision.
///
/// `Double` is IEEE double precision (53 bits of significand). `Digits(n)`
/// requests roughly `n` decimal digits of precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Precision {
    Double,
    Digits(u32),
}

impl Precision {
    pub const DEFAULT: Precision = Precision::Digits(34);

    // 3.321928094887362 is log2(10), the factor pinned by the plan.
    #[allow(clippy::approx_constant)]
    pub fn bits(&self) -> u32 {
        match self {
            Precision::Double => 53,
            Precision::Digits(d) => {
                ((*d as f64 * 3.321928094887362).ceil() as u32).saturating_add(10)
            }
        }
    }

    pub fn from_digits(d: u32) -> Result<Self, CalcError> {
        if (1..=200).contains(&d) {
            Ok(Precision::Digits(d))
        } else {
            Err(CalcError::PrecisionOutOfRange(d))
        }
    }
}

fn prec_bits(prec: Precision) -> u64 {
    prec.bits() as u64
}

fn ensure_finite(value: Float) -> Result<Real, CalcError> {
    if value.is_nan() || value.is_infinite() {
        Err(CalcError::NonFiniteNumber)
    } else {
        Ok(Real(value))
    }
}

/// Arbitrary-precision real number backed by `malachite::Float`.
///
/// Values are always finite: non-finite results are reported as
/// `CalcError` instead of being stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Real(Float);

impl Real {
    pub fn from_f64(f: f64, prec: Precision) -> Result<Self, CalcError> {
        if !f.is_finite() {
            return Err(CalcError::NonFiniteNumber);
        }
        let (value, _) = Float::from_primitive_float_prec(f, prec_bits(prec));
        ensure_finite(value)
    }

    pub fn from_rational(r: &Rational, prec: Precision) -> Self {
        let (value, _) = Float::from_rational_prec_ref(&r.0, prec_bits(prec));
        Real(value)
    }

    pub fn from_integer(i: i64, prec: Precision) -> Self {
        let integer = Integer::from(i);
        let (value, _) = Float::from_integer_prec_ref(&integer, prec_bits(prec));
        Real(value)
    }

    pub fn to_f64_lossy(&self) -> f64 {
        f64::rounding_from(&self.0, RoundingMode::Nearest).0
    }

    pub fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    pub fn is_negative(&self) -> bool {
        self.0.is_sign_negative()
    }

    pub fn add(&self, other: &Self, prec: Precision) -> Result<Self, CalcError> {
        let (value, _) = self.0.add_prec_ref_ref(&other.0, prec_bits(prec));
        ensure_finite(value)
    }

    pub fn sub(&self, other: &Self, prec: Precision) -> Result<Self, CalcError> {
        let (value, _) = self.0.sub_prec_ref_ref(&other.0, prec_bits(prec));
        ensure_finite(value)
    }

    pub fn mul(&self, other: &Self, prec: Precision) -> Result<Self, CalcError> {
        let (value, _) = self.0.mul_prec_ref_ref(&other.0, prec_bits(prec));
        ensure_finite(value)
    }

    pub fn div(&self, other: &Self, prec: Precision) -> Result<Self, CalcError> {
        if other.0.is_zero() {
            return Err(CalcError::DivisionByZero);
        }
        let (value, _) = self.0.div_prec_ref_ref(&other.0, prec_bits(prec));
        ensure_finite(value)
    }

    pub fn neg(&self, prec: Precision) -> Result<Self, CalcError> {
        let mut value = -self.0.clone();
        value.set_prec(prec_bits(prec));
        ensure_finite(value)
    }

    /// Round to the nearest integer, ties away from zero.
    pub fn round_to_integer_ties_away(&self, prec: Precision) -> Result<Self, CalcError> {
        let (mut value, _, _) = self.0.round_to_integer_ties_away_ref();
        value.set_prec(prec_bits(prec));
        ensure_finite(value)
    }

    /// Greatest integer not greater than `self`.
    pub fn floor(&self, prec: Precision) -> Result<Self, CalcError> {
        let (mut value, _, _) = self.0.round_to_integer_round_ref(RoundingMode::Floor);
        value.set_prec(prec_bits(prec));
        ensure_finite(value)
    }

    /// Smallest integer not less than `self`.
    pub fn ceil(&self, prec: Precision) -> Result<Self, CalcError> {
        let (mut value, _, _) = self.0.round_to_integer_round_ref(RoundingMode::Ceiling);
        value.set_prec(prec_bits(prec));
        ensure_finite(value)
    }

    /// Integer part, toward zero.
    pub fn trunc(&self, prec: Precision) -> Result<Self, CalcError> {
        let (mut value, _, _) = self.0.round_to_integer_round_ref(RoundingMode::Down);
        value.set_prec(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn pow(&self, other: &Self, prec: Precision) -> Result<Self, CalcError> {
        if self.0.is_zero() {
            if other.0.is_zero() {
                return Err(CalcError::DomainError("0^0 is undefined".to_string()));
            }
            if other.0.is_sign_negative() {
                return Err(CalcError::DivisionByZero);
            }
            return Ok(Real::from_integer(0, prec));
        }
        // Reject huge integral exponents before the library gets a chance
        // to attempt a costly computation.
        match Integer::try_from(&other.0) {
            Ok(exp) => {
                if exp.abs() > 1_000_000i64 {
                    return Err(CalcError::PowTooLarge);
                }
            }
            Err(_) => {
                if self.0.is_sign_negative() {
                    return Err(CalcError::DomainError(
                        "negative base with non-integral exponent".to_string(),
                    ));
                }
            }
        }
        let (value, _) = self.0.pow_prec_ref_ref(&other.0, prec_bits(prec));
        ensure_finite(value)
    }

    pub fn sqrt(&self, prec: Precision) -> Result<Self, CalcError> {
        if self.0.is_sign_negative() && !self.0.is_zero() {
            return Err(CalcError::DomainError(
                "sqrt of negative number".to_string(),
            ));
        }
        let (value, _) = self.0.sqrt_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn exp(&self, prec: Precision) -> Result<Self, CalcError> {
        let (value, _) = self.0.exp_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn ln(&self, prec: Precision) -> Result<Self, CalcError> {
        if self.0.is_zero() || self.0.is_sign_negative() {
            return Err(CalcError::DomainError(
                "ln of non-positive number".to_string(),
            ));
        }
        let (value, _) = self.0.ln_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn log10(&self, prec: Precision) -> Result<Self, CalcError> {
        if self.0.is_zero() || self.0.is_sign_negative() {
            return Err(CalcError::DomainError(
                "log10 of non-positive number".to_string(),
            ));
        }
        let (value, _) = self.0.log_base_10_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn sin(&self, prec: Precision) -> Result<Self, CalcError> {
        let (value, _) = self.0.sin_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn cos(&self, prec: Precision) -> Result<Self, CalcError> {
        let (value, _) = self.0.cos_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn tan(&self, prec: Precision) -> Result<Self, CalcError> {
        let (value, _) = self.0.tan_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn asin(&self, prec: Precision) -> Result<Self, CalcError> {
        if self.0 < -malachite::Float::ONE || self.0 > malachite::Float::ONE {
            return Err(CalcError::DomainError(
                "asin argument out of range".to_string(),
            ));
        }
        let (value, _) = self.0.asin_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn acos(&self, prec: Precision) -> Result<Self, CalcError> {
        if self.0 < -malachite::Float::ONE || self.0 > malachite::Float::ONE {
            return Err(CalcError::DomainError(
                "acos argument out of range".to_string(),
            ));
        }
        let (value, _) = self.0.acos_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn atan(&self, prec: Precision) -> Result<Self, CalcError> {
        let (value, _) = self.0.atan_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn sinh(&self, prec: Precision) -> Result<Self, CalcError> {
        let (value, _) = self.0.sinh_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn cosh(&self, prec: Precision) -> Result<Self, CalcError> {
        let (value, _) = self.0.cosh_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn tanh(&self, prec: Precision) -> Result<Self, CalcError> {
        let (value, _) = self.0.tanh_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn asinh(&self, prec: Precision) -> Result<Self, CalcError> {
        let (value, _) = self.0.asinh_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn acosh(&self, prec: Precision) -> Result<Self, CalcError> {
        if self.0 < malachite::Float::ONE {
            return Err(CalcError::DomainError("acosh argument < 1".to_string()));
        }
        let (value, _) = self.0.acosh_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn atanh(&self, prec: Precision) -> Result<Self, CalcError> {
        if self.0 <= -malachite::Float::ONE || self.0 >= malachite::Float::ONE {
            return Err(CalcError::DomainError(
                "atanh argument out of range".to_string(),
            ));
        }
        let (value, _) = self.0.atanh_prec_ref(prec_bits(prec));
        ensure_finite(value)
    }

    pub fn abs(&self) -> Self {
        Real(self.0.clone().abs())
    }

    pub fn approx_eq(&self, other: &Self, tol_digits: u32) -> bool {
        if self.0.is_nan() || self.0.is_infinite() || other.0.is_nan() || other.0.is_infinite() {
            return false;
        }
        // Tolerances finer than 190 digits cannot be certified: the
        // comparison is computed at at most 200 digits of working
        // precision (the maximum supported, less 10 guard digits).
        // Above that only bit-identical values pass. This also bounds
        // the work: no power of ten proportional to `tol_digits` is
        // ever constructed, so huge tolerances return immediately.
        if tol_digits > 190 {
            return self.0 == other.0;
        }
        if self.0 == other.0 {
            return true;
        }
        // `tol_digits + 10 <= 200`, so this is within the supported
        // precision range and is never downgraded.
        let bits = Precision::Digits(tol_digits + 10).bits() as u64;
        let (diff, _) = self.0.sub_prec_ref_ref(&other.0, bits);
        let diff = diff.abs();
        if diff.is_zero() {
            return true;
        }
        // Relative tolerance: |a - b| < 10^-tol_digits * max(1, |a|, |b|).
        let abs_self = self.0.clone().abs();
        let abs_other = other.0.clone().abs();
        let scale = if abs_self >= abs_other {
            abs_self
        } else {
            abs_other
        };
        let scale = if scale.is_zero() || scale < Float::ONE {
            Float::ONE
        } else {
            scale
        };
        let unit = Natural::from(10u32).pow(tol_digits as u64);
        let unit_rational = malachite::Rational::from_sign_and_naturals(true, Natural::ONE, unit);
        // `ten_pow_inv` is 10^-tol_digits, so the threshold is
        // scale * 10^-tol_digits. Dividing by it instead would give
        // scale * 10^+tol_digits and accept almost anything.
        let (ten_pow_inv, _) = Float::from_rational_prec_ref(&unit_rational, bits);
        let (threshold, _) = scale.mul_prec_ref_ref(&ten_pow_inv, bits);
        diff < threshold
    }
}

impl fmt::Display for Real {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// Exact rational number backed by `malachite::Rational`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rational(malachite::Rational);

impl Rational {
    pub fn from_i64(n: i64, d: i64) -> Result<Self, CalcError> {
        if d == 0 {
            return Err(CalcError::DivisionByZero);
        }
        Ok(Rational(malachite::Rational::from_signeds(n, d)))
    }

    pub fn from_decimal_str(s: &str) -> Result<Self, CalcError> {
        let parse_error = |pos: usize| CalcError::Parse {
            pos,
            message: format!("invalid decimal number: {s:?}"),
        };
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(parse_error(0));
        }
        let bytes = trimmed.as_bytes();
        let mut idx = 0usize;
        let mut negative = false;
        if bytes[idx] == b'+' || bytes[idx] == b'-' {
            negative = bytes[idx] == b'-';
            idx += 1;
        }
        let int_start = idx;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            idx += 1;
        }
        let int_digits = &trimmed[int_start..idx];
        let mut frac_digits = "";
        if idx < bytes.len() && bytes[idx] == b'.' {
            idx += 1;
            let frac_start = idx;
            while idx < bytes.len() && bytes[idx].is_ascii_digit() {
                idx += 1;
            }
            frac_digits = &trimmed[frac_start..idx];
        }
        if int_digits.is_empty() && frac_digits.is_empty() {
            return Err(parse_error(idx));
        }
        let mut exponent: i64 = 0;
        if idx < bytes.len() && (bytes[idx] == b'e' || bytes[idx] == b'E') {
            idx += 1;
            let mut exp_negative = false;
            if idx < bytes.len() && (bytes[idx] == b'+' || bytes[idx] == b'-') {
                exp_negative = bytes[idx] == b'-';
                idx += 1;
            }
            let exp_start = idx;
            while idx < bytes.len() && bytes[idx].is_ascii_digit() {
                idx += 1;
            }
            if idx == exp_start {
                return Err(parse_error(idx));
            }
            exponent = trimmed[exp_start..idx]
                .parse::<i64>()
                .map_err(|_| parse_error(exp_start))?;
            if exponent.abs() > 10_000 {
                return Err(parse_error(exp_start));
            }
            if exp_negative {
                exponent = -exponent;
            }
        }
        if idx != bytes.len() {
            return Err(parse_error(idx));
        }

        let digits: String = int_digits.chars().chain(frac_digits.chars()).collect();
        let digits = digits.trim_start_matches('0');
        if digits.is_empty() {
            return Ok(Rational(malachite::Rational::from_signeds(0i64, 1i64)));
        }
        let numerator = Natural::from_str(digits).map_err(|_| parse_error(0))?;
        let net_exponent = exponent - frac_digits.len() as i64;
        let (numerator, denominator) = if net_exponent >= 0 {
            let factor = Natural::from(10u32).pow(net_exponent as u64);
            (numerator * factor, Natural::ONE)
        } else {
            let denominator = Natural::from(10u32).pow((-net_exponent) as u64);
            (numerator, denominator)
        };
        Ok(Rational(malachite::Rational::from_sign_and_naturals(
            !negative,
            numerator,
            denominator,
        )))
    }

    pub fn add(&self, other: &Self) -> Result<Self, CalcError> {
        // Malachite implements arithmetic for `&Rational`, so no clone
        // of either operand is needed.
        Ok(Rational(&self.0 + &other.0))
    }

    pub fn sub(&self, other: &Self) -> Result<Self, CalcError> {
        Ok(Rational(&self.0 - &other.0))
    }

    pub fn mul(&self, other: &Self) -> Result<Self, CalcError> {
        Ok(Rational(&self.0 * &other.0))
    }

    pub fn div(&self, other: &Self) -> Result<Self, CalcError> {
        if other.0 == malachite::Rational::ZERO {
            return Err(CalcError::DivisionByZero);
        }
        Ok(Rational(&self.0 / &other.0))
    }

    pub fn neg(&self) -> Self {
        Rational(-&self.0)
    }

    pub fn abs(&self) -> Self {
        if self.0 < malachite::Rational::ZERO {
            Rational(-&self.0)
        } else {
            self.clone()
        }
    }

    pub fn pow_int(&self, exp: i32) -> Result<Self, CalcError> {
        if self.0 == malachite::Rational::ZERO {
            if exp == 0 {
                return Err(CalcError::DomainError("0^0 is undefined".to_string()));
            }
            if exp < 0 {
                return Err(CalcError::DivisionByZero);
            }
        }
        Ok(Rational((&self.0).pow(exp as i64)))
    }

    pub fn is_integer(&self) -> bool {
        *self.0.denominator_ref() == 1
    }

    pub fn is_zero(&self) -> bool {
        self.0 == malachite::Rational::ZERO
    }

    pub fn is_one(&self) -> bool {
        self.0 == malachite::Rational::ONE
    }

    /// Exact value as an `i64`, or `None` when the rational is not an
    /// integer representable in `i64`. Uses malachite's `TryFrom`
    /// conversion directly instead of formatting and re-parsing.
    pub fn as_i64(&self) -> Option<i64> {
        i64::try_from(&self.0).ok()
    }

    pub fn to_real(&self, prec: Precision) -> Real {
        Real::from_rational(self, prec)
    }

    /// Round to the nearest integer, ties away from zero.
    pub fn round_to_integer(&self) -> Self {
        let half = Rational::from_i64(1, 2).expect("denominator 2 is non-zero");
        if self.0 < malachite::Rational::ZERO {
            Rational((&self.0 - &half.0).ceiling().into())
        } else {
            Rational((&self.0 + &half.0).floor().into())
        }
    }

    /// Greatest integer not greater than `self`.
    pub fn floor(&self) -> Self {
        Rational(self.0.clone().floor().into())
    }

    /// Smallest integer not less than `self`.
    pub fn ceil(&self) -> Self {
        Rational(self.0.clone().ceiling().into())
    }

    /// Integer part, toward zero.
    pub fn trunc(&self) -> Self {
        if self.0 < malachite::Rational::ZERO {
            self.ceil()
        } else {
            self.floor()
        }
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Rational {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.cmp(&other.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CalcError;

    #[test]
    fn rational_addition_is_exact() {
        let third = Rational::from_i64(1, 3).unwrap();
        let sixth = Rational::from_i64(1, 6).unwrap();
        assert_eq!(third.add(&sixth).unwrap().to_string(), "1/2");
    }

    #[test]
    fn rational_from_decimal_is_exact() {
        assert_eq!(
            Rational::from_decimal_str("2.5").unwrap().to_string(),
            "5/2"
        );
    }

    #[test]
    fn rational_division_by_zero() {
        assert_eq!(Rational::from_i64(1, 0), Err(CalcError::DivisionByZero));
    }

    #[test]
    fn real_default_precision_has_34_digits() {
        let third = Rational::from_i64(1, 3)
            .unwrap()
            .to_real(Precision::DEFAULT);
        let displayed = third.to_string();
        assert!(
            displayed.contains(&"3".repeat(30)),
            "expected at least 30 consecutive 3s in {displayed}"
        );
    }

    #[test]
    fn real_sin_pi_over_2_is_one() {
        let pi = Rational::from_decimal_str("3.141592653589793238462643383279502884")
            .unwrap()
            .to_real(Precision::DEFAULT);
        let two = Real::from_integer(2, Precision::DEFAULT);
        let pi_over_2 = pi.div(&two, Precision::DEFAULT).unwrap();
        let result = pi_over_2.sin(Precision::DEFAULT).unwrap();
        let one = Real::from_integer(1, Precision::DEFAULT);
        assert!(result.approx_eq(&one, 30));
    }

    #[test]
    fn real_rejects_non_finite() {
        assert_eq!(
            Real::from_f64(f64::INFINITY, Precision::DEFAULT),
            Err(CalcError::NonFiniteNumber)
        );
        assert_eq!(
            Real::from_f64(f64::NAN, Precision::DEFAULT),
            Err(CalcError::NonFiniteNumber)
        );
        assert_eq!(
            Real::from_f64(f64::NEG_INFINITY, Precision::DEFAULT),
            Err(CalcError::NonFiniteNumber)
        );
    }

    #[test]
    fn precision_out_of_range() {
        assert_eq!(
            Precision::from_digits(0),
            Err(CalcError::PrecisionOutOfRange(0))
        );
        assert_eq!(
            Precision::from_digits(201),
            Err(CalcError::PrecisionOutOfRange(201))
        );
        assert!(Precision::from_digits(1).is_ok());
        assert!(Precision::from_digits(200).is_ok());
    }

    #[test]
    fn real_division_by_zero_is_error() {
        let one = Real::from_integer(1, Precision::DEFAULT);
        let zero = Real::from_integer(0, Precision::DEFAULT);
        assert_eq!(
            one.div(&zero, Precision::DEFAULT),
            Err(CalcError::DivisionByZero)
        );
    }

    #[test]
    fn real_sqrt_of_negative_is_domain_error() {
        let minus_one = Real::from_integer(-1, Precision::DEFAULT);
        assert!(matches!(
            minus_one.sqrt(Precision::DEFAULT),
            Err(CalcError::DomainError(_))
        ));
    }

    #[test]
    fn real_pow_huge_integer_exponent_is_pow_too_large() {
        let base = Real::from_integer(2, Precision::DEFAULT);
        let exponent = Real::from_integer(2_000_000, Precision::DEFAULT);
        assert_eq!(
            base.pow(&exponent, Precision::DEFAULT),
            Err(CalcError::PowTooLarge)
        );
    }

    #[test]
    fn real_arithmetic_and_functions() {
        let prec = Precision::DEFAULT;
        let two = Real::from_integer(2, prec);
        let three = Real::from_integer(3, prec);
        assert!(two
            .add(&three, prec)
            .unwrap()
            .approx_eq(&Real::from_integer(5, prec), 30));
        assert!(three
            .sub(&two, prec)
            .unwrap()
            .approx_eq(&Real::from_integer(1, prec), 30));
        assert!(two
            .mul(&three, prec)
            .unwrap()
            .approx_eq(&Real::from_integer(6, prec), 30));
        assert!(two
            .pow(&Real::from_integer(10, prec), prec)
            .unwrap()
            .approx_eq(&Real::from_integer(1024, prec), 30));
        assert!(Real::from_integer(9, prec)
            .sqrt(prec)
            .unwrap()
            .approx_eq(&three, 30));
        assert!(Real::from_integer(0, prec)
            .exp(prec)
            .unwrap()
            .approx_eq(&Real::from_integer(1, prec), 30));
        assert!(Real::from_integer(1, prec)
            .ln(prec)
            .unwrap()
            .approx_eq(&Real::from_integer(0, prec), 30));
        assert!(Real::from_integer(100, prec)
            .log10(prec)
            .unwrap()
            .approx_eq(&two, 30));
        assert!(Real::from_integer(0, prec)
            .cos(prec)
            .unwrap()
            .approx_eq(&Real::from_integer(1, prec), 30));
        assert!(Real::from_integer(0, prec)
            .tan(prec)
            .unwrap()
            .approx_eq(&Real::from_integer(0, prec), 30));
        assert!(two
            .neg(prec)
            .unwrap()
            .approx_eq(&Real::from_integer(-2, prec), 30));
        assert_eq!(two.neg(prec).unwrap().abs().to_f64_lossy(), 2.0);
    }

    #[test]
    fn approx_eq_above_supported_precision_does_not_falsely_pass() {
        // Values differing only at the 40th decimal digit, built at
        // 60 digits so the difference survives construction.
        let prec = Precision::Digits(60);
        let one = Real::from_integer(1, prec);
        let decimal = format!("1.{}1", "0".repeat(39));
        let slightly_above_one = Rational::from_decimal_str(&decimal).unwrap().to_real(prec);
        assert_ne!(one, slightly_above_one);
        // Within a certifiable tolerance (30 < 40 digits of agreement).
        assert!(one.approx_eq(&slightly_above_one, 30));
        // Above the certifiable range (190 digits), only exact equality
        // passes — these differ, so this must be false, not a
        // downgrade to a coarser working precision.
        assert!(!one.approx_eq(&slightly_above_one, 191));
        assert!(!one.approx_eq(&slightly_above_one, 200));
        assert!(one.approx_eq(&one, 191));
    }

    #[test]
    fn approx_eq_huge_tol_digits_returns_promptly() {
        let one = Real::from_integer(1, Precision::DEFAULT);
        let two = Real::from_integer(2, Precision::DEFAULT);
        // Bounded: no power of ten proportional to the tolerance is
        // constructed, so these return immediately instead of hanging.
        assert!(!one.approx_eq(&two, 1_000_000));
        assert!(!one.approx_eq(&two, u32::MAX));
        assert!(one.approx_eq(&one, 1_000_000));
        assert!(one.approx_eq(&one, u32::MAX));
    }

    #[test]
    fn approx_eq_rejects_clearly_different_values() {
        let one = Real::from_integer(1, Precision::DEFAULT);
        let two = Real::from_integer(2, Precision::DEFAULT);
        let half = Real::from_integer(1, Precision::DEFAULT)
            .div(&two, Precision::DEFAULT)
            .unwrap();
        assert!(!one.approx_eq(&two, 30));
        assert!(!one.approx_eq(&half, 30));
        assert!(!one.approx_eq(&two, 1));
    }

    #[test]
    fn approx_eq_accepts_genuinely_close_pair() {
        // 1 vs 1 + 1e-35, built at 60 digits so the difference survives
        // construction; agreement to 35 digits is within tol 30.
        let prec = Precision::Digits(60);
        let one = Real::from_integer(1, prec);
        let decimal = format!("1.{}1", "0".repeat(34));
        let slightly_above_one = Rational::from_decimal_str(&decimal).unwrap().to_real(prec);
        assert_ne!(one, slightly_above_one);
        assert!(one.approx_eq(&slightly_above_one, 30));
    }

    #[test]
    fn rational_is_one_and_as_i64() {
        assert!(Rational::from_i64(1, 1).unwrap().is_one());
        assert!(Rational::from_i64(2, 2).unwrap().is_one());
        assert!(!Rational::from_i64(0, 1).unwrap().is_one());
        assert!(!Rational::from_i64(-1, 1).unwrap().is_one());
        assert!(!Rational::from_i64(1, 2).unwrap().is_one());
        assert_eq!(Rational::from_i64(-42, 1).unwrap().as_i64(), Some(-42));
        assert_eq!(Rational::from_i64(1, 2).unwrap().as_i64(), None);
        assert_eq!(Rational::from_i64(2, 2).unwrap().as_i64(), Some(1));
        // Out of i64 range: no truncation.
        assert_eq!(
            Rational::from_decimal_str("99999999999999999999999999")
                .unwrap()
                .as_i64(),
            None
        );
    }

    #[test]
    fn rational_pow_int_is_exact() {
        let two_thirds = Rational::from_i64(2, 3).unwrap();
        assert_eq!(two_thirds.pow_int(2).unwrap().to_string(), "4/9");
        assert_eq!(two_thirds.pow_int(-1).unwrap().to_string(), "3/2");
        let zero = Rational::from_i64(0, 1).unwrap();
        assert!(matches!(zero.pow_int(0), Err(CalcError::DomainError(_))));
        assert_eq!(zero.pow_int(-1), Err(CalcError::DivisionByZero));
    }
}
