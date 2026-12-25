use crate::error::CalcError;
use crate::expr::{BinOp, Constant, Expr, UserFunction};
use crate::number::{Precision, Rational, Real};
use crate::parser;
use std::collections::HashMap;
use std::fmt;

/// A value produced by evaluating an expression.
#[derive(Debug, Clone)]
pub enum Value {
    Real(Real),
    Rational(Rational),
    Text(String),
    Bool(bool),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Real(value) => fmt::Display::fmt(value, f),
            Value::Rational(value) => fmt::Display::fmt(value, f),
            Value::Text(value) => fmt::Display::fmt(value, f),
            Value::Bool(value) => fmt::Display::fmt(value, f),
        }
    }
}

/// How angles are interpreted for `sin`, `cos`, and `tan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AngleMode {
    #[default]
    Radians,
    Degrees,
}

/// Evaluation settings: arithmetic precision and angle mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context {
    pub precision: Precision,
    pub angle_mode: AngleMode,
}

impl Default for Context {
    fn default() -> Self {
        Context {
            precision: Precision::DEFAULT,
            angle_mode: AngleMode::Radians,
        }
    }
}

/// Variable and user-function bindings consulted during evaluation.
#[derive(Debug, Clone, Default)]
pub struct Env {
    variables: HashMap<String, Value>,
    functions: HashMap<String, UserFunction>,
}

impl Env {
    pub fn new() -> Self {
        Env::default()
    }

    pub fn define_variable(&mut self, name: &str, value: Value) {
        self.variables.insert(name.to_string(), value);
    }

    pub fn define_function(&mut self, func: UserFunction) {
        self.functions.insert(func.name.clone(), func);
    }

    pub fn lookup_variable(&self, name: &str) -> Result<Value, CalcError> {
        self.variables
            .get(name)
            .cloned()
            .ok_or_else(|| CalcError::UndefinedVariable(name.to_string()))
    }

    fn lookup_function(&self, name: &str) -> Option<&UserFunction> {
        self.functions.get(name)
    }
}

const MAX_RECURSION_DEPTH: usize = 64;
const MAX_RATIONAL_POW_EXP: i64 = 10_000;

// 220 decimal digits each, so conversion is accurate at every
// supported precision (up to `Digits(200)`).
const PI_DECIMAL: &str = "3.1415926535897932384626433832795028841971693993751058209749445923078164062862089986280348253421170679821480865132823066470938446095505822317253594081284811174502841027019385211055596446229489549303819644288109756659334461";
const E_DECIMAL: &str = "2.7182818284590452353602874713526624977572470936999595749669676277240766303535475945713821785251664274274663919320030599218174135966290435729003342952605956307381323286279434907632338298807531952510190115738341879307021540";

fn constant_real(constant: Constant, ctx: &Context) -> Result<Real, CalcError> {
    let decimal = match constant {
        Constant::Pi => PI_DECIMAL,
        Constant::E => E_DECIMAL,
    };
    Ok(Rational::from_decimal_str(decimal)?.to_real(ctx.precision))
}

fn value_to_real(value: &Value, ctx: &Context) -> Result<Real, CalcError> {
    match value {
        Value::Rational(r) => Ok(Real::from_rational(r, ctx.precision)),
        Value::Real(r) => Ok(r.clone()),
        Value::Text(_) | Value::Bool(_) => Err(CalcError::DomainError(
            "non-numeric value in numeric operation".to_string(),
        )),
    }
}

fn arity_error(name: &str, expected: usize, got: usize) -> CalcError {
    CalcError::ArityMismatch {
        name: name.to_string(),
        expected,
        got,
    }
}

/// Evaluate `expr` against `env` under `ctx`.
pub fn eval(expr: &Expr, env: &Env, ctx: &Context) -> Result<Value, CalcError> {
    eval_inner(expr, env, ctx, 0)
}

/// Parse `input` and evaluate it against `env` under `ctx`.
pub fn eval_str(input: &str, env: &Env, ctx: &Context) -> Result<Value, CalcError> {
    eval(&parser::parse(input)?, env, ctx)
}

/// Fast `f64` evaluation for graphing preview sampling.
///
/// Numeric-only: numbers, constants, variables from `bindings`, binary
/// operations, negation, and the built-ins `sin`/`cos`/`tan`/`exp`/`ln`/
/// `log10`/`sqrt`/`abs` (trig honours `angle`). User functions and
/// non-numeric expressions are rejected with `CalcError::DomainError`
/// (or `UndefinedVariable` / `UndefinedFunction` / `DivisionByZero`
/// where applicable). Depth-guarded to avoid stack overflow on deeply
/// nested trees.
pub fn eval_f64(
    expr: &Expr,
    bindings: &std::collections::HashMap<String, f64>,
    angle: AngleMode,
) -> Result<f64, CalcError> {
    fn go(
        expr: &Expr,
        bindings: &std::collections::HashMap<String, f64>,
        angle: AngleMode,
        depth: usize,
    ) -> Result<f64, CalcError> {
        if depth > 256 {
            return Err(CalcError::RecursionLimit);
        }
        match expr {
            Expr::Number(r) => Ok(r.to_real(Precision::Double).to_f64_lossy()),
            Expr::Constant(Constant::Pi) => Ok(std::f64::consts::PI),
            Expr::Constant(Constant::E) => Ok(std::f64::consts::E),
            Expr::Variable(name) => bindings
                .get(name)
                .copied()
                .ok_or_else(|| CalcError::UndefinedVariable(name.clone())),
            Expr::Neg(operand) => Ok(-go(operand, bindings, angle, depth + 1)?),
            Expr::BinOp { op, lhs, rhs } => {
                let a = go(lhs, bindings, angle, depth + 1)?;
                let b = go(rhs, bindings, angle, depth + 1)?;
                match op {
                    BinOp::Add => Ok(a + b),
                    BinOp::Sub => Ok(a - b),
                    BinOp::Mul => Ok(a * b),
                    BinOp::Div => {
                        if b == 0.0 {
                            Err(CalcError::DivisionByZero)
                        } else {
                            Ok(a / b)
                        }
                    }
                    BinOp::Pow => Ok(a.powf(b)),
                }
            }
            Expr::Call { name, args } => match name.as_str() {
                "sin" | "cos" | "tan" | "exp" | "ln" | "log10" | "sqrt" | "abs" => {
                    if args.len() != 1 {
                        return Err(arity_error(name, 1, args.len()));
                    }
                    let arg = go(&args[0], bindings, angle, depth + 1)?;
                    let arg = if matches!(name.as_str(), "sin" | "cos" | "tan")
                        && angle == AngleMode::Degrees
                    {
                        arg.to_radians()
                    } else {
                        arg
                    };
                    let result = match name.as_str() {
                        "sin" => arg.sin(),
                        "cos" => arg.cos(),
                        "tan" => arg.tan(),
                        "exp" => arg.exp(),
                        "ln" => {
                            if arg <= 0.0 {
                                return Err(CalcError::DomainError(
                                    "ln of non-positive value".to_string(),
                                ));
                            }
                            arg.ln()
                        }
                        "log10" => {
                            if arg <= 0.0 {
                                return Err(CalcError::DomainError(
                                    "log10 of non-positive value".to_string(),
                                ));
                            }
                            arg.log10()
                        }
                        "sqrt" => {
                            if arg < 0.0 {
                                return Err(CalcError::DomainError(
                                    "sqrt of negative value".to_string(),
                                ));
                            }
                            arg.sqrt()
                        }
                        "abs" => arg.abs(),
                        _ => unreachable!(),
                    };
                    Ok(result)
                }
                _ => Err(CalcError::UndefinedFunction(name.clone())),
            },
        }
    }
    go(expr, bindings, angle, 0)
}

fn eval_inner(expr: &Expr, env: &Env, ctx: &Context, depth: usize) -> Result<Value, CalcError> {
    match expr {
        Expr::Number(r) => Ok(Value::Rational(r.clone())),
        Expr::Constant(constant) => Ok(Value::Real(constant_real(*constant, ctx)?)),
        Expr::Variable(name) => env.lookup_variable(name),
        Expr::Neg(operand) => match eval_inner(operand, env, ctx, depth)? {
            Value::Rational(r) => Ok(Value::Rational(r.neg())),
            Value::Real(r) => Ok(Value::Real(r.neg(ctx.precision)?)),
            _ => Err(CalcError::DomainError(
                "negation of non-numeric value".to_string(),
            )),
        },
        Expr::BinOp { op, lhs, rhs } => {
            let lhs = eval_inner(lhs, env, ctx, depth)?;
            let rhs = eval_inner(rhs, env, ctx, depth)?;
            eval_binop(*op, lhs, rhs, ctx)
        }
        Expr::Call { name, args } => eval_call(name, args, env, ctx, depth),
    }
}

fn eval_binop(op: BinOp, lhs: Value, rhs: Value, ctx: &Context) -> Result<Value, CalcError> {
    match op {
        BinOp::Pow => eval_pow(lhs, rhs, ctx),
        _ => {
            if let (Value::Rational(a), Value::Rational(b)) = (&lhs, &rhs) {
                let result = match op {
                    BinOp::Add => a.add(b)?,
                    BinOp::Sub => a.sub(b)?,
                    BinOp::Mul => a.mul(b)?,
                    BinOp::Div => a.div(b)?,
                    BinOp::Pow => unreachable!("Pow handled above"),
                };
                return Ok(Value::Rational(result));
            }
            let a = value_to_real(&lhs, ctx)?;
            let b = value_to_real(&rhs, ctx)?;
            let result = match op {
                BinOp::Add => a.add(&b, ctx.precision)?,
                BinOp::Sub => a.sub(&b, ctx.precision)?,
                BinOp::Mul => a.mul(&b, ctx.precision)?,
                BinOp::Div => a.div(&b, ctx.precision)?,
                BinOp::Pow => unreachable!("Pow handled above"),
            };
            Ok(Value::Real(result))
        }
    }
}

fn eval_pow(lhs: Value, rhs: Value, ctx: &Context) -> Result<Value, CalcError> {
    if let (Value::Rational(base), Value::Rational(exp)) = (&lhs, &rhs) {
        if exp.is_integer() {
            // An integer Rational displays as a plain integer, so this
            // recovers the exact exponent without a new Rational API.
            let exp_int: i64 = match exp.to_string().parse() {
                Ok(value) => value,
                Err(_) => return Err(CalcError::PowTooLarge),
            };
            // `unsigned_abs()` instead of `abs()`: `i64::MIN.abs()`
            // overflows.
            if exp_int.unsigned_abs() > MAX_RATIONAL_POW_EXP as u64 {
                return Err(CalcError::PowTooLarge);
            }
            return Ok(Value::Rational(base.pow_int(exp_int as i32)?));
        }
    }
    let base = value_to_real(&lhs, ctx)?;
    let exp = value_to_real(&rhs, ctx)?;
    Ok(Value::Real(base.pow(&exp, ctx.precision)?))
}

fn eval_call(
    name: &str,
    args: &[Expr],
    env: &Env,
    ctx: &Context,
    depth: usize,
) -> Result<Value, CalcError> {
    match name {
        "sin" | "cos" | "tan" | "exp" | "ln" | "log10" | "sqrt" | "abs" => {
            if args.len() != 1 {
                return Err(arity_error(name, 1, args.len()));
            }
            let arg = value_to_real(&eval_inner(&args[0], env, ctx, depth)?, ctx)?;
            let result = match name {
                "sin" => to_radians(arg, ctx)?.sin(ctx.precision)?,
                "cos" => to_radians(arg, ctx)?.cos(ctx.precision)?,
                "tan" => to_radians(arg, ctx)?.tan(ctx.precision)?,
                "exp" => arg.exp(ctx.precision)?,
                "ln" => arg.ln(ctx.precision)?,
                "log10" => arg.log10(ctx.precision)?,
                "sqrt" => arg.sqrt(ctx.precision)?,
                "abs" => arg.abs(),
                _ => unreachable!("builtin names checked above"),
            };
            Ok(Value::Real(result))
        }
        _ => {
            let func = match env.lookup_function(name) {
                Some(func) => func.clone(),
                None => return Err(CalcError::UndefinedFunction(name.to_string())),
            };
            if args.len() != func.params.len() {
                return Err(arity_error(name, func.params.len(), args.len()));
            }
            if depth >= MAX_RECURSION_DEPTH {
                return Err(CalcError::RecursionLimit);
            }
            let mut child = env.clone();
            for (param, arg) in func.params.iter().zip(args) {
                child.define_variable(param, eval_inner(arg, env, ctx, depth)?);
            }
            eval_inner(&func.body, &child, ctx, depth + 1)
        }
    }
}

fn to_radians(arg: Real, ctx: &Context) -> Result<Real, CalcError> {
    if ctx.angle_mode != AngleMode::Degrees {
        return Ok(arg);
    }
    let factor = constant_real(Constant::Pi, ctx)?
        .div(&Real::from_integer(180, ctx.precision), ctx.precision)?;
    arg.mul(&factor, ctx.precision)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CalcError;
    use crate::number::{Precision, Rational, Real};
    use crate::parser::parse_function_definition;

    fn ctx() -> Context {
        Context::default()
    }

    fn rational_str(value: Value) -> String {
        match value {
            Value::Rational(r) => r.to_string(),
            other => panic!("expected Rational, got {other:?}"),
        }
    }

    fn assert_real_approx_one(value: Value, prec: Precision) {
        match value {
            Value::Real(real) => {
                let one = Real::from_integer(1, prec);
                assert!(real.approx_eq(&one, 30), "expected approx 1, got {real}");
            }
            other => panic!("expected Real, got {other:?}"),
        }
    }

    #[test]
    fn arithmetic_precedence() {
        let value = eval_str("2 + 3 * 4", &Env::new(), &ctx()).unwrap();
        assert_eq!(rational_str(value), "14");
    }

    #[test]
    fn value_display_delegates_to_inner_value() {
        assert_eq!(
            Value::Rational(Rational::from_i64(1, 2).unwrap()).to_string(),
            "1/2"
        );
        assert!(Value::Real(Real::from_integer(3, Precision::DEFAULT))
            .to_string()
            .starts_with("3.000"));
        assert_eq!(Value::Text("hello".to_string()).to_string(), "hello");
        assert_eq!(Value::Bool(true).to_string(), "true");
        assert_eq!(Value::Bool(false).to_string(), "false");
    }

    #[test]
    fn rational_arithmetic_stays_exact() {
        let value = eval_str("1/3 + 1/6", &Env::new(), &ctx()).unwrap();
        assert_eq!(rational_str(value), "1/2");
    }

    #[test]
    fn variable_lookup() {
        let mut env = Env::new();
        env.define_variable("x", Value::Rational(Rational::from_i64(3, 1).unwrap()));
        let value = eval_str("x ^ 2", &env, &ctx()).unwrap();
        assert_eq!(rational_str(value), "9");
    }

    #[test]
    fn sin_pi_over_2() {
        let value = eval_str("sin(pi / 2)", &Env::new(), &ctx()).unwrap();
        assert_real_approx_one(value, Precision::DEFAULT);
    }

    #[test]
    fn degrees_mode() {
        let mut ctx = ctx();
        ctx.angle_mode = AngleMode::Degrees;
        let value = eval_str("sin(90)", &Env::new(), &ctx).unwrap();
        assert_real_approx_one(value, Precision::DEFAULT);
    }

    #[test]
    fn undefined_variable_errors() {
        assert!(matches!(
            eval_str("nosuchvar + 1", &Env::new(), &ctx()),
            Err(CalcError::UndefinedVariable(ref name)) if name == "nosuchvar"
        ));
    }

    #[test]
    fn domain_errors() {
        assert!(matches!(
            eval_str("sqrt(-1)", &Env::new(), &ctx()),
            Err(CalcError::DomainError(_))
        ));
        assert!(matches!(
            eval_str("ln(0)", &Env::new(), &ctx()),
            Err(CalcError::DomainError(_))
        ));
        assert!(matches!(
            eval_str("log10(0)", &Env::new(), &ctx()),
            Err(CalcError::DomainError(_))
        ));
        assert!(matches!(
            eval_str("log10(-2)", &Env::new(), &ctx()),
            Err(CalcError::DomainError(_))
        ));
    }

    #[test]
    fn division_by_zero_errors() {
        assert!(matches!(
            eval_str("1/0", &Env::new(), &ctx()),
            Err(CalcError::DivisionByZero)
        ));
    }

    #[test]
    fn user_function_call() {
        let mut env = Env::new();
        env.define_function(parse_function_definition("f(x) = x ^ 2").unwrap());
        let value = eval_str("f(3)", &env, &ctx()).unwrap();
        assert_eq!(rational_str(value), "9");
    }

    #[test]
    fn recursion_limit() {
        let mut env = Env::new();
        env.define_function(parse_function_definition("f(x) = f(x) + 1").unwrap());
        assert!(matches!(
            eval_str("f(1)", &env, &ctx()),
            Err(CalcError::RecursionLimit)
        ));
    }

    #[test]
    fn pow_right_associative_value() {
        let value = eval_str("2 ^ 3 ^ 2", &Env::new(), &ctx()).unwrap();
        assert_eq!(rational_str(value), "512");
    }

    #[test]
    fn pow_negative_integer_exponent_stays_exact() {
        let value = eval_str("2 ^ -3", &Env::new(), &ctx()).unwrap();
        assert_eq!(rational_str(value), "1/8");
    }

    #[test]
    fn pow_too_large() {
        assert!(matches!(
            eval_str("2 ^ 10001", &Env::new(), &ctx()),
            Err(CalcError::PowTooLarge)
        ));
        assert!(matches!(
            eval_str("2 ^ -10001", &Env::new(), &ctx()),
            Err(CalcError::PowTooLarge)
        ));
    }

    #[test]
    fn pow_i64_min_exponent_returns_pow_too_large_not_panic() {
        // i64::MIN has no positive counterpart, so `abs()` would
        // overflow; the guard must use `unsigned_abs()`, not `abs()`.
        assert!(matches!(
            eval_str("2 ^ -9223372036854775808", &Env::new(), &ctx()),
            Err(CalcError::PowTooLarge)
        ));
    }

    #[test]
    fn pow_non_integer_exponent_uses_real() {
        let value = eval_str("2 ^ 0.5", &Env::new(), &ctx()).unwrap();
        match value {
            Value::Real(real) => {
                let sqrt2 = Rational::from_i64(2, 1)
                    .unwrap()
                    .to_real(Precision::DEFAULT)
                    .sqrt(Precision::DEFAULT)
                    .unwrap();
                assert!(
                    real.approx_eq(&sqrt2, 30),
                    "expected approx sqrt(2), got {real}"
                );
            }
            other => panic!("expected Real, got {other:?}"),
        }
    }

    #[test]
    fn mixed_real_and_rational_coerces_to_real() {
        assert!(matches!(
            eval_str("1 + pi", &Env::new(), &ctx()),
            Ok(Value::Real(_))
        ));
        assert!(matches!(
            eval_str("2 * pi", &Env::new(), &ctx()),
            Ok(Value::Real(_))
        ));
    }

    #[test]
    fn undefined_function_errors() {
        assert!(matches!(
            eval_str("nosuch(1)", &Env::new(), &ctx()),
            Err(CalcError::UndefinedFunction(ref name)) if name == "nosuch"
        ));
    }

    #[test]
    fn arity_mismatch_for_user_and_builtin() {
        let mut env = Env::new();
        env.define_function(parse_function_definition("f(x) = x").unwrap());
        assert!(matches!(
            eval_str("f(1, 2)", &env, &ctx()),
            Err(CalcError::ArityMismatch { name, expected: 1, got: 2 }) if name == "f"
        ));
        assert!(matches!(
            eval_str("sin(1, 2)", &Env::new(), &ctx()),
            Err(CalcError::ArityMismatch { name, expected: 1, got: 2 }) if name == "sin"
        ));
    }

    #[test]
    fn builtins_force_real() {
        match eval_str("sqrt(9)", &Env::new(), &ctx()).unwrap() {
            Value::Real(real) => {
                assert!(real.approx_eq(&Real::from_integer(3, Precision::DEFAULT), 30))
            }
            other => panic!("expected Real, got {other:?}"),
        }
        match eval_str("abs(-3)", &Env::new(), &ctx()).unwrap() {
            Value::Real(real) => {
                assert!(real.approx_eq(&Real::from_integer(3, Precision::DEFAULT), 30))
            }
            other => panic!("expected Real, got {other:?}"),
        }
        match eval_str("log10(100)", &Env::new(), &ctx()).unwrap() {
            Value::Real(real) => {
                assert!(real.approx_eq(&Real::from_integer(2, Precision::DEFAULT), 30))
            }
            other => panic!("expected Real, got {other:?}"),
        }
    }

    #[test]
    fn neg_exact_and_real() {
        let value = eval_str("-1/2", &Env::new(), &ctx()).unwrap();
        assert_eq!(rational_str(value), "-1/2");
        assert!(matches!(
            eval_str("-pi", &Env::new(), &ctx()),
            Ok(Value::Real(_))
        ));
    }

    #[test]
    fn user_params_shadow_globals() {
        let mut env = Env::new();
        env.define_variable("x", Value::Rational(Rational::from_i64(100, 1).unwrap()));
        env.define_function(parse_function_definition("f(x) = x + 1").unwrap());
        let value = eval_str("f(5)", &env, &ctx()).unwrap();
        assert_eq!(rational_str(value), "6");
    }

    #[test]
    fn context_default() {
        let ctx = Context::default();
        assert_eq!(ctx.precision, Precision::DEFAULT);
        assert_eq!(ctx.angle_mode, AngleMode::Radians);
    }

    #[test]
    fn constant_e_is_accurate() {
        match eval_str("ln(e)", &Env::new(), &ctx()).unwrap() {
            Value::Real(real) => {
                assert!(real.approx_eq(&Real::from_integer(1, Precision::DEFAULT), 30))
            }
            other => panic!("expected Real, got {other:?}"),
        }
    }

    #[test]
    fn constants_accurate_at_digits_150() {
        let prec = Precision::from_digits(150).unwrap();
        let mut ctx = ctx();
        ctx.precision = prec;
        // sin(pi / 2) == 1 only to the precision of the pi literal: a
        // 100-digit literal would fail agreement at 140 digits.
        match eval_str("sin(pi / 2)", &Env::new(), &ctx).unwrap() {
            Value::Real(real) => {
                assert!(
                    real.approx_eq(&Real::from_integer(1, prec), 140),
                    "sin(pi / 2) not 1 to 140 digits at Digits(150): {real}"
                )
            }
            other => panic!("expected Real, got {other:?}"),
        }
        match eval_str("ln(e)", &Env::new(), &ctx).unwrap() {
            Value::Real(real) => {
                assert!(
                    real.approx_eq(&Real::from_integer(1, prec), 140),
                    "ln(e) not 1 to 140 digits at Digits(150): {real}"
                )
            }
            other => panic!("expected Real, got {other:?}"),
        }
    }

    #[test]
    fn real_division_by_zero() {
        assert!(matches!(
            eval_str("pi / 0", &Env::new(), &ctx()),
            Err(CalcError::DivisionByZero)
        ));
    }

    #[test]
    fn eval_f64_arithmetic_and_trig() {
        let mut bindings = std::collections::HashMap::new();
        bindings.insert("x".to_string(), 3.0);
        assert_eq!(
            eval_f64(
                &parser::parse("2 + 3 * 4").unwrap(),
                &bindings,
                AngleMode::Radians
            )
            .unwrap(),
            14.0
        );
        assert_eq!(
            eval_f64(
                &parser::parse("x ^ 2").unwrap(),
                &bindings,
                AngleMode::Radians
            )
            .unwrap(),
            9.0
        );
        let v = eval_f64(
            &parser::parse("sin(pi / 2)").unwrap(),
            &bindings,
            AngleMode::Radians,
        )
        .unwrap();
        assert!((v - 1.0).abs() < 1e-12, "sin(pi/2) = {v}");
        let v = eval_f64(
            &parser::parse("sin(90)").unwrap(),
            &bindings,
            AngleMode::Degrees,
        )
        .unwrap();
        assert!((v - 1.0).abs() < 1e-12, "sin(90 deg) = {v}");
    }

    #[test]
    fn eval_f64_errors() {
        let bindings = std::collections::HashMap::new();
        assert!(matches!(
            eval_f64(
                &parser::parse("nosuch + 1").unwrap(),
                &bindings,
                AngleMode::Radians
            ),
            Err(CalcError::UndefinedVariable(_))
        ));
        assert!(matches!(
            eval_f64(
                &parser::parse("1 / 0").unwrap(),
                &bindings,
                AngleMode::Radians
            ),
            Err(CalcError::DivisionByZero)
        ));
        assert!(matches!(
            eval_f64(
                &parser::parse("ln(-1)").unwrap(),
                &bindings,
                AngleMode::Radians
            ),
            Err(CalcError::DomainError(_))
        ));
        assert!(matches!(
            eval_f64(
                &parser::parse("nosuchfn(1)").unwrap(),
                &bindings,
                AngleMode::Radians
            ),
            Err(CalcError::UndefinedFunction(_))
        ));
    }
}
