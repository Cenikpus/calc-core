//! Workspace persistence: save/restore a calculator session as JSON.
//!
//! Stack entries, variables, functions, and programs are stored as
//! expression/source strings (re-evaluated on load, so precision and
//! angle mode are restored exactly). Plots are stored as their
//! definition strings (`"function: expr"`, `"parametric: x, y"`,
//! `"polar: expr"`, `"implicit: expr"`, `"sequence: expr"`).

use crate::error::CalcError;
use crate::eval::{AngleMode, Context, Env, Value};
use crate::number::{Precision, Rational, Real};
use crate::stack::Calculator;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Workspace {
    pub stack: Vec<String>,
    pub variables: BTreeMap<String, String>,
    pub functions: BTreeMap<String, String>,
    pub programs: BTreeMap<String, String>,
    pub plots: Vec<String>,
    /// Decimal digits of precision, or 0 for `Precision::Double`.
    pub precision_digits: u32,
    /// "Radians" or "Degrees".
    pub angle_mode: String,
}

fn value_to_string(v: &Value) -> Result<String, CalcError> {
    match v {
        Value::Rational(r) => Ok(r.to_string()),
        Value::Real(r) => Ok(format!("Real({r})")),
        Value::Text(t) => Ok(format!("Text(\"{t}\")")),
        Value::Bool(b) => Ok(format!("Bool({b})")),
        Value::Complex(re, im) => Ok(format!("Complex({re}, {im})")),
        Value::Unit { amount, unit } => Ok(format!("Unit({}, {unit})", value_to_string(amount)?)),
        Value::Matrix(rows) => {
            let mut out = String::from("[");
            for (i, row) in rows.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push('[');
                for (j, cell) in row.iter().enumerate() {
                    if j > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&value_to_string(cell)?);
                }
                out.push(']');
            }
            out.push(']');
            Ok(out)
        }
    }
}

fn string_to_value(s: &str) -> Result<Value, CalcError> {
    if let Some(inner) = s.strip_prefix("Real(").and_then(|x| x.strip_suffix(')')) {
        return Ok(Value::Real(Real::from_decimal_str(inner)?));
    }
    if let Some(inner) = s.strip_prefix("Bool(").and_then(|x| x.strip_suffix(')')) {
        return match inner {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(CalcError::Parse {
                pos: 0,
                message: format!("invalid Bool value {s:?}"),
            }),
        };
    }
    if let Some(inner) = s
        .strip_prefix("Text(\"")
        .and_then(|x| x.strip_suffix("\")"))
    {
        return Ok(Value::Text(inner.to_string()));
    }
    if let Some(inner) = s.strip_prefix("Complex(").and_then(|x| x.strip_suffix(')')) {
        let (re, im) = inner.split_once(", ").ok_or_else(|| CalcError::Parse {
            pos: 0,
            message: format!("invalid Complex value {s:?}"),
        })?;
        return Ok(Value::Complex(
            Real::from_decimal_str(re)?,
            Real::from_decimal_str(im)?,
        ));
    }
    if let Some(inner) = s.strip_prefix("Unit(").and_then(|x| x.strip_suffix(')')) {
        // Format: "Unit(<amount>, <unit>)"; amounts may contain
        // commas only inside nested Unit/Complex forms, which we
        // do not persist, so the last ", " separates the unit.
        if let Some(idx) = inner.rfind(", ") {
            let (amount_str, unit) = inner.split_at(idx);
            return Ok(Value::Unit {
                amount: Box::new(string_to_value(amount_str)?),
                unit: unit[2..].to_string(),
            });
        }
        return Err(CalcError::Parse {
            pos: 0,
            message: format!("invalid Unit value {s:?}"),
        });
    }
    // Plain rational literal, or an expression to evaluate.
    if let Ok(r) = Rational::from_decimal_str(s) {
        return Ok(Value::Rational(r));
    }
    crate::eval::eval_str(s, &Env::new(), &Context::default())
}

impl Real {
    fn from_decimal_str(s: &str) -> Result<Self, CalcError> {
        let r = Rational::from_decimal_str(s)?;
        Ok(Self::from_rational(&r, Precision::Digits(200)))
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
    let mut stack = Vec::new();
    for v in &calc.stack {
        stack.push(value_to_string(v)?);
    }
    let mut variables = BTreeMap::new();
    for (name, value) in calc.env.variables() {
        variables.insert(name.clone(), value_to_string(value)?);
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
    for entry in &ws.stack {
        calc.stack.push(string_to_value(entry)?);
    }
    for (name, value) in &ws.variables {
        calc.env.define_variable(name, string_to_value(value)?);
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
    fn missing_file_is_io_error() {
        assert!(matches!(
            load_workspace("definitely-not-a-real-file-xyz.json"),
            Err(CalcError::Io(_))
        ));
    }
}
