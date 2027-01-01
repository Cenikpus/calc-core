//! Workspace persistence: save/restore a calculator session as JSON.
//!
//! Stack entries and variables are serialized as structured
//! [`StoredValue`] data (serde), not hand-rolled strings: `Real`
//! and `Rational` values keep their full decimal/fraction text and
//! are rebuilt at the workspace's own precision on load, and
//! `Text`/`Complex`/`Unit`/`Matrix` values round-trip without
//! prefix/suffix parsing. Functions and programs are stored as
//! their source strings and re-parsed on load. Plots are stored
//! as their definition strings (`"function: expr"`,
//! `"parametric: x, y"`, `"polar: expr"`, `"implicit: expr"`,
//! `"sequence: expr"`).

use crate::error::CalcError;
use crate::eval::{AngleMode, Value};
use crate::number::{Precision, Rational, Real};
use crate::stack::Calculator;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Workspace {
    pub stack: Vec<StoredValue>,
    pub variables: BTreeMap<String, StoredValue>,
    pub functions: BTreeMap<String, String>,
    pub programs: BTreeMap<String, String>,
    pub plots: Vec<String>,
    /// Decimal digits of precision, or 0 for `Precision::Double`.
    pub precision_digits: u32,
    /// "Radians" or "Degrees".
    pub angle_mode: String,
}

/// Serde representation of a [`Value`]. Numeric payloads are
/// decimal/fraction strings because `Rational` and `Real` wrap
/// malachite types that do not implement serde; the strings are
/// parsed strictly on load (no expression re-evaluation).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum StoredValue {
    /// Rational Display form: an integer or `num/den`.
    Rational(String),
    /// Real Display form (decimal, possibly with exponent).
    Real(String),
    Text(String),
    Bool(bool),
    Complex {
        re: String,
        im: String,
    },
    Unit {
        amount: Box<StoredValue>,
        unit: String,
    },
    Matrix(Vec<Vec<StoredValue>>),
    List(Vec<StoredValue>),
}

impl StoredValue {
    pub fn from_value(v: &Value) -> Self {
        match v {
            Value::Rational(r) => StoredValue::Rational(r.to_string()),
            Value::Real(r) => StoredValue::Real(r.to_string()),
            Value::Text(t) => StoredValue::Text(t.clone()),
            Value::Bool(b) => StoredValue::Bool(*b),
            Value::Complex(re, im) => StoredValue::Complex {
                re: re.to_string(),
                im: im.to_string(),
            },
            Value::Unit { amount, unit } => StoredValue::Unit {
                amount: Box::new(Self::from_value(amount)),
                unit: unit.clone(),
            },
            Value::Matrix(rows) => StoredValue::Matrix(
                rows.iter()
                    .map(|row| row.iter().map(Self::from_value).collect())
                    .collect(),
            ),
            Value::List(items) => StoredValue::List(items.iter().map(Self::from_value).collect()),
        }
    }

    pub fn to_value(&self, prec: Precision) -> Result<Value, CalcError> {
        fn parse_decimal(s: &str) -> Result<Rational, CalcError> {
            Rational::from_decimal_str(s)
        }
        fn parse_real(s: &str, prec: Precision) -> Result<Real, CalcError> {
            // Rebuild at the workspace precision, not a fixed
            // Digits(200).
            Ok(Real::from_rational(&parse_decimal(s)?, prec))
        }
        match self {
            StoredValue::Rational(s) => {
                if let Some((num, den)) = s.split_once('/') {
                    let n = parse_decimal(num)?;
                    let d = parse_decimal(den)?;
                    Ok(Value::Rational(n.div(&d)?))
                } else {
                    Ok(Value::Rational(parse_decimal(s)?))
                }
            }
            StoredValue::Real(s) => Ok(Value::Real(parse_real(s, prec)?)),
            StoredValue::Text(t) => Ok(Value::Text(t.clone())),
            StoredValue::Bool(b) => Ok(Value::Bool(*b)),
            StoredValue::Complex { re, im } => {
                Ok(Value::Complex(parse_real(re, prec)?, parse_real(im, prec)?))
            }
            StoredValue::Unit { amount, unit } => Ok(Value::Unit {
                amount: Box::new(amount.to_value(prec)?),
                unit: unit.clone(),
            }),
            StoredValue::Matrix(rows) => rows
                .iter()
                .map(|row| row.iter().map(|cell| cell.to_value(prec)).collect())
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Matrix),
            StoredValue::List(items) => items
                .iter()
                .map(|item| item.to_value(prec))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::List),
        }
    }
}

/// Save a workspace. Programs are stored only when their original
/// source is tracked by the caller — use
/// [`save_workspace_with_sources`] for that; this convenience form
/// records an empty program map (programs are then skipped on load).
pub fn save_workspace(path: &str, calc: &Calculator, plots: &[String]) -> Result<(), CalcError> {
    let workspace = capture_workspace(calc, plots)?;
    let json =
        serde_json::to_string_pretty(&workspace).map_err(|e| CalcError::Io(e.to_string()))?;
    fs::write(path, json).map_err(|e| CalcError::Io(e.to_string()))
}

/// Save, preserving program sources verbatim (name -> source string).
pub fn save_workspace_with_sources(
    path: &str,
    calc: &Calculator,
    plots: &[String],
    program_sources: &BTreeMap<String, String>,
) -> Result<(), CalcError> {
    let mut workspace = capture_workspace(calc, plots)?;
    workspace.programs = program_sources.clone();
    let json =
        serde_json::to_string_pretty(&workspace).map_err(|e| CalcError::Io(e.to_string()))?;
    fs::write(path, json).map_err(|e| CalcError::Io(e.to_string()))
}

fn capture_workspace(calc: &Calculator, plots: &[String]) -> Result<Workspace, CalcError> {
    let stack = calc.stack.iter().map(StoredValue::from_value).collect();
    let mut variables = BTreeMap::new();
    for (name, value) in calc.env.variables() {
        variables.insert(name.clone(), StoredValue::from_value(value));
    }
    let mut functions = BTreeMap::new();
    for (name, func) in calc.env.functions() {
        functions.insert(
            name.clone(),
            format!("{name}({}) = {}", func.params.join(", "), func.body),
        );
    }
    let programs = calc
        .env
        .program_sources()
        .iter()
        .filter(|(_, s)| !s.is_empty())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Ok(Workspace {
        stack,
        variables,
        functions,
        programs,
        plots: plots.to_vec(),
        precision_digits: match calc.ctx.precision {
            Precision::Double => 0,
            Precision::Digits(d) => d,
        },
        angle_mode: match calc.ctx.angle_mode {
            AngleMode::Radians => "Radians".to_string(),
            AngleMode::Degrees => "Degrees".to_string(),
        },
    })
}

#[allow(clippy::type_complexity)]
pub fn load_workspace(
    path: &str,
) -> Result<(Calculator, Vec<String>, BTreeMap<String, String>), CalcError> {
    let text = fs::read_to_string(path).map_err(|e| CalcError::Io(e.to_string()))?;
    let ws: Workspace = serde_json::from_str(&text).map_err(|e| CalcError::Io(e.to_string()))?;
    let mut calc = Calculator::new();
    calc.ctx.precision = if ws.precision_digits == 0 {
        Precision::Double
    } else {
        Precision::from_digits(ws.precision_digits)?
    };
    calc.ctx.angle_mode = match ws.angle_mode.as_str() {
        "Degrees" => AngleMode::Degrees,
        _ => AngleMode::Radians,
    };
    let prec = calc.ctx.precision;
    for entry in &ws.stack {
        calc.stack.push(entry.to_value(prec)?);
    }
    for (name, value) in &ws.variables {
        calc.env.define_variable(name, value.to_value(prec)?);
    }
    for source in ws.functions.values() {
        calc.define_function_from_str(source)?;
    }
    for source in ws.programs.values() {
        if !source.is_empty() {
            calc.define_program_from_str(source)?;
        }
    }
    Ok((calc, ws.plots, ws.programs))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::Value;
    use crate::number::Rational;

    fn temp_path(tag: &str) -> String {
        std::env::temp_dir()
            .join(format!("calc-core-workspace-{tag}.json"))
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn round_trip_preserves_state() {
        let mut calc = Calculator::new();
        calc.ctx.precision = Precision::Digits(34);
        calc.ctx.angle_mode = AngleMode::Degrees;
        calc.enter_expr("2 + 3 * 4").unwrap();
        calc.enter_expr("1/2").unwrap();
        calc.env
            .define_variable("x", Value::Rational(Rational::from_i64(7, 2).unwrap()));
        calc.define_function_from_str("f(x) = x ^ 2").unwrap();
        calc.define_program_from_str("sum: 0 STO:sum FOR k 1 5 RCL:sum RCL:k + STO:sum NEXT")
            .unwrap();
        let mut sources = BTreeMap::new();
        sources.insert(
            "sum".to_string(),
            "sum: 0 STO:sum FOR k 1 5 RCL:sum RCL:k + STO:sum NEXT".to_string(),
        );
        let plots = vec!["function: x ^ 2".to_string(), "polar: 1".to_string()];
        let path = temp_path("roundtrip");
        save_workspace_with_sources(&path, &calc, &plots, &sources).unwrap();
        let (mut loaded, loaded_plots, loaded_sources) = load_workspace(&path).unwrap();
        assert_eq!(
            loaded_sources.get("sum").map(String::as_str),
            Some(sources["sum"].as_str())
        );
        assert_eq!(loaded.stack.len(), 2);
        assert_eq!(loaded.stack[0].to_string(), "14");
        assert_eq!(loaded.stack[1].to_string(), "1/2");
        assert_eq!(loaded.ctx.precision, Precision::Digits(34));
        assert_eq!(loaded.ctx.angle_mode, AngleMode::Degrees);
        assert_eq!(loaded.env.lookup_variable("x").unwrap().to_string(), "7/2");
        assert_eq!(loaded.enter_expr("f(3)").unwrap().to_string(), "9");
        loaded.run_program("sum").unwrap();
        assert_eq!(loaded.env.lookup_variable("sum").unwrap().to_string(), "15");
        assert_eq!(loaded_plots, plots);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn round_trip_preserves_text_complex_unit_matrix() {
        let mut calc = Calculator::new();
        calc.ctx.precision = Precision::Digits(34);
        calc.env
            .define_variable("label", Value::Text("a)b, \"quoted\" (x)".to_string()));
        calc.env.define_variable(
            "z",
            Value::Complex(
                Rational::from_i64(3, 2)
                    .unwrap()
                    .to_real(Precision::Digits(34)),
                Rational::from_i64(-1, 4)
                    .unwrap()
                    .to_real(Precision::Digits(34)),
            ),
        );
        calc.env.define_variable(
            "d",
            Value::Unit {
                amount: Box::new(Value::Rational(Rational::from_i64(5, 1).unwrap())),
                unit: "m/s".to_string(),
            },
        );
        calc.env.define_variable(
            "m",
            Value::Matrix(vec![vec![
                Value::Rational(Rational::from_i64(1, 1).unwrap()),
                Value::Real(
                    Rational::from_i64(1, 3)
                        .unwrap()
                        .to_real(Precision::Digits(34)),
                ),
            ]]),
        );
        calc.env.define_variable("flag", Value::Bool(true));
        let path = temp_path("rich");
        save_workspace(&path, &calc, &[]).unwrap();
        let (loaded, _, _) = load_workspace(&path).unwrap();
        assert!(matches!(
            loaded.env.lookup_variable("label").unwrap(),
            Value::Text(ref t) if t == "a)b, \"quoted\" (x)"
        ));
        match loaded.env.lookup_variable("z").unwrap() {
            Value::Complex(re, im) => {
                assert!(re.approx_eq(
                    &Rational::from_i64(3, 2)
                        .unwrap()
                        .to_real(Precision::Digits(34)),
                    30
                ));
                assert!(im.approx_eq(
                    &Rational::from_i64(-1, 4)
                        .unwrap()
                        .to_real(Precision::Digits(34)),
                    30
                ));
            }
            other => panic!("expected Complex, got {other:?}"),
        }
        assert_eq!(
            loaded.env.lookup_variable("d").unwrap().to_string(),
            "5_m/s"
        );
        assert_eq!(
            loaded.env.lookup_variable("flag").unwrap().to_string(),
            "true"
        );
        match loaded.env.lookup_variable("m").unwrap() {
            Value::Matrix(rows) => {
                assert_eq!(rows[0][0].to_string(), "1");
                assert!(matches!(&rows[0][1], Value::Real(r) if r.approx_eq(
                    &Rational::from_i64(1, 3).unwrap().to_real(Precision::Digits(34)),
                    30
                )));
            }
            other => panic!("expected Matrix, got {other:?}"),
        }
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn round_trip_preserves_list() {
        let mut calc = Calculator::new();
        calc.env.define_variable(
            "xs",
            Value::List(vec![
                Value::Rational(Rational::from_i64(1, 1).unwrap()),
                Value::Rational(Rational::from_i64(2, 1).unwrap()),
                Value::Text("three".to_string()),
            ]),
        );
        let path = temp_path("list");
        save_workspace(&path, &calc, &[]).unwrap();
        let (loaded, _, _) = load_workspace(&path).unwrap();
        assert_eq!(
            loaded.env.lookup_variable("xs").unwrap().to_string(),
            "{1, 2, \"three\"}"
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn load_rejects_malformed_stored_real() {
        let path = temp_path("malformed");
        fs::write(
            &path,
            r#"{"stack":[{"Real":"not-a-number"}],"variables":{},"functions":{},"programs":{},"plots":[],"precision_digits":34,"angle_mode":"Radians"}"#,
        )
        .unwrap();
        assert!(load_workspace(&path).is_err());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn missing_file_is_io_error() {
        assert!(matches!(
            load_workspace("definitely-not-a-real-file-xyz.json"),
            Err(CalcError::Io(_))
        ));
    }

    fn write_and_load(tag: &str, contents: &str) -> Result<Calculator, CalcError> {
        let path = temp_path(tag);
        fs::write(&path, contents).unwrap();
        let result = load_workspace(&path).map(|(calc, _, _)| calc);
        let _ = fs::remove_file(&path);
        result
    }

    const EMPTY_WS: &str = r#"{"stack":[],"variables":{},"functions":{},"programs":{},"plots":[],"precision_digits":34,"angle_mode":"Radians"}"#;

    #[test]
    fn load_rejects_invalid_json_syntax() {
        for (tag, contents) in [
            ("badjson", "{not json"),
            ("empty", ""),
            ("truncated", r#"{"stack":[],"variables":"#),
            (
                "trailing",
                r#"{"stack":[],"variables":{},"functions":{},"programs":{},"plots":[],"precision_digits":34,"angle_mode":"Radians"} garbage"#,
            ),
        ] {
            assert!(
                write_and_load(tag, contents).is_err(),
                "expected load error for {tag}: {contents:?}"
            );
        }
        assert!(write_and_load("valid_empty", EMPTY_WS).is_ok());
    }

    #[test]
    fn load_rejects_wrong_field_types_and_missing_fields() {
        for (tag, contents) in [
            (
                "stack_string",
                r#"{"stack":"1","variables":{},"functions":{},"programs":{},"plots":[],"precision_digits":34,"angle_mode":"Radians"}"#,
            ),
            (
                "precision_string",
                r#"{"stack":[],"variables":{},"functions":{},"programs":{},"plots":[],"precision_digits":"34","angle_mode":"Radians"}"#,
            ),
            (
                "missing_plots",
                r#"{"stack":[],"variables":{},"functions":{},"programs":{},"precision_digits":34,"angle_mode":"Radians"}"#,
            ),
            (
                "unknown_variant",
                r#"{"stack":[{"Nope":"1"}],"variables":{},"functions":{},"programs":{},"plots":[],"precision_digits":34,"angle_mode":"Radians"}"#,
            ),
        ] {
            assert!(
                write_and_load(tag, contents).is_err(),
                "expected load error for {tag}"
            );
        }
    }

    #[test]
    fn load_rejects_out_of_range_precision() {
        for digits in [201, 99999] {
            let contents = format!(
                r#"{{"stack":[],"variables":{{}},"functions":{{}},"programs":{{}},"plots":[],"precision_digits":{digits},"angle_mode":"Radians"}}"#
            );
            assert!(
                matches!(
                    write_and_load(&format!("prec{digits}"), &contents),
                    Err(CalcError::PrecisionOutOfRange(_))
                ),
                "precision_digits {digits} must be PrecisionOutOfRange"
            );
        }
    }

    #[test]
    fn load_rejects_malformed_stored_values_and_sources() {
        for (tag, contents) in [
            (
                "rational_div_zero",
                r#"{"stack":[{"Rational":"1/0"}],"variables":{},"functions":{},"programs":{},"plots":[],"precision_digits":34,"angle_mode":"Radians"}"#,
            ),
            (
                "rational_garbage",
                r#"{"stack":[{"Rational":"abc"}],"variables":{},"functions":{},"programs":{},"plots":[],"precision_digits":34,"angle_mode":"Radians"}"#,
            ),
            (
                "bad_function",
                r#"{"stack":[],"variables":{},"functions":{"f":"not a definition"},"programs":{},"plots":[],"precision_digits":34,"angle_mode":"Radians"}"#,
            ),
            (
                "bad_program",
                r#"{"stack":[],"variables":{},"functions":{},"programs":{"p":"p: FOR"},"plots":[],"precision_digits":34,"angle_mode":"Radians"}"#,
            ),
        ] {
            assert!(
                write_and_load(tag, contents).is_err(),
                "expected load error for {tag}"
            );
        }
    }

    #[test]
    fn load_unknown_angle_mode_falls_back_to_radians() {
        let contents = EMPTY_WS.replace("Radians", "Grads");
        let calc = write_and_load("angle_grads", &contents).unwrap();
        assert_eq!(calc.ctx.angle_mode, AngleMode::Radians);
    }

    #[test]
    fn save_to_missing_directory_is_io_error() {
        let calc = Calculator::new();
        assert!(matches!(
            save_workspace("definitely-no-such-dir-xyz/ws.json", &calc, &[]),
            Err(CalcError::Io(_))
        ));
    }
}
