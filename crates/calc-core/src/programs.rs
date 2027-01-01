//! RPN stack programs: user routines written in postfix notation.
//!
//! Source format: `name: <tokens...>`, whitespace separated. Tokens:
//! numbers, `+ - * / ^`, `NEG DUP DROP SWAP ENTER`, `STO:name`,
//! `RCL:name`, builtin names (`sin`, `cos`, ...), variable names,
//! string literals (`"yd"` or `'yd'`, pushing a `Text` value),
//! `IF` / `ELSE` / `ENDIF`, `REPEAT` / `UNTIL`, `FOR name lo hi` /
//! `NEXT`. Execution runs on a [`Calculator`]'s stack with a
//! 100,000-step limit.
//!
//! Builtins: every fixed-arity builtin in `eval` is available as a
//! token, popping its arguments from the stack (last argument on
//! top), including `convert` (value, from-unit `Text`, to-unit
//! `Text`). The variadic `mean`/`variance`/`stddev`/`median`/`sum`/
//! `product` use a count-on-top convention: push the values, then
//! push how many values there are (a non-negative integer), then
//! the builtin pops the count and that many arguments, preserving
//! anything below them. A count of 0 delegates to `eval`, which
//! errors with an arity mismatch.

use crate::error::CalcError;
use crate::eval::{eval, eval_with_bindings, Value};
use crate::expr::{BinOp, Expr};
use crate::number::{Precision, Rational, Real};
use crate::parser;
use crate::stack::Calculator;

const MAX_STEPS: usize = 100_000;
const MAX_PARSE_DEPTH: usize = 64;

#[derive(Debug, Clone)]
pub enum ProgramOp {
    Push(Value),
    Variable(String),
    Call(String),
    /// Variadic builtin: pop a count from the top, then that many
    /// arguments, and apply the builtin to them.
    VariadicCall(String),
    Binary(BinOp),
    /// Comparison: pop rhs then lhs, push `Bool(lhs OP rhs)`.
    Compare(CompareOp),
    Neg,
    Dup,
    Drop,
    Swap,
    Store(String),
    Recall(String),
    /// Jump to `target` (first op of the else branch) when the
    /// condition popped from the stack is false.
    If(usize),
    /// Jump to `target` (first op after ENDIF) unconditionally.
    Else(usize),
    EndIf,
    /// Marker; execution falls through.
    Repeat,
    /// Pop the condition; jump back to `target` when it is false.
    Until(usize),
    /// Evaluate bounds, initialise the loop variable, push loop state.
    For {
        name: String,
        lo: Expr,
        hi: Expr,
    },
    /// Increment the loop variable; jump back to the body when in range.
    Next,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub name: String,
    pub ops: Vec<ProgramOp>,
}

struct Parser {
    tokens: Vec<String>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&str> {
        self.tokens.get(self.pos).map(String::as_str)
    }

    fn next(&mut self) -> Option<String> {
        let t = self.tokens.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    /// Parse ops until one of `stops` (consumed) or end of input.
    /// Returns the ops and the stop token, if any.
    fn parse_block(
        &mut self,
        stops: &[&str],
        depth: usize,
    ) -> Result<(Vec<ProgramOp>, Option<String>), CalcError> {
        if depth > MAX_PARSE_DEPTH {
            return Err(parse_error("program nesting too deep"));
        }
        let mut ops = Vec::new();
        while let Some(tok) = self.peek() {
            if stops.contains(&tok) {
                return Ok((ops, Some(self.next().unwrap())));
            }
            match tok {
                "IF" => {
                    self.next();
                    let (then_ops, stop) = self.parse_block(&["ELSE", "ENDIF"], depth + 1)?;
                    let if_idx = ops.len();
                    ops.push(ProgramOp::If(usize::MAX));
                    ops.extend(then_ops);
                    match stop.as_deref() {
                        Some("ELSE") => {
                            let else_idx = ops.len();
                            ops.push(ProgramOp::Else(usize::MAX));
                            let (else_ops, stop2) = self.parse_block(&["ENDIF"], depth + 1)?;
                            ops.extend(else_ops);
                            if stop2.is_none() {
                                return Err(parse_error("ENDIF expected after ELSE"));
                            }
                            let end = ops.len();
                            ops.push(ProgramOp::EndIf);
                            ops[if_idx] = ProgramOp::If(else_idx + 1);
                            ops[else_idx] = ProgramOp::Else(end + 1);
                        }
                        Some("ENDIF") => {
                            let end = ops.len();
                            ops.push(ProgramOp::EndIf);
                            ops[if_idx] = ProgramOp::If(end + 1);
                        }
                        _ => return Err(parse_error("ENDIF expected after IF")),
                    }
                }
                "REPEAT" => {
                    self.next();
                    let start = ops.len();
                    ops.push(ProgramOp::Repeat);
                    let (body, stop) = self.parse_block(&["UNTIL"], depth + 1)?;
                    ops.extend(body);
                    if stop.is_none() {
                        return Err(parse_error("UNTIL expected after REPEAT"));
                    }
                    ops.push(ProgramOp::Until(start));
                }
                "FOR" => {
                    self.next();
                    let name = self
                        .next()
                        .ok_or_else(|| parse_error("FOR needs a variable name"))?;
                    let lo_tok = self
                        .next()
                        .ok_or_else(|| parse_error("FOR needs a lower bound"))?;
                    let hi_tok = self
                        .next()
                        .ok_or_else(|| parse_error("FOR needs an upper bound"))?;
                    ops.push(ProgramOp::For {
                        name,
                        lo: parser::parse(&lo_tok)
                            .map_err(|_| parse_error("invalid FOR lower bound"))?,
                        hi: parser::parse(&hi_tok)
                            .map_err(|_| parse_error("invalid FOR upper bound"))?,
                    });
                }
                "NEXT" => {
                    // Handled by the caller of the enclosing FOR? NEXT is
                    // matched here as a plain op; the executor pairs it
                    // with the most recent loop state.
                    self.next();
                    ops.push(ProgramOp::Next);
                }
                "ENDIF" | "UNTIL" | "ELSE" => {
                    return Err(parse_error(format!("unexpected {tok}")));
                }
                _ => {
                    ops.push(parse_simple_op(&self.next().unwrap())?);
                }
            }
        }
        Ok((ops, None))
    }
}

fn parse_error(message: impl Into<String>) -> CalcError {
    CalcError::Parse {
        pos: 0,
        message: message.into(),
    }
}

/// Arity of a fixed-arity builtin usable as a program token, or
/// `None` for non-builtins and for the variadic builtins (see
/// [`is_variadic_builtin`]). `convert` is fixed-arity 3: its unit
/// arguments are `Text` values pushed by string literals.
fn builtin_arity(name: &str) -> Option<usize> {
    Some(match name {
        // Unary numeric / special functions.
        "sin" | "cos" | "tan" | "sec" | "csc" | "cot" | "exp" | "ln" | "log" | "log10" | "sqrt"
        | "abs" | "real" | "round" | "floor" | "ceil" | "trunc" | "sign" | "ipart" | "fpart"
        | "lpn1" | "frac" | "j0" | "j1" | "y0" | "y1" | "asin" | "acos" | "atan" | "arcsec"
        | "arccsc" | "arccot" | "sinh" | "cosh" | "tanh" | "asinh" | "acosh" | "atanh" | "erf"
        | "erfi" | "fresnels" | "fresnelc" | "ei" | "ci" | "si" | "gamma" | "digamma"
        | "lambertw" => 1,
        // Unary extended builtins.
        "re" | "im" | "conj" | "det" | "inv" | "transpose" | "trace" | "factorial" | "prime"
        | "pfact" | "normpdf" | "normcdf" | "invNorm" | "identity" | "dim" | "eigenvalues"
        | "bnot" | "todms" | "length" | "sort" | "reverse" => 1,
        "ztest" => 3,
        // Binary extended builtins.
        "complex" | "gcd" | "lcm" | "binompmf" | "poissonpmf" | "remainder" | "mod" | "root"
        | "percent" | "pctchg" | "npr" | "ncr" | "perm" | "comb" | "randInt" | "randNorm"
        | "randBinom" | "binomcdf" | "poissoncdf" | "geometpdf" | "geometcdf" | "expcdf"
        | "invExp" | "tcdf" | "invT" | "chi2cdf" | "invChi2" | "row" | "col" | "pmt" | "fv"
        | "pv" | "dms" | "tobase" | "frombase" | "band" | "bor" | "bxor" | "shl" | "shr"
        | "get" | "append" | "concat" | "linreg" | "quadreg" | "expreg" | "lnreg" | "logreg"
        | "powreg" | "ttest" | "chisqtest" => 2,
        "rand" => 0,
        "put" => 3,
        // convert(value, from-unit Text, to-unit Text).
        "convert" => 3,
        _ => return None,
    })
}

/// Whether `name` is a variadic builtin usable as a program token
/// under the count-on-top convention (see the module docs).
fn is_variadic_builtin(name: &str) -> bool {
    matches!(
        name,
        "mean" | "variance" | "stddev" | "median" | "sum" | "product" | "min" | "max" | "list"
    )
}

fn parse_simple_op(tok: &str) -> Result<ProgramOp, CalcError> {
    // String literal: `"yd"` or `'yd'`, pushing a `Text` value. The
    // program tokenizer is whitespace-based, so a literal is a single
    // whitespace-delimited token; embedded quotes are rejected.
    if tok.starts_with('"') || tok.starts_with('\'') {
        let quote = tok.chars().next().unwrap();
        if tok.len() < 2 || !tok.ends_with(quote) {
            return Err(parse_error(format!("unterminated string literal {tok:?}")));
        }
        let inner = &tok[1..tok.len() - 1];
        if inner.contains(quote) {
            return Err(parse_error(format!("invalid string literal {tok:?}")));
        }
        return Ok(ProgramOp::Push(Value::Text(inner.to_string())));
    }
    match tok {
        "+" => Ok(ProgramOp::Binary(BinOp::Add)),
        "-" => Ok(ProgramOp::Binary(BinOp::Sub)),
        "*" => Ok(ProgramOp::Binary(BinOp::Mul)),
        "/" => Ok(ProgramOp::Binary(BinOp::Div)),
        "^" => Ok(ProgramOp::Binary(BinOp::Pow)),
        "=" => Ok(ProgramOp::Compare(CompareOp::Eq)),
        "<>" => Ok(ProgramOp::Compare(CompareOp::Ne)),
        "<" => Ok(ProgramOp::Compare(CompareOp::Lt)),
        "<=" => Ok(ProgramOp::Compare(CompareOp::Le)),
        ">" => Ok(ProgramOp::Compare(CompareOp::Gt)),
        ">=" => Ok(ProgramOp::Compare(CompareOp::Ge)),
        "NEG" => Ok(ProgramOp::Neg),
        "DUP" | "ENTER" => Ok(ProgramOp::Dup),
        "DROP" => Ok(ProgramOp::Drop),
        "SWAP" => Ok(ProgramOp::Swap),
        _ if let Some(name) = tok.strip_prefix("STO:") => {
            if name.is_empty() {
                Err(parse_error("STO needs a variable name"))
            } else {
                Ok(ProgramOp::Store(name.to_string()))
            }
        }
        _ if let Some(name) = tok.strip_prefix("RCL:") => {
            if name.is_empty() {
                Err(parse_error("RCL needs a variable name"))
            } else {
                Ok(ProgramOp::Recall(name.to_string()))
            }
        }
        _ if builtin_arity(tok).is_some() => Ok(ProgramOp::Call(tok.to_string())),
        _ if is_variadic_builtin(tok) => Ok(ProgramOp::VariadicCall(tok.to_string())),
        _ => {
            if let Ok(r) = Rational::from_decimal_str(tok) {
                Ok(ProgramOp::Push(Value::Rational(r)))
            } else if tok.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && (tok.chars().next().unwrap().is_ascii_alphabetic() || tok.starts_with('_'))
            {
                Ok(ProgramOp::Variable(tok.to_string()))
            } else {
                Err(parse_error(format!("invalid program token {tok:?}")))
            }
        }
    }
}

/// Parse `name: <tokens...>` into a `Program`.
pub fn parse_program(source: &str) -> Result<Program, CalcError> {
    let mut tokens = source
        .split_whitespace()
        .map(String::from)
        .collect::<Vec<_>>();
    if tokens.is_empty() {
        return Err(parse_error("empty program"));
    }
    let first = tokens.remove(0);
    let name = first
        .strip_suffix(':')
        .ok_or_else(|| parse_error("program must start with `name:`"))?
        .to_string();
    if name.is_empty() {
        return Err(parse_error("program name is empty"));
    }
    let mut parser = Parser { tokens, pos: 0 };
    let (ops, stop) = parser.parse_block(&[], 0)?;
    if stop.is_some() {
        return Err(parse_error("unexpected block terminator"));
    }
    Ok(Program { name, ops })
}

struct LoopState {
    name: String,
    hi: Value,
    body_start: usize,
}

fn pop_condition(calc: &mut Calculator) -> Result<bool, CalcError> {
    match calc.pop()? {
        Value::Bool(b) => Ok(b),
        Value::Rational(r) => Ok(!r.is_zero()),
        Value::Real(r) => Ok(!r.is_zero()),
        _ => Err(CalcError::DomainError(
            "IF/UNTIL condition must be numeric or boolean".to_string(),
        )),
    }
}

/// Exact ordering for numeric values: Rationals compare as
/// Rationals (no f64 rounding, no tolerance); mixed Rational/Real
/// pairs convert the Rational at the working precision and compare
/// via the Real difference, whose sign is exact at that precision.
fn compare_numeric(
    lhs: &Value,
    rhs: &Value,
    prec: Precision,
) -> Result<std::cmp::Ordering, CalcError> {
    use std::cmp::Ordering;
    match (lhs, rhs) {
        (Value::Rational(a), Value::Rational(b)) => Ok(a.cmp(b)),
        (Value::Real(a), Value::Real(b)) => {
            let diff = a.sub(b, prec)?;
            if diff.is_zero() {
                Ok(Ordering::Equal)
            } else if diff.is_negative() {
                Ok(Ordering::Less)
            } else {
                Ok(Ordering::Greater)
            }
        }
        (Value::Rational(a), Value::Real(b)) => {
            compare_numeric(&Value::Real(a.to_real(prec)), &Value::Real(b.clone()), prec)
        }
        (Value::Real(a), Value::Rational(b)) => {
            compare_numeric(&Value::Real(a.clone()), &Value::Real(b.to_real(prec)), prec)
        }
        _ => Err(CalcError::DomainError("expected numeric value".to_string())),
    }
}

fn value_to_f64(v: &Value) -> Result<f64, CalcError> {
    match v {
        Value::Real(r) => Ok(r.to_f64_lossy()),
        Value::Rational(r) => Ok(r.to_real(Precision::Double).to_f64_lossy()),
        _ => Err(CalcError::DomainError("expected numeric value".to_string())),
    }
}

fn apply_builtin(name: &str, args: Vec<Value>, calc: &Calculator) -> Result<Value, CalcError> {
    // Bind the popped arguments as temporary variables and evaluate
    // the call against the borrowed env (no `Env` clone).
    let bindings: Vec<(String, Value)> = args
        .into_iter()
        .enumerate()
        .map(|(i, value)| (format!("__prog_arg{i}"), value))
        .collect();
    let expr = Expr::Call {
        name: name.to_string(),
        args: bindings
            .iter()
            .map(|(var, _)| Expr::Variable(var.clone()))
            .collect(),
    };
    let binding_refs: Vec<(&str, Value)> = bindings
        .iter()
        .map(|(var, value)| (var.as_str(), value.clone()))
        .collect();
    eval_with_bindings(&expr, &calc.env, &calc.ctx, &binding_refs)
}

/// Validate a variadic builtin's count (the value on top of the
/// stack): a non-negative integer, as a `Rational` or an integral
/// `Real`. Anything else is a domain error, not a panic.
fn variadic_count(name: &str, value: &Value) -> Result<usize, CalcError> {
    let bad = || {
        CalcError::DomainError(format!(
            "{name} count must be a non-negative integer, got {value}"
        ))
    };
    match value {
        Value::Rational(r) if r.is_integer() => match r.as_i64() {
            Some(n) if n >= 0 => Ok(n as usize),
            _ => Err(bad()),
        },
        Value::Real(r) => {
            let n = r.to_f64_lossy();
            if n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= usize::MAX as f64 {
                Ok(n as usize)
            } else {
                Err(bad())
            }
        }
        _ => Err(bad()),
    }
}

/// Execute `program` on `calc`'s stack and environment.
pub fn execute_program(program: &Program, calc: &mut Calculator) -> Result<(), CalcError> {
    let mut ip: usize = 0;
    let mut steps: usize = 0;
    let mut loops: Vec<LoopState> = Vec::new();
    while ip < program.ops.len() {
        steps += 1;
        if steps > MAX_STEPS {
            return Err(CalcError::StepLimit);
        }
        match &program.ops[ip] {
            ProgramOp::Push(v) => calc.enter(v.clone()),
            ProgramOp::Variable(name) => {
                // A bare identifier naming a user function calls it
                // with its parameters from the stack (top = last).
                if let Some(func) = calc.env.lookup_function_pub(name).cloned() {
                    if calc.stack.len() < func.params.len() {
                        return Err(CalcError::StackUnderflow);
                    }
                    let mut child = calc.env.clone();
                    for param in func.params.iter().rev() {
                        child.define_variable(param, calc.pop()?);
                    }
                    let result = eval(&func.body, &child, &calc.ctx)?;
                    calc.enter(result);
                } else {
                    let v = calc.env.lookup_variable(name)?;
                    calc.enter(v);
                }
            }
            ProgramOp::Call(name) => {
                let arity = builtin_arity(name).unwrap_or(1);
                // Pop in reverse: the top of the stack is the last arg.
                let mut args = Vec::with_capacity(arity);
                for _ in 0..arity {
                    args.push(calc.pop()?);
                }
                args.reverse();
                calc.enter(apply_builtin(name, args, calc)?);
            }
            ProgramOp::VariadicCall(name) => {
                // Count-on-top: pop the count, then that many args.
                // A count of 0 delegates to `eval`, which errors
                // with an arity mismatch rather than panicking.
                let count = variadic_count(name, &calc.pop()?)?;
                if calc.stack.len() < count {
                    return Err(CalcError::StackUnderflow);
                }
                let mut args = Vec::with_capacity(count);
                for _ in 0..count {
                    args.push(calc.pop()?);
                }
                args.reverse();
                calc.enter(apply_builtin(name, args, calc)?);
            }
            ProgramOp::Compare(op) => {
                let rhs = calc.pop()?;
                let lhs = calc.pop()?;
                let result = match (&lhs, &rhs) {
                    (Value::Bool(a), Value::Bool(b)) => match op {
                        CompareOp::Eq => a == b,
                        CompareOp::Ne => a != b,
                        _ => {
                            return Err(CalcError::DomainError(
                                "ordering comparison on booleans".to_string(),
                            ))
                        }
                    },
                    _ => {
                        use std::cmp::Ordering;
                        let ord = compare_numeric(&lhs, &rhs, calc.ctx.precision)?;
                        match op {
                            CompareOp::Eq => ord == Ordering::Equal,
                            CompareOp::Ne => ord != Ordering::Equal,
                            CompareOp::Lt => ord == Ordering::Less,
                            CompareOp::Le => ord != Ordering::Greater,
                            CompareOp::Gt => ord == Ordering::Greater,
                            CompareOp::Ge => ord != Ordering::Less,
                        }
                    }
                };
                calc.enter(Value::Bool(result));
            }
            ProgramOp::Binary(op) => {
                calc.binary(*op)?;
            }
            ProgramOp::Neg => {
                let v = calc.pop()?;
                let out = match v {
                    Value::Rational(r) => Value::Rational(r.neg()),
                    Value::Real(r) => Value::Real(r.neg(calc.ctx.precision)?),
                    Value::Complex(re, im) => {
                        Value::Complex(re.neg(calc.ctx.precision)?, im.neg(calc.ctx.precision)?)
                    }
                    _ => {
                        return Err(CalcError::DomainError(
                            "NEG of non-numeric value".to_string(),
                        ))
                    }
                };
                calc.enter(out);
            }
            ProgramOp::Dup => calc.dup()?,
            ProgramOp::Drop => calc.drop()?,
            ProgramOp::Swap => calc.swap()?,
            ProgramOp::Store(name) => {
                // HP-48 STO stores a copy; the stack is unchanged.
                let v = calc
                    .stack
                    .last()
                    .cloned()
                    .ok_or(CalcError::StackUnderflow)?;
                calc.env.define_variable(name, v);
            }
            ProgramOp::Recall(name) => {
                let v = calc.env.lookup_variable(name)?;
                calc.enter(v);
            }
            ProgramOp::If(target) => {
                if !pop_condition(calc)? {
                    ip = *target;
                    continue;
                }
            }
            ProgramOp::Else(target) => {
                ip = *target;
                continue;
            }
            ProgramOp::EndIf => {}
            ProgramOp::Repeat => {}
            ProgramOp::Until(start) => {
                if !pop_condition(calc)? {
                    ip = *start;
                    continue;
                }
            }
            ProgramOp::For { name, lo, hi } => {
                let lo_v = eval(lo, &calc.env, &calc.ctx)?;
                let hi_v = eval(hi, &calc.env, &calc.ctx)?;
                calc.env.define_variable(name, lo_v);
                loops.push(LoopState {
                    name: name.clone(),
                    hi: hi_v,
                    body_start: ip + 1,
                });
            }
            ProgramOp::Next => {
                let state = match loops.last_mut() {
                    Some(s) => s,
                    None => return Err(CalcError::DomainError("NEXT without FOR".to_string())),
                };
                let current = calc
                    .env
                    .lookup_variable(&state.name)
                    .map_err(|_| CalcError::DomainError("loop variable is missing".to_string()))?;
                // Integer bounds stay exact; other values go through f64.
                let (next_val, still_running) = match (&current, &state.hi) {
                    (Value::Rational(cur), Value::Rational(_hi)) => {
                        let next = cur.add(&crate::number::Rational::from_i64(1, 1).unwrap())?;
                        (Value::Rational(next), true)
                    }
                    _ => {
                        let cur_f = value_to_f64(&current)?;
                        let hi_f = value_to_f64(&state.hi)?;
                        let next_f = cur_f + 1.0;
                        (
                            Value::Real(Real::from_f64(next_f, calc.ctx.precision)?),
                            next_f <= hi_f,
                        )
                    }
                };
                // Rational bounds compare exactly via Rational Ord,
                // so loops above 2^53 terminate correctly.
                let still_running = match (&next_val, &state.hi) {
                    (Value::Rational(n), Value::Rational(h)) => n <= h,
                    _ => still_running,
                };
                if still_running {
                    calc.env.define_variable(&state.name.clone(), next_val);
                    ip = state.body_start;
                    continue;
                } else {
                    loops.pop();
                }
            }
        }
        ip += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(source: &str) -> Calculator {
        let program = parse_program(source).unwrap();
        let mut calc = Calculator::new();
        execute_program(&program, &mut calc).unwrap();
        calc
    }

    #[test]
    fn program_for_loop_sums() {
        // sum = 0; FOR k 1 5: sum = sum + k; NEXT  => 15
        let calc = run("sum: 0 STO:sum FOR k 1 5 RCL:sum RCL:k + STO:sum NEXT");
        match calc.env.lookup_variable("sum").unwrap() {
            Value::Real(r) => assert!((r.to_f64_lossy() - 15.0).abs() < 1e-9),
            Value::Rational(r) => assert_eq!(r.to_string(), "15"),
            other => panic!("expected numeric sum, got {other:?}"),
        }
    }

    #[test]
    fn program_if_picks_max() {
        // Stack: 3 7 -> IF 7>3 keep 7 else keep 3 (simplified via DUP/SWAP)
        // Simpler test: IF with a boolean condition from comparison built
        // via subtraction sign is not available; use a stored flag.
        let mut calc = Calculator::new();
        calc.env.define_variable("flag", Value::Bool(true));
        let program = parse_program("pick: RCL:flag IF 42 ELSE 7 ENDIF").unwrap();
        execute_program(&program, &mut calc).unwrap();
        assert_eq!(calc.stack.last().unwrap().to_string(), "42");
    }

    #[test]
    fn program_compare_distinct_rationals_rounding_to_same_f64() {
        // 2^53 and 2^53+1 are distinct rationals but the same f64.
        let calc = run("cmp: 9007199254740992 9007199254740993 =");
        assert_eq!(calc.stack.last().unwrap().to_string(), "false");
        let calc = run("cmp: 9007199254740992 9007199254740993 <");
        assert_eq!(calc.stack.last().unwrap().to_string(), "true");
        let calc = run("cmp: 9007199254740992 9007199254740993 <>");
        assert_eq!(calc.stack.last().unwrap().to_string(), "true");
        let calc = run("cmp: 9007199254740993 9007199254740993 =");
        assert_eq!(calc.stack.last().unwrap().to_string(), "true");
    }

    #[test]
    fn program_if_on_tiny_nonzero_real() {
        // 1e-400 is non-zero at Digits(34) but underflows f64 to 0.0.
        let mut calc = Calculator::new();
        calc.env.define_variable(
            "tiny",
            Value::Real(
                Rational::from_decimal_str("1e-400")
                    .unwrap()
                    .to_real(Precision::DEFAULT),
            ),
        );
        let program = parse_program("t: RCL:tiny IF 42 ELSE 7 ENDIF").unwrap();
        execute_program(&program, &mut calc).unwrap();
        assert_eq!(calc.stack.last().unwrap().to_string(), "42");
    }

    #[test]
    fn program_for_loop_above_2_to_53() {
        // Single-iteration loop at 2^53+1: f64 comparison of the
        // incremented bound against the hi bound would loop forever.
        let calc =
            run("cnt: 0 STO:cnt FOR k 9007199254740993 9007199254740993 RCL:cnt 1 + STO:cnt NEXT");
        assert_eq!(calc.env.lookup_variable("cnt").unwrap().to_string(), "1");
        let calc =
            run("cnt: 0 STO:cnt FOR k 9007199254740992 9007199254740995 RCL:cnt 1 + STO:cnt NEXT");
        assert_eq!(calc.env.lookup_variable("cnt").unwrap().to_string(), "4");
    }

    #[test]
    fn program_nested_blocks_depth_cap() {
        let deep_if = format!("p: {} 1 {}", "IF 1 ".repeat(100), ["ENDIF"; 100].join(" "));
        assert!(parse_program(&deep_if).is_err());
        let deep_repeat = format!(
            "p: {} 1 {}",
            "REPEAT ".repeat(100),
            ["UNTIL"; 100].join(" ")
        );
        assert!(parse_program(&deep_repeat).is_err());
        // Moderate nesting still parses.
        let ok = format!("p: {} 1 {}", "IF 1 ".repeat(10), ["ENDIF"; 10].join(" "));
        assert!(parse_program(&ok).is_ok());
    }

    #[test]
    fn program_repeat_step_limit() {
        let program = parse_program("loop: REPEAT 0 UNTIL").unwrap();
        let mut calc = Calculator::new();
        assert_eq!(
            execute_program(&program, &mut calc),
            Err(CalcError::StepLimit)
        );
    }

    #[test]
    fn program_fixed_arity_builtins_beyond_original_eight() {
        // Unary: asin(1/2) = pi/6.
        let calc = run("p: 0.5 asin");
        match calc.stack.last().unwrap() {
            Value::Real(r) => {
                assert!((r.to_f64_lossy() - std::f64::consts::PI / 6.0).abs() < 1e-12)
            }
            other => panic!("expected Real, got {other:?}"),
        }
        // Unary: sinh(0) = 0 (a Real, displayed "0.0"), factorial(5)
        // = 120, prime(7) = true.
        assert_eq!(run("p: 0 sinh").stack.last().unwrap().to_string(), "0.0");
        assert_eq!(
            run("p: 5 factorial").stack.last().unwrap().to_string(),
            "120"
        );
        assert_eq!(run("p: 7 prime").stack.last().unwrap().to_string(), "true");
        assert_eq!(run("p: 8 prime").stack.last().unwrap().to_string(), "false");
        // Binary: gcd/lcm argument order (top of stack is last arg).
        assert_eq!(run("p: 12 18 gcd").stack.last().unwrap().to_string(), "6");
        assert_eq!(run("p: 4 6 lcm").stack.last().unwrap().to_string(), "12");
        // Binary: complex(1, 2) (Real parts display at full precision).
        match run("p: 1 2 complex").stack.last().unwrap() {
            Value::Complex(re, im) => {
                assert_eq!(re.to_f64_lossy(), 1.0);
                assert_eq!(im.to_f64_lossy(), 2.0);
            }
            other => panic!("expected Complex, got {other:?}"),
        }
        match run("p: 1 2 complex re").stack.last().unwrap() {
            Value::Real(r) => assert_eq!(r.to_f64_lossy(), 1.0),
            other => panic!("expected Real, got {other:?}"),
        }
        // Unary: arcsec(2) = pi/3.
        match run("p: 2 arcsec").stack.last().unwrap() {
            Value::Real(r) => {
                assert!((r.to_f64_lossy() - std::f64::consts::PI / 3.0).abs() < 1e-12)
            }
            other => panic!("expected Real, got {other:?}"),
        }
        // Unary: normpdf(0).
        match run("p: 0 normpdf").stack.last().unwrap() {
            Value::Real(r) => {
                assert!(
                    (r.to_f64_lossy() - 1.0 / (2.0 * std::f64::consts::PI).sqrt()).abs() < 1e-12
                )
            }
            other => panic!("expected Real, got {other:?}"),
        }
        // Variadic builtins use count-on-top: `1 2 sum` reads 2 as
        // the count but only one argument remains, so it underflows.
        let program = parse_program("p: 1 2 sum").unwrap();
        let mut calc = Calculator::new();
        assert!(execute_program(&program, &mut calc).is_err());
    }

    #[test]
    fn program_variadic_builtins() {
        // Count-on-top convention: push the values, then push how many
        // values there are, then the builtin pops the count and that
        // many arguments (preserving anything below them).
        assert_eq!(
            run("p: 1 2 3 4 4 sum").stack.last().unwrap().to_string(),
            "10"
        );
        assert_eq!(
            run("p: 2 3 4 3 product").stack.last().unwrap().to_string(),
            "24"
        );
        assert_eq!(
            run("p: 1 2 3 4 4 mean").stack.last().unwrap().to_string(),
            "5/2"
        );
        assert_eq!(
            run("p: 3 1 2 3 median").stack.last().unwrap().to_string(),
            "2"
        );
        assert_eq!(
            run("p: 1 2 3 4 4 median").stack.last().unwrap().to_string(),
            "5/2"
        );
        assert_eq!(
            run("p: 1 2 3 4 4 variance")
                .stack
                .last()
                .unwrap()
                .to_string(),
            "5/4"
        );
        match run("p: 1 2 3 4 4 stddev").stack.last().unwrap() {
            Value::Real(r) => {
                assert!((r.to_f64_lossy() - 1.25f64.sqrt()).abs() < 1e-12)
            }
            other => panic!("expected Real stddev, got {other:?}"),
        }
        // Single argument and stack preservation below the arguments.
        assert_eq!(run("p: 42 1 mean").stack.last().unwrap().to_string(), "42");
        let calc = run("p: 99 1 2 2 sum");
        assert_eq!(calc.stack.len(), 2);
        assert_eq!(calc.stack[0].to_string(), "99");
        assert_eq!(calc.stack.last().unwrap().to_string(), "3");
    }

    #[test]
    fn program_variadic_empty_and_bad_counts_error_cleanly() {
        // Empty argument list (count 0) must error, not panic.
        for source in ["p: 0 sum", "p: 0 mean", "p: 0 median", "p: 0 product"] {
            let program = parse_program(source).unwrap();
            let mut calc = Calculator::new();
            assert!(execute_program(&program, &mut calc).is_err(), "{source}");
        }
        // Count larger than the stack, negative, and fractional counts.
        for source in ["p: 1 3 sum", "p: 1 2 -1 sum", "p: 1 2 1.5 sum"] {
            let program = parse_program(source).unwrap();
            let mut calc = Calculator::new();
            assert!(execute_program(&program, &mut calc).is_err(), "{source}");
        }
    }

    #[test]
    fn program_convert_builtin() {
        // 1 yd = 1143/1250 m exactly (0.9144).
        let calc = run(r#"p: 1 "yd" "m" convert"#);
        match calc.stack.last().unwrap() {
            Value::Rational(r) => assert_eq!(r.to_string(), "1143/1250"),
            other => panic!("expected Rational, got {other:?}"),
        }
        // 25 C = 5963/20 K exactly.
        assert_eq!(
            run(r#"p: 25 "C" "K" convert"#)
                .stack
                .last()
                .unwrap()
                .to_string(),
            "5963/20"
        );
        // Single-quoted literals push the same Text values.
        assert_eq!(
            run("p: 1 'yd' 'm' convert")
                .stack
                .last()
                .unwrap()
                .to_string(),
            "1143/1250"
        );
        // A bare string literal pushes a Text value.
        assert_eq!(
            run(r#"p: "yd""#).stack.last().unwrap().to_string(),
            "\"yd\""
        );
    }

    #[test]
    fn program_convert_and_string_literal_errors() {
        // Unterminated / mismatched string literals are parse errors.
        assert!(parse_program(r#"p: 1 "yd "m" convert"#).is_err());
        assert!(parse_program(r#"p: "yd"#).is_err());
        assert!(parse_program(r#"p: "yd'"#).is_err());
        // Non-Text unit arguments and stack underflow error cleanly.
        for source in [r#"p: 1 2 "m" convert"#, r#"p: 1 "yd" convert"#] {
            let program = parse_program(source).unwrap();
            let mut calc = Calculator::new();
            assert!(execute_program(&program, &mut calc).is_err(), "{source}");
        }
    }

    #[test]
    fn program_log_token_is_natural_log() {
        let calc = run("lg: 100 log");
        match calc.stack.last().unwrap() {
            Value::Real(r) => assert!((r.to_f64_lossy() - 100f64.ln()).abs() < 1e-12),
            other => panic!("expected Real, got {other:?}"),
        }
    }

    #[test]
    fn program_arithmetic_and_builtins() {
        let calc = run("calc: 3 4 + sin");
        // sin(7 rad) approx -0.657
        match calc.stack.last().unwrap() {
            Value::Real(r) => assert!((r.to_f64_lossy() - 7.0f64.sin()).abs() < 1e-12),
            other => panic!("expected Real, got {other:?}"),
        }
    }
}
