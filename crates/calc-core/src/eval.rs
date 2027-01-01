use crate::error::CalcError;
use crate::expr::{BinOp, Constant, Expr, UserFunction};
use crate::number::{Precision, Rational, Real};
use crate::parser;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, OnceLock};

/// A value produced by evaluating an expression.
#[derive(Debug, Clone)]
pub enum Value {
    Real(Real),
    Rational(Rational),
    Text(String),
    Bool(bool),
    Matrix(Vec<Vec<Value>>),
    /// A one-dimensional list of values, `{1, 2, 3}`.
    List(Vec<Value>),
    Complex(Real, Real),
    /// A quantity: numeric amount in the named unit (e.g. `5_m`).
    Unit {
        amount: Box<Value>,
        unit: String,
    },
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Real(value) => fmt::Display::fmt(value, f),
            Value::Rational(value) => fmt::Display::fmt(value, f),
            Value::Text(value) => write!(f, "\"{value}\""),
            Value::Bool(value) => fmt::Display::fmt(value, f),
            Value::Matrix(rows) => {
                write!(f, "[")?;
                for (i, row) in rows.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "[")?;
                    for (j, cell) in row.iter().enumerate() {
                        if j > 0 {
                            write!(f, ", ")?;
                        }
                        fmt::Display::fmt(cell, f)?;
                    }
                    write!(f, "]")?;
                }
                write!(f, "]")
            }
            Value::List(items) => {
                write!(f, "{{")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    fmt::Display::fmt(item, f)?;
                }
                write!(f, "}}")
            }
            Value::Complex(re, im) => {
                if re.to_f64_lossy() == 0.0 {
                    write!(f, "{im}i")
                } else if im.to_f64_lossy() < 0.0 {
                    write!(f, "{re} - {}i", im.abs())
                } else {
                    write!(f, "{re} + {im}i")
                }
            }
            Value::Unit { amount, unit } => write!(f, "{amount}_{unit}"),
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
    programs: HashMap<String, crate::programs::Program>,
    program_sources: HashMap<String, String>,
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

    pub fn define_program(&mut self, program: crate::programs::Program) {
        self.programs.insert(program.name.clone(), program);
    }

    pub fn define_program_with_source(&mut self, program: crate::programs::Program, source: &str) {
        self.program_sources
            .insert(program.name.clone(), source.to_string());
        self.programs.insert(program.name.clone(), program);
    }

    pub fn program_sources(&self) -> &HashMap<String, String> {
        &self.program_sources
    }

    pub fn lookup_program(&self, name: &str) -> Option<&crate::programs::Program> {
        self.programs.get(name)
    }

    /// All stored programs, for persistence.
    pub fn programs(&self) -> &HashMap<String, crate::programs::Program> {
        &self.programs
    }

    /// All stored variables, for persistence.
    pub fn variables(&self) -> &HashMap<String, Value> {
        &self.variables
    }

    /// All stored user functions, for persistence.
    pub fn functions(&self) -> &HashMap<String, UserFunction> {
        &self.functions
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

    pub fn lookup_function_pub(&self, name: &str) -> Option<&UserFunction> {
        self.functions.get(name)
    }
}

const MAX_RECURSION_DEPTH: usize = 64;
/// Cap on `eval_inner` recursion depth (AST depth). Flat chains build
/// left-deep trees, so depth must be incremented on every recursive
/// descent, not only on user-function calls.
const MAX_EVAL_DEPTH: usize = 64;
const MAX_RATIONAL_POW_EXP: i64 = 10_000;

// 220 decimal digits each, so conversion is accurate at every
// supported precision (up to `Digits(200)`).
const PI_DECIMAL: &str = "3.1415926535897932384626433832795028841971693993751058209749445923078164062862089986280348253421170679821480865132823066470938446095505822317253594081284811174502841027019385211055596446229489549303819644288109756659334461";
const E_DECIMAL: &str = "2.7182818284590452353602874713526624977572470936999595749669676277240766303535475945713821785251664274274663919320030599218174135966290435729003342952605956307381323286279434907632338298807531952510190115738341879307021540";

// Physical constants (CODATA 2018). Exact by SI definition: c, h, kB,
// qe, NA. Others are measured values.
const SPEED_OF_LIGHT_DECIMAL: &str = "299792458";
const PLANCK_DECIMAL: &str = "6.62607015e-34";
const REDUCED_PLANCK_DECIMAL: &str = "1.054571817e-34";
const GRAVITATIONAL_DECIMAL: &str = "6.67430e-11";
const BOLTZMANN_DECIMAL: &str = "1.380649e-23";
const ELEMENTARY_CHARGE_DECIMAL: &str = "1.602176634e-19";
const AVOGADRO_DECIMAL: &str = "6.02214076e23";
const VACUUM_PERMITTIVITY_DECIMAL: &str = "8.8541878128e-12";
const VACUUM_PERMEABILITY_DECIMAL: &str = "1.25663706212e-6";
const ELECTRON_MASS_DECIMAL: &str = "9.1093837015e-31";

/// Cache of `pi`/`e` converted to `Real` at each requested precision.
/// Parsing a 220-digit decimal and converting it is comparatively
/// expensive, and trig calls hit this on every evaluation, so the
/// first conversion at a precision is cached and later calls clone
/// the cached `Real`.
static CONSTANT_CACHE: OnceLock<Mutex<HashMap<(Constant, Precision), Real>>> = OnceLock::new();

fn constant_real(constant: Constant, ctx: &Context) -> Result<Real, CalcError> {
    let cache = CONSTANT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(cached) = cache.get(&(constant, ctx.precision)) {
        return Ok(cached.clone());
    }
    let decimal = match constant {
        Constant::Pi => PI_DECIMAL,
        Constant::E => E_DECIMAL,
        Constant::SpeedOfLight => SPEED_OF_LIGHT_DECIMAL,
        Constant::Planck => PLANCK_DECIMAL,
        Constant::ReducedPlanck => REDUCED_PLANCK_DECIMAL,
        Constant::Gravitational => GRAVITATIONAL_DECIMAL,
        Constant::Boltzmann => BOLTZMANN_DECIMAL,
        Constant::ElementaryCharge => ELEMENTARY_CHARGE_DECIMAL,
        Constant::Avogadro => AVOGADRO_DECIMAL,
        Constant::VacuumPermittivity => VACUUM_PERMITTIVITY_DECIMAL,
        Constant::VacuumPermeability => VACUUM_PERMEABILITY_DECIMAL,
        Constant::ElectronMass => ELECTRON_MASS_DECIMAL,
    };
    let real = Rational::from_decimal_str(decimal)?.to_real(ctx.precision);
    cache.insert((constant, ctx.precision), real.clone());
    Ok(real)
}

fn value_to_real(value: &Value, ctx: &Context) -> Result<Real, CalcError> {
    match value {
        Value::Rational(r) => Ok(Real::from_rational(r, ctx.precision)),
        Value::Real(r) => Ok(r.clone()),
        Value::Text(_)
        | Value::Bool(_)
        | Value::Matrix(_)
        | Value::List(_)
        | Value::Complex(_, _)
        | Value::Unit { .. } => Err(CalcError::DomainError(
            "non-numeric value in numeric operation".to_string(),
        )),
    }
}

/// Whether `name` is a built-in function name that user functions
/// may not shadow.
pub fn is_builtin_name(name: &str) -> bool {
    matches!(
        name,
        "sin"
            | "cos"
            | "tan"
            | "sec"
            | "csc"
            | "cot"
            | "exp"
            | "ln"
            | "log10"
            | "sqrt"
            | "abs"
            | "asin"
            | "acos"
            | "atan"
            | "arcsec"
            | "arccsc"
            | "arccot"
            | "sinh"
            | "cosh"
            | "tanh"
            | "asinh"
            | "acosh"
            | "atanh"
            | "complex"
            | "re"
            | "im"
            | "conj"
            | "det"
            | "inv"
            | "transpose"
            | "trace"
            | "convert"
            | "mean"
            | "variance"
            | "stddev"
            | "median"
            | "sum"
            | "product"
            | "normpdf"
            | "normcdf"
            | "binompmf"
            | "poissonpmf"
            | "gcd"
            | "lcm"
            | "factorial"
            | "prime"
            | "pfact"
            | "erf"
            | "erfi"
            | "fresnels"
            | "fresnelc"
            | "ei"
            | "ci"
            | "si"
            | "gamma"
            | "digamma"
            | "lambertw"
            | "log"
            | "real"
            | "round"
            | "floor"
            | "ceil"
            | "trunc"
            | "sign"
            | "ipart"
            | "fpart"
            | "lpn1"
            | "remainder"
            | "mod"
            | "root"
            | "percent"
            | "pctchg"
            | "frac"
            | "npr"
            | "ncr"
            | "perm"
            | "comb"
            | "min"
            | "max"
            | "rand"
            | "randInt"
            | "randNorm"
            | "randBinom"
            | "invNorm"
            | "binomcdf"
            | "poissoncdf"
            | "geometpdf"
            | "geometcdf"
            | "expcdf"
            | "invExp"
            | "tcdf"
            | "invT"
            | "chi2cdf"
            | "invChi2"
            | "j0"
            | "j1"
            | "y0"
            | "y1"
            | "fnInt"
            | "nDeriv"
            | "fMin"
            | "fMax"
            | "identity"
            | "dim"
            | "row"
            | "col"
            | "eigenvalues"
            | "npv"
            | "irr"
            | "pmt"
            | "fv"
            | "pv"
            | "dms"
            | "todms"
            | "tobase"
            | "frombase"
            | "band"
            | "bor"
            | "bxor"
            | "bnot"
            | "shl"
            | "shr"
            | "list"
            | "length"
            | "get"
            | "put"
            | "append"
            | "concat"
            | "sort"
            | "reverse"
            | "seq"
            | "linreg"
            | "quadreg"
            | "expreg"
            | "lnreg"
            | "logreg"
            | "powreg"
            | "ztest"
            | "ttest"
            | "chisqtest"
    )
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
    eval_inner(expr, env, ctx, 0, &[])
}

/// Evaluate `expr` against `env` under `ctx`, with `bindings` shadowing
/// any same-named variables in `env` for the duration of the call.
/// This lets callers bind a temporary variable (e.g. an RPN operand)
/// without cloning the whole `Env`; bindings are searched in reverse
/// order, so a later binding wins, matching `define_variable`.
pub fn eval_with_bindings(
    expr: &Expr,
    env: &Env,
    ctx: &Context,
    bindings: &[(&str, Value)],
) -> Result<Value, CalcError> {
    eval_inner(expr, env, ctx, 0, bindings)
}

fn lookup_binding(bindings: &[(&str, Value)], name: &str) -> Option<Value> {
    bindings
        .iter()
        .rev()
        .find(|(bound, _)| *bound == name)
        .map(|(_, value)| value.clone())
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
            Expr::Constant(Constant::SpeedOfLight) => Ok(299_792_458.0),
            Expr::Constant(Constant::Planck) => Ok(6.626_070_15e-34),
            Expr::Constant(Constant::ReducedPlanck) => Ok(1.054_571_817e-34),
            Expr::Constant(Constant::Gravitational) => Ok(6.674_30e-11),
            Expr::Constant(Constant::Boltzmann) => Ok(1.380_649e-23),
            Expr::Constant(Constant::ElementaryCharge) => Ok(1.602_176_634e-19),
            Expr::Constant(Constant::Avogadro) => Ok(6.022_140_76e23),
            Expr::Constant(Constant::VacuumPermittivity) => Ok(8.854_187_812_8e-12),
            Expr::Constant(Constant::VacuumPermeability) => Ok(1.256_637_062_12e-6),
            Expr::Constant(Constant::ElectronMass) => Ok(9.109_383_701_5e-31),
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
                    BinOp::Pow => {
                        if a == 0.0 && b == 0.0 {
                            return Err(CalcError::DomainError("0^0 is undefined".to_string()));
                        }
                        if a == 0.0 && b < 0.0 {
                            return Err(CalcError::DivisionByZero);
                        }
                        if a < 0.0 && b.fract() != 0.0 {
                            return Err(CalcError::DomainError(
                                "negative base to a fractional power".to_string(),
                            ));
                        }
                        let result = a.powf(b);
                        if !result.is_finite() {
                            return Err(CalcError::NonFiniteNumber);
                        }
                        Ok(result)
                    }
                }
            }
            Expr::Call { name, args } => match name.as_str() {
                "min" | "max" => {
                    if args.len() < 2 {
                        return Err(arity_error(name, 2, args.len()));
                    }
                    let mut best = go(&args[0], bindings, angle, depth + 1)?;
                    for arg in &args[1..] {
                        let v = go(arg, bindings, angle, depth + 1)?;
                        if (name == "min" && v < best) || (name == "max" && v > best) {
                            best = v;
                        }
                    }
                    Ok(best)
                }
                "npr" | "perm" | "ncr" | "comb" => {
                    if args.len() != 2 {
                        return Err(arity_error(name, 2, args.len()));
                    }
                    let n = go(&args[0], bindings, angle, depth + 1)?;
                    let r = go(&args[1], bindings, angle, depth + 1)?;
                    if !n.is_finite()
                        || !r.is_finite()
                        || n.fract() != 0.0
                        || r.fract() != 0.0
                        || !(0.0..=200.0).contains(&n)
                        || !(0.0..=n).contains(&r)
                    {
                        return Err(CalcError::DomainError(
                            "nPr/nCr requires 0 <= r <= n <= 200".to_string(),
                        ));
                    }
                    let (n, r) = (n as i64, r as i64);
                    let mut acc = 1.0f64;
                    if matches!(name.as_str(), "npr" | "perm") {
                        for i in 0..r {
                            acc *= (n - i) as f64;
                        }
                    } else {
                        let r = r.min(n - r);
                        for i in 1..=r {
                            acc *= (n - r + i) as f64;
                            acc /= i as f64;
                        }
                    }
                    if !acc.is_finite() {
                        return Err(CalcError::NonFiniteNumber);
                    }
                    Ok(acc)
                }
                "remainder" | "mod" => {
                    if args.len() != 2 {
                        return Err(arity_error(name, 2, args.len()));
                    }
                    let a = go(&args[0], bindings, angle, depth + 1)?;
                    let b = go(&args[1], bindings, angle, depth + 1)?;
                    if b == 0.0 {
                        return Err(CalcError::DivisionByZero);
                    }
                    Ok(a - b * (a / b).floor())
                }
                "root" => {
                    if args.len() != 2 {
                        return Err(arity_error("root", 2, args.len()));
                    }
                    let x = go(&args[0], bindings, angle, depth + 1)?;
                    let n = go(&args[1], bindings, angle, depth + 1)?;
                    if n == 0.0 || n.fract() != 0.0 {
                        return Err(CalcError::DomainError(
                            "root index must be a non-zero integer".to_string(),
                        ));
                    }
                    if x < 0.0 && n % 2.0 == 0.0 {
                        return Err(CalcError::DomainError(
                            "even root of a negative number".to_string(),
                        ));
                    }
                    let result = if x < 0.0 {
                        -((-x).powf(1.0 / n))
                    } else {
                        x.powf(1.0 / n)
                    };
                    if !result.is_finite() {
                        return Err(CalcError::NonFiniteNumber);
                    }
                    Ok(result)
                }
                "percent" | "pctchg" => {
                    if args.len() != 2 {
                        return Err(arity_error(name, 2, args.len()));
                    }
                    let a = go(&args[0], bindings, angle, depth + 1)?;
                    let b = go(&args[1], bindings, angle, depth + 1)?;
                    if name == "percent" {
                        Ok(a * b / 100.0)
                    } else {
                        if b == 0.0 {
                            return Err(CalcError::DivisionByZero);
                        }
                        Ok((a - b) / b * 100.0)
                    }
                }
                "frac" => {
                    if args.len() != 1 {
                        return Err(arity_error("frac", 1, args.len()));
                    }
                    let x = go(&args[0], bindings, angle, depth + 1)?;
                    let rational = Rational::from_decimal_str(&x.to_string()).map_err(|_| {
                        CalcError::DomainError("frac() expects a numeric value".to_string())
                    })?;
                    Ok(frac_approx(&rational, 1000)
                        .to_string()
                        .parse()
                        .unwrap_or(x))
                }
                // `round(x)` / `round(x, n)`: nearest integer, or
                // `n` decimal places (negative `n` = tens/hundreds).
                // Ties go away from zero.
                "round" => {
                    if !(1..=2).contains(&args.len()) {
                        return Err(arity_error("round", 1, args.len()));
                    }
                    let x = go(&args[0], bindings, angle, depth + 1)?;
                    let places: i64 = if args.len() == 2 {
                        let p = go(&args[1], bindings, angle, depth + 1)?;
                        if !p.is_finite() || p.fract() != 0.0 {
                            return Err(CalcError::DomainError(
                                "round places must be an integer".to_string(),
                            ));
                        }
                        p as i64
                    } else {
                        0
                    };
                    if !(-200..=200).contains(&places) {
                        return Err(CalcError::DomainError(
                            "round places out of range (-200..=200)".to_string(),
                        ));
                    }
                    let factor = 10f64.powi(places as i32);
                    let scaled = x * factor;
                    let rounded = if scaled >= 0.0 {
                        (scaled + 0.5).floor()
                    } else {
                        (scaled - 0.5).ceil()
                    };
                    let result = rounded / factor;
                    if !result.is_finite() {
                        return Err(CalcError::NonFiniteNumber);
                    }
                    Ok(result)
                }
                // `real(x)` is a no-op in f64: every value is real.
                "real" => {
                    if args.len() != 1 {
                        return Err(arity_error("real", 1, args.len()));
                    }
                    go(&args[0], bindings, angle, depth + 1)
                }
                // `log`: natural log, optionally to a given base.
                // (The parser rewrites `log(...)` to `ln`; this arm
                // covers directly-constructed expressions.)
                "log" => match args.len() {
                    1 => {
                        let arg = go(&args[0], bindings, angle, depth + 1)?;
                        if arg <= 0.0 {
                            return Err(CalcError::DomainError(
                                "log of non-positive value".to_string(),
                            ));
                        }
                        Ok(arg.ln())
                    }
                    2 => {
                        let x = go(&args[0], bindings, angle, depth + 1)?;
                        let base = go(&args[1], bindings, angle, depth + 1)?;
                        if x <= 0.0 || base <= 0.0 || base == 1.0 {
                            return Err(CalcError::DomainError(
                                "log of non-positive value or base 1".to_string(),
                            ));
                        }
                        Ok(x.ln() / base.ln())
                    }
                    _ => Err(arity_error("log", 1, args.len())),
                },
                "sin" | "cos" | "tan" | "sec" | "csc" | "cot" | "exp" | "ln" | "log10" | "sqrt"
                | "abs" | "floor" | "ceil" | "trunc" | "sign" | "ipart" | "fpart" | "lpn1"
                | "asin" | "acos" | "atan" | "arcsec" | "arccsc" | "arccot" | "sinh" | "cosh"
                | "tanh" | "asinh" | "acosh" | "atanh" | "erf" | "erfi" | "fresnels"
                | "fresnelc" | "ei" | "ci" | "si" | "gamma" | "digamma" | "lambertw" | "j0"
                | "j1" | "y0" | "y1" => {
                    if args.len() != 1 {
                        return Err(arity_error(name, 1, args.len()));
                    }
                    let arg = go(&args[0], bindings, angle, depth + 1)?;
                    let arg =
                        if matches!(name.as_str(), "sin" | "cos" | "tan" | "sec" | "csc" | "cot")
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
                        "sec" => {
                            if arg.cos() == 0.0 {
                                return Err(CalcError::DomainError(
                                    "sec of odd multiple of pi/2".to_string(),
                                ));
                            }
                            1.0 / arg.cos()
                        }
                        "csc" => {
                            if arg.sin() == 0.0 {
                                return Err(CalcError::DomainError(
                                    "csc of multiple of pi".to_string(),
                                ));
                            }
                            1.0 / arg.sin()
                        }
                        "cot" => {
                            if arg.sin() == 0.0 {
                                return Err(CalcError::DomainError(
                                    "cot of multiple of pi".to_string(),
                                ));
                            }
                            arg.cos() / arg.sin()
                        }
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
                        "floor" => arg.floor(),
                        "ceil" => arg.ceil(),
                        "trunc" => arg.trunc(),
                        "sign" => {
                            if arg.is_sign_negative() {
                                -1.0
                            } else if arg == 0.0 {
                                0.0
                            } else {
                                1.0
                            }
                        }
                        "ipart" => arg.trunc(),
                        "fpart" => arg - arg.trunc(),
                        "lpn1" => arg.ln_1p(),
                        "asin" => {
                            if arg < -1.0 || arg > 1.0 {
                                return Err(CalcError::DomainError(
                                    "asin argument out of range".to_string(),
                                ));
                            }
                            arg.asin()
                        }
                        "acos" => {
                            if arg < -1.0 || arg > 1.0 {
                                return Err(CalcError::DomainError(
                                    "acos argument out of range".to_string(),
                                ));
                            }
                            arg.acos()
                        }
                        "atan" => arg.atan(),
                        "arcsec" => {
                            if arg.abs() < 1.0 {
                                return Err(CalcError::DomainError(
                                    "arcsec argument with |x| < 1".to_string(),
                                ));
                            }
                            (1.0 / arg).acos()
                        }
                        "arccsc" => {
                            if arg.abs() < 1.0 {
                                return Err(CalcError::DomainError(
                                    "arccsc argument with |x| < 1".to_string(),
                                ));
                            }
                            (1.0 / arg).asin()
                        }
                        "arccot" => {
                            if arg == 0.0 {
                                return Err(CalcError::DomainError("arccot of 0".to_string()));
                            }
                            let result = (1.0 / arg).atan();
                            if arg < 0.0 {
                                result + std::f64::consts::PI
                            } else {
                                result
                            }
                        }
                        "sinh" => arg.sinh(),
                        "cosh" => arg.cosh(),
                        "tanh" => arg.tanh(),
                        "asinh" => arg.asinh(),
                        "acosh" => {
                            if arg < 1.0 {
                                return Err(CalcError::DomainError(
                                    "acosh argument < 1".to_string(),
                                ));
                            }
                            arg.acosh()
                        }
                        "atanh" => {
                            if arg <= -1.0 || arg >= 1.0 {
                                return Err(CalcError::DomainError(
                                    "atanh argument out of range".to_string(),
                                ));
                            }
                            arg.atanh()
                        }
                        "erf" => crate::special::erf_f64(arg),
                        "erfi" => crate::special::erfi_f64(arg),
                        "fresnels" => crate::special::fresnels_f64(arg),
                        "fresnelc" => crate::special::fresnelc_f64(arg),
                        "ei" => crate::special::ei_f64(arg),
                        "ci" => crate::special::ci_f64(arg)?,
                        "si" => crate::special::si_f64(arg),
                        "gamma" => crate::special::gamma_f64(arg)?,
                        "lambertw" => crate::special::lambertw_f64(arg)?,
                        "digamma" => crate::special::digamma_f64(arg)?,
                        "j0" => crate::special::bessel_j0_f64(arg),
                        "j1" => crate::special::bessel_j1_f64(arg),
                        "y0" => crate::special::bessel_y0_f64(arg)?,
                        "y1" => crate::special::bessel_y1_f64(arg)?,
                        _ => unreachable!(),
                    };
                    let result = if matches!(
                        name.as_str(),
                        "asin" | "acos" | "atan" | "arcsec" | "arccsc" | "arccot"
                    ) && angle == AngleMode::Degrees
                    {
                        result.to_degrees()
                    } else {
                        result
                    };
                    if result.is_nan() {
                        return Err(CalcError::DomainError(format!(
                            "{name} of out-of-domain argument"
                        )));
                    }
                    if result.is_infinite() {
                        return Err(CalcError::NonFiniteNumber);
                    }
                    Ok(result)
                }
                _ => Err(CalcError::UndefinedFunction(name.clone())),
            },
            Expr::Text(_) | Expr::Matrix(_) | Expr::Unit(..) => Err(CalcError::DomainError(
                "non-numeric expression in f64 evaluation".to_string(),
            )),
        }
    }
    go(expr, bindings, angle, 0)
}

fn eval_inner(
    expr: &Expr,
    env: &Env,
    ctx: &Context,
    depth: usize,
    bindings: &[(&str, Value)],
) -> Result<Value, CalcError> {
    if depth > MAX_EVAL_DEPTH {
        return Err(CalcError::RecursionLimit);
    }
    match expr {
        Expr::Number(r) => Ok(Value::Rational(r.clone())),
        Expr::Constant(constant) => Ok(Value::Real(constant_real(*constant, ctx)?)),
        Expr::Variable(name) => match lookup_binding(bindings, name) {
            Some(value) => Ok(value),
            None => env.lookup_variable(name),
        },
        Expr::Neg(operand) => match eval_inner(operand, env, ctx, depth + 1, bindings)? {
            Value::Rational(r) => Ok(Value::Rational(r.neg())),
            Value::Real(r) => Ok(Value::Real(r.neg(ctx.precision)?)),
            Value::Complex(re, im) => Ok(Value::Complex(
                re.neg(ctx.precision)?,
                im.neg(ctx.precision)?,
            )),
            _ => Err(CalcError::DomainError(
                "negation of non-numeric value".to_string(),
            )),
        },
        Expr::BinOp { op, lhs, rhs } => {
            let lhs = eval_inner(lhs, env, ctx, depth + 1, bindings)?;
            let rhs = eval_inner(rhs, env, ctx, depth + 1, bindings)?;
            eval_binop(*op, lhs, rhs, ctx)
        }
        Expr::Call { name, args } => eval_call(name, args, env, ctx, depth + 1, bindings),
        Expr::Unit(amount, unit) => {
            let amount = eval_inner(amount, env, ctx, depth + 1, bindings)?;
            if !matches!(amount, Value::Rational(_) | Value::Real(_)) {
                return Err(CalcError::DomainError(
                    "unit amount must be numeric".to_string(),
                ));
            }
            if crate::units::parse_compound(unit).is_none()
                && !crate::units::base_info(unit)
                    .map(|(_, _, _, t)| t)
                    .unwrap_or(false)
            {
                return Err(CalcError::DomainError(format!("unknown unit {unit}")));
            }
            Ok(Value::Unit {
                amount: Box::new(amount),
                unit: unit.clone(),
            })
        }
        Expr::Text(text) => Ok(Value::Text(text.clone())),
        Expr::Matrix(rows) => {
            if rows.is_empty() || rows.iter().any(|r| r.is_empty()) {
                return Err(CalcError::DomainError(
                    "matrix must have at least one row and one column".to_string(),
                ));
            }
            if rows.iter().any(|r| r.len() != rows[0].len()) {
                return Err(CalcError::DomainError(
                    "ragged matrix: all rows must have the same length".to_string(),
                ));
            }
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let mut evaluated = Vec::with_capacity(row.len());
                for cell in row {
                    evaluated.push(eval_inner(cell, env, ctx, depth + 1, bindings)?);
                }
                out.push(evaluated);
            }
            Ok(Value::Matrix(out))
        }
    }
}

fn eval_binop(op: BinOp, lhs: Value, rhs: Value, ctx: &Context) -> Result<Value, CalcError> {
    if matches!(
        lhs,
        Value::Matrix(_) | Value::Complex(_, _) | Value::Unit { .. }
    ) || matches!(
        rhs,
        Value::Matrix(_) | Value::Complex(_, _) | Value::Unit { .. }
    ) {
        return eval_binop_matrix_complex(op, lhs, rhs, ctx);
    }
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
            // Convert directly from the Rational (no Display round-trip);
            // `None` means the exponent does not fit in i64, which is
            // certainly beyond the cap below.
            let exp_int: i64 = match exp.as_i64() {
                Some(value) => value,
                None => return Err(CalcError::PowTooLarge),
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

fn integer_exponent(v: &Value) -> Option<i32> {
    match v {
        Value::Rational(r) => r.as_i64().and_then(|n| i32::try_from(n).ok()),
        Value::Real(r) => {
            let f = r.to_f64_lossy();
            if f.fract() == 0.0 && f.abs() <= i32::MAX as f64 {
                Some(f as i32)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn complex_mul(
    a: &Real,
    b: &Real,
    c: &Real,
    d: &Real,
    prec: Precision,
) -> Result<(Real, Real), CalcError> {
    // (a + bi) * (c + di) = (ac - bd) + (ad + bc)i
    Ok((
        a.mul(c, prec)?.sub(&b.mul(d, prec)?, prec)?,
        a.mul(d, prec)?.add(&b.mul(c, prec)?, prec)?,
    ))
}

fn complex_pow(re: &Real, im: &Real, exp: i32, ctx: &Context) -> Result<Value, CalcError> {
    if exp == i32::MIN {
        return Err(CalcError::PowTooLarge);
    }
    // Negative exponents: invert first, then raise the inverse to |exp|.
    // `exp` is not i32::MIN here, so `-exp` cannot overflow.
    let (base_re, base_im, mut exp) = if exp < 0 {
        if re.to_f64_lossy() == 0.0 && im.to_f64_lossy() == 0.0 {
            return Err(CalcError::DivisionByZero);
        }
        let denom = re
            .mul(re, ctx.precision)?
            .add(&im.mul(im, ctx.precision)?, ctx.precision)?;
        (
            re.div(&denom, ctx.precision)?,
            im.neg(ctx.precision)?.div(&denom, ctx.precision)?,
            -exp,
        )
    } else {
        (re.clone(), im.clone(), exp)
    };
    // Exponentiation by squaring: O(log exp) complex multiplications
    // instead of O(exp).
    let mut result_re = Real::from_integer(1, ctx.precision);
    let mut result_im = Real::from_integer(0, ctx.precision);
    let mut base_re = base_re;
    let mut base_im = base_im;
    while exp > 0 {
        if exp & 1 == 1 {
            let (new_re, new_im) =
                complex_mul(&result_re, &result_im, &base_re, &base_im, ctx.precision)?;
            result_re = new_re;
            result_im = new_im;
        }
        exp >>= 1;
        if exp > 0 {
            let (new_re, new_im) =
                complex_mul(&base_re, &base_im, &base_re, &base_im, ctx.precision)?;
            base_re = new_re;
            base_im = new_im;
        }
    }
    Ok(Value::Complex(result_re, result_im))
}

fn eval_binop_matrix_complex(
    op: BinOp,
    lhs: Value,
    rhs: Value,
    ctx: &Context,
) -> Result<Value, CalcError> {
    if matches!(lhs, Value::Unit { .. }) || matches!(rhs, Value::Unit { .. }) {
        return eval_binop_unit(op, lhs, rhs, ctx);
    }
    // Complex arithmetic.
    if let (Value::Complex(a, b), Value::Complex(c, d)) = (&lhs, &rhs) {
        let prec = ctx.precision;
        return match op {
            BinOp::Add => Ok(Value::Complex(a.add(c, prec)?, b.add(d, prec)?)),
            BinOp::Sub => Ok(Value::Complex(a.sub(c, prec)?, b.sub(d, prec)?)),
            BinOp::Mul => Ok(Value::Complex(
                a.mul(c, prec)?.sub(&b.mul(d, prec)?, prec)?,
                a.mul(d, prec)?.add(&b.mul(c, prec)?, prec)?,
            )),
            BinOp::Div => {
                let denom = c.mul(c, prec)?.add(&d.mul(d, prec)?, prec)?;
                if denom.is_zero() {
                    return Err(CalcError::DivisionByZero);
                }
                Ok(Value::Complex(
                    a.mul(c, prec)?
                        .add(&b.mul(d, prec)?, prec)?
                        .div(&denom, prec)?,
                    b.mul(c, prec)?
                        .sub(&a.mul(d, prec)?, prec)?
                        .div(&denom, prec)?,
                ))
            }
            BinOp::Pow => Err(CalcError::DomainError(
                "complex power not supported".to_string(),
            )),
        };
    }
    // Complex with a real scalar.
    let scalar = |v: &Value| -> Option<Real> {
        match v {
            Value::Real(r) => Some(r.clone()),
            Value::Rational(r) => Some(Real::from_rational(r, ctx.precision)),
            _ => None,
        }
    };
    if let Value::Complex(re, im) = &lhs {
        if let Some(s) = scalar(&rhs) {
            return match op {
                BinOp::Add | BinOp::Sub => {
                    let re2 = if op == BinOp::Add {
                        re.add(&s, ctx.precision)?
                    } else {
                        re.sub(&s, ctx.precision)?
                    };
                    Ok(Value::Complex(re2, im.clone()))
                }
                BinOp::Mul => Ok(Value::Complex(
                    re.mul(&s, ctx.precision)?,
                    im.mul(&s, ctx.precision)?,
                )),
                BinOp::Div => Ok(Value::Complex(
                    re.div(&s, ctx.precision)?,
                    im.div(&s, ctx.precision)?,
                )),
                BinOp::Pow => {
                    if let Some(exp) = integer_exponent(&rhs) {
                        complex_pow(re, im, exp, ctx)
                    } else {
                        Err(CalcError::DomainError(
                            "complex power requires an integer exponent".to_string(),
                        ))
                    }
                }
            };
        }
    }
    if let Value::Complex(re, im) = &rhs {
        if let Some(s) = scalar(&lhs) {
            return match op {
                BinOp::Add => Ok(Value::Complex(s.add(re, ctx.precision)?, im.clone())),
                BinOp::Sub => Ok(Value::Complex(
                    s.sub(re, ctx.precision)?,
                    im.neg(ctx.precision)?,
                )),
                BinOp::Mul => Ok(Value::Complex(
                    re.mul(&s, ctx.precision)?,
                    im.mul(&s, ctx.precision)?,
                )),
                BinOp::Div => {
                    // (s + 0i) / (re + di)
                    let denom = re
                        .mul(re, ctx.precision)?
                        .add(&im.mul(im, ctx.precision)?, ctx.precision)?;
                    if denom.is_zero() {
                        return Err(CalcError::DivisionByZero);
                    }
                    Ok(Value::Complex(
                        s.mul(re, ctx.precision)?.div(&denom, ctx.precision)?,
                        s.mul(im, ctx.precision)?
                            .neg(ctx.precision)?
                            .div(&denom, ctx.precision)?,
                    ))
                }
                BinOp::Pow => Err(CalcError::DomainError(
                    "complex power requires an integer exponent".to_string(),
                )),
            };
        }
    }
    // Matrix arithmetic. When every entry is rational, stay exact
    // in `Rational` so integer results print as `1`, not
    // `1.0000000000000000000000000000000000`.
    if let (Value::Matrix(a), Value::Matrix(b)) = (&lhs, &rhs) {
        if let (Some(a_rat), Some(b_rat)) = (matrix_to_rationals(a), matrix_to_rationals(b)) {
            return matrix_arith_rational(&a_rat, &b_rat, op);
        }
        let a_real = matrix_to_reals(a, ctx)?;
        let b_real = matrix_to_reals(b, ctx)?;
        return match op {
            BinOp::Add | BinOp::Sub => {
                if a_real.len() != b_real.len()
                    || a_real
                        .iter()
                        .zip(b_real.iter())
                        .any(|(x, y)| x.len() != y.len())
                {
                    return Err(CalcError::DomainError(
                        "matrix dimension mismatch".to_string(),
                    ));
                }
                let mut out = Vec::new();
                for (row_a, row_b) in a_real.iter().zip(b_real.iter()) {
                    let mut row = Vec::new();
                    for (x, y) in row_a.iter().zip(row_b.iter()) {
                        row.push(if op == BinOp::Add {
                            Value::Real(x.add(y, ctx.precision)?)
                        } else {
                            Value::Real(x.sub(y, ctx.precision)?)
                        });
                    }
                    out.push(row);
                }
                Ok(Value::Matrix(out))
            }
            BinOp::Mul => {
                if a_real.is_empty() || b_real.is_empty() || a_real[0].len() != b_real.len() {
                    return Err(CalcError::DomainError(
                        "matrix dimension mismatch for multiplication".to_string(),
                    ));
                }
                let mut out = Vec::new();
                for row_a in &a_real {
                    let mut row = Vec::new();
                    for j in 0..b_real[0].len() {
                        let mut sum = Real::from_integer(0, ctx.precision);
                        for (x, col) in row_a.iter().zip(b_real.iter()) {
                            sum = sum.add(&x.mul(&col[j], ctx.precision)?, ctx.precision)?;
                        }
                        row.push(Value::Real(sum));
                    }
                    out.push(row);
                }
                Ok(Value::Matrix(out))
            }
            _ => Err(CalcError::DomainError(
                "unsupported matrix operation".to_string(),
            )),
        };
    }
    // Scalar * matrix / matrix * scalar: propagate errors.
    let scalar_matrix = |m: &Vec<Vec<Value>>, s: &Real| -> Result<Value, CalcError> {
        let reals = matrix_to_reals(m, ctx)?;
        let mut out = Vec::with_capacity(reals.len());
        for row in &reals {
            let mut r = Vec::with_capacity(row.len());
            for x in row {
                r.push(Value::Real(x.mul(s, ctx.precision)?));
            }
            out.push(r);
        }
        Ok(Value::Matrix(out))
    };
    // Rational scalar × rational matrix stays exact.
    if op == BinOp::Mul {
        if let (Value::Matrix(m), Value::Rational(s)) = (&lhs, &rhs) {
            if let Some(m_rat) = matrix_to_rationals(m) {
                let mut out = Vec::with_capacity(m_rat.len());
                for row in &m_rat {
                    let mut r = Vec::with_capacity(row.len());
                    for x in row {
                        r.push(Value::Rational(x.mul(s)?));
                    }
                    out.push(r);
                }
                return Ok(Value::Matrix(out));
            }
        }
        if let (Value::Rational(s), Value::Matrix(m)) = (&lhs, &rhs) {
            if let Some(m_rat) = matrix_to_rationals(m) {
                let mut out = Vec::with_capacity(m_rat.len());
                for row in &m_rat {
                    let mut r = Vec::with_capacity(row.len());
                    for x in row {
                        r.push(Value::Rational(s.mul(x)?));
                    }
                    out.push(r);
                }
                return Ok(Value::Matrix(out));
            }
        }
    }
    if let (Value::Matrix(m), s) = (&lhs, &rhs) {
        if let Some(s) = scalar(s) {
            if op == BinOp::Mul {
                return scalar_matrix(m, &s);
            }
        }
    }
    if let (s, Value::Matrix(m)) = (&lhs, &rhs) {
        if let Some(s) = scalar(s) {
            if op == BinOp::Mul {
                return scalar_matrix(m, &s);
            }
        }
    }
    Err(CalcError::DomainError(
        "unsupported operation on matrix/complex value".to_string(),
    ))
}

/// Convert a unit value to SI base units (amount scaled, compound
/// unit string). Temperature is converted to kelvin.
fn unit_to_si(v: &Value, ctx: &Context) -> Result<(Value, String), CalcError> {
    match v {
        Value::Unit { amount, unit } => {
            // Temperature is affine, not a scale factor, and
            // `parse_compound` rejects temperature units, so handle
            // it before the compound-unit path.
            if let Some((_, _, _, true)) = crate::units::base_info(unit) {
                let kelvin = match amount.as_ref() {
                    Value::Rational(r) => {
                        Value::Rational(crate::units::temperature_to_kelvin(r, unit)?)
                    }
                    Value::Real(r) => {
                        let f = r.to_f64_lossy();
                        let k = match unit.as_str() {
                            "K" => f,
                            "C" => f + 273.15,
                            "F" => (f - 32.0) * 5.0 / 9.0 + 273.15,
                            _ => unreachable!(),
                        };
                        Value::Real(Real::from_f64(k, ctx.precision)?)
                    }
                    _ => unreachable!(),
                };
                return Ok((kelvin, "K".to_string()));
            }
            let (exponents, factor) = crate::units::parse_compound(unit)
                .ok_or_else(|| CalcError::DomainError(format!("unknown unit {unit}")))?;
            let base = crate::units::format_compound(&exponents).unwrap_or_else(|| "1".to_string());
            let scaled = match amount.as_ref() {
                Value::Rational(r) => Value::Rational(r.mul(&factor)?),
                Value::Real(r) => {
                    Value::Real(r.mul(&Real::from_rational(&factor, ctx.precision), ctx.precision)?)
                }
                _ => {
                    return Err(CalcError::DomainError(
                        "unit amount must be numeric".to_string(),
                    ))
                }
            };
            Ok((scaled, base))
        }
        _ => Err(CalcError::DomainError("expected a unit value".to_string())),
    }
}

fn eval_binop_unit(op: BinOp, lhs: Value, rhs: Value, ctx: &Context) -> Result<Value, CalcError> {
    use std::collections::BTreeMap;
    let is_unit = |v: &Value| matches!(v, Value::Unit { .. });
    match op {
        BinOp::Add | BinOp::Sub => {
            if !is_unit(&lhs) || !is_unit(&rhs) {
                return Err(CalcError::DomainError(
                    "unit addition requires two unit values".to_string(),
                ));
            }
            let (a, unit_a) = unit_to_si(&lhs, ctx)?;
            let (b, unit_b) = unit_to_si(&rhs, ctx)?;
            if unit_a != unit_b {
                return Err(CalcError::DomainError(format!(
                    "cannot add {unit_a} and {unit_b}"
                )));
            }
            let result = match (&a, &b) {
                (Value::Rational(x), Value::Rational(y)) => Value::Rational(if op == BinOp::Add {
                    x.add(y)?
                } else {
                    x.sub(y)?
                }),
                _ => {
                    let ar = value_to_real(&a, ctx)?;
                    let br = value_to_real(&b, ctx)?;
                    Value::Real(if op == BinOp::Add {
                        ar.add(&br, ctx.precision)?
                    } else {
                        ar.sub(&br, ctx.precision)?
                    })
                }
            };
            Ok(Value::Unit {
                amount: Box::new(result),
                unit: unit_a,
            })
        }
        BinOp::Mul | BinOp::Div => {
            // Unit op unit: combine exponent maps.
            let combine = |sign: i32| -> Result<Value, CalcError> {
                let (a_exp, a_fac) = match &lhs {
                    Value::Unit { unit, .. } => crate::units::parse_compound(unit)
                        .ok_or_else(|| CalcError::DomainError(format!("unknown unit {unit}")))?,
                    _ => (BTreeMap::new(), Rational::from_i64(1, 1).unwrap()),
                };
                let (b_exp, b_fac) = match &rhs {
                    Value::Unit { unit, .. } => crate::units::parse_compound(unit)
                        .ok_or_else(|| CalcError::DomainError(format!("unknown unit {unit}")))?,
                    _ => (BTreeMap::new(), Rational::from_i64(1, 1).unwrap()),
                };
                let mut exponents = a_exp;
                for (k, e) in b_exp {
                    *exponents.entry(k).or_insert(0) += sign * e;
                }
                let factor = if sign > 0 {
                    a_fac.mul(&b_fac)?
                } else {
                    a_fac.div(&b_fac)?
                };
                let amount = match (lhs, rhs) {
                    (Value::Unit { amount: a, .. }, Value::Unit { amount: b, .. }) => {
                        match (&*a, &*b) {
                            (Value::Rational(x), Value::Rational(y)) => {
                                Value::Rational(if sign > 0 { x.mul(y)? } else { x.div(y)? })
                            }
                            _ => {
                                let a = value_to_real(&a, ctx)?;
                                let b = value_to_real(&b, ctx)?;
                                Value::Real(if sign > 0 {
                                    a.mul(&b, ctx.precision)?
                                } else {
                                    a.div(&b, ctx.precision)?
                                })
                            }
                        }
                    }
                    (Value::Unit { amount: a, .. }, other) => match (&*a, &other) {
                        (Value::Rational(x), Value::Rational(y)) => {
                            Value::Rational(if sign > 0 { x.mul(y)? } else { x.div(y)? })
                        }
                        _ => {
                            let a = value_to_real(&a, ctx)?;
                            let other = value_to_real(&other, ctx)?;
                            Value::Real(if sign > 0 {
                                a.mul(&other, ctx.precision)?
                            } else {
                                a.div(&other, ctx.precision)?
                            })
                        }
                    },
                    (other, Value::Unit { amount: b, .. }) => match (&other, &*b) {
                        (Value::Rational(x), Value::Rational(y)) => {
                            Value::Rational(if sign > 0 { x.mul(y)? } else { x.div(y)? })
                        }
                        _ => {
                            let other = value_to_real(&other, ctx)?;
                            let b = value_to_real(&b, ctx)?;
                            Value::Real(if sign > 0 {
                                other.mul(&b, ctx.precision)?
                            } else {
                                other.div(&b, ctx.precision)?
                            })
                        }
                    },
                    _ => {
                        return Err(CalcError::DomainError(
                            "unit operation requires a unit operand".to_string(),
                        ))
                    }
                };
                let amount = match amount {
                    Value::Rational(r) => Value::Rational(r.mul(&factor)?),
                    Value::Real(r) => Value::Real(
                        r.mul(&Real::from_rational(&factor, ctx.precision), ctx.precision)?,
                    ),
                    other => other,
                };
                let unit =
                    crate::units::format_compound(&exponents).unwrap_or_else(|| "1".to_string());
                Ok(Value::Unit {
                    amount: Box::new(amount),
                    unit,
                })
            };
            if op == BinOp::Mul {
                combine(1)
            } else {
                combine(-1)
            }
        }
        BinOp::Pow => {
            if let Value::Unit { amount, unit } = &lhs {
                if let Some(exp) = integer_exponent(&rhs) {
                    if exp.unsigned_abs() > MAX_RATIONAL_POW_EXP as u32 {
                        return Err(CalcError::PowTooLarge);
                    }
                    let (mut exponents, factor) = crate::units::parse_compound(unit)
                        .ok_or_else(|| CalcError::DomainError(format!("unknown unit {unit}")))?;
                    for e in exponents.values_mut() {
                        *e = e.checked_mul(exp).ok_or(CalcError::PowTooLarge)?;
                    }
                    let factor = factor
                        .pow_int(exp)
                        .map_err(|_| CalcError::DomainError("unit power overflow".to_string()))?;
                    let amount = match amount.as_ref() {
                        Value::Rational(r) => Value::Rational(r.pow_int(exp)?),
                        Value::Real(r) => Value::Real(r.pow(
                            &Real::from_integer(exp as i64, ctx.precision),
                            ctx.precision,
                        )?),
                        _ => {
                            return Err(CalcError::DomainError(
                                "unit amount must be numeric".to_string(),
                            ))
                        }
                    };
                    let amount = match amount {
                        Value::Rational(r) => Value::Rational(r.mul(&factor)?),
                        Value::Real(r) => Value::Real(
                            r.mul(&Real::from_rational(&factor, ctx.precision), ctx.precision)?,
                        ),
                        other => other,
                    };
                    return Ok(Value::Unit {
                        amount: Box::new(amount),
                        unit: crate::units::format_compound(&exponents)
                            .unwrap_or_else(|| "1".to_string()),
                    });
                }
            }
            Err(CalcError::DomainError(
                "unit power requires an integer exponent".to_string(),
            ))
        }
    }
}

/// All-rational view of a matrix, or `None` if any cell is not a
/// `Rational` (or the matrix is ragged).
fn matrix_to_rationals(m: &[Vec<Value>]) -> Option<Vec<Vec<Rational>>> {
    if m.is_empty() || m.iter().any(|r| r.is_empty() || r.len() != m[0].len()) {
        return None;
    }
    let mut out = Vec::with_capacity(m.len());
    for row in m {
        let mut r = Vec::with_capacity(row.len());
        for cell in row {
            match cell {
                Value::Rational(x) => r.push(x.clone()),
                _ => return None,
            }
        }
        out.push(r);
    }
    Some(out)
}

/// Exact `Rational` matrix arithmetic for `+`, `−`, and `*`.
fn matrix_arith_rational(
    a: &[Vec<Rational>],
    b: &[Vec<Rational>],
    op: BinOp,
) -> Result<Value, CalcError> {
    match op {
        BinOp::Add | BinOp::Sub => {
            if a.len() != b.len() || a.iter().zip(b.iter()).any(|(x, y)| x.len() != y.len()) {
                return Err(CalcError::DomainError(
                    "matrix dimension mismatch".to_string(),
                ));
            }
            let mut out = Vec::with_capacity(a.len());
            for (row_a, row_b) in a.iter().zip(b.iter()) {
                let mut row = Vec::with_capacity(row_a.len());
                for (x, y) in row_a.iter().zip(row_b.iter()) {
                    row.push(Value::Rational(if op == BinOp::Add {
                        x.add(y)?
                    } else {
                        x.sub(y)?
                    }));
                }
                out.push(row);
            }
            Ok(Value::Matrix(out))
        }
        BinOp::Mul => {
            if a.is_empty() || b.is_empty() || a[0].len() != b.len() {
                return Err(CalcError::DomainError(
                    "matrix dimension mismatch for multiplication".to_string(),
                ));
            }
            let mut out = Vec::with_capacity(a.len());
            for row_a in a {
                let mut row = Vec::with_capacity(b[0].len());
                for j in 0..b[0].len() {
                    let mut sum = Rational::from_i64(0, 1)?;
                    for (x, col) in row_a.iter().zip(b.iter()) {
                        sum = sum.add(&x.mul(&col[j])?)?;
                    }
                    row.push(Value::Rational(sum));
                }
                out.push(row);
            }
            Ok(Value::Matrix(out))
        }
        _ => Err(CalcError::DomainError(
            "unsupported matrix operation".to_string(),
        )),
    }
}

fn matrix_to_reals(m: &[Vec<Value>], ctx: &Context) -> Result<Vec<Vec<Real>>, CalcError> {
    if m.is_empty() || m.iter().any(|r| r.is_empty() || r.len() != m[0].len()) {
        return Err(CalcError::DomainError(
            "ragged matrix: all rows must have the same length".to_string(),
        ));
    }
    let mut out = Vec::with_capacity(m.len());
    for row in m {
        let mut r = Vec::with_capacity(row.len());
        for cell in row {
            match cell {
                Value::Real(x) => r.push(x.clone()),
                Value::Rational(x) => r.push(Real::from_rational(x, ctx.precision)),
                _ => {
                    return Err(CalcError::DomainError(
                        "matrix contains non-numeric value".to_string(),
                    ))
                }
            }
        }
        out.push(r);
    }
    Ok(out)
}

fn value_as_f64(v: &Value) -> Result<f64, CalcError> {
    match v {
        Value::Real(r) => Ok(r.to_f64_lossy()),
        Value::Rational(r) => Ok(r.to_real(Precision::Double).to_f64_lossy()),
        _ => Err(CalcError::DomainError("expected numeric value".to_string())),
    }
}

fn value_as_integer(v: &Value) -> Result<i64, CalcError> {
    match v {
        Value::Rational(r) => {
            if r.is_integer() {
                r.to_string()
                    .parse()
                    .map_err(|_| CalcError::DomainError("integer out of range".to_string()))
            } else {
                Err(CalcError::DomainError("expected integer".to_string()))
            }
        }
        Value::Real(r) => {
            let f = r.to_f64_lossy();
            if f.fract() == 0.0 && f.abs() < 9.0e15 {
                Ok(f as i64)
            } else {
                Err(CalcError::DomainError("expected integer".to_string()))
            }
        }
        _ => Err(CalcError::DomainError("expected integer".to_string())),
    }
}

fn matrix_det(reals: &[Vec<Real>], ctx: &Context) -> Result<Real, CalcError> {
    let n = reals.len();
    if n == 0 || reals.iter().any(|r| r.len() != n) {
        return Err(CalcError::DomainError(
            "det requires a square matrix".to_string(),
        ));
    }
    let mut a = reals.to_vec();
    let mut det = Real::from_integer(1, ctx.precision);
    for col in 0..n {
        let pivot = (col..n)
            .max_by(|&i, &j| {
                a[i][col]
                    .to_f64_lossy()
                    .abs()
                    .partial_cmp(&a[j][col].to_f64_lossy().abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap();
        if a[pivot][col].is_zero() {
            return Ok(Real::from_integer(0, ctx.precision));
        }
        if pivot != col {
            a.swap(pivot, col);
            det = det.neg(ctx.precision)?;
        }
        det = det.mul(&a[col][col], ctx.precision)?;
        for row in (col + 1)..n {
            if a[row][col].is_zero() {
                continue;
            }
            let factor = a[row][col].div(&a[col][col], ctx.precision)?;
            for j in col..n {
                let sub = a[col][j].mul(&factor, ctx.precision)?;
                a[row][j] = a[row][j].sub(&sub, ctx.precision)?;
            }
        }
    }
    Ok(det)
}

fn matrix_inv(reals: &[Vec<Real>], ctx: &Context) -> Result<Vec<Vec<Real>>, CalcError> {
    let n = reals.len();
    if n == 0 || reals.iter().any(|r| r.len() != n) {
        return Err(CalcError::DomainError(
            "inv requires a square matrix".to_string(),
        ));
    }
    let mut a: Vec<Vec<Real>> = Vec::with_capacity(n);
    for (i, row) in reals.iter().enumerate() {
        let mut wide = row.clone();
        for j in 0..n {
            wide.push(Real::from_integer(
                if i == j { 1 } else { 0 },
                ctx.precision,
            ));
        }
        a.push(wide);
    }
    for col in 0..n {
        let pivot = (col..n)
            .max_by(|&i, &j| {
                a[i][col]
                    .to_f64_lossy()
                    .abs()
                    .partial_cmp(&a[j][col].to_f64_lossy().abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap();
        if a[pivot][col].is_zero() {
            return Err(CalcError::DomainError("matrix is singular".to_string()));
        }
        if pivot != col {
            a.swap(pivot, col);
        }
        let pv = a[col][col].clone();
        for v in a[col].iter_mut() {
            *v = v.div(&pv, ctx.precision)?;
        }
        for row in 0..n {
            if row == col {
                continue;
            }
            let factor = a[row][col].clone();
            if factor.is_zero() {
                continue;
            }
            for j in 0..2 * n {
                let sub = a[col][j].mul(&factor, ctx.precision)?;
                a[row][j] = a[row][j].sub(&sub, ctx.precision)?;
            }
        }
    }
    Ok(a.iter().map(|row| row[n..].to_vec()).collect())
}

/// Best rational approximation to `r` with denominator at most
/// `max_den`, via continued fractions (HP-48 `->Q` style).
fn frac_approx(r: &Rational, max_den: i64) -> Rational {
    let max_den = Rational::from_i64(max_den, 1).unwrap();
    let sign = if r < &Rational::from_i64(0, 1).unwrap() {
        -1
    } else {
        1
    };
    let mut x = if sign < 0 { r.neg() } else { r.clone() };
    let orig = x.clone();
    // Convergents p0/q0, p1/q1; keep the last one within the cap.
    let mut p_prev = Rational::from_i64(0, 1).unwrap();
    let mut p_cur = Rational::from_i64(1, 1).unwrap();
    let mut q_prev = Rational::from_i64(1, 1).unwrap();
    let mut q_cur = Rational::from_i64(0, 1).unwrap();
    let mut best: Option<Rational> = None;
    loop {
        let a = x.floor();
        let next_p = a.mul(&p_cur).unwrap().add(&p_prev).unwrap();
        let next_q = a.mul(&q_cur).unwrap().add(&q_prev).unwrap();
        if next_q > max_den {
            // Try the best semiconvergent (p_prev + k*p_cur) /
            // (q_prev + k*q_cur) within the cap, and keep
            // whichever of it and the last convergent is closer.
            if let Some(k) = max_den
                .sub(&q_prev)
                .unwrap()
                .div(&q_cur)
                .ok()
                .and_then(|q| q.as_i64())
                .filter(|&k| k >= 1)
            {
                let semi_p = p_prev
                    .add(&Rational::from_i64(k, 1).unwrap().mul(&p_cur).unwrap())
                    .unwrap();
                let semi_q = q_prev
                    .add(&Rational::from_i64(k, 1).unwrap().mul(&q_cur).unwrap())
                    .unwrap();
                let semi = semi_p.div(&semi_q).unwrap();
                let last = p_cur.div(&q_cur).unwrap();
                let err = |cand: &Rational| cand.sub(&orig).unwrap().abs();
                best = Some(if err(&semi) < err(&last) { semi } else { last });
            }
            break;
        }
        p_prev = p_cur;
        p_cur = next_p;
        q_prev = q_cur;
        q_cur = next_q;
        let rem = x.sub(&a).unwrap();
        if rem.is_zero() {
            break;
        }
        x = Rational::from_i64(1, 1).unwrap().div(&rem).unwrap();
    }
    let result = match best {
        Some(r) => r,
        None => p_cur.div(&q_cur).unwrap(),
    };
    if sign < 0 {
        result.neg()
    } else {
        result
    }
}

// Thread-local xorshift64* state for the random number family.
// State 0 means "not yet seeded": the first draw seeds from
// system time (mixed with a process-wide counter so threads
// started in the same nanosecond still differ).
thread_local! {
    static RNG_STATE: std::cell::RefCell<u64> = const { std::cell::RefCell::new(0) };
}

static RNG_SEED_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn rng_time_seed() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x2545_F491_4F6C_DD1D);
    let counter = RNG_SEED_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let seed = nanos ^ counter.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    if seed == 0 {
        0x2545_F491_4F6C_DD1D
    } else {
        seed
    }
}

fn rng_seed(seed: u64) {
    RNG_STATE.with(|s| {
        *s.borrow_mut() = if seed == 0 {
            0x2545_F491_4F6C_DD1D
        } else {
            seed
        }
    });
}

fn rng_next_u64() -> u64 {
    RNG_STATE.with(|s| {
        let mut state = *s.borrow();
        if state == 0 {
            state = rng_time_seed();
        }
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        *s.borrow_mut() = state;
        state.wrapping_mul(0x2545_F491_4F6C_DD1D)
    })
}

/// Uniform random value in `[0, 1)`.
fn rng_uniform() -> f64 {
    (rng_next_u64() >> 11) as f64 / (1u64 << 53) as f64
}

/// Binomial probability mass at `k` in `f64`, via the log-gamma
/// form so large `n` does not overflow intermediate factorials.
fn binom_pmf_f64(n: i64, p: f64, k: i64) -> Result<f64, CalcError> {
    if p == 0.0 {
        return Ok(if k == 0 { 1.0 } else { 0.0 });
    }
    if p == 1.0 {
        return Ok(if k == n { 1.0 } else { 0.0 });
    }
    let log_pmf = crate::special::lgamma_f64((n + 1) as f64)?
        - crate::special::lgamma_f64((k + 1) as f64)?
        - crate::special::lgamma_f64((n - k + 1) as f64)?
        + k as f64 * p.ln()
        + (n - k) as f64 * (1.0 - p).ln();
    Ok(log_pmf.exp())
}

/// Student's t CDF via the regularized incomplete beta function.
fn t_cdf_f64(x: f64, df: f64) -> Result<f64, CalcError> {
    let xb = df / (df + x * x);
    let ib = crate::special::incomplete_beta_p(xb, df / 2.0, 0.5)?;
    Ok(if x >= 0.0 { 1.0 - 0.5 * ib } else { 0.5 * ib })
}

/// Inverse Student's t CDF by bisection.
fn inv_t_f64(p: f64, df: f64) -> Result<f64, CalcError> {
    let mut lo = -100.0;
    let mut hi = 100.0;
    while t_cdf_f64(lo, df)? > p {
        lo *= 2.0;
    }
    while t_cdf_f64(hi, df)? < p {
        hi *= 2.0;
    }
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if t_cdf_f64(mid, df)? < p {
            lo = mid;
        } else {
            hi = mid;
        }
        if hi - lo < 1e-12 {
            break;
        }
    }
    Ok(0.5 * (lo + hi))
}

/// Inverse chi-square CDF by bisection.
fn inv_chi2_f64(p: f64, df: f64) -> Result<f64, CalcError> {
    let mut lo = 0.0;
    let mut hi = df.max(1.0);
    while crate::special::incomplete_gamma_p(df / 2.0, hi / 2.0)? < p {
        hi *= 2.0;
    }
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if crate::special::incomplete_gamma_p(df / 2.0, mid / 2.0)? < p {
            lo = mid;
        } else {
            hi = mid;
        }
        if hi - lo < 1e-12 {
            break;
        }
    }
    Ok(0.5 * (lo + hi))
}

/// Adaptive Simpson's rule for `fnInt`.
fn adaptive_simpson(
    f: &mut dyn FnMut(f64) -> Result<f64, CalcError>,
    a: f64,
    b: f64,
    eps: f64,
    depth: u32,
) -> Result<f64, CalcError> {
    let m = 0.5 * (a + b);
    let fa = f(a)?;
    let fm = f(m)?;
    let fb = f(b)?;
    let whole = (b - a) / 6.0 * (fa + 4.0 * fm + fb);
    let lm = 0.5 * (a + m);
    let rm = 0.5 * (m + b);
    let flm = f(lm)?;
    let frm = f(rm)?;
    let left = (m - a) / 6.0 * (fa + 4.0 * flm + fm);
    let right = (b - m) / 6.0 * (fm + 4.0 * frm + fb);
    let delta = left + right - whole;
    if depth == 0 || delta.abs() <= 15.0 * eps {
        Ok(left + right + delta / 15.0)
    } else {
        Ok(adaptive_simpson(f, a, m, eps / 2.0, depth - 1)?
            + adaptive_simpson(f, m, b, eps / 2.0, depth - 1)?)
    }
}

/// Golden-section search for an extremum of `f` on `[a, b]`
/// (assumed unimodal). Returns the extremum *value*.
fn golden_extremum(
    f: &mut dyn FnMut(f64) -> Result<f64, CalcError>,
    mut a: f64,
    mut b: f64,
    maximize: bool,
) -> Result<f64, CalcError> {
    let inv_phi = (5.0f64.sqrt() - 1.0) / 2.0;
    let mut c = b - inv_phi * (b - a);
    let mut d = a + inv_phi * (b - a);
    let mut fc = f(c)?;
    let mut fd = f(d)?;
    for _ in 0..200 {
        if b - a < 1e-12 {
            break;
        }
        let better = if maximize { fc < fd } else { fc > fd };
        if better {
            a = c;
            c = d;
            fc = fd;
            d = a + inv_phi * (b - a);
            fd = f(d)?;
        } else {
            b = d;
            d = c;
            fd = fc;
            c = b - inv_phi * (b - a);
            fc = f(c)?;
        }
    }
    f(0.5 * (a + b))
}

/// Numeric elements of a `List` value, for regressions and tests.
fn list_numbers(value: &Value, ctx: &Context) -> Result<Vec<f64>, CalcError> {
    match value {
        Value::List(items) => items
            .iter()
            .map(|item| value_to_real(item, ctx).map(|r| r.to_f64_lossy()))
            .collect(),
        _ => Err(CalcError::DomainError("expected a list".to_string())),
    }
}

/// Least-squares line through `(xs, ys)`; returns `(slope, intercept)`.
fn least_squares_line(xs: &[f64], ys: &[f64]) -> Result<(f64, f64), CalcError> {
    let n = xs.len() as f64;
    let mean_x = xs.iter().sum::<f64>() / n;
    let mean_y = ys.iter().sum::<f64>() / n;
    let mut sxy = 0.0;
    let mut sxx = 0.0;
    for (x, y) in xs.iter().zip(ys) {
        sxy += (x - mean_x) * (y - mean_y);
        sxx += (x - mean_x) * (x - mean_x);
    }
    if sxx == 0.0 {
        return Err(CalcError::DomainError(
            "regression requires varying x values".to_string(),
        ));
    }
    let slope = sxy / sxx;
    Ok((slope, mean_y - slope * mean_x))
}

/// Pearson correlation coefficient and its square.
fn correlation(xs: &[f64], ys: &[f64]) -> Result<(f64, f64), CalcError> {
    let n = xs.len() as f64;
    let mean_x = xs.iter().sum::<f64>() / n;
    let mean_y = ys.iter().sum::<f64>() / n;
    let mut sxy = 0.0;
    let mut sxx = 0.0;
    let mut syy = 0.0;
    for (x, y) in xs.iter().zip(ys) {
        sxy += (x - mean_x) * (y - mean_y);
        sxx += (x - mean_x) * (x - mean_x);
        syy += (y - mean_y) * (y - mean_y);
    }
    if sxx == 0.0 || syy == 0.0 {
        return Err(CalcError::DomainError(
            "correlation requires varying x and y values".to_string(),
        ));
    }
    let r = sxy / (sxx * syy).sqrt();
    Ok((r, r * r))
}

/// Solve a small dense linear system by Gaussian elimination with
/// partial pivoting.
fn solve_linear_system(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Result<Vec<f64>, CalcError> {
    let n = b.len();
    for col in 0..n {
        let pivot = (col..n)
            .max_by(|&r1, &r2| a[r1][col].abs().partial_cmp(&a[r2][col].abs()).unwrap())
            .ok_or_else(|| CalcError::DomainError("singular system".to_string()))?;
        if a[pivot][col] == 0.0 {
            return Err(CalcError::DomainError("singular system".to_string()));
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        for row in (col + 1)..n {
            let factor = a[row][col] / a[col][col];
            for j in col..n {
                a[row][j] -= factor * a[col][j];
            }
            b[row] -= factor * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = b[i];
        for j in (i + 1)..n {
            sum -= a[i][j] * x[j];
        }
        x[i] = sum / a[i][i];
    }
    Ok(x)
}

/// Standard normal CDF in `f64`.
fn normal_cdf_f64(x: f64) -> f64 {
    0.5 * (1.0 + crate::special::erf_f64(x / std::f64::consts::SQRT_2))
}

/// The `places` argument of `round(x, n)`: an integer value.
fn round_places(value: &Value) -> Result<i64, CalcError> {
    match value {
        Value::Rational(r) if r.is_integer() => r
            .as_i64()
            .ok_or_else(|| CalcError::DomainError("round places must be an integer".to_string())),
        Value::Real(r) => {
            let f = r.to_f64_lossy();
            if f.is_finite() && f.fract() == 0.0 && f.abs() <= i64::MAX as f64 {
                Ok(f as i64)
            } else {
                Err(CalcError::DomainError(
                    "round places must be an integer".to_string(),
                ))
            }
        }
        _ => Err(CalcError::DomainError(
            "round places must be an integer".to_string(),
        )),
    }
}

/// Round a rational to `places` decimal places, ties away from zero.
fn round_rational(r: &Rational, places: i64) -> Result<Rational, CalcError> {
    let scale = Rational::from_i64(10, 1)?.pow_int(places as i32)?;
    let scaled = r.mul(&scale)?;
    let rounded = scaled.round_to_integer();
    rounded.div(&scale)
}

fn eval_call(
    name: &str,
    args: &[Expr],
    env: &Env,
    ctx: &Context,
    depth: usize,
    bindings: &[(&str, Value)],
) -> Result<Value, CalcError> {
    match name {
        // `npr`/`perm` and `ncr`/`comb`: exact integer counts,
        // domain 0 <= r <= n <= 200 (factorial's cap).
        "npr" | "perm" | "ncr" | "comb" => {
            if args.len() != 2 {
                return Err(arity_error(name, 2, args.len()));
            }
            let n = value_as_integer(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?)?;
            let r = value_as_integer(&eval_inner(&args[1], env, ctx, depth + 1, bindings)?)?;
            if !(0..=200).contains(&n) || !(0..=n).contains(&r) {
                return Err(CalcError::DomainError(
                    "nPr/nCr requires 0 <= r <= n <= 200".to_string(),
                ));
            }
            let mut acc = Rational::from_i64(1, 1).unwrap();
            if matches!(name, "npr" | "perm") {
                for i in 0..r {
                    acc = acc.mul(&Rational::from_i64(n - i, 1).unwrap())?;
                }
            } else {
                let r = r.min(n - r);
                for i in 1..=r {
                    acc = acc.mul(&Rational::from_i64(n - r + i, 1).unwrap())?;
                    acc = acc.div(&Rational::from_i64(i, 1).unwrap())?;
                }
            }
            Ok(Value::Rational(acc))
        }
        // `min`/`max`: 2+ numeric arguments, or a single list;
        // rationals stay exact.
        "min" | "max" => {
            if args.is_empty() {
                return Err(arity_error(name, 2, 0));
            }
            let mut values = Vec::with_capacity(args.len());
            for arg in args {
                values.push(eval_inner(arg, env, ctx, depth + 1, bindings)?);
            }
            // A single list argument expands to its elements.
            let mut was_list = false;
            if values.len() == 1 {
                if let Value::List(items) = &values[0] {
                    values = items.clone();
                    was_list = true;
                }
            }
            if values.len() < 2 && !was_list {
                return Err(arity_error(name, 2, values.len()));
            }
            if values.is_empty() {
                return Err(CalcError::DomainError(format!(
                    "{name} requires at least one value"
                )));
            }
            if values.iter().all(|v| matches!(v, Value::Rational(_))) {
                let mut best = match &values[0] {
                    Value::Rational(r) => r.clone(),
                    _ => unreachable!(),
                };
                for v in &values[1..] {
                    let r = match v {
                        Value::Rational(r) => r,
                        _ => unreachable!(),
                    };
                    if (name == "min" && r < &best) || (name == "max" && r > &best) {
                        best = r.clone();
                    }
                }
                return Ok(Value::Rational(best));
            }
            let mut best: Option<Real> = None;
            for v in &values {
                let r = value_to_real(v, ctx)?;
                let take = match &best {
                    None => true,
                    Some(b) => {
                        let diff = r.sub(b, ctx.precision)?;
                        if name == "min" {
                            diff.is_negative()
                        } else {
                            !diff.is_negative() && !diff.is_zero()
                        }
                    }
                };
                if take {
                    best = Some(r);
                }
            }
            Ok(Value::Real(best.unwrap()))
        }
        // Random number family. `rand()` is uniform in [0, 1);
        // `rand(seed)` reseeds and returns the first value.
        "rand" | "randInt" | "randNorm" | "randBinom" => match name {
            "rand" => {
                if args.len() == 1 {
                    let seed =
                        value_as_integer(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?)?;
                    rng_seed(seed as u64);
                } else if !args.is_empty() {
                    return Err(arity_error("rand", 0, args.len()));
                }
                Ok(Value::Real(Real::from_f64(rng_uniform(), ctx.precision)?))
            }
            "randInt" => {
                if args.len() != 2 {
                    return Err(arity_error("randInt", 2, args.len()));
                }
                let lo = value_as_integer(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?)?;
                let hi = value_as_integer(&eval_inner(&args[1], env, ctx, depth + 1, bindings)?)?;
                if lo > hi {
                    return Err(CalcError::DomainError(
                        "randInt requires min <= max".to_string(),
                    ));
                }
                let span = (hi as i128 - lo as i128 + 1) as u128;
                let offset = (rng_next_u64() as u128 % span) as i64;
                Ok(Value::Rational(Rational::from_i64(
                    lo.wrapping_add(offset),
                    1,
                )?))
            }
            "randNorm" => {
                if args.len() != 2 {
                    return Err(arity_error("randNorm", 2, args.len()));
                }
                let mu = value_as_f64(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?)?;
                let sigma = value_as_f64(&eval_inner(&args[1], env, ctx, depth + 1, bindings)?)?;
                if sigma <= 0.0 || !sigma.is_finite() || !mu.is_finite() {
                    return Err(CalcError::DomainError(
                        "randNorm requires sigma > 0".to_string(),
                    ));
                }
                // Box–Muller.
                let u1 = rng_uniform().max(f64::MIN_POSITIVE);
                let u2 = rng_uniform();
                let z = (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos();
                Ok(Value::Real(Real::from_f64(mu + sigma * z, ctx.precision)?))
            }
            _ => {
                // randBinom
                if args.len() != 2 {
                    return Err(arity_error("randBinom", 2, args.len()));
                }
                let n = value_as_integer(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?)?;
                let p = value_as_f64(&eval_inner(&args[1], env, ctx, depth + 1, bindings)?)?;
                if !(0..=10_000).contains(&n) || !(0.0..=1.0).contains(&p) {
                    return Err(CalcError::DomainError(
                        "randBinom requires 0 <= n <= 10000 and 0 <= p <= 1".to_string(),
                    ));
                }
                let mut successes = 0i64;
                for _ in 0..n {
                    if rng_uniform() < p {
                        successes += 1;
                    }
                }
                Ok(Value::Rational(Rational::from_i64(successes, 1)?))
            }
        },
        // `remainder`/`mod`: a - b * floor(a / b) (sign of divisor).
        "remainder" | "mod" => {
            if args.len() != 2 {
                return Err(arity_error(name, 2, args.len()));
            }
            let a = eval_inner(&args[0], env, ctx, depth + 1, bindings)?;
            let b = eval_inner(&args[1], env, ctx, depth + 1, bindings)?;
            match (a, b) {
                (Value::Rational(a), Value::Rational(b)) => {
                    let q = a.div(&b)?.floor();
                    Ok(Value::Rational(a.sub(&b.mul(&q)?)?))
                }
                (a, b) => {
                    let a = value_to_real(&a, ctx)?;
                    let b = value_to_real(&b, ctx)?;
                    let q = a.div(&b, ctx.precision)?.floor(ctx.precision)?;
                    Ok(Value::Real(
                        a.sub(&b.mul(&q, ctx.precision)?, ctx.precision)?,
                    ))
                }
            }
        }
        // `root(x, n)`: n-th root; negative x only for odd n.
        "root" => {
            if args.len() != 2 {
                return Err(arity_error("root", 2, args.len()));
            }
            let n = round_places(&eval_inner(&args[1], env, ctx, depth + 1, bindings)?)?;
            if n == 0 || n == i64::MIN {
                return Err(CalcError::DomainError(
                    "root index must be non-zero".to_string(),
                ));
            }
            let x = value_to_real(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?, ctx)?;
            if x.is_negative() && n % 2 == 0 {
                return Err(CalcError::DomainError(
                    "even root of a negative number".to_string(),
                ));
            }
            let exponent = Real::from_integer(1, ctx.precision)
                .div(&Real::from_integer(n, ctx.precision), ctx.precision)?;
            let result = if x.is_negative() {
                x.neg(ctx.precision)?
                    .pow(&exponent, ctx.precision)?
                    .neg(ctx.precision)?
            } else {
                x.pow(&exponent, ctx.precision)?
            };
            Ok(Value::Real(result))
        }
        // `percent(x, y)` = x * y / 100; `pctchg(new, old)` =
        // (new - old) / old * 100.
        "percent" | "pctchg" => {
            if args.len() != 2 {
                return Err(arity_error(name, 2, args.len()));
            }
            let a = eval_inner(&args[0], env, ctx, depth + 1, bindings)?;
            let b = eval_inner(&args[1], env, ctx, depth + 1, bindings)?;
            match (a, b) {
                (Value::Rational(a), Value::Rational(b)) => {
                    let hundred = Rational::from_i64(100, 1).unwrap();
                    Ok(Value::Rational(if name == "percent" {
                        a.mul(&b)?.div(&hundred)?
                    } else {
                        a.sub(&b)?.div(&b)?.mul(&hundred)?
                    }))
                }
                (a, b) => {
                    let a = value_to_real(&a, ctx)?;
                    let b = value_to_real(&b, ctx)?;
                    let hundred = Real::from_integer(100, ctx.precision);
                    Ok(Value::Real(if name == "percent" {
                        a.mul(&b, ctx.precision)?.div(&hundred, ctx.precision)?
                    } else {
                        a.sub(&b, ctx.precision)?
                            .div(&b, ctx.precision)?
                            .mul(&hundred, ctx.precision)?
                    }))
                }
            }
        }
        // `frac(x)`: best rational approximation, denominator <= 1000.
        "frac" => {
            if args.len() != 1 {
                return Err(arity_error("frac", 1, args.len()));
            }
            let rational = match eval_inner(&args[0], env, ctx, depth + 1, bindings)? {
                Value::Rational(r) => r,
                Value::Real(r) => Rational::from_decimal_str(&r.to_string()).map_err(|_| {
                    CalcError::DomainError("frac() expects a numeric value".to_string())
                })?,
                _ => {
                    return Err(CalcError::DomainError(
                        "frac() expects a numeric value".to_string(),
                    ))
                }
            };
            Ok(Value::Rational(frac_approx(&rational, 1000)))
        }
        // `round(x)` rounds to the nearest integer; `round(x, n)`
        // rounds to `n` decimal places (negative `n` rounds to
        // tens/hundreds). Ties go away from zero. Rationals stay
        // exact; Reals stay Real.
        "round" => {
            if !(1..=2).contains(&args.len()) {
                return Err(arity_error("round", 1, args.len()));
            }
            let places: i64 = if args.len() == 2 {
                round_places(&eval_inner(&args[1], env, ctx, depth + 1, bindings)?)?
            } else {
                0
            };
            if !(-200..=200).contains(&places) {
                return Err(CalcError::DomainError(
                    "round places out of range (-200..=200)".to_string(),
                ));
            }
            match eval_inner(&args[0], env, ctx, depth + 1, bindings)? {
                Value::Rational(r) => Ok(Value::Rational(round_rational(&r, places)?)),
                Value::Real(r) => {
                    let factor = Real::from_integer(10, ctx.precision)
                        .pow(&Real::from_integer(places, ctx.precision), ctx.precision)?;
                    let scaled = r.mul(&factor, ctx.precision)?;
                    let rounded = scaled.round_to_integer_ties_away(ctx.precision)?;
                    Ok(Value::Real(rounded.div(&factor, ctx.precision)?))
                }
                _ => Err(CalcError::DomainError(
                    "round() expects a numeric value".to_string(),
                )),
            }
        }
        // `real(x)` forces a numeric value into high-precision
        // decimal form, discarding exact rational representation.
        "real" => {
            if args.len() != 1 {
                return Err(arity_error("real", 1, args.len()));
            }
            match eval_inner(&args[0], env, ctx, depth + 1, bindings)? {
                Value::Real(r) => Ok(Value::Real(r)),
                Value::Rational(r) => Ok(Value::Real(r.to_real(ctx.precision))),
                _ => Err(CalcError::DomainError(
                    "real() expects a numeric value".to_string(),
                )),
            }
        }
        // `log` is an alias for the natural log, optionally to a
        // given base. The parser rewrites `log(...)` calls to `ln`,
        // so this arm serves program tokens, which bypass parsing.
        "log" => match args.len() {
            1 => {
                let arg =
                    value_to_real(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?, ctx)?;
                Ok(Value::Real(arg.ln(ctx.precision)?))
            }
            2 => {
                let x = value_to_real(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?, ctx)?;
                let base =
                    value_to_real(&eval_inner(&args[1], env, ctx, depth + 1, bindings)?, ctx)?;
                Ok(Value::Real(
                    x.ln(ctx.precision)?
                        .div(&base.ln(ctx.precision)?, ctx.precision)?,
                ))
            }
            _ => Err(arity_error("log", 1, args.len())),
        },
        "sin" | "cos" | "tan" | "sec" | "csc" | "cot" | "exp" | "ln" | "log10" | "sqrt" | "abs"
        | "floor" | "ceil" | "trunc" | "sign" | "ipart" | "fpart" | "lpn1" | "asin" | "acos"
        | "atan" | "arcsec" | "arccsc" | "arccot" | "sinh" | "cosh" | "tanh" | "asinh"
        | "acosh" | "atanh" | "erf" | "erfi" | "fresnels" | "fresnelc" | "ei" | "ci" | "si"
        | "gamma" | "digamma" | "lambertw" | "j0" | "j1" | "y0" | "y1" => {
            if args.len() != 1 {
                return Err(arity_error(name, 1, args.len()));
            }
            if matches!(
                name,
                "erf"
                    | "erfi"
                    | "fresnels"
                    | "fresnelc"
                    | "ei"
                    | "ci"
                    | "si"
                    | "gamma"
                    | "digamma"
                    | "lambertw"
                    | "j0"
                    | "j1"
                    | "y0"
                    | "y1"
            ) {
                let arg =
                    value_to_real(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?, ctx)?;
                let result = match name {
                    "erf" => crate::special::erf_real(&arg, ctx.precision)?,
                    "erfi" => crate::special::erfi_real(&arg, ctx.precision)?,
                    "fresnels" => crate::special::fresnels_real(&arg, ctx.precision)?,
                    "fresnelc" => crate::special::fresnelc_real(&arg, ctx.precision)?,
                    "ei" => crate::special::ei_real(&arg, ctx.precision)?,
                    "ci" => crate::special::ci_real(&arg, ctx.precision)?,
                    "si" => crate::special::si_real(&arg, ctx.precision)?,
                    "gamma" => crate::special::gamma_real(&arg, ctx.precision)?,
                    "digamma" => crate::special::digamma_real(&arg, ctx.precision)?,
                    "lambertw" => crate::special::lambertw_real(&arg, ctx.precision)?,
                    "j0" => crate::special::bessel_j0_real(&arg, ctx.precision)?,
                    "j1" => crate::special::bessel_j1_real(&arg, ctx.precision)?,
                    "y0" => crate::special::bessel_y0_real(&arg, ctx.precision)?,
                    "y1" => crate::special::bessel_y1_real(&arg, ctx.precision)?,
                    _ => unreachable!(),
                };
                return Ok(Value::Real(result));
            }
            if matches!(name, "asin" | "acos" | "atan" | "asinh" | "acosh" | "atanh") {
                let arg =
                    value_to_real(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?, ctx)?;
                let result = match name {
                    "asin" => arg.asin(ctx.precision)?,
                    "acos" => arg.acos(ctx.precision)?,
                    "atan" => arg.atan(ctx.precision)?,
                    "asinh" => arg.asinh(ctx.precision)?,
                    "acosh" => arg.acosh(ctx.precision)?,
                    "atanh" => arg.atanh(ctx.precision)?,
                    _ => unreachable!(),
                };
                return if ctx.angle_mode == AngleMode::Degrees
                    && matches!(name, "asin" | "acos" | "atan")
                {
                    let factor = constant_real(Constant::Pi, ctx)?
                        .div(&Real::from_integer(180, ctx.precision), ctx.precision)?;
                    Ok(Value::Real(result.div(&factor, ctx.precision)?))
                } else {
                    Ok(Value::Real(result))
                };
            }
            if matches!(name, "arcsec" | "arccsc" | "arccot") {
                let arg =
                    value_to_real(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?, ctx)?;
                if matches!(name, "arcsec" | "arccsc") && arg.abs().to_f64_lossy() < 1.0 {
                    return Err(CalcError::DomainError(format!(
                        "{name} argument with |x| < 1"
                    )));
                }
                if name == "arccot" && arg.is_zero() {
                    return Err(CalcError::DomainError("arccot of 0".to_string()));
                }
                let recip = Real::from_integer(1, ctx.precision).div(&arg, ctx.precision)?;
                let mut result = match name {
                    "arcsec" => recip.acos(ctx.precision)?,
                    "arccsc" => recip.asin(ctx.precision)?,
                    "arccot" => {
                        let r = recip.atan(ctx.precision)?;
                        if arg.is_negative() {
                            r.add(&constant_real(Constant::Pi, ctx)?, ctx.precision)?
                        } else {
                            r
                        }
                    }
                    _ => unreachable!(),
                };
                if ctx.angle_mode == AngleMode::Degrees {
                    let factor = constant_real(Constant::Pi, ctx)?
                        .div(&Real::from_integer(180, ctx.precision), ctx.precision)?;
                    result = result.div(&factor, ctx.precision)?;
                }
                return Ok(Value::Real(result));
            }
            if matches!(name, "sinh" | "cosh" | "tanh") {
                let arg =
                    value_to_real(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?, ctx)?;
                let result = match name {
                    "sinh" => arg.sinh(ctx.precision)?,
                    "cosh" => arg.cosh(ctx.precision)?,
                    "tanh" => arg.tanh(ctx.precision)?,
                    _ => unreachable!(),
                };
                return Ok(Value::Real(result));
            }
            if matches!(name, "sec" | "csc" | "cot") {
                let arg = to_radians(
                    value_to_real(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?, ctx)?,
                    ctx,
                )?;
                let result = match name {
                    "sec" => Real::from_integer(1, ctx.precision)
                        .div(&arg.cos(ctx.precision)?, ctx.precision)?,
                    "csc" => Real::from_integer(1, ctx.precision)
                        .div(&arg.sin(ctx.precision)?, ctx.precision)?,
                    "cot" => arg
                        .cos(ctx.precision)?
                        .div(&arg.sin(ctx.precision)?, ctx.precision)?,
                    _ => unreachable!(),
                };
                return Ok(Value::Real(result));
            }
            if matches!(name, "floor" | "ceil" | "trunc") {
                // Evaluate the argument exactly once; rationals
                // stay exact, reals stay Real.
                return match eval_inner(&args[0], env, ctx, depth + 1, bindings)? {
                    Value::Rational(r) => Ok(Value::Rational(match name {
                        "floor" => r.floor(),
                        "ceil" => r.ceil(),
                        _ => r.trunc(),
                    })),
                    Value::Real(r) => Ok(Value::Real(match name {
                        "floor" => r.floor(ctx.precision)?,
                        "ceil" => r.ceil(ctx.precision)?,
                        _ => r.trunc(ctx.precision)?,
                    })),
                    _ => Err(CalcError::DomainError(format!(
                        "{name}() expects a numeric value"
                    ))),
                };
            }
            if matches!(name, "sign" | "ipart" | "fpart") {
                // Evaluate the argument exactly once; rationals
                // stay exact, reals stay Real.
                return match eval_inner(&args[0], env, ctx, depth + 1, bindings)? {
                    Value::Rational(r) => Ok(Value::Rational(match name {
                        "sign" => {
                            if r < Rational::from_i64(0, 1).unwrap() {
                                Rational::from_i64(-1, 1).unwrap()
                            } else if r.is_zero() {
                                Rational::from_i64(0, 1).unwrap()
                            } else {
                                Rational::from_i64(1, 1).unwrap()
                            }
                        }
                        "ipart" => r.trunc(),
                        _ => r.sub(&r.trunc())?,
                    })),
                    Value::Real(r) => Ok(Value::Real(match name {
                        "sign" => Real::from_integer(
                            if r.is_negative() {
                                -1
                            } else if r.is_zero() {
                                0
                            } else {
                                1
                            },
                            ctx.precision,
                        ),
                        "ipart" => r.trunc(ctx.precision)?,
                        _ => r.sub(&r.trunc(ctx.precision)?, ctx.precision)?,
                    })),
                    _ => Err(CalcError::DomainError(format!(
                        "{name}() expects a numeric value"
                    ))),
                };
            }
            if name == "abs" {
                // Evaluate the argument exactly once.
                match eval_inner(&args[0], env, ctx, depth + 1, bindings)? {
                    Value::Complex(re, im) => {
                        let modulus = re
                            .mul(&re, ctx.precision)?
                            .add(&im.mul(&im, ctx.precision)?, ctx.precision)?
                            .sqrt(ctx.precision)?;
                        return Ok(Value::Real(modulus));
                    }
                    Value::Rational(r) => return Ok(Value::Rational(r.abs())),
                    other => return Ok(Value::Real(value_to_real(&other, ctx)?.abs())),
                }
            }
            let arg = value_to_real(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?, ctx)?;
            let result = match name {
                "sin" => to_radians(arg, ctx)?.sin(ctx.precision)?,
                "cos" => to_radians(arg, ctx)?.cos(ctx.precision)?,
                "tan" => to_radians(arg, ctx)?.tan(ctx.precision)?,
                "exp" => arg.exp(ctx.precision)?,
                "ln" => arg.ln(ctx.precision)?,
                "log10" => arg.log10(ctx.precision)?,
                "sqrt" => arg.sqrt(ctx.precision)?,
                "abs" => arg.abs(),
                "lpn1" => arg
                    .add(&Real::from_integer(1, ctx.precision), ctx.precision)?
                    .ln(ctx.precision)?,
                _ => unreachable!("builtin names checked above"),
            };
            Ok(Value::Real(result))
        }
        "complex" | "re" | "im" | "conj" | "det" | "inv" | "transpose" | "trace" | "convert"
        | "mean" | "variance" | "stddev" | "median" | "sum" | "product" | "normpdf" | "normcdf"
        | "invNorm" | "binompmf" | "binomcdf" | "poissonpmf" | "poissoncdf" | "geometpdf"
        | "geometcdf" | "expcdf" | "invExp" | "tcdf" | "invT" | "chi2cdf" | "invChi2" | "gcd"
        | "lcm" | "factorial" | "prime" | "pfact" | "fnInt" | "nDeriv" | "fMin" | "fMax"
        | "identity" | "dim" | "row" | "col" | "eigenvalues" | "npv" | "irr" | "pmt" | "fv"
        | "pv" | "dms" | "todms" | "tobase" | "frombase" | "band" | "bor" | "bxor" | "bnot"
        | "shl" | "shr" | "list" | "length" | "get" | "put" | "append" | "concat" | "sort"
        | "reverse" | "seq" | "linreg" | "quadreg" | "expreg" | "lnreg" | "logreg" | "powreg"
        | "ztest" | "ttest" | "chisqtest" => {
            eval_extended_builtin(name, args, env, ctx, depth, bindings)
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
                child.define_variable(param, eval_inner(arg, env, ctx, depth + 1, bindings)?);
            }
            eval_inner(&func.body, &child, ctx, depth + 1, bindings)
        }
    }
}

fn eval_extended_builtin(
    name: &str,
    args: &[Expr],
    env: &Env,
    ctx: &Context,
    depth: usize,
    bindings: &[(&str, Value)],
) -> Result<Value, CalcError> {
    let eval_args = |n: usize| -> Result<Vec<Value>, CalcError> {
        if args.len() != n {
            return Err(arity_error(name, n, args.len()));
        }
        args.iter()
            .map(|a| eval_inner(a, env, ctx, depth + 1, bindings))
            .collect()
    };
    let to_real_value = |v: &Value| -> Result<Real, CalcError> {
        match v {
            Value::Real(r) => Ok(r.clone()),
            Value::Rational(r) => Ok(Real::from_rational(r, ctx.precision)),
            _ => Err(CalcError::DomainError(format!(
                "{name} expects a numeric argument"
            ))),
        }
    };
    match name {
        "complex" => {
            let v = eval_args(2)?;
            Ok(Value::Complex(to_real_value(&v[0])?, to_real_value(&v[1])?))
        }
        "re" | "im" => {
            let v = eval_args(1)?;
            match &v[0] {
                Value::Complex(re, im) => Ok(Value::Real(if name == "re" {
                    re.clone()
                } else {
                    im.clone()
                })),
                _ => Err(CalcError::DomainError(format!(
                    "{name} expects a complex argument"
                ))),
            }
        }
        "conj" => {
            let v = eval_args(1)?;
            match &v[0] {
                Value::Complex(re, im) => Ok(Value::Complex(re.clone(), im.neg(ctx.precision)?)),
                _ => Err(CalcError::DomainError(
                    "conj expects a complex argument".to_string(),
                )),
            }
        }
        "det" | "inv" | "transpose" | "trace" => {
            let v = eval_args(1)?;
            let m = match &v[0] {
                Value::Matrix(m) => m.clone(),
                _ => {
                    return Err(CalcError::DomainError(format!(
                        "{name} expects a matrix argument"
                    )))
                }
            };
            let reals = matrix_to_reals(&m, ctx)?;
            match name {
                "det" => Ok(Value::Real(matrix_det(&reals, ctx)?)),
                "inv" => Ok(Value::Matrix(
                    matrix_inv(&reals, ctx)?
                        .iter()
                        .map(|row| row.iter().map(|x| Value::Real(x.clone())).collect())
                        .collect(),
                )),
                "transpose" => {
                    let cols = reals.first().map(Vec::len).unwrap_or(0);
                    let mut out = Vec::with_capacity(cols);
                    for j in 0..cols {
                        out.push(
                            reals
                                .iter()
                                .map(|row| Value::Real(row[j].clone()))
                                .collect(),
                        );
                    }
                    Ok(Value::Matrix(out))
                }
                "trace" => {
                    if reals.iter().any(|row| row.len() != reals.len()) {
                        return Err(CalcError::DomainError(
                            "trace requires a square matrix".to_string(),
                        ));
                    }
                    let mut sum = Real::from_integer(0, ctx.precision);
                    for (i, row) in reals
                        .iter()
                        .enumerate()
                        .take(reals.len().min(row_len(&reals)))
                    {
                        sum = sum.add(&row[i], ctx.precision)?;
                    }
                    Ok(Value::Real(sum))
                }
                _ => unreachable!(),
            }
        }
        "convert" => {
            let v = eval_args(3)?;
            let from = match &v[1] {
                Value::Text(s) => s.clone(),
                _ => {
                    return Err(CalcError::DomainError(
                        "convert expects unit names".to_string(),
                    ))
                }
            };
            let to = match &v[2] {
                Value::Text(s) => s.clone(),
                _ => {
                    return Err(CalcError::DomainError(
                        "convert expects unit names".to_string(),
                    ))
                }
            };
            // Exact rational path: route through units::base_info /
            // temperature_to_kelvin so every unit units.rs knows
            // (yd, Wh, kcal, mL, t, mg, ms, kJ, ...) converts exactly
            // and e.g. 25 C -> 5963/20 K, not a rounded f64.
            if let Value::Rational(amount) = &v[0] {
                return convert_rational(amount, &from, &to)
                    .map(Value::Rational)
                    .map_err(|_| {
                        CalcError::DomainError(format!("cannot convert from {from} to {to}"))
                    });
            }
            let amount = to_real_value(&v[0])?;
            Ok(Value::Real(convert_real(
                &amount,
                &from,
                &to,
                ctx.precision,
            )?))
        }
        "mean" | "variance" | "stddev" | "median" | "sum" | "product" => {
            if args.is_empty() {
                return Err(arity_error(name, 1, 0));
            }
            let mut v = eval_args(args.len())?;
            // A single list argument expands to its elements.
            if v.len() == 1 {
                if let Value::List(items) = &v[0] {
                    v = items.clone();
                }
            }
            if v.is_empty() {
                // sum/product keep their identities; the rest need data.
                return match name {
                    "sum" => Ok(Value::Rational(Rational::from_i64(0, 1).unwrap())),
                    "product" => Ok(Value::Rational(Rational::from_i64(1, 1).unwrap())),
                    _ => Err(CalcError::DomainError(format!(
                        "{name} requires at least one value"
                    ))),
                };
            }
            // Exact path when every input is rational.
            if v.iter().all(|x| matches!(x, Value::Rational(_))) {
                let rs: Vec<Rational> = v
                    .iter()
                    .map(|x| match x {
                        Value::Rational(r) => r.clone(),
                        _ => unreachable!(),
                    })
                    .collect();
                let zero = Rational::from_i64(0, 1).unwrap();
                let mut sum = zero.clone();
                for r in &rs {
                    sum = sum.add(r)?;
                }
                match name {
                    "sum" => return Ok(Value::Rational(sum)),
                    "product" => {
                        let mut acc = Rational::from_i64(1, 1).unwrap();
                        for r in &rs {
                            acc = acc.mul(r)?;
                        }
                        return Ok(Value::Rational(acc));
                    }
                    "mean" => {
                        return Ok(Value::Rational(
                            sum.div(&Rational::from_i64(rs.len() as i64, 1).unwrap())?,
                        ));
                    }
                    "median" => {
                        let mut s = rs.clone();
                        s.sort();
                        let n = s.len();
                        return Ok(Value::Rational(if n % 2 == 1 {
                            s[n / 2].clone()
                        } else {
                            s[n / 2 - 1]
                                .add(&s[n / 2])?
                                .div(&Rational::from_i64(2, 1).unwrap())?
                        }));
                    }
                    "variance" => {
                        let mean = sum.div(&Rational::from_i64(rs.len() as i64, 1).unwrap())?;
                        let mut acc = zero.clone();
                        for r in &rs {
                            acc = acc.add(&r.sub(&mean)?.mul(&r.sub(&mean)?)?)?;
                        }
                        return Ok(Value::Rational(
                            acc.div(&Rational::from_i64(rs.len() as i64, 1).unwrap())?,
                        ));
                    }
                    "stddev" => {
                        let mean = sum.div(&Rational::from_i64(rs.len() as i64, 1).unwrap())?;
                        let mut acc = zero.clone();
                        for r in &rs {
                            acc = acc.add(&r.sub(&mean)?.mul(&r.sub(&mean)?)?)?;
                        }
                        let var = acc.div(&Rational::from_i64(rs.len() as i64, 1).unwrap())?;
                        return Ok(Value::Real(
                            Real::from_rational(&var, ctx.precision).sqrt(ctx.precision)?,
                        ));
                    }
                    _ => unreachable!(),
                }
            }
            let xs: Vec<f64> = v.iter().map(value_as_f64).collect::<Result<_, _>>()?;
            let out = match name {
                "sum" => xs.iter().sum(),
                "product" => xs.iter().product(),
                "mean" => xs.iter().sum::<f64>() / xs.len() as f64,
                "median" => {
                    let mut s = xs.clone();
                    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    let n = s.len();
                    if n % 2 == 1 {
                        s[n / 2]
                    } else {
                        0.5 * (s[n / 2 - 1] + s[n / 2])
                    }
                }
                "variance" => {
                    let mean = xs.iter().sum::<f64>() / xs.len() as f64;
                    xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / xs.len() as f64
                }
                "stddev" => {
                    let mean = xs.iter().sum::<f64>() / xs.len() as f64;
                    (xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / xs.len() as f64).sqrt()
                }
                _ => unreachable!(),
            };
            Ok(Value::Real(Real::from_f64(out, ctx.precision)?))
        }
        "normpdf" => {
            let (x, mu, sigma) = if args.len() == 1 {
                (
                    value_as_f64(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?)?,
                    0.0,
                    1.0,
                )
            } else if args.len() == 3 {
                (
                    value_as_f64(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?)?,
                    value_as_f64(&eval_inner(&args[1], env, ctx, depth + 1, bindings)?)?,
                    value_as_f64(&eval_inner(&args[2], env, ctx, depth + 1, bindings)?)?,
                )
            } else {
                return Err(arity_error("normpdf", 1, args.len()));
            };
            if sigma <= 0.0 || !sigma.is_finite() {
                return Err(CalcError::DomainError(
                    "normpdf requires sigma > 0".to_string(),
                ));
            }
            let z = (x - mu) / sigma;
            Ok(Value::Real(Real::from_f64(
                (-z * z / 2.0).exp() / (sigma * (2.0 * std::f64::consts::PI).sqrt()),
                ctx.precision,
            )?))
        }
        "normcdf" => {
            let (x, mu, sigma) = if args.len() == 1 {
                (
                    to_real_value(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?)?,
                    Real::from_integer(0, ctx.precision),
                    Real::from_integer(1, ctx.precision),
                )
            } else if args.len() == 3 {
                let x = to_real_value(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?)?;
                let mu = to_real_value(&eval_inner(&args[1], env, ctx, depth + 1, bindings)?)?;
                let sigma = to_real_value(&eval_inner(&args[2], env, ctx, depth + 1, bindings)?)?;
                if sigma.is_negative() || sigma.is_zero() {
                    return Err(CalcError::DomainError(
                        "normcdf requires sigma > 0".to_string(),
                    ));
                }
                (x, mu, sigma)
            } else {
                return Err(arity_error("normcdf", 1, args.len()));
            };
            let sqrt_two = Real::from_integer(2, ctx.precision).sqrt(ctx.precision)?;
            let z = x
                .sub(&mu, ctx.precision)?
                .div(&sigma, ctx.precision)?
                .div(&sqrt_two, ctx.precision)?;
            let erf_val = crate::special::erf_real(&z, ctx.precision)?;
            let result = Real::from_integer(1, ctx.precision)
                .add(&erf_val, ctx.precision)?
                .div(&Real::from_integer(2, ctx.precision), ctx.precision)?;
            Ok(Value::Real(result))
        }
        "invNorm" => {
            let (p, mu, sigma) = if args.len() == 1 {
                (
                    value_as_f64(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?)?,
                    0.0,
                    1.0,
                )
            } else if args.len() == 3 {
                (
                    value_as_f64(&eval_inner(&args[0], env, ctx, depth + 1, bindings)?)?,
                    value_as_f64(&eval_inner(&args[1], env, ctx, depth + 1, bindings)?)?,
                    value_as_f64(&eval_inner(&args[2], env, ctx, depth + 1, bindings)?)?,
                )
            } else {
                return Err(arity_error("invNorm", 1, args.len()));
            };
            if sigma <= 0.0 || !sigma.is_finite() {
                return Err(CalcError::DomainError(
                    "invNorm requires sigma > 0".to_string(),
                ));
            }
            let z = crate::special::inv_norm_f64(p)?;
            Ok(Value::Real(Real::from_f64(mu + sigma * z, ctx.precision)?))
        }
        "binomcdf" => {
            let v = eval_args(3)?;
            let n = value_as_integer(&v[0])?;
            let p = value_as_f64(&v[1])?;
            let x = value_as_integer(&v[2])?;
            if !(0..=10_000).contains(&n) || !(0.0..=1.0).contains(&p) || x < 0 {
                return Err(CalcError::DomainError(
                    "binomcdf arguments out of range".to_string(),
                ));
            }
            if x >= n {
                return Ok(Value::Real(Real::from_integer(1, ctx.precision)));
            }
            let mut sum = 0.0;
            for k in 0..=x {
                sum += binom_pmf_f64(n, p, k)?;
            }
            Ok(Value::Real(Real::from_f64(sum, ctx.precision)?))
        }
        "poissoncdf" => {
            let v = eval_args(2)?;
            let lambda = value_as_f64(&v[0])?;
            let x = value_as_integer(&v[1])?;
            if lambda < 0.0 || !lambda.is_finite() || x < 0 {
                return Err(CalcError::DomainError(
                    "poissoncdf arguments out of range".to_string(),
                ));
            }
            // P(X <= x) = Q(x + 1, lambda) = 1 - P(x + 1, lambda);
            // the incomplete-gamma form does not underflow for
            // large lambda (unlike the exp(-lambda) recurrence).
            let result = 1.0 - crate::special::incomplete_gamma_p((x + 1) as f64, lambda)?;
            Ok(Value::Real(Real::from_f64(result, ctx.precision)?))
        }
        "geometpdf" => {
            let v = eval_args(2)?;
            let p = value_as_f64(&v[0])?;
            let k = value_as_integer(&v[1])?;
            if !(0.0..=1.0).contains(&p) || k < 1 {
                return Err(CalcError::DomainError(
                    "geometpdf requires 0 <= p <= 1 and k >= 1".to_string(),
                ));
            }
            Ok(Value::Real(Real::from_f64(
                (1.0 - p).powi((k - 1) as i32) * p,
                ctx.precision,
            )?))
        }
        "geometcdf" => {
            let v = eval_args(2)?;
            let p = value_as_f64(&v[0])?;
            let k = value_as_integer(&v[1])?;
            if !(0.0..=1.0).contains(&p) || k < 0 {
                return Err(CalcError::DomainError(
                    "geometcdf requires 0 <= p <= 1 and k >= 0".to_string(),
                ));
            }
            Ok(Value::Real(Real::from_f64(
                1.0 - (1.0 - p).powi(k as i32),
                ctx.precision,
            )?))
        }
        "expcdf" => {
            let v = eval_args(2)?;
            let lambda = value_as_f64(&v[0])?;
            let x = value_as_f64(&v[1])?;
            if lambda <= 0.0 || !lambda.is_finite() {
                return Err(CalcError::DomainError(
                    "expcdf requires lambda > 0".to_string(),
                ));
            }
            let result = if x <= 0.0 {
                0.0
            } else {
                1.0 - (-lambda * x).exp()
            };
            Ok(Value::Real(Real::from_f64(result, ctx.precision)?))
        }
        "invExp" => {
            let v = eval_args(2)?;
            let p = value_as_f64(&v[0])?;
            let lambda = value_as_f64(&v[1])?;
            if !(0.0..1.0).contains(&p) || lambda <= 0.0 || !lambda.is_finite() {
                return Err(CalcError::DomainError(
                    "invExp requires 0 < p < 1 and lambda > 0".to_string(),
                ));
            }
            Ok(Value::Real(Real::from_f64(
                -(1.0 - p).ln() / lambda,
                ctx.precision,
            )?))
        }
        "tcdf" => {
            let v = eval_args(2)?;
            let x = value_as_f64(&v[0])?;
            let df = value_as_f64(&v[1])?;
            if df <= 0.0 || !df.is_finite() {
                return Err(CalcError::DomainError("tcdf requires df > 0".to_string()));
            }
            Ok(Value::Real(Real::from_f64(
                t_cdf_f64(x, df)?,
                ctx.precision,
            )?))
        }
        "invT" => {
            let v = eval_args(2)?;
            let p = value_as_f64(&v[0])?;
            let df = value_as_f64(&v[1])?;
            if !(0.0..1.0).contains(&p) || df <= 0.0 || !df.is_finite() {
                return Err(CalcError::DomainError(
                    "invT requires 0 < p < 1 and df > 0".to_string(),
                ));
            }
            Ok(Value::Real(Real::from_f64(
                inv_t_f64(p, df)?,
                ctx.precision,
            )?))
        }
        "chi2cdf" => {
            let v = eval_args(2)?;
            let x = value_as_f64(&v[0])?;
            let df = value_as_f64(&v[1])?;
            if df <= 0.0 || !df.is_finite() {
                return Err(CalcError::DomainError(
                    "chi2cdf requires df > 0".to_string(),
                ));
            }
            let result = if x <= 0.0 {
                0.0
            } else {
                crate::special::incomplete_gamma_p(df / 2.0, x / 2.0)?
            };
            Ok(Value::Real(Real::from_f64(result, ctx.precision)?))
        }
        "invChi2" => {
            let v = eval_args(2)?;
            let p = value_as_f64(&v[0])?;
            let df = value_as_f64(&v[1])?;
            if !(0.0..1.0).contains(&p) || df <= 0.0 || !df.is_finite() {
                return Err(CalcError::DomainError(
                    "invChi2 requires 0 < p < 1 and df > 0".to_string(),
                ));
            }
            Ok(Value::Real(Real::from_f64(
                inv_chi2_f64(p, df)?,
                ctx.precision,
            )?))
        }
        "binompmf" => {
            let v = eval_args(3)?;
            let k = value_as_integer(&v[0])?;
            let n = value_as_integer(&v[1])?;
            let p = value_as_f64(&v[2])?;
            if k < 0 || k > n || n > 10000 || !(0.0..=1.0).contains(&p) {
                return Err(CalcError::DomainError(
                    "binompmf arguments out of range".to_string(),
                ));
            }
            if p == 0.0 {
                return Ok(Value::Real(Real::from_f64(
                    if k == 0 { 1.0 } else { 0.0 },
                    ctx.precision,
                )?));
            }
            if p == 1.0 {
                return Ok(Value::Real(Real::from_f64(
                    if k == n { 1.0 } else { 0.0 },
                    ctx.precision,
                )?));
            }
            // Log-space: never materialise C(n, k) or k!.
            let mut log_coeff = 0.0f64;
            for i in 1..=k.min(n - k) {
                log_coeff += ((n - i + 1) as f64).ln() - (i as f64).ln();
            }
            let log_pmf = log_coeff + (k as f64) * p.ln() + ((n - k) as f64) * (1.0 - p).ln();
            Ok(Value::Real(Real::from_f64(log_pmf.exp(), ctx.precision)?))
        }
        "poissonpmf" => {
            let v = eval_args(2)?;
            let k = value_as_integer(&v[0])?;
            let lambda = value_as_f64(&v[1])?;
            if !(0..=10000).contains(&k) || lambda < 0.0 {
                return Err(CalcError::DomainError(
                    "poissonpmf arguments out of range".to_string(),
                ));
            }
            if lambda == 0.0 {
                return Ok(Value::Real(Real::from_f64(
                    if k == 0 { 1.0 } else { 0.0 },
                    ctx.precision,
                )?));
            }
            let mut log_fact = 0.0f64;
            for i in 1..=k {
                log_fact += (i as f64).ln();
            }
            let log_pmf = -lambda + (k as f64) * lambda.ln() - log_fact;
            Ok(Value::Real(Real::from_f64(log_pmf.exp(), ctx.precision)?))
        }
        "gcd" => {
            let v = eval_args(2)?;
            let a = value_as_integer(&v[0])?.unsigned_abs();
            let b = value_as_integer(&v[1])?.unsigned_abs();
            // i64::MIN has unsigned_abs() == 2^63, which does not fit
            // back into an i64; reject it (and any result that would
            // overflow) instead of truncating.
            let g = gcd_u64(a, b);
            if a > i64::MAX as u64 || b > i64::MAX as u64 || g > i64::MAX as u64 {
                return Err(CalcError::DomainError("gcd overflow".to_string()));
            }
            Ok(Value::Rational(Rational::from_i64(g as i64, 1).unwrap()))
        }
        "lcm" => {
            let v = eval_args(2)?;
            let a = value_as_integer(&v[0])?.unsigned_abs();
            let b = value_as_integer(&v[1])?.unsigned_abs();
            if a == 0 || b == 0 {
                return Ok(Value::Rational(Rational::from_i64(0, 1).unwrap()));
            }
            let reduced = a / gcd_u64(a, b);
            if reduced > i64::MAX as u64 / b {
                return Err(CalcError::DomainError("lcm overflow".to_string()));
            }
            Ok(Value::Rational(
                Rational::from_i64((reduced * b) as i64, 1).unwrap(),
            ))
        }
        "factorial" => {
            let v = eval_args(1)?;
            let n = value_as_integer(&v[0])?;
            if !(0..=200).contains(&n) {
                return Err(CalcError::DomainError("factorial out of range".to_string()));
            }
            let mut acc = Rational::from_i64(1, 1).unwrap();
            for i in 2..=n {
                acc = acc.mul(&Rational::from_i64(i, 1).unwrap()).unwrap();
            }
            Ok(Value::Rational(acc))
        }
        "prime" => {
            let v = eval_args(1)?;
            let n = value_as_integer(&v[0])?;
            // Primes are positive by definition.
            Ok(Value::Bool(n > 0 && is_prime_u64(n as u64)))
        }
        "fnInt" | "nDeriv" | "fMin" | "fMax" => {
            let expected = if name == "nDeriv" { 2 } else { 3 };
            let v = eval_args(expected)?;
            let source = match &v[0] {
                Value::Text(t) => t.clone(),
                _ => {
                    return Err(CalcError::DomainError(format!(
                        "{name} expects an expression string as first argument"
                    )))
                }
            };
            let expr = parser::parse(&source)?;
            let mut bindings: HashMap<String, f64> = HashMap::new();
            let mut eval_at = |x: f64| -> Result<f64, CalcError> {
                bindings.insert("x".to_string(), x);
                eval_f64(&expr, &bindings, ctx.angle_mode)
            };
            match name {
                "fnInt" => {
                    let mut a = value_as_f64(&v[1])?;
                    let mut b = value_as_f64(&v[2])?;
                    if a == b {
                        return Ok(Value::Real(Real::from_integer(0, ctx.precision)));
                    }
                    let mut sign = 1.0;
                    if a > b {
                        std::mem::swap(&mut a, &mut b);
                        sign = -1.0;
                    }
                    let result = sign * adaptive_simpson(&mut eval_at, a, b, 1e-10, 20)?;
                    Ok(Value::Real(Real::from_f64(result, ctx.precision)?))
                }
                "nDeriv" => {
                    let x = value_as_f64(&v[1])?;
                    let h = 1e-6 * x.abs().max(1.0);
                    let result = (eval_at(x + h)? - eval_at(x - h)?) / (2.0 * h);
                    Ok(Value::Real(Real::from_f64(result, ctx.precision)?))
                }
                _ => {
                    let mut a = value_as_f64(&v[1])?;
                    let mut b = value_as_f64(&v[2])?;
                    if a == b {
                        return Ok(Value::Real(Real::from_f64(eval_at(a)?, ctx.precision)?));
                    }
                    if a > b {
                        std::mem::swap(&mut a, &mut b);
                    }
                    let maximize = name == "fMax";
                    let result = golden_extremum(&mut eval_at, a, b, maximize)?;
                    Ok(Value::Real(Real::from_f64(result, ctx.precision)?))
                }
            }
        }
        "npv" | "irr" => {
            if args.len() < 2 {
                return Err(arity_error(name, 2, args.len()));
            }
            let mut cash_flows = Vec::with_capacity(args.len());
            for arg in args {
                cash_flows.push(value_as_f64(&eval_inner(
                    arg,
                    env,
                    ctx,
                    depth + 1,
                    bindings,
                )?)?);
            }
            if name == "npv" {
                let rate = cash_flows.remove(0);
                if rate <= -1.0 {
                    return Err(CalcError::DomainError("npv requires rate > -1".to_string()));
                }
                let mut total = 0.0;
                for (t, cf) in cash_flows.iter().enumerate() {
                    total += cf / (1.0 + rate).powi(t as i32);
                }
                Ok(Value::Real(Real::from_f64(total, ctx.precision)?))
            } else {
                // IRR by bisection; needs a sign change in NPV.
                if !cash_flows.iter().any(|cf| *cf > 0.0) || !cash_flows.iter().any(|cf| *cf < 0.0)
                {
                    return Err(CalcError::DomainError(
                        "irr requires cash flows with a sign change".to_string(),
                    ));
                }
                let npv_at = |rate: f64| -> f64 {
                    cash_flows
                        .iter()
                        .enumerate()
                        .map(|(t, cf)| cf / (1.0 + rate).powi(t as i32))
                        .sum()
                };
                let mut lo = -0.99;
                let mut hi = 10.0;
                let (flo, fhi) = (npv_at(lo), npv_at(hi));
                if flo == 0.0 {
                    return Ok(Value::Real(Real::from_f64(lo, ctx.precision)?));
                }
                if fhi == 0.0 {
                    return Ok(Value::Real(Real::from_f64(hi, ctx.precision)?));
                }
                if (flo > 0.0) == (fhi > 0.0) {
                    return Err(CalcError::DomainError(
                        "irr requires cash flows with a sign change".to_string(),
                    ));
                }
                for _ in 0..200 {
                    let mid = 0.5 * (lo + hi);
                    let fm = npv_at(mid);
                    if (fm > 0.0) == (flo > 0.0) {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                    if hi - lo < 1e-12 {
                        break;
                    }
                }
                Ok(Value::Real(Real::from_f64(0.5 * (lo + hi), ctx.precision)?))
            }
        }
        "pmt" | "fv" | "pv" => {
            let v = eval_args(3)?;
            let principal = value_as_f64(&v[0])?;
            let rate = value_as_f64(&v[1])?;
            let n = value_as_integer(&v[2])?;
            if n < 1 || rate <= -1.0 {
                return Err(CalcError::DomainError(
                    "pmt/fv/pv require n >= 1 and rate > -1".to_string(),
                ));
            }
            let result = if rate == 0.0 {
                match name {
                    "pmt" => principal / n as f64,
                    "fv" => principal,
                    _ => principal * n as f64,
                }
            } else {
                let growth = (1.0 + rate).powi(n as i32);
                match name {
                    "pmt" => principal * rate * growth / (growth - 1.0),
                    "fv" => principal * growth,
                    _ => principal * (1.0 - growth.recip()) / rate,
                }
            };
            Ok(Value::Real(Real::from_f64(result, ctx.precision)?))
        }
        "dms" => {
            let v = eval_args(3)?;
            let (d, m, s) = (
                value_as_f64(&v[0])?,
                value_as_f64(&v[1])?,
                value_as_f64(&v[2])?,
            );
            if m < 0.0 || s < 0.0 || m >= 60.0 || s >= 60.0 {
                return Err(CalcError::DomainError(
                    "dms requires 0 <= minutes, seconds < 60".to_string(),
                ));
            }
            let sign = if d < 0.0 || (d == 0.0 && (m < 0.0 || s < 0.0)) {
                -1.0
            } else {
                1.0
            };
            Ok(Value::Real(Real::from_f64(
                sign * (d.abs() + m / 60.0 + s / 3600.0),
                ctx.precision,
            )?))
        }
        "todms" => {
            let v = eval_args(1)?;
            let x = value_as_f64(&v[0])?;
            let sign = if x < 0.0 { "-" } else { "" };
            let total = x.abs();
            let mut degrees = total.floor() as i64;
            let mut minutes = ((total - degrees as f64) * 60.0).floor() as i64;
            let mut seconds = ((total - degrees as f64) * 60.0 - minutes as f64) * 60.0;
            // A seconds value rounding up to 60 carries into minutes.
            if seconds >= 59.9999995 {
                seconds = 0.0;
                minutes += 1;
                if minutes >= 60 {
                    minutes = 0;
                    degrees += 1;
                }
            }
            let seconds_text = if seconds.fract() == 0.0 {
                format!("{}", seconds as i64)
            } else {
                format!("{:.6}", seconds)
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_string()
            };
            Ok(Value::Text(format!(
                "{sign}{degrees}°{minutes}'{seconds_text}\""
            )))
        }
        "tobase" => {
            let v = eval_args(2)?;
            let n = value_as_integer(&v[0])?;
            let base = value_as_integer(&v[1])?;
            if n < 0 || !(2..=36).contains(&base) {
                return Err(CalcError::DomainError(
                    "tobase requires n >= 0 and 2 <= base <= 36".to_string(),
                ));
            }
            if n == 0 {
                return Ok(Value::Text("0".to_string()));
            }
            let digits = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
            let mut out = Vec::new();
            let mut n = n;
            while n > 0 {
                out.push(digits[(n % base) as usize]);
                n /= base;
            }
            out.reverse();
            Ok(Value::Text(
                out.into_iter().map(char::from).collect::<String>(),
            ))
        }
        "frombase" => {
            let v = eval_args(2)?;
            let text = match &v[0] {
                Value::Text(t) => t.clone(),
                _ => {
                    return Err(CalcError::DomainError(
                        "frombase expects a text argument".to_string(),
                    ))
                }
            };
            let base = value_as_integer(&v[1])?;
            if !(2..=36).contains(&base) {
                return Err(CalcError::DomainError(
                    "frombase requires 2 <= base <= 36".to_string(),
                ));
            }
            if text.is_empty() {
                return Err(CalcError::DomainError(
                    "frombase expects a non-empty digit string".to_string(),
                ));
            }
            let mut value: i64 = 0;
            for ch in text.chars() {
                let digit = ch.to_digit(base as u32).ok_or_else(|| {
                    CalcError::DomainError(format!("invalid digit {ch:?} for base {base}"))
                })? as i64;
                value = value
                    .checked_mul(base)
                    .and_then(|v| v.checked_add(digit))
                    .ok_or_else(|| CalcError::DomainError("frombase overflow".to_string()))?;
            }
            Ok(Value::Rational(Rational::from_i64(value, 1)?))
        }
        "band" | "bor" | "bxor" | "bnot" | "shl" | "shr" => {
            let arity = if name == "bnot" { 1 } else { 2 };
            let v = eval_args(arity)?;
            let a = value_as_integer(&v[0])?;
            let result = match name {
                "bnot" => !a,
                "band" => a & value_as_integer(&v[1])?,
                "bor" => a | value_as_integer(&v[1])?,
                "bxor" => a ^ value_as_integer(&v[1])?,
                "shl" => {
                    let shift = value_as_integer(&v[1])?;
                    if !(0..=63).contains(&shift) {
                        return Err(CalcError::DomainError(
                            "shift must be in 0..=63".to_string(),
                        ));
                    }
                    a.wrapping_shl(shift as u32)
                }
                _ => {
                    let shift = value_as_integer(&v[1])?;
                    if !(0..=63).contains(&shift) {
                        return Err(CalcError::DomainError(
                            "shift must be in 0..=63".to_string(),
                        ));
                    }
                    a >> shift
                }
            };
            Ok(Value::Rational(Rational::from_i64(result, 1)?))
        }
        "list" => {
            let v = eval_args(args.len())?;
            Ok(Value::List(v))
        }
        "length" => {
            let v = eval_args(1)?;
            match &v[0] {
                Value::List(items) => {
                    Ok(Value::Rational(Rational::from_i64(items.len() as i64, 1)?))
                }
                _ => Err(CalcError::DomainError("length expects a list".to_string())),
            }
        }
        "get" => {
            let v = eval_args(2)?;
            let items = match &v[0] {
                Value::List(items) => items,
                _ => return Err(CalcError::DomainError("get expects a list".to_string())),
            };
            let index = value_as_integer(&v[1])?;
            if !(1..=items.len() as i64).contains(&index) {
                return Err(CalcError::DomainError("get index out of range".to_string()));
            }
            Ok(items[(index - 1) as usize].clone())
        }
        "put" => {
            let v = eval_args(3)?;
            let items = match &v[0] {
                Value::List(items) => items.clone(),
                _ => return Err(CalcError::DomainError("put expects a list".to_string())),
            };
            let index = value_as_integer(&v[1])?;
            if !(1..=items.len() as i64).contains(&index) {
                return Err(CalcError::DomainError("put index out of range".to_string()));
            }
            let mut items = items;
            items[(index - 1) as usize] = v[2].clone();
            Ok(Value::List(items))
        }
        "append" => {
            let v = eval_args(2)?;
            match &v[0] {
                Value::List(items) => {
                    let mut items = items.clone();
                    items.push(v[1].clone());
                    Ok(Value::List(items))
                }
                _ => Err(CalcError::DomainError("append expects a list".to_string())),
            }
        }
        "concat" => {
            let v = eval_args(2)?;
            match (&v[0], &v[1]) {
                (Value::List(a), Value::List(b)) => {
                    let mut items = a.clone();
                    items.extend(b.iter().cloned());
                    Ok(Value::List(items))
                }
                _ => Err(CalcError::DomainError(
                    "concat expects two lists".to_string(),
                )),
            }
        }
        "sort" => {
            let v = eval_args(1)?;
            let items = match &v[0] {
                Value::List(items) => items,
                _ => return Err(CalcError::DomainError("sort expects a list".to_string())),
            };
            // Sort numerically; non-numeric elements are an error.
            let mut keyed: Vec<(Real, Value)> = Vec::with_capacity(items.len());
            for item in items {
                keyed.push((value_to_real(item, ctx)?, item.clone()));
            }
            let sort_error: std::cell::Cell<Option<CalcError>> = std::cell::Cell::new(None);
            keyed.sort_by(|a, b| match a.0.sub(&b.0, ctx.precision) {
                Ok(d) if d.is_negative() => std::cmp::Ordering::Less,
                Ok(d) if d.is_zero() => std::cmp::Ordering::Equal,
                Ok(_) => std::cmp::Ordering::Greater,
                Err(e) => {
                    sort_error.set(Some(e));
                    std::cmp::Ordering::Equal
                }
            });
            if let Some(e) = sort_error.take() {
                return Err(e);
            }
            Ok(Value::List(keyed.into_iter().map(|(_, v)| v).collect()))
        }
        "reverse" => {
            let v = eval_args(1)?;
            match &v[0] {
                Value::List(items) => Ok(Value::List(items.iter().rev().cloned().collect())),
                _ => Err(CalcError::DomainError("reverse expects a list".to_string())),
            }
        }
        "seq" => {
            let v = eval_args(4)?;
            let source = match &v[0] {
                Value::Text(t) => t.clone(),
                _ => {
                    return Err(CalcError::DomainError(
                        "seq expects an expression string as first argument".to_string(),
                    ))
                }
            };
            let expr = parser::parse(&source)?;
            let start = value_as_f64(&v[1])?;
            let end = value_as_f64(&v[2])?;
            let step = value_as_f64(&v[3])?;
            if step == 0.0 {
                return Err(CalcError::DomainError(
                    "seq step must be non-zero".to_string(),
                ));
            }
            let mut items = Vec::new();
            let mut x = start;
            while (step > 0.0 && x <= end + 1e-12) || (step < 0.0 && x >= end - 1e-12) {
                let mut bindings: HashMap<String, f64> = HashMap::new();
                bindings.insert("x".to_string(), x);
                let value = eval_f64(&expr, &bindings, ctx.angle_mode)?;
                if value.fract() == 0.0 && value.abs() <= i64::MAX as f64 {
                    items.push(Value::Rational(Rational::from_i64(value as i64, 1)?));
                } else {
                    items.push(Value::Real(Real::from_f64(value, ctx.precision)?));
                }
                x += step;
                if items.len() > 10_000 {
                    return Err(CalcError::DomainError(
                        "seq produces too many elements".to_string(),
                    ));
                }
            }
            Ok(Value::List(items))
        }
        "linreg" | "quadreg" | "expreg" | "lnreg" | "logreg" | "powreg" => {
            let v = eval_args(2)?;
            let xs = list_numbers(&v[0], ctx)?;
            let ys = list_numbers(&v[1], ctx)?;
            if xs.len() != ys.len() || xs.len() < 2 {
                return Err(CalcError::DomainError(
                    "regression requires two lists of equal length >= 2".to_string(),
                ));
            }
            let result: Vec<f64> = match name {
                "linreg" => {
                    let (slope, intercept) = least_squares_line(&xs, &ys)?;
                    let (r, r2) = correlation(&xs, &ys)?;
                    vec![slope, intercept, r, r2]
                }
                "quadreg" => {
                    if xs.len() < 3 {
                        return Err(CalcError::DomainError(
                            "quadreg requires at least 3 points".to_string(),
                        ));
                    }
                    let mut a = vec![vec![0.0; 3]; 3];
                    let mut b = vec![0.0; 3];
                    for (x, y) in xs.iter().zip(&ys) {
                        let powers = [x * x, *x, 1.0];
                        for i in 0..3 {
                            for j in 0..3 {
                                a[i][j] += powers[i] * powers[j];
                            }
                            b[i] += powers[i] * y;
                        }
                    }
                    solve_linear_system(a, b)?
                }
                "expreg" => {
                    if ys.iter().any(|y| *y <= 0.0) {
                        return Err(CalcError::DomainError(
                            "expreg requires positive y values".to_string(),
                        ));
                    }
                    let ly: Vec<f64> = ys.iter().map(|y| y.ln()).collect();
                    let (_, intercept, slope, _) = {
                        let (slope, intercept) = least_squares_line(&xs, &ly)?;
                        (slope, intercept, slope, 0.0)
                    };
                    vec![intercept.exp(), slope.exp()]
                }
                "lnreg" | "logreg" => {
                    if xs.iter().any(|x| *x <= 0.0) {
                        return Err(CalcError::DomainError(
                            "lnreg/logreg require positive x values".to_string(),
                        ));
                    }
                    let lx: Vec<f64> = if name == "lnreg" {
                        xs.iter().map(|x| x.ln()).collect()
                    } else {
                        xs.iter().map(|x| x.log10()).collect()
                    };
                    let (slope, intercept) = least_squares_line(&lx, &ys)?;
                    vec![intercept, slope]
                }
                _ => {
                    // powreg: ln y = ln a + b ln x.
                    if xs.iter().any(|x| *x <= 0.0) || ys.iter().any(|y| *y <= 0.0) {
                        return Err(CalcError::DomainError(
                            "powreg requires positive x and y values".to_string(),
                        ));
                    }
                    let lx: Vec<f64> = xs.iter().map(|x| x.ln()).collect();
                    let ly: Vec<f64> = ys.iter().map(|y| y.ln()).collect();
                    let (slope, intercept) = least_squares_line(&lx, &ly)?;
                    vec![intercept.exp(), slope]
                }
            };
            let mut row = Vec::with_capacity(result.len());
            for r in &result {
                row.push(Value::Real(Real::from_f64(*r, ctx.precision)?));
            }
            Ok(Value::Matrix(vec![row]))
        }
        "ztest" | "ttest" => {
            let v = eval_args(if name == "ztest" { 3 } else { 2 })?;
            let mu0 = value_as_f64(&v[0])?;
            let xs = list_numbers(&v[if name == "ztest" { 2 } else { 1 }], ctx)?;
            if xs.len() < 2 {
                return Err(CalcError::DomainError(
                    "hypothesis test requires at least 2 observations".to_string(),
                ));
            }
            let mean = xs.iter().sum::<f64>() / xs.len() as f64;
            if name == "ztest" {
                let sigma = value_as_f64(&v[1])?;
                if sigma <= 0.0 || !sigma.is_finite() {
                    return Err(CalcError::DomainError(
                        "ztest requires sigma > 0".to_string(),
                    ));
                }
                let z = (mean - mu0) / (sigma / (xs.len() as f64).sqrt());
                let p = 2.0 * (1.0 - normal_cdf_f64(z.abs()));
                Ok(Value::Matrix(vec![vec![
                    Value::Real(Real::from_f64(z, ctx.precision)?),
                    Value::Real(Real::from_f64(p, ctx.precision)?),
                ]]))
            } else {
                let var =
                    xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (xs.len() - 1) as f64;
                let df = (xs.len() - 1) as f64;
                let t = (mean - mu0) / ((var / xs.len() as f64).sqrt());
                let p = 2.0 * (1.0 - t_cdf_f64(t.abs(), df)?);
                Ok(Value::Matrix(vec![vec![
                    Value::Real(Real::from_f64(t, ctx.precision)?),
                    Value::Real(Real::from_f64(p, ctx.precision)?),
                    Value::Real(Real::from_f64(df, ctx.precision)?),
                ]]))
            }
        }
        "chisqtest" => {
            let v = eval_args(2)?;
            let observed = list_numbers(&v[0], ctx)?;
            let expected = list_numbers(&v[1], ctx)?;
            if observed.len() != expected.len() || observed.len() < 2 {
                return Err(CalcError::DomainError(
                    "chisqtest requires two lists of equal length >= 2".to_string(),
                ));
            }
            let mut chi2 = 0.0;
            for (o, e) in observed.iter().zip(&expected) {
                if *e <= 0.0 {
                    return Err(CalcError::DomainError(
                        "chisqtest requires positive expected values".to_string(),
                    ));
                }
                chi2 += (o - e).powi(2) / e;
            }
            let df = (observed.len() - 1) as f64;
            let p = 1.0 - crate::special::incomplete_gamma_p(df / 2.0, chi2 / 2.0)?;
            Ok(Value::Matrix(vec![vec![
                Value::Real(Real::from_f64(chi2, ctx.precision)?),
                Value::Real(Real::from_f64(p, ctx.precision)?),
                Value::Real(Real::from_f64(df, ctx.precision)?),
            ]]))
        }
        "identity" => {
            let v = eval_args(1)?;
            let n = value_as_integer(&v[0])?;
            if !(0..=100).contains(&n) {
                return Err(CalcError::DomainError(
                    "identity requires 0 <= n <= 100".to_string(),
                ));
            }
            let one = Rational::from_i64(1, 1).unwrap();
            let zero = Rational::from_i64(0, 1).unwrap();
            let rows = (0..n)
                .map(|i| {
                    (0..n)
                        .map(|j| Value::Rational(if i == j { one.clone() } else { zero.clone() }))
                        .collect()
                })
                .collect();
            Ok(Value::Matrix(rows))
        }
        "dim" => {
            let v = eval_args(1)?;
            match &v[0] {
                Value::Matrix(rows) => Ok(Value::Matrix(vec![vec![
                    Value::Rational(Rational::from_i64(rows.len() as i64, 1)?),
                    Value::Rational(Rational::from_i64(
                        rows.first().map_or(0, Vec::len) as i64,
                        1,
                    )?),
                ]])),
                _ => Err(CalcError::DomainError("dim expects a matrix".to_string())),
            }
        }
        "row" | "col" => {
            let v = eval_args(2)?;
            let rows = match &v[0] {
                Value::Matrix(rows) => rows,
                _ => {
                    return Err(CalcError::DomainError(
                        "row/col expects a matrix".to_string(),
                    ))
                }
            };
            let index = value_as_integer(&v[1])?;
            if name == "row" {
                if !(1..=rows.len() as i64).contains(&index) {
                    return Err(CalcError::DomainError("row index out of range".to_string()));
                }
                Ok(Value::Matrix(vec![rows[(index - 1) as usize].clone()]))
            } else {
                let width = rows.first().map_or(0, Vec::len) as i64;
                if !(1..=width).contains(&index) {
                    return Err(CalcError::DomainError(
                        "column index out of range".to_string(),
                    ));
                }
                Ok(Value::Matrix(vec![rows
                    .iter()
                    .map(|row| row[(index - 1) as usize].clone())
                    .collect()]))
            }
        }
        "eigenvalues" => {
            let v = eval_args(1)?;
            let reals = match &v[0] {
                Value::Matrix(rows) => matrix_to_reals(rows, ctx)?,
                _ => {
                    return Err(CalcError::DomainError(
                        "eigenvalues expects a matrix".to_string(),
                    ))
                }
            };
            let f64s: Vec<Vec<f64>> = reals
                .iter()
                .map(|row| row.iter().map(|r| r.to_f64_lossy()).collect())
                .collect();
            let values = crate::cas::eigenvalues(&f64s)?;
            let mut row = Vec::with_capacity(values.len());
            for c in &values {
                if c.im == 0.0 {
                    row.push(Value::Real(Real::from_f64(c.re, ctx.precision)?));
                } else {
                    row.push(Value::Complex(
                        Real::from_f64(c.re, ctx.precision)?,
                        Real::from_f64(c.im, ctx.precision)?,
                    ));
                }
            }
            Ok(Value::Matrix(vec![row]))
        }
        "pfact" => {
            let v = eval_args(1)?;
            let n = value_as_integer(&v[0])?;
            if n <= 1 {
                return Ok(Value::Matrix(Vec::new()));
            }
            let mut factors: Vec<u64> = Vec::new();
            factor_u64(n as u64, &mut factors);
            factors.sort_unstable();
            Ok(Value::Matrix(vec![factors
                .into_iter()
                .map(|d| Value::Rational(Rational::from_i64(d as i64, 1).unwrap()))
                .collect()]))
        }
        _ => Err(CalcError::UndefinedFunction(name.to_string())),
    }
}

fn row_len(reals: &[Vec<Real>]) -> usize {
    reals.first().map(Vec::len).unwrap_or(0)
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a
}

fn is_prime_u64(n: u64) -> bool {
    // Called with unsigned_abs by the `prime` built-in; primes are
    // positive, so negative inputs are rejected by the caller.
    if n < 2 {
        return false;
    }
    for p in [2u64, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37] {
        if n == p {
            return true;
        }
        if n.is_multiple_of(p) {
            return false;
        }
    }
    let d = n - 1;
    let s = d.trailing_zeros();
    let d = d >> s;
    // First 12 primes: deterministic for all u64.
    for a in [2u64, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37] {
        let mut x = mod_pow(a, d, n);
        if x == 1 || x == n - 1 {
            continue;
        }
        let mut composite = true;
        for _ in 1..s {
            x = (x as u128 * x as u128 % n as u128) as u64;
            if x == n - 1 {
                composite = false;
                break;
            }
        }
        if composite {
            return false;
        }
    }
    true
}

fn mul_mod(a: u64, b: u64, modulus: u64) -> u64 {
    // Inputs are < 2^63 (pfact takes an i64), so the u128 product
    // cannot overflow.
    (a as u128 * b as u128 % modulus as u128) as u64
}

fn factor_u64(n: u64, out: &mut Vec<u64>) {
    if n == 1 {
        return;
    }
    if is_prime_u64(n) {
        out.push(n);
        return;
    }
    let d = pollard_rho(n);
    factor_u64(d, out);
    factor_u64(n / d, out);
}

/// Pollard–rho factor finder (deterministic polynomial seeds).
/// Returns a non-trivial factor of composite `n`.
fn pollard_rho(n: u64) -> u64 {
    if n.is_multiple_of(2) {
        return 2;
    }
    if n.is_multiple_of(3) {
        return 3;
    }
    for c in 1u64.. {
        let mut x: u64 = 2;
        let mut y: u64 = 2;
        let mut d: u64 = 1;
        // Floyd cycle detection on f(v) = v^2 + c (mod n).
        while d == 1 {
            x = (mul_mod(x, x, n) + c) % n;
            y = (mul_mod(y, y, n) + c) % n;
            y = (mul_mod(y, y, n) + c) % n;
            d = gcd_u64(x.abs_diff(y), n);
        }
        if d != n {
            return d;
        }
        // d == n: this seed collapsed; try the next polynomial.
    }
    unreachable!("pollard_rho: no factor found for composite n")
}

fn mod_pow(mut base: u64, mut exp: u64, modulus: u64) -> u64 {
    let mut result: u128 = 1;
    base %= modulus;
    while exp > 0 {
        if exp & 1 == 1 {
            result = result * base as u128 % modulus as u128;
        }
        base = (base as u128 * base as u128 % modulus as u128) as u64;
        exp >>= 1;
    }
    result as u64
}

fn is_temperature_unit(name: &str) -> bool {
    matches!(name, "C" | "F" | "K")
}

fn convert_rational(amount: &Rational, from: &str, to: &str) -> Result<Rational, CalcError> {
    if is_temperature_unit(from) || is_temperature_unit(to) {
        if !is_temperature_unit(from) || !is_temperature_unit(to) {
            return Err(CalcError::DomainError(
                "temperature conversion mismatch".into(),
            ));
        }
        let kelvin = crate::units::temperature_to_kelvin(amount, from)?;
        return crate::units::temperature_from_kelvin(&kelvin, to);
    }
    let (dim_from, _, factor_from, is_temp_from) = crate::units::base_info(from)
        .ok_or_else(|| CalcError::DomainError(format!("unknown unit {from}")))?;
    let (dim_to, _, factor_to, is_temp_to) = crate::units::base_info(to)
        .ok_or_else(|| CalcError::DomainError(format!("unknown unit {to}")))?;
    if is_temp_from || is_temp_to || dim_from != dim_to {
        return Err(CalcError::DomainError(format!(
            "cannot convert from {from} to {to}"
        )));
    }
    amount.mul(&factor_from)?.div(&factor_to)
}

fn convert_real(amount: &Real, from: &str, to: &str, prec: Precision) -> Result<Real, CalcError> {
    if is_temperature_unit(from) || is_temperature_unit(to) {
        if !is_temperature_unit(from) || !is_temperature_unit(to) {
            return Err(CalcError::DomainError(
                "temperature conversion mismatch".into(),
            ));
        }
        // Affine conversion in Real precision via exact rational offsets.
        let offset = |n: i64, d: i64| Rational::from_i64(n, d).unwrap().to_real(prec);
        let kelvin = match from {
            "K" => amount.clone(),
            "C" => amount.add(&offset(27315, 100), prec)?,
            "F" => {
                let shifted = amount.sub(&offset(32, 1), prec)?;
                shifted
                    .mul(&offset(5, 9), prec)?
                    .add(&offset(27315, 100), prec)?
            }
            _ => unreachable!(),
        };
        return match to {
            "K" => Ok(kelvin),
            "C" => kelvin.sub(&offset(27315, 100), prec),
            "F" => kelvin
                .sub(&offset(27315, 100), prec)?
                .mul(&offset(9, 5), prec)?
                .add(&offset(32, 1), prec),
            _ => unreachable!(),
        };
    }
    let (dim_from, _, factor_from, is_temp_from) = crate::units::base_info(from)
        .ok_or_else(|| CalcError::DomainError(format!("unknown unit {from}")))?;
    let (dim_to, _, factor_to, is_temp_to) = crate::units::base_info(to)
        .ok_or_else(|| CalcError::DomainError(format!("unknown unit {to}")))?;
    if is_temp_from || is_temp_to || dim_from != dim_to {
        return Err(CalcError::DomainError(format!(
            "cannot convert from {from} to {to}"
        )));
    }
    amount
        .mul(&factor_from.to_real(prec), prec)?
        .div(&factor_to.to_real(prec), prec)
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
    use crate::parser::{parse, parse_function_definition};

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
        assert_eq!(Value::Text("hello".to_string()).to_string(), "\"hello\"");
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
    fn reciprocal_inverse_trig() {
        fn real_f64(input: &str, ctx: &Context) -> f64 {
            match eval_str(input, &Env::new(), ctx).unwrap() {
                Value::Real(r) => r.to_f64_lossy(),
                other => panic!("expected Real for {input}, got {other:?}"),
            }
        }
        let pi = std::f64::consts::PI;
        assert!(is_builtin_name("arcsec"));
        assert!(is_builtin_name("arccsc"));
        assert!(is_builtin_name("arccot"));
        assert!((real_f64("arcsec(2)", &ctx()) - pi / 3.0).abs() < 1e-12);
        assert!((real_f64("arcsec(-2)", &ctx()) - 2.0 * pi / 3.0).abs() < 1e-12);
        assert!((real_f64("arccsc(2)", &ctx()) - pi / 6.0).abs() < 1e-12);
        assert!((real_f64("arccsc(-2)", &ctx()) + pi / 6.0).abs() < 1e-12);
        assert!((real_f64("arccot(1)", &ctx()) - pi / 4.0).abs() < 1e-12);
        assert!((real_f64("arccot(-1)", &ctx()) - 3.0 * pi / 4.0).abs() < 1e-12);
        assert!(eval_str("arcsec(0.5)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("arccsc(0.5)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("arccot(0)", &Env::new(), &ctx()).is_err());
        // Degrees mode converts the result like asin/acos/atan.
        let mut deg = ctx();
        deg.angle_mode = AngleMode::Degrees;
        assert!((real_f64("arcsec(2)", &deg) - 60.0).abs() < 1e-9);
        assert!((real_f64("arccot(1)", &deg) - 45.0).abs() < 1e-9);
        // f64 fast path honours the same values and domain checks.
        let mut b = std::collections::HashMap::new();
        b.insert("x".to_string(), 2.0);
        assert!(
            (eval_f64(&parser::parse("arcsec(x)").unwrap(), &b, AngleMode::Radians).unwrap()
                - pi / 3.0)
                .abs()
                < 1e-12
        );
        assert!(
            (eval_f64(
                &parser::parse("arcsec(2)").unwrap(),
                &std::collections::HashMap::new(),
                AngleMode::Degrees
            )
            .unwrap()
                - 60.0)
                .abs()
                < 1e-12
        );
        assert!(eval_f64(
            &parser::parse("arcsec(0.5)").unwrap(),
            &std::collections::HashMap::new(),
            AngleMode::Radians
        )
        .is_err());
        assert!(eval_f64(
            &parser::parse("arccot(0)").unwrap(),
            &std::collections::HashMap::new(),
            AngleMode::Radians
        )
        .is_err());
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
    fn round_to_decimal_places() {
        // Rational inputs stay exact.
        assert_eq!(
            rational_str(eval_str("round(1/3, 2)", &Env::new(), &ctx()).unwrap()),
            "33/100"
        );
        assert_eq!(
            rational_str(eval_str("round(2/3, 2)", &Env::new(), &ctx()).unwrap()),
            "67/100"
        );
        assert_eq!(
            rational_str(eval_str("round(1/3)", &Env::new(), &ctx()).unwrap()),
            "0"
        );
        assert_eq!(
            rational_str(eval_str("round(2/3)", &Env::new(), &ctx()).unwrap()),
            "1"
        );
        // Ties go away from zero.
        assert_eq!(
            rational_str(eval_str("round(5/2)", &Env::new(), &ctx()).unwrap()),
            "3"
        );
        assert_eq!(
            rational_str(eval_str("round(-5/2)", &Env::new(), &ctx()).unwrap()),
            "-3"
        );
        // Negative places round to tens/hundreds.
        assert_eq!(
            rational_str(eval_str("round(123456, -2)", &Env::new(), &ctx()).unwrap()),
            "123500"
        );
        assert_eq!(
            rational_str(eval_str("round(123456, -3)", &Env::new(), &ctx()).unwrap()),
            "123000"
        );
        // Real inputs stay Real.
        let v = eval_str("round(sqrt(2), 4)", &Env::new(), &ctx()).unwrap();
        let expected = (std::f64::consts::SQRT_2 * 10_000.0).round() / 10_000.0;
        assert!(
            matches!(&v, Value::Real(r) if (r.to_f64_lossy() - expected).abs() < 1e-12),
            "{v}"
        );
        // Errors: non-numeric, non-integer places, out-of-range places, arity.
        assert!(eval_str("round(\"x\")", &Env::new(), &ctx()).is_err());
        assert!(eval_str("round(1, 1/2)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("round(1, 201)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("round()", &Env::new(), &ctx()).is_err());
        assert!(eval_str("round(1, 2, 3)", &Env::new(), &ctx()).is_err());
        // The f64 path agrees.
        let b = HashMap::new();
        assert!(
            (eval_f64(&parse("round(1.234, 2)").unwrap(), &b, AngleMode::Radians).unwrap() - 1.23)
                .abs()
                < 1e-12
        );
        assert!(
            (eval_f64(&parse("round(2.5)").unwrap(), &b, AngleMode::Radians).unwrap() - 3.0).abs()
                < 1e-12
        );
        assert!(
            (eval_f64(&parse("round(-2.5)").unwrap(), &b, AngleMode::Radians).unwrap() + 3.0).abs()
                < 1e-12
        );
    }

    #[test]
    fn regressions_and_hypothesis_tests() {
        let matrix_row = |s: &str| -> Vec<f64> {
            match eval_str(s, &Env::new(), &ctx()).unwrap() {
                Value::Matrix(rows) => rows[0]
                    .iter()
                    .map(|cell| match cell {
                        Value::Real(r) => r.to_f64_lossy(),
                        Value::Rational(r) => r.to_real(Precision::Double).to_f64_lossy(),
                        other => panic!("expected numeric, got {other:?}"),
                    })
                    .collect(),
                other => panic!("expected Matrix, got {other:?}"),
            }
        };
        let close = |got: &[f64], expected: &[f64]| {
            assert_eq!(got.len(), expected.len(), "got {got:?}");
            for (g, e) in got.iter().zip(expected) {
                assert!((g - e).abs() < 1e-9, "got {got:?}, expected {expected:?}");
            }
        };
        close(
            &matrix_row("linreg(list(1, 2, 3), list(2, 4, 6))"),
            &[2.0, 0.0, 1.0, 1.0],
        );
        close(
            &matrix_row("quadreg(list(0, 1, 2), list(1, 2, 5))"),
            &[1.0, 0.0, 1.0],
        );
        close(
            &matrix_row("expreg(list(0, 1, 2), list(2, 4, 8))"),
            &[2.0, 2.0],
        );
        close(
            &matrix_row("lnreg(list(1, 2, 4), list(1, 2, 3))"),
            &[1.0, 1.0 / std::f64::consts::LN_2],
        );
        close(
            &matrix_row("logreg(list(1, 10, 100), list(0, 1, 2))"),
            &[0.0, 1.0],
        );
        close(
            &matrix_row("powreg(list(1, 2, 4), list(1, 4, 16))"),
            &[1.0, 2.0],
        );
        // ztest: sample mean 1/15, sigma 1, n 3 -> z = 0.11547.
        let z = matrix_row("ztest(0, 1, list(0.1, -0.1, 0.2))");
        assert_eq!(z.len(), 2);
        assert!((z[0] - 0.11547005383792514).abs() < 1e-9, "z = {z:?}");
        assert!((z[1] - 0.9081).abs() < 1e-3, "p = {z:?}");
        // ttest: mean 2.5, df 3.
        let t = matrix_row("ttest(0, list(1, 2, 3, 4))");
        assert_eq!(t.len(), 3);
        assert!((t[2] - 3.0).abs() < 1e-12, "df = {t:?}");
        // chisqtest: (10-15)^2/15 + (20-15)^2/15 = 10/3.
        let c = matrix_row("chisqtest(list(10, 20), list(15, 15))");
        assert_eq!(c.len(), 3);
        assert!((c[0] - 10.0 / 3.0).abs() < 1e-9, "chi2 = {c:?}");
        assert!((c[2] - 1.0).abs() < 1e-12, "df = {c:?}");
        // Mismatched lengths and non-lists error.
        assert!(eval_str("linreg(list(1, 2), list(1))", &Env::new(), &ctx()).is_err());
        assert!(eval_str("linreg(1, 2)", &Env::new(), &ctx()).is_err());
    }

    #[test]
    fn list_values_and_accessors() {
        assert_eq!(
            eval_str("list(1, 2, 3)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "{1, 2, 3}"
        );
        assert_eq!(
            eval_str("list()", &Env::new(), &ctx()).unwrap().to_string(),
            "{}"
        );
        assert_eq!(
            rational_str(eval_str("length(list(1, 2, 3))", &Env::new(), &ctx()).unwrap()),
            "3"
        );
        assert_eq!(
            rational_str(eval_str("get(list(10, 20), 2)", &Env::new(), &ctx()).unwrap()),
            "20"
        );
        assert!(eval_str("get(list(1), 0)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("get(list(1), 2)", &Env::new(), &ctx()).is_err());
        assert_eq!(
            eval_str("put(list(1, 2), 1, 9)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "{9, 2}"
        );
        assert_eq!(
            eval_str("append(list(1), 2)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "{1, 2}"
        );
        assert_eq!(
            eval_str("concat(list(1, 2), list(3))", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "{1, 2, 3}"
        );
        assert_eq!(
            eval_str("sort(list(3, 1, 2))", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "{1, 2, 3}"
        );
        assert_eq!(
            eval_str("reverse(list(1, 2))", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "{2, 1}"
        );
        assert_eq!(
            eval_str(r#"seq("x ^ 2", 1, 3, 1)"#, &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "{1, 4, 9}"
        );
        // Statistics accept a single list argument.
        assert_eq!(
            rational_str_or_real(&eval_str("mean(list(2, 4, 9))", &Env::new(), &ctx()).unwrap()),
            "5"
        );
        assert_eq!(
            rational_str(eval_str("sum(list(2, 4, 9))", &Env::new(), &ctx()).unwrap()),
            "15"
        );
        assert_eq!(
            rational_str(eval_str("min(list(3, 1, 2))", &Env::new(), &ctx()).unwrap()),
            "1"
        );
        assert_eq!(
            rational_str(eval_str("max(list(3, 1, 2))", &Env::new(), &ctx()).unwrap()),
            "3"
        );
        assert!(eval_str("length(5)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("sort(list(1, \"x\"))", &Env::new(), &ctx()).is_err());
        // Empty lists: sum/product keep identities, the rest error.
        assert_eq!(
            rational_str(eval_str("sum(list())", &Env::new(), &ctx()).unwrap()),
            "0"
        );
        assert_eq!(
            rational_str(eval_str("product(list())", &Env::new(), &ctx()).unwrap()),
            "1"
        );
        assert!(eval_str("median(list())", &Env::new(), &ctx()).is_err());
        assert!(eval_str("mean(list())", &Env::new(), &ctx()).is_err());
        assert!(eval_str("variance(list())", &Env::new(), &ctx()).is_err());
        assert!(eval_str("stddev(list())", &Env::new(), &ctx()).is_err());
    }

    #[test]
    fn dms_and_base_bit_operations() {
        let dms_val = |s: &str| -> f64 {
            match eval_str(s, &Env::new(), &ctx()).unwrap() {
                Value::Real(r) => r.to_f64_lossy(),
                Value::Rational(r) => r.to_real(Precision::Double).to_f64_lossy(),
                other => panic!("expected numeric, got {other:?}"),
            }
        };
        assert!((dms_val("dms(1, 30, 0)") - 1.5).abs() < 1e-12);
        assert!((dms_val("dms(-1, 30, 0)") + 1.5).abs() < 1e-12);
        assert!((dms_val("dms(1, 0, 36)") - 1.01).abs() < 1e-12);
        assert!(matches!(
            eval_str("todms(1.5)", &Env::new(), &ctx()).unwrap(),
            Value::Text(ref t) if t == "1°30'0\""
        ));
        assert!(matches!(
            eval_str("todms(-1.5)", &Env::new(), &ctx()).unwrap(),
            Value::Text(ref t) if t == "-1°30'0\""
        ));
        assert!(matches!(
            eval_str("todms(1.01)", &Env::new(), &ctx()).unwrap(),
            Value::Text(ref t) if t == "1°0'36\""
        ));
        assert!(matches!(
            eval_str("todms(-1.01)", &Env::new(), &ctx()).unwrap(),
            Value::Text(ref t) if t == "-1°0'36\""
        ));
        assert!(matches!(
            eval_str(r#"tobase(255, 16)"#, &Env::new(), &ctx()).unwrap(),
            Value::Text(ref t) if t == "FF"
        ));
        assert!(matches!(
            eval_str(r#"tobase(5, 2)"#, &Env::new(), &ctx()).unwrap(),
            Value::Text(ref t) if t == "101"
        ));
        assert_eq!(
            rational_str(eval_str(r#"frombase("FF", 16)"#, &Env::new(), &ctx()).unwrap()),
            "255"
        );
        assert_eq!(
            rational_str(eval_str(r#"frombase("101", 2)"#, &Env::new(), &ctx()).unwrap()),
            "5"
        );
        assert!(eval_str(r#"tobase(10, 1)"#, &Env::new(), &ctx()).is_err());
        assert!(eval_str(r#"frombase("2", 2)"#, &Env::new(), &ctx()).is_err());
        assert!(eval_str(r#"frombase("FF", 10)"#, &Env::new(), &ctx()).is_err());
        assert_eq!(
            rational_str(eval_str("band(12, 10)", &Env::new(), &ctx()).unwrap()),
            "8"
        );
        assert_eq!(
            rational_str(eval_str("bor(12, 10)", &Env::new(), &ctx()).unwrap()),
            "14"
        );
        assert_eq!(
            rational_str(eval_str("bxor(12, 10)", &Env::new(), &ctx()).unwrap()),
            "6"
        );
        assert_eq!(
            rational_str(eval_str("bnot(0)", &Env::new(), &ctx()).unwrap()),
            "-1"
        );
        assert_eq!(
            rational_str(eval_str("shl(1, 4)", &Env::new(), &ctx()).unwrap()),
            "16"
        );
        assert_eq!(
            rational_str(eval_str("shr(16, 2)", &Env::new(), &ctx()).unwrap()),
            "4"
        );
        assert!(eval_str("shl(1, 64)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("band(1.5, 2)", &Env::new(), &ctx()).is_err());
    }

    #[test]
    fn finance_functions() {
        let close = |s: &str, expected: f64| {
            let v = eval_str(s, &Env::new(), &ctx()).unwrap();
            let f = match v {
                Value::Real(r) => r.to_f64_lossy(),
                Value::Rational(r) => r.to_real(Precision::Double).to_f64_lossy(),
                other => panic!("expected numeric, got {other:?}"),
            };
            assert!(
                (f - expected).abs() < 1e-6,
                "{s} = {f}, expected {expected}"
            );
        };
        close("npv(0.1, -100, 60, 60)", 4.132231404958667);
        close("irr(-100, 60, 60)", 0.1306623862917305);
        close("pmt(1000, 0.1, 2)", 576.1904761904762);
        close("fv(1000, 0.1, 2)", 1210.0);
        close("pv(100, 0.1, 2)", 173.5537190082645);
        // Zero rate: limiting cases, no division by zero.
        assert_eq!(
            rational_str_or_real(&eval_str("pmt(1000, 0, 4)", &Env::new(), &ctx()).unwrap()),
            "250"
        );
        assert_eq!(
            rational_str_or_real(&eval_str("fv(1000, 0, 2)", &Env::new(), &ctx()).unwrap()),
            "1000"
        );
        assert_eq!(
            rational_str_or_real(&eval_str("pv(100, 0, 2)", &Env::new(), &ctx()).unwrap()),
            "200"
        );
        assert!(eval_str("irr(100, 200)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("npv(0.1)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("pmt(1000, 0.1)", &Env::new(), &ctx()).is_err());
    }

    #[test]
    fn matrix_extras() {
        assert_eq!(
            eval_str("identity(2)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[1, 0], [0, 1]]"
        );
        assert_eq!(
            eval_str("identity(0)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[]"
        );
        assert!(eval_str("identity(-1)", &Env::new(), &ctx()).is_err());
        assert_eq!(
            eval_str("dim([[1, 2], [3, 4]])", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[2, 2]]"
        );
        assert_eq!(
            eval_str("row([[1, 2], [3, 4]], 2)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[3, 4]]"
        );
        assert_eq!(
            eval_str("col([[1, 2], [3, 4]], 1)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[1, 3]]"
        );
        assert!(eval_str("row([[1, 2], [3, 4]], 3)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("col([[1, 2], [3, 4]], 0)", &Env::new(), &ctx()).is_err());
        // Diagonal matrix: eigenvalues are the diagonal entries.
        let v = eval_str("eigenvalues([[2, 0], [0, 3]])", &Env::new(), &ctx()).unwrap();
        match v {
            Value::Matrix(rows) => {
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].len(), 2);
                let mut vals: Vec<f64> = rows[0]
                    .iter()
                    .map(|cell| match cell {
                        Value::Real(r) => r.to_f64_lossy(),
                        Value::Rational(r) => r.to_real(Precision::Double).to_f64_lossy(),
                        Value::Complex(re, _) => re.to_f64_lossy(),
                        other => panic!("expected numeric eigenvalue, got {other:?}"),
                    })
                    .collect();
                vals.sort_by(|a, b| a.partial_cmp(b).unwrap());
                assert!((vals[0] - 2.0).abs() < 1e-9, "vals = {vals:?}");
                assert!((vals[1] - 3.0).abs() < 1e-9, "vals = {vals:?}");
            }
            other => panic!("expected Matrix, got {other:?}"),
        }
        assert!(eval_str("eigenvalues([[1, 2, 3], [4, 5, 6]])", &Env::new(), &ctx()).is_err());
    }

    #[test]
    fn numeric_calculus() {
        let close = |s: &str, expected: f64| {
            let v = eval_str(s, &Env::new(), &ctx()).unwrap();
            let f = match v {
                Value::Real(r) => r.to_f64_lossy(),
                other => panic!("expected Real, got {other:?}"),
            };
            assert!(
                (f - expected).abs() < 1e-8,
                "{s} = {f}, expected {expected}"
            );
        };
        close(r#"fnInt("x ^ 2", 0, 3)"#, 9.0);
        close(r#"fnInt("sin(x)", 0, pi)"#, 2.0);
        close(r#"fnInt("exp(x)", 0, 1)"#, std::f64::consts::E - 1.0);
        close(r#"nDeriv("x ^ 2", 3)"#, 6.0);
        close(r#"nDeriv("sin(x)", 0)"#, 1.0);
        close(r#"fMin("x ^ 2 - 2 * x + 1", 0, 3)"#, 0.0);
        close(r#"fMax("sin(x)", 0, pi)"#, 1.0);
        assert!(eval_str(r#"fnInt("sqrt(", 0, 1)"#, &Env::new(), &ctx()).is_err());
        // Reversed bounds give the negated integral.
        close(r#"fnInt("x ^ 2", 1, 0)"#, -1.0 / 3.0);
        assert!(eval_str(r#"fnInt(1, 0, 1)"#, &Env::new(), &ctx()).is_err());
    }

    #[test]
    fn bessel_functions() {
        let close = |s: &str, expected: f64| {
            let v = eval_str(s, &Env::new(), &ctx()).unwrap();
            let f = match v {
                Value::Real(r) => r.to_f64_lossy(),
                other => panic!("expected Real, got {other:?}"),
            };
            assert!(
                (f - expected).abs() < 1e-9,
                "{s} = {f}, expected {expected}"
            );
        };
        close("j0(0)", 1.0);
        close("j1(0)", 0.0);
        close("j0(1)", 0.7651976865579666);
        close("j1(1)", 0.4400505857449335);
        close("y0(1)", 0.08825696421567697);
        close("y1(1)", -0.78121282130129);
        close("j0(10)", -0.2459357644513483);
        close("j1(10)", 0.04347274616886144);
        close("y0(10)", 0.0556711672835994);
        close("y1(10)", 0.2490154242069539);
        assert!(eval_str("y0(0)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("y1(-1)", &Env::new(), &ctx()).is_err());
        // f64 path agrees.
        let b = HashMap::new();
        assert!(
            (eval_f64(&parse("j0(1)").unwrap(), &b, AngleMode::Radians).unwrap()
                - 0.7651976865579666)
                .abs()
                < 1e-12
        );
        assert!(
            (eval_f64(&parse("y1(1)").unwrap(), &b, AngleMode::Radians).unwrap()
                + 0.7812128213002889)
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn distribution_cdfs_and_inverses() {
        let close = |s: &str, expected: f64, tol: f64| {
            let v = eval_str(s, &Env::new(), &ctx()).unwrap();
            let f = match v {
                Value::Real(r) => r.to_f64_lossy(),
                other => panic!("expected Real, got {other:?}"),
            };
            assert!(
                (f - expected).abs() < tol,
                "{s} = {f}, expected {expected} ± {tol}"
            );
        };
        // Normal (1-arg standard kept; 3-arg mu/sigma).
        close("normcdf(0)", 0.5, 1e-12);
        close("normcdf(1.96, 0, 1)", 0.975, 1e-4);
        close("normcdf(70, 70, 10)", 0.5, 1e-12);
        close("normpdf(0, 0, 1)", 0.3989422804, 1e-9);
        close("invNorm(0.975)", 1.959964, 1e-6);
        close("invNorm(0.5, 70, 10)", 70.0, 1e-9);
        assert!(eval_str("invNorm(0)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("invNorm(1)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("normcdf(0, 0, 0)", &Env::new(), &ctx()).is_err());
        // Discrete.
        close("binomcdf(10, 0.5, 5)", 0.623046875, 1e-12);
        close("poissoncdf(3, 3)", 0.647231, 1e-6);
        close("poissoncdf(1000, 1000)", 0.508, 1e-3);
        close("geometpdf(0.2, 4)", 0.1024, 1e-12);
        close("geometcdf(0.2, 4)", 0.5904, 1e-12);
        assert!(eval_str("binomcdf(10, 1.5, 3)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("geometpdf(0.2, 0)", &Env::new(), &ctx()).is_err());
        // Exponential.
        close("expcdf(2, 1)", 0.8646647168, 1e-9);
        close("invExp(0.5, 2)", 0.3465735903, 1e-9);
        assert!(eval_str("invExp(1, 2)", &Env::new(), &ctx()).is_err());
        // t and chi-square.
        close("tcdf(2.228, 10)", 0.975, 1e-4);
        close("tcdf(-2.228, 10)", 0.025, 1e-4);
        close("tcdf(0.1, 10)", 0.5388, 1e-3);
        close("tcdf(1, 10)", 0.829, 1e-3);
        close("invT(0.975, 10)", 2.228138, 1e-4);
        close("invT(0.6, 10)", 0.260, 1e-3);
        close("invT(0.75, 10)", 0.70, 1e-3);
        close("chi2cdf(3.841, 1)", 0.95, 1e-4);
        close("invChi2(0.95, 1)", 3.841459, 1e-4);
        assert!(eval_str("tcdf(1, 0)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("invChi2(1.5, 2)", &Env::new(), &ctx()).is_err());
    }

    #[test]
    fn random_family() {
        // Seeding reproduces the sequence.
        let first = eval_str("rand(42)", &Env::new(), &ctx()).unwrap();
        let second = eval_str("rand(42)", &Env::new(), &ctx()).unwrap();
        assert_eq!(first.to_string(), second.to_string());
        let third = eval_str("rand()", &Env::new(), &ctx()).unwrap();
        assert_ne!(first.to_string(), third.to_string());
        // Unseeded draws are seeded from system time, not the fixed
        // default: a fresh thread's first unseeded draw must differ
        // from the default-seed first draw (rand(0)).
        let default_first = eval_str("rand(0)", &Env::new(), &ctx()).unwrap();
        let fresh_thread_first =
            std::thread::spawn(|| eval_str("rand()", &Env::new(), &ctx()).unwrap().to_string())
                .join()
                .unwrap();
        assert_ne!(default_first.to_string(), fresh_thread_first);
        // rand() stays in [0, 1).
        for _ in 0..50 {
            let v = eval_str("rand()", &Env::new(), &ctx()).unwrap();
            let f = match v {
                Value::Real(r) => r.to_f64_lossy(),
                other => panic!("expected Real, got {other:?}"),
            };
            assert!((0.0..1.0).contains(&f), "rand() = {f}");
        }
        // randInt bounds are inclusive.
        for _ in 0..200 {
            let v = eval_str("randInt(1, 6)", &Env::new(), &ctx()).unwrap();
            let n = match v {
                Value::Rational(r) => r.as_i64().unwrap(),
                other => panic!("expected integer Rational, got {other:?}"),
            };
            assert!((1..=6).contains(&n), "randInt = {n}");
        }
        assert!(eval_str("randInt(5, 1)", &Env::new(), &ctx()).is_err());
        // randNorm: sample mean near 0 over many draws.
        let mut sum = 0.0;
        for _ in 0..2000 {
            sum += match eval_str("randNorm(0, 1)", &Env::new(), &ctx()).unwrap() {
                Value::Real(r) => r.to_f64_lossy(),
                other => panic!("expected Real, got {other:?}"),
            };
        }
        assert!((sum / 2000.0).abs() < 0.2, "mean = {}", sum / 2000.0);
        assert!(eval_str("randNorm(0, -1)", &Env::new(), &ctx()).is_err());
        // randBinom bounds and errors.
        for _ in 0..100 {
            let v = eval_str("randBinom(10, 0.5)", &Env::new(), &ctx()).unwrap();
            let n = match v {
                Value::Rational(r) => r.as_i64().unwrap(),
                other => panic!("expected integer Rational, got {other:?}"),
            };
            assert!((0..=10).contains(&n), "randBinom = {n}");
        }
        assert!(eval_str("randBinom(10, 1.5)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("randBinom(-1, 0.5)", &Env::new(), &ctx()).is_err());
    }

    #[test]
    fn min_max_and_npr_ncr() {
        assert_eq!(
            rational_str(eval_str("min(3, 1, 2)", &Env::new(), &ctx()).unwrap()),
            "1"
        );
        assert_eq!(
            rational_str(eval_str("max(3, 1, 2)", &Env::new(), &ctx()).unwrap()),
            "3"
        );
        assert_eq!(
            rational_str(eval_str("min(-1, 0)", &Env::new(), &ctx()).unwrap()),
            "-1"
        );
        assert!(eval_str("min(5)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("max()", &Env::new(), &ctx()).is_err());
        assert!(eval_str("min(1, \"x\")", &Env::new(), &ctx()).is_err());
        // nPr / nCr exact.
        assert_eq!(
            rational_str(eval_str("npr(10, 3)", &Env::new(), &ctx()).unwrap()),
            "720"
        );
        assert_eq!(
            rational_str(eval_str("ncr(10, 3)", &Env::new(), &ctx()).unwrap()),
            "120"
        );
        assert_eq!(
            rational_str(eval_str("npr(5, 0)", &Env::new(), &ctx()).unwrap()),
            "1"
        );
        assert_eq!(
            rational_str(eval_str("ncr(0, 0)", &Env::new(), &ctx()).unwrap()),
            "1"
        );
        assert_eq!(
            rational_str(eval_str("ncr(10, 10)", &Env::new(), &ctx()).unwrap()),
            "1"
        );
        assert_eq!(
            rational_str(eval_str("npr(5, 5)", &Env::new(), &ctx()).unwrap()),
            "120"
        );
        assert_eq!(
            rational_str(eval_str("perm(5, 2)", &Env::new(), &ctx()).unwrap()),
            "20"
        );
        assert_eq!(
            rational_str(eval_str("comb(5, 2)", &Env::new(), &ctx()).unwrap()),
            "10"
        );
        // Domain errors.
        assert!(eval_str("ncr(5, 6)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("npr(-1, 2)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("ncr(5, -1)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("ncr(201, 2)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("ncr(5.5, 2)", &Env::new(), &ctx()).is_err());
        // f64 path.
        let b = HashMap::new();
        assert!(
            (eval_f64(&parse("ncr(10, 3)").unwrap(), &b, AngleMode::Radians).unwrap() - 120.0)
                .abs()
                < 1e-9
        );
        assert!(
            (eval_f64(&parse("min(3, 1, 2)").unwrap(), &b, AngleMode::Radians).unwrap() - 1.0)
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn number_utilities() {
        // sign / iPart / fPart.
        assert_eq!(
            rational_str(eval_str("sign(-3)", &Env::new(), &ctx()).unwrap()),
            "-1"
        );
        assert_eq!(
            rational_str(eval_str("sign(0)", &Env::new(), &ctx()).unwrap()),
            "0"
        );
        assert_eq!(
            rational_str(eval_str("sign(5/2)", &Env::new(), &ctx()).unwrap()),
            "1"
        );
        assert_eq!(
            rational_str(eval_str("ipart(7/2)", &Env::new(), &ctx()).unwrap()),
            "3"
        );
        assert_eq!(
            rational_str(eval_str("ipart(-7/2)", &Env::new(), &ctx()).unwrap()),
            "-3"
        );
        assert_eq!(
            rational_str(eval_str("fpart(7/2)", &Env::new(), &ctx()).unwrap()),
            "1/2"
        );
        assert_eq!(
            rational_str(eval_str("fpart(-7/2)", &Env::new(), &ctx()).unwrap()),
            "-1/2"
        );
        // remainder / mod: sign of the divisor.
        assert_eq!(
            rational_str(eval_str("remainder(7, 3)", &Env::new(), &ctx()).unwrap()),
            "1"
        );
        assert_eq!(
            rational_str(eval_str("remainder(-7, 3)", &Env::new(), &ctx()).unwrap()),
            "2"
        );
        assert_eq!(
            rational_str(eval_str("mod(-7, 3)", &Env::new(), &ctx()).unwrap()),
            "2"
        );
        assert_eq!(
            rational_str(eval_str("mod(7, -3)", &Env::new(), &ctx()).unwrap()),
            "-2"
        );
        assert!(eval_str("remainder(1, 0)", &Env::new(), &ctx()).is_err());
        // LNP1.
        assert_eq!(
            rational_str_or_real(&eval_str("lpn1(0)", &Env::new(), &ctx()).unwrap()),
            "0"
        );
        let v = eval_str("lpn1(1)", &Env::new(), &ctx()).unwrap();
        assert!((v.to_string().parse::<f64>().unwrap() - 2f64.ln()).abs() < 1e-12);
        // root.
        assert_eq!(
            rational_str_or_real(&eval_str("root(27, 3)", &Env::new(), &ctx()).unwrap()),
            "3"
        );
        assert_eq!(
            rational_str_or_real(&eval_str("root(-8, 3)", &Env::new(), &ctx()).unwrap()),
            "-2"
        );
        assert_eq!(
            rational_str_or_real(&eval_str("root(4, 2)", &Env::new(), &ctx()).unwrap()),
            "2"
        );
        assert!(eval_str("root(-4, 2)", &Env::new(), &ctx()).is_err());
        assert!(eval_str("root(4, 0)", &Env::new(), &ctx()).is_err());
        // Negative indices take the reciprocal root.
        let root_val = |s: &str| -> f64 {
            match eval_str(s, &Env::new(), &ctx()).unwrap() {
                Value::Real(r) => r.to_f64_lossy(),
                Value::Rational(r) => r.to_real(Precision::Double).to_f64_lossy(),
                other => panic!("expected numeric, got {other:?}"),
            }
        };
        assert!((root_val("root(27, -3)") - 1.0 / 3.0).abs() < 1e-12);
        assert!((root_val("root(4, -2)") - 0.5).abs() < 1e-12);
        assert!(eval_str("root(0, -1)", &Env::new(), &ctx()).is_err());
        // frac: best rational with denominator <= 1000.
        assert_eq!(
            rational_str(eval_str("frac(0.3333333333333333)", &Env::new(), &ctx()).unwrap()),
            "1/3"
        );
        assert_eq!(
            rational_str(eval_str("frac(0.333)", &Env::new(), &ctx()).unwrap()),
            "333/1000"
        );
        // Semiconvergent beats the last convergent within the cap.
        assert_eq!(
            rational_str(eval_str("frac(1/1001)", &Env::new(), &ctx()).unwrap()),
            "1/1000"
        );
        assert_eq!(
            rational_str(eval_str("frac(2)", &Env::new(), &ctx()).unwrap()),
            "2"
        );
        assert_eq!(
            rational_str(eval_str("frac(1/3)", &Env::new(), &ctx()).unwrap()),
            "1/3"
        );
        // percent / pctchg.
        assert_eq!(
            rational_str(eval_str("percent(10, 50)", &Env::new(), &ctx()).unwrap()),
            "5"
        );
        assert_eq!(
            rational_str(eval_str("pctchg(110, 100)", &Env::new(), &ctx()).unwrap()),
            "10"
        );
        assert!(eval_str("pctchg(1, 0)", &Env::new(), &ctx()).is_err());
        // f64 path.
        let b = HashMap::new();
        assert!(
            (eval_f64(&parse("sign(-2.5)").unwrap(), &b, AngleMode::Radians).unwrap() + 1.0).abs()
                < 1e-12
        );
        assert!(
            (eval_f64(&parse("lpn1(1)").unwrap(), &b, AngleMode::Radians).unwrap() - 2f64.ln())
                .abs()
                < 1e-12
        );
        assert!(
            (eval_f64(&parse("root(27, 3)").unwrap(), &b, AngleMode::Radians).unwrap() - 3.0).abs()
                < 1e-12
        );
    }

    #[test]
    fn floor_ceil_trunc() {
        // Rational inputs stay exact.
        assert_eq!(
            rational_str(eval_str("floor(7/2)", &Env::new(), &ctx()).unwrap()),
            "3"
        );
        assert_eq!(
            rational_str(eval_str("floor(-7/2)", &Env::new(), &ctx()).unwrap()),
            "-4"
        );
        assert_eq!(
            rational_str(eval_str("ceil(7/2)", &Env::new(), &ctx()).unwrap()),
            "4"
        );
        assert_eq!(
            rational_str(eval_str("ceil(-7/2)", &Env::new(), &ctx()).unwrap()),
            "-3"
        );
        assert_eq!(
            rational_str(eval_str("trunc(7/2)", &Env::new(), &ctx()).unwrap()),
            "3"
        );
        assert_eq!(
            rational_str(eval_str("trunc(-7/2)", &Env::new(), &ctx()).unwrap()),
            "-3"
        );
        assert_eq!(
            rational_str(eval_str("floor(3)", &Env::new(), &ctx()).unwrap()),
            "3"
        );
        // Real inputs stay Real.
        assert!(
            matches!(&eval_str("floor(sqrt(2))", &Env::new(), &ctx()).unwrap(), Value::Real(r) if (r.to_f64_lossy() - 1.0).abs() < 1e-12)
        );
        assert!(
            matches!(&eval_str("ceil(sqrt(2))", &Env::new(), &ctx()).unwrap(), Value::Real(r) if (r.to_f64_lossy() - 2.0).abs() < 1e-12)
        );
        assert!(
            matches!(&eval_str("trunc(-sqrt(2))", &Env::new(), &ctx()).unwrap(), Value::Real(r) if (r.to_f64_lossy() + 1.0).abs() < 1e-12)
        );
        // Errors: non-numeric and wrong arities.
        assert!(eval_str("floor(\"x\")", &Env::new(), &ctx()).is_err());
        assert!(eval_str("ceil()", &Env::new(), &ctx()).is_err());
        assert!(eval_str("trunc(1, 2)", &Env::new(), &ctx()).is_err());
        // The f64 path agrees.
        let b = HashMap::new();
        assert!(
            (eval_f64(&parse("floor(-1.5)").unwrap(), &b, AngleMode::Radians).unwrap() + 2.0).abs()
                < 1e-12
        );
        assert!(
            (eval_f64(&parse("ceil(-1.5)").unwrap(), &b, AngleMode::Radians).unwrap() + 1.0).abs()
                < 1e-12
        );
        assert!(
            (eval_f64(&parse("trunc(-1.5)").unwrap(), &b, AngleMode::Radians).unwrap() + 1.0).abs()
                < 1e-12
        );
    }

    #[test]
    fn real_coerces_rational_to_real() {
        let v = eval_str("real(1/3)", &Env::new(), &ctx()).unwrap();
        match &v {
            Value::Real(r) => {
                assert!(
                    (r.to_f64_lossy() - 1.0 / 3.0).abs() < 1e-12,
                    "real(1/3) = {r}"
                );
            }
            other => panic!("expected Real, got {other:?}"),
        }
        // Integers and existing Reals stay Real.
        assert!(matches!(
            eval_str("real(2)", &Env::new(), &ctx()).unwrap(),
            Value::Real(_)
        ));
        assert!(matches!(
            eval_str("real(sqrt(2))", &Env::new(), &ctx()).unwrap(),
            Value::Real(_)
        ));
        // Non-numeric and wrong arities are errors.
        assert!(eval_str("real(\"x\")", &Env::new(), &ctx()).is_err());
        assert!(eval_str("real()", &Env::new(), &ctx()).is_err());
        assert!(eval_str("real(1, 2)", &Env::new(), &ctx()).is_err());
        // The f64 path agrees.
        let b = HashMap::new();
        assert!(
            (eval_f64(&parse("real(1/3)").unwrap(), &b, AngleMode::Radians).unwrap() - 1.0 / 3.0)
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn log_is_natural_log_with_optional_base() {
        // One argument: natural log (math/programming convention).
        assert_eq!(
            rational_str_or_real(&eval_str("log(1)", &Env::new(), &ctx()).unwrap()),
            "0"
        );
        let v = eval_str("log(100)", &Env::new(), &ctx()).unwrap();
        assert!(
            (v.to_string().parse::<f64>().unwrap() - 100f64.ln()).abs() < 1e-12,
            "log(100) = {v}"
        );
        // Two arguments: log base `base`.
        assert_eq!(
            rational_str_or_real(&eval_str("log(100, 10)", &Env::new(), &ctx()).unwrap()),
            "2"
        );
        assert_eq!(
            rational_str_or_real(&eval_str("log(8, 2)", &Env::new(), &ctx()).unwrap()),
            "3"
        );
        // Domains: non-positive argument or base, base 1.
        for bad in [
            "log(0)",
            "log(-1)",
            "log(100, 0)",
            "log(100, -2)",
            "log(100, 1)",
        ] {
            assert!(
                eval_str(bad, &Env::new(), &ctx()).is_err(),
                "{bad} must be an error"
            );
        }
        // Wrong arities are errors, not panics.
        assert!(eval_str("log()", &Env::new(), &ctx()).is_err());
        assert!(eval_str("log(1, 2, 3)", &Env::new(), &ctx()).is_err());
        // The f64 path agrees.
        let b = HashMap::new();
        assert!(
            (eval_f64(&parse("log(100)").unwrap(), &b, AngleMode::Radians).unwrap() - 100f64.ln())
                .abs()
                < 1e-12
        );
        assert!(
            (eval_f64(&parse("log(8, 2)").unwrap(), &b, AngleMode::Radians).unwrap() - 3.0).abs()
                < 1e-12
        );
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
        // abs preserves exactness for rational inputs.
        assert_eq!(
            eval_str("abs(-3)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "3"
        );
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
    fn physical_constants_evaluate() {
        let approx = |src: &str, expected: f64| match eval_f64(
            &parse(src).unwrap(),
            &HashMap::new(),
            AngleMode::Radians,
        )
        .unwrap()
        {
            v if (v - expected).abs() <= expected.abs() * 1e-12 => {}
            other => panic!("{src}: got {other}, expected {expected}"),
        };
        approx("c", 299_792_458.0);
        approx("h", 6.626_070_15e-34);
        approx("hbar", 1.054_571_817e-34);
        approx("G", 6.674_30e-11);
        approx("kB", 1.380_649e-23);
        approx("qe", 1.602_176_634e-19);
        approx("NA", 6.022_140_76e23);
        approx("eps0", 8.854_187_812_8e-12);
        approx("mu0", 1.256_637_062_12e-6);
        approx("me", 9.109_383_701_5e-31);
        // Real path: c is exact.
        assert!(eval_str("c", &Env::new(), &ctx())
            .unwrap()
            .to_string()
            .starts_with("299792458"));
    }

    #[test]
    fn constant_real_repeated_calls_return_equal_values() {
        // The cached conversion must be identical on every call, at
        // the default precision and at another precision.
        let first_pi = constant_real(Constant::Pi, &ctx()).unwrap();
        for _ in 0..5 {
            assert_eq!(constant_real(Constant::Pi, &ctx()).unwrap(), first_pi);
        }
        let first_e = constant_real(Constant::E, &ctx()).unwrap();
        for _ in 0..5 {
            assert_eq!(constant_real(Constant::E, &ctx()).unwrap(), first_e);
        }
        let mut ctx150 = ctx();
        ctx150.precision = Precision::from_digits(150).unwrap();
        let pi150 = constant_real(Constant::Pi, &ctx150).unwrap();
        assert_eq!(constant_real(Constant::Pi, &ctx150).unwrap(), pi150);
        assert_ne!(pi150, first_pi);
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

    fn rational_str_or_real(v: &Value) -> String {
        match v {
            Value::Rational(r) => r.to_string(),
            Value::Real(r) => {
                let s = r.to_string();
                if let Ok(f) = s.parse::<f64>() {
                    if f.fract() == 0.0 {
                        return format!("{}", f as i64);
                    }
                }
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            }
            other => panic!("expected numeric, got {other:?}"),
        }
    }

    #[test]
    fn rational_matrix_arithmetic_stays_exact() {
        // Integer results must print as `1`, not `1.000...0`.
        assert_eq!(
            eval_str("[[1, 2], [3, 4]] * [[5, 6], [7, 8]]", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[19, 22], [43, 50]]"
        );
        assert_eq!(
            eval_str("[[1, 2], [3, 4]] + [[1, 1], [1, 1]]", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[2, 3], [4, 5]]"
        );
        assert_eq!(
            eval_str("2 * [[1, 2], [3, 4]]", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[2, 4], [6, 8]]"
        );
        assert_eq!(
            eval_str("[[1, 2], [3, 4]] * 2", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[2, 4], [6, 8]]"
        );
        // Fractions stay exact too.
        assert_eq!(
            eval_str(
                "[[1/2, 0], [0, 1/2]] * [[2, 0], [0, 2]]",
                &Env::new(),
                &ctx()
            )
            .unwrap()
            .to_string(),
            "[[1, 0], [0, 1]]"
        );
    }

    #[test]
    fn matrix_det_and_inv() {
        let v = eval_str("det([[1, 2], [3, 4]])", &Env::new(), &ctx()).unwrap();
        assert_eq!(rational_str_or_real(&v), "-2");
        let v = eval_str("inv([[2, 0], [0, 4]])", &Env::new(), &ctx()).unwrap();
        match v {
            Value::Matrix(rows) => {
                assert_eq!(rational_str_or_real(&rows[0][0]), "0.5");
                assert_eq!(rational_str_or_real(&rows[1][1]), "0.25");
            }
            other => panic!("expected Matrix, got {other:?}"),
        }
        let v = eval_str("[[1, 2], [3, 4]] * [[1, 0], [0, 1]]", &Env::new(), &ctx()).unwrap();
        match v {
            Value::Matrix(rows) => assert_eq!(rational_str_or_real(&rows[0][1]), "2"),
            other => panic!("expected Matrix, got {other:?}"),
        }
    }

    #[test]
    fn complex_multiplication() {
        let v = eval_str("complex(3, 4) * complex(1, 1)", &Env::new(), &ctx()).unwrap();
        match v {
            Value::Complex(re, im) => {
                assert_eq!(rational_str_or_real(&Value::Real(re)), "-1");
                assert_eq!(rational_str_or_real(&Value::Real(im)), "7");
            }
            other => panic!("expected Complex, got {other:?}"),
        }
    }

    #[test]
    fn ragged_matrix_is_error_not_panic() {
        assert!(matches!(
            eval_str("transpose([[1, 2], [3]])", &Env::new(), &ctx()),
            Err(CalcError::DomainError(_))
        ));
    }

    #[test]
    fn lcm_overflow_is_error() {
        assert!(matches!(
            eval_str("lcm(4000000000, 3999999999)", &Env::new(), &ctx()),
            Err(CalcError::DomainError(_))
        ));
    }

    #[test]
    fn pmf_large_arguments() {
        let v = eval_str("binompmf(5000, 10000, 0.5)", &Env::new(), &ctx()).unwrap();
        assert!((rational_str_or_real(&v).parse::<f64>().unwrap() - 0.008).abs() < 0.001);
        let v = eval_str("poissonpmf(200, 200)", &Env::new(), &ctx()).unwrap();
        assert!((rational_str_or_real(&v).parse::<f64>().unwrap() - 0.028).abs() < 0.002);
    }

    #[test]
    fn complex_arithmetic() {
        let v = eval_str("complex(3, 4) + complex(1, 1)", &Env::new(), &ctx()).unwrap();
        match v {
            Value::Complex(re, im) => {
                assert_eq!(rational_str_or_real(&Value::Real(re)), "4");
                assert_eq!(rational_str_or_real(&Value::Real(im)), "5");
            }
            other => panic!("expected Complex, got {other:?}"),
        }
        let v = eval_str("abs(complex(3, 4))", &Env::new(), &ctx()).unwrap();
        assert_eq!(rational_str_or_real(&v), "5");
        let v = eval_str("re(complex(2, -3))", &Env::new(), &ctx()).unwrap();
        assert_eq!(rational_str_or_real(&v), "2");
    }

    #[test]
    fn convert_and_statistics() {
        let v = eval_str(r#"convert(1, "km", "m")"#, &Env::new(), &ctx()).unwrap();
        assert_eq!(rational_str_or_real(&v), "1000");
        let v = eval_str(r#"convert(32, "F", "C")"#, &Env::new(), &ctx()).unwrap();
        assert_eq!(rational_str_or_real(&v), "0");
        let v = eval_str("mean(1, 2, 3, 4)", &Env::new(), &ctx()).unwrap();
        assert_eq!(rational_str_or_real(&v), "5/2");
        let v = eval_str("factorial(5)", &Env::new(), &ctx()).unwrap();
        assert_eq!(rational_str(v), "120");
    }

    #[test]
    fn unit_literals_and_arithmetic() {
        let v = eval_str("5_km + 500_m", &Env::new(), &ctx()).unwrap();
        assert_eq!(v.to_string(), "5500_m");
        let v = eval_str("2_m / s", &Env::new(), &ctx()).unwrap();
        assert_eq!(v.to_string(), "2_m/s");
        let v = eval_str("1_km / 1_h", &Env::new(), &ctx()).unwrap();
        assert_eq!(v.to_string(), "5/18_m/s");
        let v = eval_str("25_C", &Env::new(), &ctx()).unwrap();
        assert_eq!(v.to_string(), "25_C");
        assert!(matches!(
            eval_str("5_foo", &Env::new(), &ctx()),
            Err(CalcError::DomainError(_))
        ));
        assert!(matches!(
            eval_str("1_m + 1_kg", &Env::new(), &ctx()),
            Err(CalcError::DomainError(_))
        ));
    }

    #[test]
    fn unknown_units_are_domain_errors() {
        let is_domain = |s: &str| {
            matches!(
                eval_str(s, &Env::new(), &ctx()),
                Err(CalcError::DomainError(_))
            )
        };
        // Unknown unit literals, alone and in arithmetic.
        assert!(is_domain("1_foo"));
        assert!(is_domain("1_foo + 1_m"));
        assert!(is_domain("1_m + 1_foo"));
        assert!(is_domain("2 * 1_foo"));
        assert!(is_domain("1_m / 1_foo"));
        assert!(is_domain("sqrt(1_foo)"));
        assert!(is_domain("1_foo ^ 2"));
        // The error names the offending unit.
        assert!(matches!(
            eval_str("1_foo", &Env::new(), &ctx()),
            Err(CalcError::DomainError(ref msg)) if msg.contains("foo")
        ));
        // convert: unknown source, unknown target, incompatible dimensions.
        assert!(is_domain(r#"convert(1, "km", "foo")"#));
        assert!(is_domain(r#"convert(1, "foo", "m")"#));
        assert!(is_domain(r#"convert(1, "km", "kg")"#));
        assert!(is_domain(r#"convert(1, "m", "s")"#));
    }

    #[test]
    fn special_functions_values() {
        let close = |s: &str, expected: f64| {
            let v = eval_str(s, &Env::new(), &ctx()).unwrap();
            assert!(
                (v.to_string().parse::<f64>().unwrap() - expected).abs() < 1e-12,
                "{s} = {v}, expected {expected}"
            );
        };
        close("erf(0)", 0.0);
        close("erf(1)", 0.8427007929497149);
        close("erf(-1)", -0.8427007929497149);
        close("erf(2)", 0.9953222650189527);
        close("erf(4)", 0.999999984582742);
        close("erfi(1)", 1.6504257587975428);
        close("erfi(2)", 18.564802414575553);
        close("ei(1)", 1.8951178163559368);
        close("ei(-1)", -0.2193839343955205);
        close("ei(5)", 40.18527535580317);
        close("si(1)", 0.946083070367183);
        close("si(3.14159265358979)", 1.8519370519824665);
        close("ci(1)", 0.33740392290096816);
        close("fresnelc(1)", 0.7798934003768228);
        close("fresnels(1)", 0.4382591473903548);
        close("gamma(0.5)", std::f64::consts::PI.sqrt());
        close("gamma(5)", 24.0);
        close("gamma(1.5)", 0.5 * std::f64::consts::PI.sqrt());
        close("digamma(1)", -std::f64::consts::EULER_GAMMA);
        close(
            "digamma(0.5)",
            -std::f64::consts::EULER_GAMMA - 2.0 * std::f64::consts::LN_2,
        );
    }

    #[test]
    fn pfact_prime_factorization() {
        // 12 = 2 * 2 * 3, as a single-row matrix of factors.
        assert_eq!(
            eval_str("pfact(12)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[2, 2, 3]]"
        );
        assert_eq!(
            eval_str("pfact(97)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[97]]"
        );
        assert_eq!(
            eval_str("pfact(360)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[2, 2, 2, 3, 3, 5]]"
        );
        // 1 has no prime factors.
        assert_eq!(
            eval_str("pfact(1)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[]"
        );
    }

    fn complex_parts(value: Value) -> (f64, f64) {
        match value {
            Value::Complex(re, im) => (re.to_f64_lossy(), im.to_f64_lossy()),
            other => panic!("expected Complex, got {other:?}"),
        }
    }

    #[test]
    fn complex_pow_matches_repeated_multiplication() {
        // (1+i)^2 = 2i, ^3 = -2+2i, ^4 = -4, ^10 = 32i.
        assert_eq!(
            complex_parts(eval_str("complex(1, 1) ^ 2", &Env::new(), &ctx()).unwrap()),
            (0.0, 2.0)
        );
        assert_eq!(
            complex_parts(eval_str("complex(1, 1) ^ 3", &Env::new(), &ctx()).unwrap()),
            (-2.0, 2.0)
        );
        assert_eq!(
            complex_parts(eval_str("complex(1, 1) ^ 4", &Env::new(), &ctx()).unwrap()),
            (-4.0, 0.0)
        );
        assert_eq!(
            complex_parts(eval_str("complex(1, 1) ^ 10", &Env::new(), &ctx()).unwrap()),
            (0.0, 32.0)
        );
        // Negative exponents invert first: (1+i)^-1 = 1/2 - i/2,
        // (1+i)^-2 = -i/2.
        let (re, im) = complex_parts(eval_str("complex(1, 1) ^ -1", &Env::new(), &ctx()).unwrap());
        assert!((re - 0.5).abs() < 1e-30 && (im + 0.5).abs() < 1e-30);
        let (re, im) = complex_parts(eval_str("complex(1, 1) ^ -2", &Env::new(), &ctx()).unwrap());
        assert!(re.abs() < 1e-30 && (im + 0.5).abs() < 1e-30);
        // Zero exponent is 1.
        assert_eq!(
            complex_parts(eval_str("complex(3, 4) ^ 0", &Env::new(), &ctx()).unwrap()),
            (1.0, 0.0)
        );
        // Zero base with a negative exponent is a division by zero.
        assert!(matches!(
            eval_str("complex(0, 0) ^ -1", &Env::new(), &ctx()),
            Err(CalcError::DivisionByZero)
        ));
    }

    #[test]
    fn complex_pow_large_exponent_is_fast_and_correct() {
        // i^1000000 = 1 (period 4); a linear loop would do 10^6
        // multiplications, squaring does ~20.
        assert_eq!(
            complex_parts(eval_str("complex(0, 1) ^ 1000000", &Env::new(), &ctx()).unwrap()),
            (1.0, 0.0)
        );
        assert_eq!(
            complex_parts(eval_str("complex(1, 0) ^ 1000000", &Env::new(), &ctx()).unwrap()),
            (1.0, 0.0)
        );
        // (1+i)^1000: angle 1000 * pi/4 = 250*pi, so the value is
        // real and positive with magnitude 2^500; check it completes
        // and is (numerically) real.
        let (re, im) =
            complex_parts(eval_str("complex(1, 1) ^ 1000", &Env::new(), &ctx()).unwrap());
        assert!(re.is_finite() && re > 0.0 && im.abs() < 1e-20 * re.abs());
    }

    #[test]
    fn complex_pow_i32_min_exponent_is_error_not_panic() {
        assert!(
            eval_str("complex(1, 2) ^ -2147483648", &Env::new(), &ctx()).is_err(),
            "i32::MIN exponent must be an Err, not a panic"
        );
    }

    #[test]
    fn matrix_det_zero_and_singular_and_inv_singular() {
        assert_eq!(
            rational_str_or_real(&eval_str("det([[0, 0], [0, 0]])", &Env::new(), &ctx()).unwrap()),
            "0"
        );
        assert_eq!(
            rational_str_or_real(&eval_str("det([[1, 2], [2, 4]])", &Env::new(), &ctx()).unwrap()),
            "0"
        );
        match eval_str("inv([[1, 2], [2, 4]])", &Env::new(), &ctx()) {
            Err(CalcError::DomainError(msg)) => {
                assert!(
                    msg.contains("singular"),
                    "inv of singular matrix should report singular, got {msg:?}"
                );
            }
            other => panic!("expected singular DomainError, got {other:?}"),
        }
    }

    #[test]
    fn temperature_unit_addition() {
        let v = eval_str("25_C + 5_C", &Env::new(), &ctx()).unwrap();
        // Existing convention: each temperature converts to kelvin
        // before adding (298.15 + 278.15), mirroring simplify("25_C")
        // -> 5963/20_K.
        assert_eq!(v.to_string(), "5763/10_K");
    }

    #[test]
    fn unit_division_by_zero_is_error_not_zero() {
        // Real amounts (pi) force the Real (Unit, Unit) branch.
        assert!(
            eval_str("(pi)_m / (0.0)_m", &Env::new(), &ctx()).is_err(),
            "unit division by zero must be Err, not 0"
        );
        assert!(
            eval_str("(pi)_m / (0)_m", &Env::new(), &ctx()).is_err(),
            "unit division by zero must be Err, not 0"
        );
    }

    #[test]
    fn special_functions_large_arguments() {
        let close = |s: &str, expected: f64| {
            let v = eval_str(s, &Env::new(), &ctx()).unwrap();
            assert!(
                (v.to_string().parse::<f64>().unwrap() - expected).abs() < 1e-6,
                "{s} = {v}, expected {expected} within 1e-6"
            );
        };
        // Accurate values (asymptotic error <1e-9 at these x); the
        // prompt's rounded 0.605 / 1.55 are outside the 1/(sqrt(2pi)x)
        // / 1/x oscillation amplitude around 0.5 / pi/2, so they cannot
        // be the true values at x=10 / x=100.
        close("fresnelc(10)", 0.49989869420551575);
        close("fresnels(10)", 0.46816997858488224);
        close("si(100)", 1.5622254668890563);
        close("ci(100)", -0.005148825142610492);
    }

    #[test]
    fn long_flat_chain_is_error_not_stack_overflow() {
        let chain = std::iter::repeat_n("1", 1000)
            .collect::<Vec<_>>()
            .join(" + ");
        assert!(
            eval_str(&chain, &Env::new(), &ctx()).is_err(),
            "1000-term flat chain must return Err, not crash"
        );
        let moderate = std::iter::repeat_n("1", 50).collect::<Vec<_>>().join(" + ");
        assert_eq!(
            rational_str(eval_str(&moderate, &Env::new(), &ctx()).unwrap()),
            "50"
        );
    }

    #[test]
    fn number_theory_and_probability() {
        assert_eq!(
            rational_str(eval_str("gcd(12, 18)", &Env::new(), &ctx()).unwrap()),
            "6"
        );
        assert!(matches!(
            eval_str("prime(97)", &Env::new(), &ctx()).unwrap(),
            Value::Bool(true)
        ));
        assert!(matches!(
            eval_str("prime(91)", &Env::new(), &ctx()).unwrap(),
            Value::Bool(false)
        ));
        let v = eval_str("normpdf(0)", &Env::new(), &ctx()).unwrap();
        assert!(
            (rational_str_or_real(&v).parse::<f64>().unwrap() - 0.3989422804014327).abs() < 1e-9
        );
    }

    #[test]
    fn pmf_boundaries_are_finite() {
        let approx = |s: &str, expected: f64| {
            let v = eval_str(s, &Env::new(), &ctx()).unwrap();
            let got = rational_str_or_real(&v).parse::<f64>().unwrap();
            assert!(
                (got - expected).abs() < 1e-12,
                "{s} = {got}, expected {expected}"
            );
        };
        approx("binompmf(0, 10, 0)", 1.0);
        // p == 1: probability is 1 only for k == n (so (1, 10, 1) is 0).
        approx("binompmf(10, 10, 1)", 1.0);
        approx("binompmf(1, 10, 1)", 0.0);
        approx("binompmf(1, 10, 0)", 0.0);
        approx("binompmf(0, 10, 1)", 0.0);
        approx("poissonpmf(0, 0)", 1.0);
        approx("poissonpmf(1, 0)", 0.0);
    }

    #[test]
    fn prime_miller_rabin_u64_range() {
        assert!(matches!(
            eval_str("prime(341550071728321)", &Env::new(), &ctx()).unwrap(),
            Value::Bool(false)
        ));
        assert!(matches!(
            eval_str("prime(2)", &Env::new(), &ctx()).unwrap(),
            Value::Bool(true)
        ));
        assert!(matches!(
            eval_str("prime(561)", &Env::new(), &ctx()).unwrap(),
            Value::Bool(false)
        ));
    }

    #[test]
    fn gcd_i64_min_errors() {
        assert!(eval_str("gcd(-9223372036854775808, 2)", &Env::new(), &ctx()).is_err());
    }

    #[test]
    fn complex_division_by_tiny_nonzero() {
        let v = eval_str("1 / complex(0, 1e-400)", &Env::new(), &ctx());
        assert!(
            matches!(v, Ok(Value::Complex(_, _))),
            "tiny-but-nonzero complex divisor must not be DivisionByZero, got {v:?}"
        );
        let v = eval_str("complex(1, 0) / complex(0, 1e-400)", &Env::new(), &ctx());
        assert!(
            matches!(v, Ok(Value::Complex(_, _))),
            "tiny-but-nonzero complex divisor must not be DivisionByZero, got {v:?}"
        );
    }

    #[test]
    fn median_rationals_exact_ordering() {
        // 2^53 and 2^53+1 round to the same f64; exact median is 2^53+1.
        let v = eval_str(
            "median(9007199254740993, 9007199254740992, 9007199254740993)",
            &Env::new(),
            &ctx(),
        )
        .unwrap();
        assert_eq!(rational_str(v), "9007199254740993");
    }

    #[test]
    fn trace_requires_square() {
        assert!(eval_str("trace([[1, 2], [3, 4], [5, 6]])", &Env::new(), &ctx()).is_err());
        assert!(eval_str("trace([[1, 2, 3], [4, 5, 6]])", &Env::new(), &ctx()).is_err());
        assert_eq!(
            rational_str_or_real(
                &eval_str("trace([[1, 2], [3, 4]])", &Env::new(), &ctx()).unwrap()
            ),
            "5"
        );
    }

    #[test]
    fn eval_f64_pow_nonfinite_errors() {
        let bindings = std::collections::HashMap::new();
        assert!(eval_f64(
            &parser::parse("10 ^ 400").unwrap(),
            &bindings,
            AngleMode::Radians
        )
        .is_err());
    }

    #[test]
    fn normcdf_accuracy() {
        let v = eval_str("normcdf(1.96)", &Env::new(), &ctx()).unwrap();
        let got = rational_str_or_real(&v).parse::<f64>().unwrap();
        assert!(
            (got - 0.9750021048517795).abs() < 1e-9,
            "normcdf(1.96) = {got}"
        );
    }

    #[test]
    fn convert_uses_exact_units_table() {
        // yd, Wh, d, mL, t, mg, ms, kJ, kcal were missing from the
        // old f64-only table.
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "yd", "m")"#, &Env::new(), &ctx()).unwrap()),
            "1143/1250"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "Wh", "J")"#, &Env::new(), &ctx()).unwrap()),
            "3600"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "d", "s")"#, &Env::new(), &ctx()).unwrap()),
            "86400"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "mL", "L")"#, &Env::new(), &ctx()).unwrap()),
            "1/1000"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "t", "kg")"#, &Env::new(), &ctx()).unwrap()),
            "1000"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "mg", "kg")"#, &Env::new(), &ctx()).unwrap()),
            "1/1000000"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "ms", "s")"#, &Env::new(), &ctx()).unwrap()),
            "1/1000"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "kJ", "J")"#, &Env::new(), &ctx()).unwrap()),
            "1000"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "kcal", "J")"#, &Env::new(), &ctx()).unwrap()),
            "4184"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(2, "kcal", "kJ")"#, &Env::new(), &ctx()).unwrap()),
            "1046/125"
        );
    }

    #[test]
    fn convert_us_volume_units() {
        // 1 US gallon = 231 cubic inches exactly = 3.785411784 L.
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "gal", "L")"#, &Env::new(), &ctx()).unwrap()),
            "473176473/125000000"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "qt", "pt")"#, &Env::new(), &ctx()).unwrap()),
            "2"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(8, "floz", "cup")"#, &Env::new(), &ctx()).unwrap()),
            "1"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "cup", "mL")"#, &Env::new(), &ctx()).unwrap()),
            "473176473/2000000"
        );
    }

    #[test]
    fn convert_yard_and_calorie_factors() {
        // 1 yd = 0.9144 m exactly; 400 m = 500000/1143 yd.
        assert_eq!(
            rational_str(eval_str(r#"convert(400, "m", "yd")"#, &Env::new(), &ctx()).unwrap()),
            "500000/1143"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "yd", "m")"#, &Env::new(), &ctx()).unwrap()),
            "1143/1250"
        );
        // Thermochemical calorie: 1 cal = 4.184 J exactly.
        assert_eq!(
            rational_str(eval_str(r#"convert(1, "cal", "J")"#, &Env::new(), &ctx()).unwrap()),
            "523/125"
        );
    }

    #[test]
    fn convert_temperature_is_exact() {
        // 25 C = 298.15 K exactly (5963/20), not 298.149999...
        assert_eq!(
            rational_str(eval_str(r#"convert(25, "C", "K")"#, &Env::new(), &ctx()).unwrap()),
            "5963/20"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(298.15, "K", "C")"#, &Env::new(), &ctx()).unwrap()),
            "25"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(32, "F", "K")"#, &Env::new(), &ctx()).unwrap()),
            "5463/20"
        );
        assert_eq!(
            rational_str(eval_str(r#"convert(212, "F", "C")"#, &Env::new(), &ctx()).unwrap()),
            "100"
        );
    }

    #[test]
    fn pfact_large_prime() {
        // 999999999999999989 is prime; trial division to sqrt(n)
        // (~1e9 iterations) must not be required.
        assert_eq!(
            eval_str("pfact(999999999999999989)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[999999999999999989]]"
        );
        // Composite with two large prime factors (~1e8 and ~1e9).
        assert_eq!(
            eval_str("pfact(99999989 * 999999937)", &Env::new(), &ctx())
                .unwrap()
                .to_string(),
            "[[99999989, 999999937]]"
        );
    }

    #[test]
    fn unit_power_exponent_cap() {
        assert!(eval_str("2_m ^ 2147483647", &Env::new(), &ctx()).is_err());
        assert!(eval_str("2_m ^ 10001", &Env::new(), &ctx()).is_err());
        assert!(eval_str("2_m ^ 2", &Env::new(), &ctx()).is_ok());
    }

    #[test]
    fn abs_basic_still_works() {
        assert_eq!(
            rational_str(eval_str("abs(-5)", &Env::new(), &ctx()).unwrap()),
            "5"
        );
        assert_eq!(
            rational_str(eval_str("abs(5)", &Env::new(), &ctx()).unwrap()),
            "5"
        );
        assert_eq!(
            rational_str(eval_str("abs(-2.5)", &Env::new(), &ctx()).unwrap()),
            "5/2"
        );
    }
}
