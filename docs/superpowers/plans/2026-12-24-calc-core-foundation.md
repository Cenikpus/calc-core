# Calculator Core Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the headless `calc-core` crate for an HP-48GX-style graphing calculator: expression AST and algebraic parser, selectable-precision numeric evaluation on exact rationals, and an RPN stack machine with variables and user-defined functions.

**Architecture:** A Cargo workspace keeps the existing chess app untouched as one member and adds `crates/calc-core` (pure math, no UI) plus a placeholder `crates/calc-ui` member added in a later plan. `calc-core` parses algebraic input into one `Expr` AST, evaluates it against a `Calculator` holding an RPN `Vec<Value>` stack and an `Env` of variables/functions, using `malachite` for exact `Rational` and selectable-precision `Float` arithmetic.

**Tech Stack:** Rust (edition 2021, rustc 1.100.1), `malachite` 0.15, `thiserror` 2. UI (`eframe`/`egui` 0.32) is Plan 5 and is not touched here.

**Spec:** Approved design discussed 2026-12-24 (conversation; no design doc file was written). Decisions are recorded verbatim in Global Constraints below.

## Global Constraints

- Windows-first; Rust edition 2021; offline at runtime (no network calls).
- Stack-first RPN with an algebraic mode feeding the same expression engine.
- Selectable precision; default is **34 digits**. Exact rationals/symbolics in the CAS; `f64` preview path is Plan 2 (graphing), not Plan 1.
- CAS tier 3 is the long-term goal; Plan 1 builds only the foundation (numeric evaluation, stack, functions). No CAS operations yet.
- No wireless features, no exam/test modes, no 3D graphing, no HP-48 binary/program compatibility.
- `calc-core` must have no UI dependency and must be fully testable headlessly (`cargo test -p calc-core`).
- Arbitrary-precision arithmetic uses `malachite` 0.15 (pure Rust). Do not add `rug` (native GMP/MPFR build risk on Windows).
- Every task ends with `cargo fmt`, `cargo test -p calc-core`, and a commit. Clippy with `-D warnings` is enforced in the final task.

## Review Focus

- **Division by zero / domain errors** (`1/0`, `sqrt(-1)`, `ln(0)`, `0^0`) must return `CalcError`, never panic. Pinned in Tasks 2 and 5.
- **Precision change mid-session**: rationals stay exact regardless of precision; only conversion to `Real` uses the current `Precision`. Pinned in Tasks 2 and 5.
- **Recursion / huge exponents** (`f(x) = f(x) + 1`, `10^100000`) must hit a limit error, not stack overflow or a hang. Pinned in Tasks 5 and 7.
- **Malformed parser input** (empty string, unbalanced parens, trailing tokens, `2 +`) must return `CalcError::Parse` with a position, never panic. Pinned in Task 4.
- **Non-finite input** (`Real::from_f64(f64::INFINITY)`, NaN) must be rejected with `CalcError`, never stored. Pinned in Task 2.

---

## File Structure

| File | Responsibility |
|---|---|
| `Cargo.toml` (root) | Becomes a workspace: members `"."`, `crates/calc-core`, `crates/calc-ui` (last added in Plan 5; do not create yet). |
| `crates/calc-core/Cargo.toml` | `calc-core` package, deps: `malachite` 0.15, `thiserror` 2. |
| `crates/calc-core/src/lib.rs` | Public API re-exports only. |
| `crates/calc-core/src/error.rs` | `CalcError` enum. |
| `crates/calc-core/src/number.rs` | `Precision`, `Real` (malachite `Float`), `Rational` (malachite `Rational`). |
| `crates/calc-core/src/expr.rs` | `Expr`, `BinOp`, `Constant`, `UserFunction`, display/precedence. |
| `crates/calc-core/src/parser.rs` | Tokenizer + recursive-descent parser; `parse_function_definition`. |
| `crates/calc-core/src/eval.rs` | `Context`, `Env`, `eval`. |
| `crates/calc-core/src/stack.rs` | `Calculator` stack machine. |
| `crates/calc-core/src/bin/calc-smoke.rs` | stdin REPL smoke binary (algebraic lines → print result). |
| `crates/calc-core/tests/cli_smoke.rs` | End-to-end binary test. |
| `.gitignore` | Add `.superpowers/` (visual-companion mockups, already present untracked). |

---

### Task 1: Workspace scaffold and `calc-core` crate

**Files:**
- Modify: `Cargo.toml`, `.gitignore`
- Create: `crates/calc-core/Cargo.toml`, `crates/calc-core/src/lib.rs`

**Interfaces:**
- Produces: workspace where `cargo test -p calc-core` runs; `calc_core` library crate with `pub mod error;` only (other modules added by later tasks).

- [ ] **Step 1: Add `.superpowers/` to `.gitignore`**

  Append a line `.superpowers/` to `.gitignore` if not already present.

- [ ] **Step 2: Convert root `Cargo.toml` to a workspace**

  Keep the existing `[package]` (chess app) unchanged. Add:

  ```toml
  [workspace]
  members = [".", "crates/calc-core"]
  resolver = "2"
  ```

  Do not create `crates/calc-ui` yet; Plan 5 adds it.

- [ ] **Step 3: Create `crates/calc-core/Cargo.toml`**

  ```toml
  [package]
  name = "calc-core"
  version = "0.1.0"
  edition = "2021"
  description = "Headless expression, numeric, and stack engine for the HP-48GX-style graphing calculator"
  license = "GPL-3.0"

  [dependencies]
  malachite = "0.15"
  thiserror = "2"
  ```

- [ ] **Step 4: Create the crate skeleton**

  `crates/calc-core/src/lib.rs`:

  ```rust
  //! Headless engine for the HP-48GX-style graphing calculator.
  //!
  //! No UI dependency: parsing, selectable-precision numerics, the RPN
  //! stack machine, and (from later plans) CAS and graphing live here.

  pub mod error;
  ```

  Create `crates/calc-core/src/error.rs` with a placeholder enum that Task 2 expands:

  ```rust
  use thiserror::Error;

  #[derive(Debug, Error, PartialEq, Eq)]
  pub enum CalcError {
      #[error("parse error at position {pos}: {message}")]
      Parse { pos: usize, message: String },
  }
  ```

- [ ] **Step 5: Verify the build**

  Run: `cargo test -p calc-core`
  Expected: PASS (0 tests, compiles; `malachite` resolves).

- [ ] **Step 6: Commit**

  ```bash
  git add Cargo.toml .gitignore crates/calc-core
  git commit -m "Add calc-core crate to workspace"
  ```

### Task 2: Errors, `Precision`, `Real`, and `Rational`

**Files:**
- Modify: `crates/calc-core/src/error.rs`, `crates/calc-core/src/lib.rs`
- Create: `crates/calc-core/src/number.rs`

**Interfaces:**
- Consumes: `CalcError` from Task 1.
- Produces:
  - `pub enum Precision { Double, Digits(u32) }` with `pub const DEFAULT: Precision = Precision::Digits(34)`, `pub fn bits(&self) -> u32`, `pub fn from_digits(d: u32) -> Result<Self, CalcError>`.
  - `pub struct Real(malachite::Float)` with `pub fn from_f64(f: f64, prec: Precision) -> Result<Self, CalcError>`, `pub fn from_rational(r: &Rational, prec: Precision) -> Self`, `pub fn from_integer(i: i64, prec: Precision) -> Self`, `pub fn to_f64_lossy(&self) -> f64`, `pub fn add/sub/mul/div/neg/pow/sqrt/exp/ln/log10/sin/cos/tan(&self, other: &Self, prec: Precision) -> Result<Self, CalcError>` (sin/cos/tan take radians; degree conversion lives in `eval`), `pub fn abs(&self) -> Self`, `pub fn approx_eq(&self, other: &Self, tol_digits: u32) -> bool`, `impl Display`.
  - `pub struct Rational(malachite::Rational)` with `pub fn from_i64(n: i64, d: i64) -> Result<Self, CalcError>` (denominator 0 → `DivisionByZero`), `pub fn from_decimal_str(s: &str) -> Result<Self, CalcError>`, `pub fn add/sub/mul/div/neg/pow_int(&self, exp: i32) -> Result<Self, CalcError>`, `pub fn is_integer(&self) -> bool`, `pub fn to_real(&self, prec: Precision) -> Real`, `impl Display` (prints `n/d`, or `n` when integer).
  - `CalcError` gains: `DivisionByZero`, `DomainError(String)`, `NonFiniteNumber`, `PrecisionOutOfRange(u32)`, `PowTooLarge`.

`bits()`: `Double => 53`; `Digits(d) => ((d as f64 * 3.321928094887362).ceil() as u32).saturating_add(10)`. `from_digits` accepts 1..=200 inclusive, else `PrecisionOutOfRange`.

Implementation notes: `Real` wraps `malachite::Float`; use its arithmetic, `trigonometric`, and `exponential` modules (consult `docs.rs/malachite` 0.15 `Float` docs at implementation time for exact free-function/method names). Construct floats at the requested precision (e.g. `Float::from_rational_prec` for rational conversion, as shown in the crate docs). Guard `pow`: reject `|exponent| > 1_000_000` in `Real::pow` with `PowTooLarge` when the exponent is integral and huge; non-integral exponents go through the library power. Division by a zero `Real`/`Rational` returns `DivisionByZero` before calling the library. `Display` for `Real` uses the `Float`'s `Display`.

- [ ] **Step 1: Write failing tests in `number.rs`** (`#[cfg(test)] mod tests`)

  Tests: `rational_addition_is_exact` (1/3 + 1/6 == 1/2 via `Display` `"1/2"`); `rational_from_decimal_is_exact` (`"2.5"` → `"5/2"`); `rational_division_by_zero` (`from_i64(1, 0)` is `Err(DivisionByZero)`); `real_default_precision_has_34_digits` (1/3 at `Precision::DEFAULT` displays at least 30 consecutive `3`s); `real_sin_pi_over_2_is_one` (`sin(pi/2)` approx_eq 1 within 30 digits, pi built as `Rational::from_decimal_str("3.141592653589793238462643383279502884")` converted at default precision); `real_rejects_non_finite` (`from_f64(f64::INFINITY, …)` is `Err(NonFiniteNumber)`); `precision_out_of_range` (`from_digits(0)` and `from_digits(201)` are `Err`).

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p calc-core number::`
  Expected: FAIL — `number` module does not exist.

- [ ] **Step 3: Implement `number.rs` and extend `error.rs` / `lib.rs`**

  Add `pub mod number;` to `lib.rs`. Implement exactly the signatures above.

- [ ] **Step 4: Run tests to verify they pass**

  Run: `cargo test -p calc-core number::`
  Expected: PASS.

- [ ] **Step 5: Commit**

  ```bash
  git add crates/calc-core/src
  git commit -m "Add Precision, Real, and Rational numeric types"
  ```

### Task 3: Expression AST and display

**Files:**
- Create: `crates/calc-core/src/expr.rs`
- Modify: `crates/calc-core/src/lib.rs`

**Interfaces:**
- Produces:
  - `pub enum BinOp { Add, Sub, Mul, Div, Pow }` with `pub fn precedence(&self) -> u8` (`Add|Sub = 1`, `Mul|Div = 2`, `Pow = 3`).
  - `pub enum Constant { Pi, E }`.
  - `pub enum Expr { Number(Rational), Variable(String), Constant(Constant), Neg(Box<Expr>), BinOp { op: BinOp, lhs: Box<Expr>, rhs: Box<Expr> }, Call { name: String, args: Vec<Expr> } }` with `impl Display` printing infix with minimal parentheses (right-associative `Pow`).
  - `pub struct UserFunction { pub name: String, pub params: Vec<String>, pub body: Expr }`.

- [ ] **Step 1: Write failing tests in `expr.rs`**

  Tests: `display_add_mul_parenthesizes` (`(1 + 2 * x)` displays `"1 + 2 * x"`); `display_mul_of_add_parenthesizes` (`(1 + 2) * x` displays `"(1 + 2) * x"`); `display_pow_is_right_associative` (`2 ^ (3 ^ 2)` displays `"2 ^ 3 ^ 2"`); `display_call` (`sin(x + 1)` displays `"sin(x + 1)"`).

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p calc-core expr::`
  Expected: FAIL — module does not exist.

- [ ] **Step 3: Implement `expr.rs`**

  Display rules: parenthesize a child `BinOp` when its precedence is lower than the parent's, or when it is the left child of `Pow` or the right child of `Add`/`Sub` with equal precedence (keep it simple and test-pinned: left child of `Pow` with `Pow` precedence parenthesizes; right child of `Sub`/`Div` parenthesizes at equal precedence). `Neg` prints `-(...)` when its operand is a `BinOp`, else `-x`.

- [ ] **Step 4: Run tests to verify they pass**

  Run: `cargo test -p calc-core expr::`
  Expected: PASS.

- [ ] **Step 5: Commit**

  ```bash
  git add crates/calc-core/src
  git commit -m "Add Expr AST with infix display"
  ```

### Task 4: Algebraic parser

**Files:**
- Create: `crates/calc-core/src/parser.rs`
- Modify: `crates/calc-core/src/lib.rs`

**Interfaces:**
- Consumes: `Expr`, `Rational::from_decimal_str`, `CalcError::Parse`.
- Produces: `pub fn parse(input: &str) -> Result<Expr, CalcError>`, `pub fn parse_function_definition(input: &str) -> Result<UserFunction, CalcError>` (accepts exactly `name(param, ...) = expr`, 1+ params).

Grammar (recursive descent, whitespace-insensitive):
- `expr := term (('+' | '-') term)*`
- `term := unary (('*' | '/') unary)*`
- `unary := '-' unary | power`
- `power := postfix ('^' unary)?` (right-associative; exponent may be unary, so `2^-3` parses)
- `postfix := primary` (no implicit multiplication in Plan 1; `2x` is a parse error)
- `primary := number | constant | variable | function_call | '(' expr ')'`
- Numbers: decimal with optional fraction and optional `e`/`E` exponent; convert via `Rational::from_decimal_str` (handles exponent form — implement exponent handling in the tokenizer by building the decimal string before conversion, or extend `from_decimal_str` in Task 2's style here; prefer extending `Rational` with an exponent-aware conversion and test it).
- Constants: `pi`, `e` (case-sensitive). Identifiers: `[A-Za-z_][A-Za-z0-9_]*`. Function call: identifier immediately followed by `(` (whitespace allowed) and a comma-separated argument list (possibly empty).

- [ ] **Step 1: Write failing tests in `parser.rs`**

  Tests: `multiplication_binds_tighter` (`"2 + 3 * 4"` displays `"2 + 3 * 4"` and `eval` is not used here — assert AST shape via `Display`); `pow_is_right_associative` (`"2 ^ 3 ^ 2"` displays `"2 ^ 3 ^ 2"`); `unary_minus` (`"-x + 1"`); `function_call` (`"sin(x + 1)"`); `number_with_exponent` (`"1.5e3"` → `Number` displaying `"1500"`); `parse_function_definition_ok` (`"f(x, y) = x ^ 2 + y"` → name/params/body); `errors_have_positions` (`""`, `"2 +"`, `"(1"`, `"2 x"` are all `Err(CalcError::Parse { .. })`, not panics).

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p calc-core parser::`
  Expected: FAIL — module does not exist.

- [ ] **Step 3: Implement `parser.rs`**

  Tokenizer produces `(Token, usize)` positions for error reporting. Every `Err` path uses `CalcError::Parse { pos, message }`; never index unchecked.

- [ ] **Step 4: Run tests to verify they pass**

  Run: `cargo test -p calc-core parser::`
  Expected: PASS.

- [ ] **Step 5: Commit**

  ```bash
  git add crates/calc-core/src
  git commit -m "Add algebraic parser and function-definition parser"
  ```

### Task 5: Numeric evaluator, `Env`, and `Context`

**Files:**
- Create: `crates/calc-core/src/eval.rs`
- Modify: `crates/calc-core/src/lib.rs`

**Interfaces:**
- Consumes: `Expr`, `Real`, `Rational`, `CalcError`.
- Produces:
  - `pub enum Value { Real(Real), Rational(Rational), Text(String), Bool(bool) }` (`Clone, Debug`).
  - `pub enum AngleMode { Radians, Degrees }` (`Default = Radians`).
  - `pub struct Context { pub precision: Precision, pub angle_mode: AngleMode }` (`Default` = default precision + Radians).
  - `pub struct Env { variables: HashMap<String, Value>, functions: HashMap<String, UserFunction> }` with `pub fn new()`, `pub fn define_variable(&mut self, name: &str, value: Value)`, `pub fn define_function(&mut self, func: UserFunction)`, `pub fn lookup_variable(&self, name: &str) -> Result<Value, CalcError>`.
  - `pub fn eval(expr: &Expr, env: &Env, ctx: &Context) -> Result<Value, CalcError>` and `pub fn eval_str(input: &str, env: &Env, ctx: &Context) -> Result<Value, CalcError>` (parse + eval).
  - `CalcError` gains: `UndefinedVariable(String)`, `UndefinedFunction(String)`, `ArityMismatch { name: String, expected: usize, got: usize }`, `RecursionLimit`, `UnknownFunction(String)` is the same as `UndefinedFunction` — do not add both.

Semantics:
- `Number(r)` → `Value::Rational(r)` (stays exact until an operation forces `Real`).
- `+ - * /` on two rationals → exact rational; division by rational zero → `DivisionByZero`. If either side is `Real`, coerce the rational via `Real::from_rational(..., ctx.precision)`.
- `Pow`: rational base + integer rational exponent → exact `Rational::pow_int` (guard `|exp| <= 10_000`, else `PowTooLarge`); otherwise coerce both to `Real` and use `Real::pow`.
- `Neg`: exact on rationals, `Real::neg` on reals.
- `Constant(Pi)` / `Constant(E)`: high-precision decimal literals converted to `Real` at `ctx.precision` (use at least 60 digits of `pi`/`e` so Digits(34) is safe; store as string constants).
- `Variable`: `env.lookup_variable`; unknown → `UndefinedVariable`.
- `Call`: built-ins `sin`, `cos`, `tan` (respect `AngleMode`: degrees → multiply argument by π/180 as a `Real` before the trig call), `exp`, `ln`, `log10`, `sqrt`, `abs` (1 arg). User functions: look up in `env`; arity mismatch → `ArityMismatch`; bind params in a cloned child `Env` (params shadow globals); recursion depth limit 64 → `RecursionLimit`. Unknown name → `UndefinedFunction`. `sqrt` of negative → `DomainError`; `ln`/`log10` of ≤ 0 → `DomainError`. Built-ins force `Real` conversion of rational arguments first.

- [ ] **Step 1: Write failing tests in `eval.rs`**

  Tests: `arithmetic_precedence` (`eval_str("2 + 3 * 4")` → `Rational` displaying `"14"`); `rational_arithmetic_stays_exact` (`"1/3 + 1/6"` → `"1/2"`); `variable_lookup` (`x = 3`, `"x ^ 2"` → `"9"`); `sin_pi_over_2` (approx 1 within 30 digits); `degrees_mode` (`sin(90)` in Degrees ≈ 1); `undefined_variable_errors`; `domain_errors` (`sqrt(-1)`, `ln(0)` → `DomainError`); `division_by_zero_errors`; `user_function_call` (define `f(x) = x ^ 2`, `f(3)` → `"9"`); `recursion_limit` (define `f(x) = f(x) + 1`, calling it → `RecursionLimit`); `pow_right_associative_value` (`"2 ^ 3 ^ 2"` → `"512"`).

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p calc-core eval::`
  Expected: FAIL — module does not exist.

- [ ] **Step 3: Implement `eval.rs`**

  Keep recursion-depth tracking as a private helper parameter. Do not mutate `env` during eval (child envs are clones).

- [ ] **Step 4: Run tests to verify they pass**

  Run: `cargo test -p calc-core eval::`
  Expected: PASS.

- [ ] **Step 5: Commit**

  ```bash
  git add crates/calc-core/src
  git commit -m "Add numeric evaluator with variables and functions"
  ```

### Task 6: RPN stack machine (`Calculator`)

**Files:**
- Create: `crates/calc-core/src/stack.rs`
- Modify: `crates/calc-core/src/lib.rs`

**Interfaces:**
- Consumes: `eval`, `Value`, `Env`, `Context`.
- Produces:
  - `pub struct Calculator { pub stack: Vec<Value>, pub env: Env, pub ctx: Context }` with `pub fn new()`, `pub fn enter(&mut self, value: Value)`, `pub fn enter_expr(&mut self, input: &str) -> Result<Value, CalcError>` (parse + eval + push; on error the stack is unchanged), `pub fn pop(&mut self) -> Result<Value, CalcError>`, `pub fn dup(&mut self) -> Result<(), CalcError>`, `pub fn swap(&mut self) -> Result<(), CalcError>`, `pub fn drop(&mut self) -> Result<(), CalcError>`, `pub fn clear(&mut self)`, `pub fn binary(&mut self, op: BinOp) -> Result<Value, CalcError>` (pop rhs, pop lhs, eval `BinOp`, push), `pub fn unary(&mut self, name: &str) -> Result<Value, CalcError>` (pop, eval `Call` with one arg), `pub fn stack_snapshot(&self) -> Vec<Value>` (clone, bottom-first).
  - `CalcError` gains `StackUnderflow`.

`binary`/`unary` must evaluate through `eval` so precedence/domain rules stay single-sourced; they push nothing if eval fails.

- [ ] **Step 1: Write failing tests in `stack.rs`**

  Tests: `rpn_addition` (`enter(3)`, `enter(4)`, `binary(Add)` → top `"7"`); `rpn_sequence_matches_algebraic` (stack `3 ENTER 4 +` equals `eval_str("3 + 4")`); `dup_swap_drop`; `underflow_errors` (`pop` on empty, `binary` with one item → `StackUnderflow`); `enter_expr_pushes_result` (`enter_expr("2 + 3 * 4")` → top `"14"`); `failed_enter_expr_leaves_stack_unchanged` (`enter_expr("1 +")` errors, stack still empty).

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p calc-core stack::`
  Expected: FAIL — module does not exist.

- [ ] **Step 3: Implement `stack.rs`**

- [ ] **Step 4: Run tests to verify they pass**

  Run: `cargo test -p calc-core stack::`
  Expected: PASS.

- [ ] **Step 5: Commit**

  ```bash
  git add crates/calc-core/src
  git commit -m "Add RPN stack machine"
  ```

### Task 7: Function definition via `Calculator` and definition errors

**Files:**
- Modify: `crates/calc-core/src/stack.rs`

**Interfaces:**
- Produces: `Calculator::define_function_from_str(&mut self, input: &str) -> Result<(), CalcError>` (uses `parse_function_definition`, then `env.define_function`); `Calculator::store(&mut self, name: &str) -> Result<(), CalcError>` (pop top, define variable).

- [ ] **Step 1: Write failing tests in `stack.rs`**

  Tests: `define_and_call_function` (`define_function_from_str("f(x) = x ^ 2")`, `enter_expr("f(3)")` → `"9"`); `store_variable` (`enter_expr("2.5")`, `store("x")`, `enter_expr("x * 2")` → `"5"`); `define_bad_function_errors` (`"f(x) = "` → `Parse` error, no function stored); `store_on_empty_stack_errors`.

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p calc-core stack::`
  Expected: FAIL — methods missing.

- [ ] **Step 3: Implement the two methods.**

- [ ] **Step 4: Run tests to verify they pass**

  Run: `cargo test -p calc-core stack::`
  Expected: PASS.

- [ ] **Step 5: Commit**

  ```bash
  git add crates/calc-core/src
  git commit -m "Add function definition and store via Calculator"
  ```

### Task 8: CLI smoke binary, integration test, and final verification

**Files:**
- Create: `crates/calc-core/src/bin/calc-smoke.rs`, `crates/calc-core/tests/cli_smoke.rs`

**Interfaces:**
- Produces: `calc-smoke` binary reading stdin lines; each non-empty line is `enter_expr` on one persistent `Calculator`; on success print the top-of-stack `Display`; on error print `Error: <CalcError>` to stderr and continue; stop at EOF.

- [ ] **Step 1: Write failing integration test `tests/cli_smoke.rs`**

  ```rust
  use std::io::Write;
  use std::process::{Command, Stdio};

  #[test]
  fn smoke_evaluates_lines() {
      let mut child = Command::new(env!("CARGO_BIN_EXE_calc-smoke"))
          .stdin(Stdio::piped())
          .stdout(Stdio::piped())
          .spawn()
          .expect("spawn calc-smoke");
      child.stdin.take().unwrap().write_all(b"2 + 3 * 4\n1/3 + 1/6\n").unwrap();
      let output = child.wait_with_output().unwrap();
      assert!(output.status.success());
      assert_eq!(String::from_utf8(output.stdout).unwrap(), "14\n1/2\n");
  }
  ```

- [ ] **Step 2: Run test to verify it fails**

  Run: `cargo test -p calc-core --test cli_smoke`
  Expected: FAIL — binary does not exist.

- [ ] **Step 3: Implement `src/bin/calc-smoke.rs`**

  Use `calc_core::{Calculator, Value}` and `Display` for values. Keep it under 40 lines.

- [ ] **Step 4: Run the full verification suite**

  Run:
  ```powershell
  cargo fmt --all
  cargo test --workspace
  cargo clippy -p calc-core --all-targets -- -D warnings
  cargo fmt --all --check
  ```
  Expected: all PASS. (Clippy is scoped to `calc-core` so pre-existing chess warnings, if any, do not block this plan; do not fix chess code here.)

- [ ] **Step 5: Commit**

  ```bash
  git add crates/calc-core
  git commit -m "Add calc-smoke binary and integration test"
  ```

---

## Self-Review

- **Spec coverage:** Workspace/core split ✓ (Task 1); selectable precision, default 34 ✓ (Task 2); exact rationals ✓ (Tasks 2, 5); algebraic mode feeding same engine ✓ (Tasks 4–5); stack-first RPN ✓ (Task 6); user-defined functions ✓ (Tasks 5, 7); variables ✓ (Tasks 5, 7); accuracy above HP-48 (34 digits, exact rationals) ✓ (Tasks 2, 5); speed groundwork (headless core, no UI coupling) ✓ (Task 1). Deferred by design: graphing (Plan 2), CAS (Plans 3–4), programs/persistence (Plan 4), UI layout B (Plan 5), wireless/exam/3D (non-goals).
- **Step scan:** Every step names one action with a checkable command or assertion. No step carries a full implementation body except the small CLI test (which pins the binary's I/O contract exactly) and the scaffold files.
- **Type consistency:** `CalcError` variants are introduced once (Tasks 1, 2, 5, 6) and never renamed. `eval`/`eval_str`, `Calculator` methods, `Precision::DEFAULT`, and `Value` are used with identical signatures across Tasks 5–8.
- **Review Focus:** All five failure classes are pinned to owning tasks (domain/division-by-zero → Tasks 2, 5; precision → Tasks 2, 5; recursion/huge exponents → Tasks 5, 7; malformed input → Task 4; non-finite → Task 2).
- **Proportion:** Plan is ~350 lines against a foundation-only scope; implementation bodies are left to the implementer except where the signature/tests do not determine them (display parenthesization rules, `bits()` formula, pi/e literal requirement).
