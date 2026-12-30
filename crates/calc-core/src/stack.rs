use crate::error::CalcError;
use crate::eval::{eval, eval_str, Context, Env, Value};
use crate::expr::{BinOp, Expr};
use crate::parser::parse_function_definition;

// Operand names used only in the cloned `Env` handed to `eval` for
// `binary`/`unary`. `Expr` has no `Real`/`Text`/`Bool` literal, so the
// popped values are bound as variables (shadowing any user variable of
// the same name in the clone) and the operation is evaluated as an
// ordinary expression. The caller's `env` is never modified.
const LHS_VAR: &str = "__calc_lhs";
const RHS_VAR: &str = "__calc_rhs";
const ARG_VAR: &str = "__calc_arg";

/// RPN stack machine over the algebraic expression engine.
///
/// `stack` is bottom-first: the top of the stack is its last element.
pub struct Calculator {
    pub stack: Vec<Value>,
    pub env: Env,
    pub ctx: Context,
}

impl Calculator {
    pub fn new() -> Self {
        Calculator {
            stack: Vec::new(),
            env: Env::new(),
            ctx: Context::default(),
        }
    }

    pub fn enter(&mut self, value: Value) {
        self.stack.push(value);
    }

    /// Parse and evaluate `input`, pushing the result. On any error the
    /// stack is left unchanged.
    pub fn enter_expr(&mut self, input: &str) -> Result<Value, CalcError> {
        let value = eval_str(input, &self.env, &self.ctx)?;
        self.stack.push(value.clone());
        Ok(value)
    }

    pub fn pop(&mut self) -> Result<Value, CalcError> {
        self.stack.pop().ok_or(CalcError::StackUnderflow)
    }

    pub fn dup(&mut self) -> Result<(), CalcError> {
        match self.stack.last() {
            Some(top) => {
                self.stack.push(top.clone());
                Ok(())
            }
            None => Err(CalcError::StackUnderflow),
        }
    }

    pub fn swap(&mut self) -> Result<(), CalcError> {
        if self.stack.len() < 2 {
            return Err(CalcError::StackUnderflow);
        }
        let len = self.stack.len();
        self.stack.swap(len - 2, len - 1);
        Ok(())
    }

    pub fn drop(&mut self) -> Result<(), CalcError> {
        self.pop()?;
        Ok(())
    }

    pub fn clear(&mut self) {
        self.stack.clear();
    }

    /// Evaluate `op` on the top two values through `eval` and push the
    /// result. On underflow or an evaluation error nothing is pushed
    /// and the stack is unchanged.
    pub fn binary(&mut self, op: BinOp) -> Result<Value, CalcError> {
        if self.stack.len() < 2 {
            return Err(CalcError::StackUnderflow);
        }
        let len = self.stack.len();
        let rhs = self.stack[len - 1].clone();
        let lhs = self.stack[len - 2].clone();
        let mut eval_env = self.env.clone();
        eval_env.define_variable(LHS_VAR, lhs);
        eval_env.define_variable(RHS_VAR, rhs);
        let expr = Expr::BinOp {
            op,
            lhs: Box::new(Expr::Variable(LHS_VAR.to_string())),
            rhs: Box::new(Expr::Variable(RHS_VAR.to_string())),
        };
        let result = eval(&expr, &eval_env, &self.ctx)?;
        self.stack.pop();
        self.stack.pop();
        self.stack.push(result.clone());
        Ok(result)
    }

    /// Evaluate `name(top)` through `eval` and push the result. On
    /// underflow or an evaluation error nothing is pushed and the stack
    /// is unchanged.
    pub fn unary(&mut self, name: &str) -> Result<Value, CalcError> {
        let Some(arg) = self.stack.last().cloned() else {
            return Err(CalcError::StackUnderflow);
        };
        let mut eval_env = self.env.clone();
        eval_env.define_variable(ARG_VAR, arg);
        let expr = Expr::Call {
            name: name.to_string(),
            args: vec![Expr::Variable(ARG_VAR.to_string())],
        };
        let result = eval(&expr, &eval_env, &self.ctx)?;
        self.stack.pop();
        self.stack.push(result.clone());
        Ok(result)
    }

    /// Parse `input` as `name(param, ...) = expr` and store it as a
    /// user-defined function. On a parse error nothing is stored.
    pub fn define_function_from_str(&mut self, input: &str) -> Result<(), CalcError> {
        let func = parse_function_definition(input)?;
        if crate::eval::is_builtin_name(&func.name) {
            return Err(CalcError::DomainError(format!(
                "cannot redefine built-in function {}",
                func.name
            )));
        }
        self.env.define_function(func);
        Ok(())
    }

    /// Parse `input` as `name: <RPN tokens>` and store it as a program.
    /// On a parse error nothing is stored.
    pub fn define_program_from_str(&mut self, input: &str) -> Result<(), CalcError> {
        let program = crate::programs::parse_program(input)?;
        self.env.define_program_with_source(program, input);
        Ok(())
    }

    /// Run a stored program on this calculator's stack.
    pub fn run_program(&mut self, name: &str) -> Result<(), CalcError> {
        let program = self
            .env
            .lookup_program(name)
            .cloned()
            .ok_or_else(|| CalcError::UndefinedFunction(format!("program {name}")))?;
        crate::programs::execute_program(&program, self)
    }

    /// Pop the top of the stack and store it as variable `name`. On
    /// underflow nothing is defined.
    pub fn store(&mut self, name: &str) -> Result<(), CalcError> {
        if name.trim().is_empty() {
            return Err(CalcError::DomainError("variable name is empty".to_string()));
        }
        // HP-48 STO stores a copy and leaves the stack unchanged.
        let value = self
            .stack
            .last()
            .cloned()
            .ok_or(CalcError::StackUnderflow)?;
        self.env.define_variable(name, value);
        Ok(())
    }

    /// A clone of the stack, bottom-first.
    pub fn stack_snapshot(&self) -> Vec<Value> {
        self.stack.clone()
    }
}

impl Default for Calculator {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CalcError;
    use crate::eval::{eval_str, Context, Env, Value};
    use crate::expr::BinOp;
    use crate::number::Rational;

    fn rational(n: i64) -> Value {
        Value::Rational(Rational::from_i64(n, 1).unwrap())
    }

    fn display(value: &Value) -> String {
        value.to_string()
    }

    fn top(calc: &Calculator) -> String {
        display(calc.stack.last().expect("stack should not be empty"))
    }

    #[test]
    fn rpn_addition() {
        let mut calc = Calculator::new();
        calc.enter(rational(3));
        calc.enter(rational(4));
        let result = calc.binary(BinOp::Add).unwrap();
        assert_eq!(display(&result), "7");
        assert_eq!(top(&calc), "7");
        assert_eq!(calc.stack.len(), 1);
    }

    #[test]
    fn rpn_sequence_matches_algebraic() {
        let mut calc = Calculator::new();
        calc.enter(rational(3));
        calc.enter(rational(4));
        let result = calc.binary(BinOp::Add).unwrap();
        let algebraic = eval_str("3 + 4", &Env::new(), &Context::default()).unwrap();
        assert_eq!(display(&result), display(&algebraic));
        assert_eq!(display(&result), "7");
    }

    #[test]
    fn dup_swap_drop() {
        let mut calc = Calculator::new();
        calc.enter(rational(1));
        calc.enter(rational(2));
        calc.swap().unwrap();
        assert_eq!(top(&calc), "1");
        assert_eq!(calc.stack_snapshot().len(), 2);
        assert_eq!(display(&calc.stack_snapshot()[0]), "2");
        calc.dup().unwrap();
        assert_eq!(calc.stack.len(), 3);
        assert_eq!(top(&calc), "1");
        calc.drop().unwrap();
        assert_eq!(calc.stack.len(), 2);
        assert_eq!(top(&calc), "1");
    }

    #[test]
    fn underflow_errors() {
        let mut calc = Calculator::new();
        assert!(matches!(calc.pop(), Err(CalcError::StackUnderflow)));
        assert!(matches!(calc.dup(), Err(CalcError::StackUnderflow)));
        assert!(matches!(calc.swap(), Err(CalcError::StackUnderflow)));
        assert!(matches!(calc.drop(), Err(CalcError::StackUnderflow)));
        assert!(matches!(calc.unary("sqrt"), Err(CalcError::StackUnderflow)));
        calc.enter(rational(1));
        assert!(matches!(
            calc.binary(BinOp::Add),
            Err(CalcError::StackUnderflow)
        ));
        assert!(matches!(calc.swap(), Err(CalcError::StackUnderflow)));
        // Failed operations leave the stack unchanged.
        assert_eq!(calc.stack.len(), 1);
        assert_eq!(top(&calc), "1");
    }

    #[test]
    fn enter_expr_pushes_result() {
        let mut calc = Calculator::new();
        let result = calc.enter_expr("2 + 3 * 4").unwrap();
        assert_eq!(display(&result), "14");
        assert_eq!(top(&calc), "14");
        assert_eq!(calc.stack.len(), 1);
    }

    #[test]
    fn failed_enter_expr_leaves_stack_unchanged() {
        let mut calc = Calculator::new();
        assert!(calc.enter_expr("1 +").is_err());
        assert!(calc.stack.is_empty());

        calc.enter(rational(5));
        assert!(calc.enter_expr("1 +").is_err());
        assert_eq!(calc.stack.len(), 1);
        assert_eq!(top(&calc), "5");
    }

    #[test]
    fn binary_operand_order() {
        let mut calc = Calculator::new();
        calc.enter(rational(12));
        calc.enter(rational(4));
        assert_eq!(display(&calc.binary(BinOp::Div).unwrap()), "3");

        let mut calc = Calculator::new();
        calc.enter(rational(3));
        calc.enter(rational(4));
        assert_eq!(display(&calc.binary(BinOp::Sub).unwrap()), "-1");
    }

    #[test]
    fn binary_failure_pushes_nothing() {
        let mut calc = Calculator::new();
        calc.enter(rational(1));
        calc.enter(rational(0));
        assert!(matches!(
            calc.binary(BinOp::Div),
            Err(CalcError::DivisionByZero)
        ));
        assert_eq!(calc.stack.len(), 2);
    }

    #[test]
    fn unary_applies_builtin_to_top() {
        let mut calc = Calculator::new();
        calc.enter(rational(9));
        match calc.unary("sqrt").unwrap() {
            Value::Real(real) => {
                assert!(real.approx_eq(
                    &crate::number::Real::from_integer(3, crate::number::Precision::DEFAULT),
                    30
                ));
            }
            other => panic!("expected Real, got {other:?}"),
        }
        assert_eq!(calc.stack.len(), 1);
    }

    #[test]
    fn unary_failure_pushes_nothing() {
        let mut calc = Calculator::new();
        calc.enter(rational(-1));
        assert!(matches!(calc.unary("sqrt"), Err(CalcError::DomainError(_))));
        assert_eq!(calc.stack.len(), 1);
        assert_eq!(top(&calc), "-1");

        let mut calc = Calculator::new();
        calc.enter(rational(1));
        assert!(matches!(
            calc.unary("nosuch"),
            Err(CalcError::UndefinedFunction(_))
        ));
        assert_eq!(calc.stack.len(), 1);
    }

    #[test]
    fn binary_with_real_operands() {
        let mut calc = Calculator::new();
        calc.enter_expr("pi").unwrap();
        calc.enter(rational(2));
        match calc.binary(BinOp::Mul).unwrap() {
            Value::Real(real) => {
                let two_pi = crate::number::Real::from_integer(2, crate::number::Precision::DEFAULT)
                    .mul(
                        &crate::number::Rational::from_decimal_str(
                            "3.1415926535897932384626433832795028841971693993751058209749445923078164062862089986280348253421170679",
                        )
                        .unwrap()
                        .to_real(crate::number::Precision::DEFAULT),
                        crate::number::Precision::DEFAULT,
                    )
                    .unwrap();
                assert!(real.approx_eq(&two_pi, 30));
            }
            other => panic!("expected Real, got {other:?}"),
        }
    }

    #[test]
    fn define_and_call_function() {
        let mut calc = Calculator::new();
        calc.define_function_from_str("f(x) = x ^ 2").unwrap();
        let result = calc.enter_expr("f(3)").unwrap();
        assert_eq!(display(&result), "9");
        assert_eq!(top(&calc), "9");
        assert_eq!(calc.stack.len(), 1);
    }

    #[test]
    fn store_variable() {
        let mut calc = Calculator::new();
        calc.enter_expr("2.5").unwrap();
        calc.store("x").unwrap();
        // HP-48 STO stores a copy and leaves the stack unchanged.
        assert_eq!(calc.stack.len(), 1);
        let result = calc.enter_expr("x * 2").unwrap();
        assert_eq!(display(&result), "5");
        assert_eq!(top(&calc), "5");
    }

    #[test]
    fn define_bad_function_errors() {
        let mut calc = Calculator::new();
        assert!(matches!(
            calc.define_function_from_str("f(x) = "),
            Err(CalcError::Parse { .. })
        ));
        // No function was stored, so calling it is an undefined-function
        // error and the stack is unchanged.
        assert!(matches!(
            calc.enter_expr("f(3)"),
            Err(CalcError::UndefinedFunction(ref name)) if name == "f"
        ));
        assert!(calc.stack.is_empty());
    }

    #[test]
    fn store_on_empty_stack_errors() {
        let mut calc = Calculator::new();
        assert!(matches!(calc.store("x"), Err(CalcError::StackUnderflow)));
        assert!(calc.stack.is_empty());
        // The failed store did not define a variable.
        assert!(matches!(
            calc.enter_expr("x"),
            Err(CalcError::UndefinedVariable(ref name)) if name == "x"
        ));
    }

    #[test]
    fn pop_and_clear_and_snapshot() {
        let mut calc = Calculator::new();
        calc.enter(rational(1));
        calc.enter(rational(2));
        // Snapshot is bottom-first and independent of the stack.
        let snapshot = calc.stack_snapshot();
        assert_eq!(snapshot.len(), 2);
        assert_eq!(display(&snapshot[0]), "1");
        assert_eq!(display(&snapshot[1]), "2");
        assert_eq!(display(&calc.pop().unwrap()), "2");
        calc.clear();
        assert!(calc.stack.is_empty());
    }
}
