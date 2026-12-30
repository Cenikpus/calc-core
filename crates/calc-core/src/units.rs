//! Unit definitions and compound-unit algebra.
//!
//! Single units map to an SI base unit with an exact rational
//! conversion factor (temperature is affine and handled specially
//! by callers). Compound units (`m/s`, `kg*m/s^2`) are represented
//! as exponent maps over base units plus a total scale factor.

use crate::error::CalcError;
use crate::number::Rational;
use std::collections::BTreeMap;

/// (dimension, base unit, factor to base unit, is_temperature)
pub fn base_info(name: &str) -> Option<(&'static str, &'static str, Rational, bool)> {
    let r = |n: i64, d: i64| Rational::from_i64(n, d).ok();
    Some(match name {
        // Length, base metre.
        "mm" => ("length", "m", r(1, 1000)?, false),
        "cm" => ("length", "m", r(1, 100)?, false),
        "m" => ("length", "m", r(1, 1)?, false),
        "km" => ("length", "m", r(1000, 1)?, false),
        "in" => ("length", "m", r(127, 5000)?, false),
        "ft" => ("length", "m", r(381, 1250)?, false),
        "yd" => ("length", "m", r(914, 3125)?, false),
        "mi" => ("length", "m", r(201_168, 125)?, false),
        // Mass, base kilogram.
        "mg" => ("mass", "kg", r(1, 1_000_000)?, false),
        "g" => ("mass", "kg", r(1, 1000)?, false),
        "kg" => ("mass", "kg", r(1, 1)?, false),
        "t" => ("mass", "kg", r(1000, 1)?, false),
        "oz" => ("mass", "kg", r(45_359_237, 1_600_000_000)?, false),
        "lb" => ("mass", "kg", r(45_359_237, 100_000_000)?, false),
        // Time, base second.
        "ms" => ("time", "s", r(1, 1000)?, false),
        "s" => ("time", "s", r(1, 1)?, false),
        "min" => ("time", "s", r(60, 1)?, false),
        "h" => ("time", "s", r(3600, 1)?, false),
        "d" => ("time", "s", r(86_400, 1)?, false),
        // Energy, base joule.
        "J" => ("energy", "J", r(1, 1)?, false),
        "kJ" => ("energy", "J", r(1000, 1)?, false),
        "cal" => ("energy", "J", r(527, 125)?, false),
        "kcal" => ("energy", "J", r(4184, 1)?, false),
        "Wh" => ("energy", "J", r(3600, 1)?, false),
        // Volume, base litre.
        "mL" => ("volume", "L", r(1, 1000)?, false),
        "L" => ("volume", "L", r(1, 1)?, false),
        // Temperature (affine; converted by callers).
        "K" => ("temperature", "K", r(1, 1)?, true),
        "C" => ("temperature", "K", r(1, 1)?, true),
        "F" => ("temperature", "K", r(1, 1)?, true),
        _ => return None,
    })
}

pub fn is_known_unit(name: &str) -> bool {
    base_info(name).is_some()
}

/// Canonical order for base units in compound strings.
const BASE_ORDER: [&str; 6] = ["m", "kg", "s", "K", "J", "L"];

/// Parse a compound unit string (`m/s`, `kg*m^2/s^2`) into an
/// exponent map over base units and a total conversion factor.
/// Returns `None` for unknown units or malformed syntax.
pub fn parse_compound(unit: &str) -> Option<(BTreeMap<String, i32>, Rational)> {
    if unit.is_empty() {
        return None;
    }
    let mut exponents: BTreeMap<String, i32> = BTreeMap::new();
    let mut factor = Rational::from_i64(1, 1).unwrap();
    let mut chars = unit.chars().peekable();
    let mut pending_sign: i32 = 1;
    while let Some(c) = chars.next() {
        if c == '*' {
            pending_sign = 1;
            continue;
        }
        if c == '/' {
            pending_sign = -1;
            continue;
        }
        let mut name = String::new();
        name.push(c);
        while let Some(&n) = chars.peek() {
            if n.is_ascii_alphanumeric() {
                name.push(chars.next().unwrap());
            } else {
                break;
            }
        }
        let (_dim, base_name, unit_factor, is_temp) = base_info(&name)?;
        if is_temp {
            return None; // Temperature does not combine.
        }
        let mut exp: i32 = 1;
        if chars.peek() == Some(&'^') {
            chars.next();
            let mut digits = String::new();
            let mut negative = false;
            if chars.peek() == Some(&'-') {
                negative = true;
                chars.next();
            }
            while let Some(&n) = chars.peek() {
                if n.is_ascii_digit() {
                    digits.push(chars.next().unwrap());
                } else {
                    break;
                }
            }
            exp = digits.parse().ok()?;
            if negative {
                exp = -exp;
            }
        }
        exp *= pending_sign;
        if exp == 0 {
            continue;
        }
        *exponents.entry(base_name.to_string()).or_insert(0) += exp;
        let scaled = if exp >= 0 {
            let mut f = Rational::from_i64(1, 1).unwrap();
            for _ in 0..exp {
                f = f.mul(&unit_factor).unwrap();
            }
            f
        } else {
            let mut f = Rational::from_i64(1, 1).unwrap();
            for _ in 0..-exp {
                f = f.div(&unit_factor).unwrap();
            }
            f
        };
        factor = factor.mul(&scaled).unwrap();
        pending_sign = 1;
    }
    exponents.retain(|_, e| *e != 0);
    Some((exponents, factor))
}

/// Format an exponent map as a canonical compound unit string
/// (`m/s`, `kg*m^2/s^2`), or `None` when the map is empty
/// (dimensionless).
pub fn format_compound(exponents: &BTreeMap<String, i32>) -> Option<String> {
    let mut numerator: Vec<String> = Vec::new();
    let mut denominator: Vec<String> = Vec::new();
    let mut push =
        |name: &str, e: i32, numerator: &mut Vec<String>, denominator: &mut Vec<String>| {
            if e > 0 {
                numerator.push(if e == 1 {
                    name.to_string()
                } else {
                    format!("{name}^{e}")
                });
            } else if e < 0 {
                denominator.push(if e == -1 {
                    name.to_string()
                } else {
                    format!("{name}^{}", -e)
                });
            }
        };
    for base in BASE_ORDER {
        if let Some(&e) = exponents.get(base) {
            push(base, e, &mut numerator, &mut denominator);
        }
    }
    for (name, e) in exponents {
        if !BASE_ORDER.contains(&name.as_str()) {
            push(name, *e, &mut numerator, &mut denominator);
        }
    }
    if numerator.is_empty() && denominator.is_empty() {
        return None;
    }
    if numerator.is_empty() {
        numerator.push("1".to_string());
    }
    let mut out = numerator.join("*");
    if !denominator.is_empty() {
        out.push('/');
        out.push_str(&denominator.join("*"));
    }
    Some(out)
}

/// Convert a temperature amount from `from` to kelvin (exact
/// rationals where possible; `F` uses the affine formula).
pub fn temperature_to_kelvin(amount: &Rational, from: &str) -> Result<Rational, CalcError> {
    match from {
        "K" => Ok(amount.clone()),
        "C" => amount.add(&Rational::from_i64(27315, 100).unwrap()),
        "F" => {
            let shifted = amount.sub(&Rational::from_i64(32, 1).unwrap())?;
            let kelvin_c = shifted.mul(&Rational::from_i64(5, 9).unwrap())?;
            kelvin_c.add(&Rational::from_i64(27315, 100).unwrap())
        }
        _ => Err(CalcError::DomainError(format!(
            "unknown temperature unit {from}"
        ))),
    }
}
