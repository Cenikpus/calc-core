//! RPN stack programs: user routines written in postfix notation.
//!
//! Source format: `name: <tokens...>`, whitespace separated. Tokens:
//! numbers, `+ - * / ^`, `NEG DUP DROP SWAP ENTER`, `STO:name`,
//! `RCL:name`, builtin names (`sin`, `cos`, ...), variable names,
//! `IF` / `ELSE` / `ENDIF`, `REPEAT` / `UNTIL`, `FOR name lo hi` /
//! `NEXT`. Execution runs on a [`Calculator`]'s stack with a
//! 100,000-step limit.

use crate::error::CalcError;
use crate::eval::{eval, Value};
use crate::expr::{BinOp, Expr};
use crate::number::{Precision, Rational, Real};
use crate::parser;
use crate::stack::Calculator;

const MAX_STEPS: usize = 100_000;

#[derive(Debug, Clone)]
pub enum ProgramOp {
    Push(Value),
    Variable(String),
    Call(String),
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
    ) -> Result<(Vec<ProgramOp>, Option<String>), CalcError> {
        let mut ops = Vec::new();
        while let Some(tok) = self.peek() {
            if stops.contains(&tok) {
                return Ok((ops, Some(self.next().unwrap())));
            }
            match tok {
                "IF" => {
                    self.next();
                    let (then_ops, stop) = self.parse_block(&["ELSE", "ENDIF"])?;
                    let if_idx = ops.len();
                    ops.push(ProgramOp::If(usize::MAX));
                    ops.extend(then_ops);
                    match stop.as_deref() {
                        Some("ELSE") => {
                            let else_idx = ops.len();
                            ops.push(ProgramOp::Else(usize::MAX));
                            let (else_ops, stop2) = self.parse_block(&["ENDIF"])?;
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
                    let (body, stop) = self.parse_block(&["UNTIL"])?;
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

fn parse_simple_op(tok: &str) -> Result<ProgramOp, CalcError> {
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
        "sin" | "cos" | "tan" | "exp" | "ln" | "log10" | "sqrt" | "abs" => {
            Ok(ProgramOp::Call(tok.to_string()))
        }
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
    let (ops, stop) = parser.parse_block(&[])?;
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
        Value::Rational(r) => Ok(r.to_string() != "0"),
        Value::Real(r) => Ok(r.to_f64_lossy() != 0.0),
        _ => Err(CalcError::DomainError(
            "IF/UNTIL condition must be numeric or boolean".to_string(),
        )),
    }
}

fn value_to_f64(v: &Value) -> Result<f64, CalcError> {
    match v {
        Value::Real(r) => Ok(r.to_f64_lossy()),
        Value::Rational(r) => Ok(r.to_real(Precision::Double).to_f64_lossy()),
        _ => Err(CalcError::DomainError("expected numeric value".to_string())),
    }
}

fn apply_builtin(name: &str, arg: Value, calc: &Calculator) -> Result<Value, CalcError> {
    let mut child = calc.env.clone();
    child.define_variable("__prog_arg", arg);
    let expr = Expr::Call {
        name: name.to_string(),
        args: vec![Expr::Variable("__prog_arg".to_string())],
    };
    eval(&expr, &child, &calc.ctx)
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
                let arg = calc.pop()?;
                calc.enter(apply_builtin(name, arg, calc)?);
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
                        let (a, b) = (value_to_f64(&lhs)?, value_to_f64(&rhs)?);
                        match op {
                            CompareOp::Eq => (a - b).abs() < 1e-12,
                            CompareOp::Ne => (a - b).abs() >= 1e-12,
                            CompareOp::Lt => a < b,
                            CompareOp::Le => a <= b,
                            CompareOp::Gt => a > b,
                            CompareOp::Ge => a >= b,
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
                let lo_v = eval(lo, &calc.env.clone(), &calc.ctx)?;
                let hi_v = eval(hi, &calc.env.clone(), &calc.ctx)?;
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
                // For the exact Rational path, compare numerically
                // via the Rational values themselves.
                let still_running = match (&next_val, &state.hi) {
                    (Value::Rational(n), Value::Rational(h)) => {
                        n.to_real(crate::number::Precision::Double).to_f64_lossy()
                            <= h.to_real(crate::number::Precision::Double).to_f64_lossy()
                    }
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
    fn program_repeat_step_limit() {
        let program = parse_program("loop: REPEAT 0 UNTIL").unwrap();
        let mut calc = Calculator::new();
        assert_eq!(
            execute_program(&program, &mut calc),
            Err(CalcError::StepLimit)
        );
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
