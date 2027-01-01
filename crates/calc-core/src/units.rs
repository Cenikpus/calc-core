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
        "yd" => ("length", "m", r(1143, 1250)?, false),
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
        "cal" => ("energy", "J", r(523, 125)?, false),
        "kcal" => ("energy", "J", r(4184, 1)?, false),
        "Wh" => ("energy", "J", r(3600, 1)?, false),
        // Volume, base litre. US customary units are exact by
        // definition: 1 gal = 231 in^3, 1 in = 2.54 cm exactly.
        "mL" => ("volume", "L", r(1, 1000)?, false),
        "L" => ("volume", "L", r(1, 1)?, false),
        "floz" => ("volume", "L", r(473_176_473, 16_000_000_000)?, false),
        "cup" => ("volume", "L", r(473_176_473, 2_000_000_000)?, false),
        "pt" => ("volume", "L", r(473_176_473, 1_000_000_000)?, false),
        "qt" => ("volume", "L", r(473_176_473, 500_000_000)?, false),
        "gal" => ("volume", "L", r(473_176_473, 125_000_000)?, false),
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
        exp = exp.checked_mul(pending_sign)?;
        if exp.abs() > 64 {
            return None;
        }
        if exp == 0 {
            continue;
        }
        let entry = exponents.entry(base_name.to_string()).or_insert(0);
        *entry = entry.checked_add(exp)?;
        if entry.abs() > 64 {
            return None;
        }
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
    let push = |name: &str, e: i32, numerator: &mut Vec<String>, denominator: &mut Vec<String>| {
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

/// Convert a temperature amount from kelvin to `to` (exact
/// rationals; `F` uses the affine formula).
pub fn temperature_from_kelvin(amount: &Rational, to: &str) -> Result<Rational, CalcError> {
    match to {
        "K" => Ok(amount.clone()),
        "C" => amount.sub(&Rational::from_i64(27315, 100).unwrap()),
        "F" => {
            let celsius = amount.sub(&Rational::from_i64(27315, 100).unwrap())?;
            let fahrenheit = celsius.mul(&Rational::from_i64(9, 5).unwrap())?;
            fahrenheit.add(&Rational::from_i64(32, 1).unwrap())
        }
        _ => Err(CalcError::DomainError(format!(
            "unknown temperature unit {to}"
        ))),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn factor(name: &str) -> Rational {
        base_info(name).unwrap().2
    }

    #[test]
    fn base_info_conversion_factors() {
        assert_eq!(factor("yd"), Rational::from_i64(1143, 1250).unwrap());
        assert_eq!(factor("Wh"), Rational::from_i64(3600, 1).unwrap());
        assert_eq!(factor("kcal"), Rational::from_i64(4184, 1).unwrap());
        assert_eq!(factor("mL"), Rational::from_i64(1, 1000).unwrap());
        assert_eq!(factor("t"), Rational::from_i64(1000, 1).unwrap());
        assert_eq!(factor("mg"), Rational::from_i64(1, 1_000_000).unwrap());
        assert_eq!(factor("ms"), Rational::from_i64(1, 1000).unwrap());
        assert_eq!(factor("kJ"), Rational::from_i64(1000, 1).unwrap());
        assert_eq!(factor("d"), Rational::from_i64(86_400, 1).unwrap());
        assert_eq!(factor("in"), Rational::from_i64(127, 5000).unwrap());
        assert_eq!(factor("ft"), Rational::from_i64(381, 1250).unwrap());
        assert_eq!(factor("mi"), Rational::from_i64(201_168, 125).unwrap());
        assert_eq!(
            factor("oz"),
            Rational::from_i64(45_359_237, 1_600_000_000).unwrap()
        );
        assert_eq!(
            factor("lb"),
            Rational::from_i64(45_359_237, 100_000_000).unwrap()
        );
        assert_eq!(factor("cal"), Rational::from_i64(523, 125).unwrap());
        assert_eq!(factor("m"), Rational::from_i64(1, 1).unwrap());
        assert_eq!(factor("kg"), Rational::from_i64(1, 1).unwrap());
        assert!(base_info("foo").is_none());
        assert!(!is_known_unit("foo"));
        assert!(is_known_unit("yd"));
        // Dimensions / temperature flags.
        assert_eq!(base_info("yd").unwrap().0, "length");
        assert_eq!(base_info("Wh").unwrap().0, "energy");
        assert!(base_info("C").unwrap().3);
        assert!(!base_info("m").unwrap().3);
    }

    #[test]
    fn parse_compound_units() {
        let (exps, f) = parse_compound("m/s").unwrap();
        assert_eq!(exps.get("m"), Some(&1));
        assert_eq!(exps.get("s"), Some(&-1));
        assert_eq!(f, Rational::from_i64(1, 1).unwrap());
        let (exps, f) = parse_compound("kg*m^2/s^2").unwrap();
        assert_eq!(exps.get("kg"), Some(&1));
        assert_eq!(exps.get("m"), Some(&2));
        assert_eq!(exps.get("s"), Some(&-2));
        assert_eq!(f, Rational::from_i64(1, 1).unwrap());
        // km/h = (1000 m)/(3600 s) = 5/18 m/s.
        let (_, f) = parse_compound("km/h").unwrap();
        assert_eq!(f, Rational::from_i64(5, 18).unwrap());
        let (_, f) = parse_compound("cm^2").unwrap();
        assert_eq!(f, Rational::from_i64(1, 10_000).unwrap());
        let (_, f) = parse_compound("g").unwrap();
        assert_eq!(f, Rational::from_i64(1, 1000).unwrap());
        assert!(
            parse_compound("C/s").is_none(),
            "temperature must not combine"
        );
        assert!(parse_compound("foo").is_none());
        assert!(parse_compound("").is_none());
        assert!(parse_compound("m^").is_none());
    }

    #[test]
    fn format_compound_round_trip() {
        // format_compound emits bases in canonical BASE_ORDER
        // (m, kg, s, K, J, L), so kg*m^2/s^2 formats as m^2*kg/s^2;
        // re-parsing the formatted form is stable.
        for unit in ["m/s", "m^2*kg/s^2", "m"] {
            let (exps, _) = parse_compound(unit).unwrap();
            assert_eq!(format_compound(&exps).as_deref(), Some(unit), "{unit}");
        }
        // A denominator-only map formats with a `1` numerator, which
        // parse_compound does not accept back (pre-existing asymmetry).
        let (exps, _) = parse_compound("s^-1").unwrap();
        assert_eq!(format_compound(&exps).as_deref(), Some("1/s"));
        let (exps, _) = parse_compound("kg*m^2/s^2").unwrap();
        assert_eq!(format_compound(&exps).as_deref(), Some("m^2*kg/s^2"));
        let formatted = format_compound(&exps).unwrap();
        let (exps2, _) = parse_compound(&formatted).unwrap();
        assert_eq!(exps, exps2);
        let empty = BTreeMap::new();
        assert!(format_compound(&empty).is_none());
    }

    #[test]
    fn temperature_to_kelvin_exact() {
        let r = |n: i64, d: i64| Rational::from_i64(n, d).unwrap();
        assert_eq!(temperature_to_kelvin(&r(25, 1), "C").unwrap(), r(5963, 20));
        assert_eq!(temperature_to_kelvin(&r(32, 1), "F").unwrap(), r(5463, 20));
        assert_eq!(temperature_to_kelvin(&r(212, 1), "F").unwrap(), r(7463, 20));
        assert_eq!(temperature_to_kelvin(&r(0, 1), "K").unwrap(), r(0, 1));
        assert!(temperature_to_kelvin(&r(1, 1), "m").is_err());
    }

    #[test]
    fn every_factor_matches_its_exact_definition() {
        // Each factor must equal the exact decimal definition of the
        // unit (SI / US customary exact by definition). This guards
        // against digit-transposition typos in the table.
        let dec = |s: &str| Rational::from_decimal_str(s).unwrap();
        let cases: &[(&str, &str)] = &[
            ("mm", "0.001"),
            ("cm", "0.01"),
            ("m", "1"),
            ("km", "1000"),
            ("in", "0.0254"),
            ("ft", "0.3048"),
            ("yd", "0.9144"),
            ("mi", "1609.344"),
            ("mg", "0.000001"),
            ("g", "0.001"),
            ("kg", "1"),
            ("t", "1000"),
            ("oz", "0.028349523125"),
            ("lb", "0.45359237"),
            ("ms", "0.001"),
            ("s", "1"),
            ("min", "60"),
            ("h", "3600"),
            ("d", "86400"),
            ("J", "1"),
            ("kJ", "1000"),
            ("cal", "4.184"),
            ("kcal", "4184"),
            ("Wh", "3600"),
            ("mL", "0.001"),
            ("L", "1"),
            ("floz", "0.0295735295625"),
            ("cup", "0.2365882365"),
            ("pt", "0.473176473"),
            ("qt", "0.946352946"),
            ("gal", "3.785411784"),
        ];
        for (name, decimal) in cases {
            assert_eq!(factor(name), dec(decimal), "factor for {name}");
        }
    }

    #[test]
    fn unknown_units_are_rejected() {
        assert!(!is_known_unit("foo"));
        assert!(!is_known_unit(""));
        assert!(is_known_unit("m"));
        assert!(is_known_unit("km"));
        assert!(parse_compound("foo").is_none());
        assert!(parse_compound("").is_none());
        assert!(parse_compound("m/foo").is_none());
        assert!(parse_compound("foo/s").is_none());
        assert!(parse_compound("m/s").is_some());
    }

    #[test]
    fn temperature_round_trips_are_exact() {
        let r = |n: i64, d: i64| Rational::from_i64(n, d).unwrap();
        for (value, unit) in [
            (r(25, 1), "C"),
            (r(32, 1), "F"),
            (r(212, 1), "F"),
            (r(0, 1), "K"),
            (r(-40, 1), "C"),
        ] {
            let kelvin = temperature_to_kelvin(&value, unit).unwrap();
            assert_eq!(temperature_from_kelvin(&kelvin, unit).unwrap(), value);
            for other in ["K", "C", "F"] {
                let back =
                    temperature_from_kelvin(&temperature_to_kelvin(&value, unit).unwrap(), other)
                        .unwrap();
                assert_eq!(
                    temperature_to_kelvin(&back, other).unwrap(),
                    kelvin,
                    "{value} {unit} -> {other} -> K"
                );
            }
        }
    }

    #[test]
    fn parse_compound_huge_exponent_rejected() {
        assert!(parse_compound("m^2147483647").is_none());
        assert!(parse_compound("m^65").is_none());
        assert!(parse_compound("m^-65").is_none());
        assert!(parse_compound("m^64").is_some());
        // Accumulated exponents must also be checked.
        assert!(parse_compound("m^64*m^64").is_none());
    }
}
