# Graphing, CAS, Programs, Persistence, and UI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Complete the HP-48GX-style graphing calculator: graphing engine, CAS (core + advanced), RPN programs, workspace persistence, and the split-workspace `egui` UI (layout B).

**Architecture:** All math stays in headless `calc-core` (new modules `graph.rs`, `cas.rs`, `programs.rs`, `workspace.rs`); a thin `crates/calc-ui` egui binary holds only presentation state and calls the core. Graphing samples in `f64` with adaptive subdivision (precise re-evaluation at the selected precision for refinement); the CAS works on the existing `Expr` AST with exact `Rational` polynomials where possible.

**Tech Stack:** Rust edition 2021, `malachite` 0.15, `thiserror` 2, `serde` 1 (derive) + `serde_json` 1 (Plan 4), `eframe`/`egui` 0.32 (Plan 5). No `rayon`/`rug` (pure-Rust, offline, Windows-first).

**Spec:** Approved design discussed 2026-12-24; Plan 1 merged as `Cenikpus/calc-core` PR #1 (`4502bba`). Decisions made on the user's behalf are recorded in the ledger section of this file's execution notes (see "Rulings" at the end).

## Global Constraints

- Windows-first; Rust edition 2021; offline at runtime.
- Stack-first RPN with an algebraic mode feeding the same expression engine.
- Selectable precision; default **34 digits**. Exact rationals/symbolics in the CAS.
- No wireless features, no exam/test modes, no 3D graphing, no HP-48 binary/program compatibility.
- `calc-core` must have no UI dependency and must be fully testable headlessly.
- Arbitrary-precision arithmetic uses `malachite` 0.15 only. Do not add `rug`.
- Every task ends with `cargo fmt`, `cargo test --workspace` (or `-p calc-core` where noted), and a commit.

## Review Focus

- **Discontinuities / non-finite values** in graphing (`1/x`, `ln(x)` for x<0) must break polylines, never draw a line through infinity or panic. Pinned in Plan 2.
- **Parser depth cap (64)** must bound all new recursive entry points (`eval_f64`, CAS transforms) — deep `Expr` trees built programmatically must not stack-overflow. Pinned in Plans 2–3.
- **CAS must not claim false results**: integration/solve fall back to numeric or `CalcError::Unsupported` rather than silently wrong answers. Pinned in Plans 3–4.
- **Program execution must terminate**: step limit (100,000) and existing recursion limit (64). Pinned in Plan 4.
- **Persistence round-trip must preserve** stack, variables, functions, programs, plots, precision, and angle mode exactly. Pinned in Plan 4.
- **UI must build and run headlessly-testable logic**: key-action mapping and app state tested without a window. Pinned in Plan 5.

---

## Plan 2 — Graphing (`crates/calc-core/src/graph.rs`)

### Task 2.1: `eval_f64` fast path

**Files:** Modify `crates/calc-core/src/eval.rs` (add `eval_f64`), Create tests in `eval.rs`.

**Interfaces:** Produces `pub fn eval_f64(expr: &Expr, bindings: &HashMap<String, f64>, angle: AngleMode) -> Result<f64, CalcError>` — numeric-only evaluation: `Number`→f64, `Constant`→π/e, variables from `bindings`, `BinOp` (Add/Sub/Mul/Div/Pow), `Neg`, built-ins `sin/cos/tan/exp/ln/log10/sqrt/abs` (degrees conversion for trig), anything else (Text/Bool/matrix) → `CalcError::DomainError`.

- [ ] Write failing tests: `2+3*4=14`, `sin(pi/2)=1` (tol 1e-12), degrees `sin(90)=1`, `x^2` at x=3 → 9, unknown variable → `UndefinedVariable`, division by zero → `DivisionByZero`.
- [ ] Run: `cargo test -p calc-core eval_f64` — expected FAIL.
- [ ] Implement `eval_f64` (depth-guarded recursion, max depth 256).
- [ ] Run tests — PASS. Commit: `Add eval_f64 fast path for graphing`.

### Task 2.2: Curve types and function sampling

**Files:** Create `crates/calc-core/src/graph.rs`; Modify `lib.rs`.

**Interfaces:**
- `pub struct Viewport { pub xmin, xmax, ymin, ymax: f64 }` (Default: -10..10, -10..10).
- `pub enum Curve { Function(Expr), Parametric { x: Expr, y: Expr, tmin: f64, tmax: f64 }, Polar(Expr, f64, f64) /* expr, tmin, tmax */, Implicit(Expr), Sequence(Expr) }` with `Curve::function(expr)`, `Curve::parametric(x, y)`, `Curve::polar(expr)`, `Curve::implicit(expr)`, `Curve::sequence(expr)` constructors (default ranges 0..2π).
- `pub struct Point { pub x: f64, pub y: f64 }`; `pub type Polyline = Vec<Point>`.
- `pub fn sample_curve(curve: &Curve, vp: &Viewport, env: &Env, ctx: &Context) -> Result<Vec<Polyline>, CalcError>`: functions via adaptive subdivision (initial 64 intervals; recurse up to depth 6, subdividing when the midpoint deviates from the linear interpolation by > 1% of viewport height or when a sign change coincides with a large jump); break polylines on non-finite values and on jumps > viewport height; parametric/polar sample t uniformly (256 points, break on non-finite); sequence evaluates n = 1..=100.
- `pub fn sample_curve_precise(...) -> Result<Vec<Polyline>, CalcError>`: same as `sample_curve` but function values computed with `eval` at `ctx.precision` and converted to `f64` only for output coordinates.

- [ ] Tests: `x^2` sample contains (0,0) and endpoints; `1/x` yields ≥2 polylines and none spans x=0; `sin(x)` on 0..2π has ≥10 points; parametric circle x=cos(t), y=sin(t) stays on unit circle; polar r=1 stays on unit circle; sequence `n^2` gives (1,1),(2,4),(3,9).
- [ ] Implement; run `cargo test -p calc-core graph::`; commit: `Add graphing sampler (function/parametric/polar/sequence)`.

### Task 2.3: Implicit curves and root finding

**Interfaces:** Extend `sample_curve` `Implicit` via marching squares on an 80×60 grid over the viewport (linear interpolation of the sign change on each grid edge; segments as 2-point polylines). Add:
- `pub fn find_roots(expr: &Expr, vp: &Viewport, env: &Env, ctx: &Context) -> Result<Vec<f64>, CalcError>` — sign-change scan (200 intervals) + bisection to 1e-10.
- `pub fn find_intersections(a: &Expr, b: &Expr, vp: &Viewport, env: &Env, ctx: &Context) -> Result<Vec<f64>, CalcError>` — roots of `a - b`.

- [ ] Tests: implicit `x^2 + y^2 - 1` produces segments whose points satisfy the equation within 1e-6; `find_roots(x^2-4, -10..10)` ≈ [-2, 2]; intersections of `x` and `x^2` ≈ [0, 1].
- [ ] Implement; test; commit: `Add implicit curves, root and intersection finding`.

---

## Plan 3 — CAS core (`crates/calc-core/src/cas.rs`)

### Task 3.1: Polynomial normalization, expand, factor

**Interfaces:**
- `pub struct Poly { pub var: String, pub coeffs: Vec<Rational> }` (ascending powers), `pub fn poly_from_expr(expr: &Expr) -> Result<Option<Poly>, CalcError>` (None if not a single-variable polynomial), `pub fn poly_to_expr(&Poly) -> Expr`.
- `pub fn expand(expr: &Expr) -> Result<Expr, CalcError>` — expand products of sums (via Poly when applicable, else recursive distribution).
- `pub fn factor(expr: &Expr) -> Result<Expr, CalcError>` — polynomial factorization over rationals: rational-root theorem + synthetic division, repeated; irreducible factors left as-is.

- [ ] Tests: expand `(x+1)*(x+2)` → `x^2 + 3*x + 2`; factor `x^2 - 4` → `(x - 2) * (x + 2)` (check via `Display` or re-expansion equality); factor `x^2 + 1` unchanged.
- [ ] Implement; test; commit: `Add polynomial expand/factor`.

### Task 3.2: Simplify and differentiate

**Interfaces:**
- `pub fn simplify(expr: &Expr) -> Result<Expr, CalcError>` — constant folding, identity rules (x+0, x*1, x*0, x^1, x^0), like-term combining in `Add`/`Mul`, recursive.
- `pub fn differentiate(expr: &Expr, var: &str) -> Result<Expr, CalcError>` — constant/variable, sum/difference, product, quotient, power (constant exponent + variable base), chain rule for `sin/cos/tan/exp/ln/log10/sqrt`, `abs` → error.

- [ ] Tests: simplify `2*x + 3*x` → `5 * x`; simplify `(1 + 2) * x` → `3 * x`; diff `x^3` → `3 * x^2`; diff `sin(x)*x` → `cos(x) * x + sin(x)` (by Display or numeric check at x=0.7); diff `ln(x)` → `1 / x`; diff constant → `0`.
- [ ] Implement; test; commit: `Add simplify and differentiate`.

### Task 3.3: Integrate, solve, limits, series

**Interfaces:**
- `pub fn integrate(expr: &Expr, var: &str) -> Result<Expr, CalcError>` — polynomial, `1/x`→`ln(x)`, `sin/cos/exp`, constant×expr, sums; `a^x`→`a^x/ln(a)`; `sqrt(x)`→`(2/3)*x^(3/2)`; `1/(1+x^2)`→`atan(x)`; otherwise `CalcError::Unsupported` (new variant, `#[error("unsupported CAS operation: {0}")]`).
- `pub fn solve(expr: &Expr, var: &str) -> Result<Vec<Value>, CalcError>` — polynomial: rational roots (exact `Rational`) plus numeric roots of the quotient (bisection/Newton on f64, deduped); non-polynomial: numeric root scan on -10..10, returned as `Value::Real`.
- `pub fn limit(expr: &Expr, var: &str, point: f64) -> Result<Value, CalcError>` — direct evaluation first; on `0/0` apply L'Hôpital once (differentiate numerator/denominator); otherwise numeric approach from both sides (f64), returning `CalcError::DomainError` if divergent.
- `pub fn series(expr: &Expr, var: &str, center: f64, terms: usize) -> Result<Expr, CalcError>` — Taylor polynomial via repeated differentiation; terms 0..=terms, coefficients evaluated numerically as `Real` at default precision.

- [ ] Tests: integrate `x^2` → `x^3 / 3` (numeric check at x=2: 8/3); integrate `sin(x)` → `-cos(x)`; solve `x^2-4` → {-2, 2}; solve `sin(x)` on scan finds roots near 0; limit `sin(x)/x` at 0 → 1; series `exp(x)` at 0, 4 terms → `1 + x + x^2/2 + x^3/6` (Display check).
- [ ] Implement; test; commit: `Add integrate, solve, limit, series`.

---

## Plan 4 — Advanced CAS, programs, persistence

### Task 4.1: Value extensions — matrices, complex, strings, units, statistics, number theory

**Files:** Modify `expr.rs` (add `BinOp`? no — matrix literal via parser), `parser.rs` (string literals `"..."`, matrix literals `[[...],[...]]`), `eval.rs` (`Value::Matrix(Vec<Vec<Value>>)`, `Value::Complex(Real, Real)`; built-ins).

**Interfaces:**
- Parser: string literal → `Expr::Text(String)` (add variant); matrix literal → `Expr::Matrix(Vec<Vec<Expr>>)` (add variant).
- Eval: `+`/`-` on matrices elementwise, `*` matrix×matrix (and scalar×matrix), `det` (Gaussian elimination on rationals/reals), `inv` (Gauss–Jordan, rationals where possible), `transpose`, `trace`; `complex(re, im)`, `re`, `im`, `conj`, `abs` (complex modulus); `convert(value, "from", "to")` for length/mass/time/temperature tables; statistics `mean`, `variance`, `stddev`, `median`, `sum`, `product` (list args); `normpdf(x)`, `normcdf(x)` (erf approximation), `binompmf(k, n, p)`, `poissonpmf(k, lambda)`; number theory `gcd`, `lcm`, `factorial` (exact), `prime` (bool, deterministic Miller–Rabin for u64).

- [ ] Tests: det [[1,2],[3,4]] = -2; inv of [[2,0],[0,4]] = [[1/2,0],[0,1/4]]; complex(3,4) abs = 5; convert(1,"km","m") = 1000; mean(1,2,3,4)=2.5; gcd(12,18)=6; prime(97)=true, prime(91)=false; factorial(5)=120.
- [ ] Implement; test; commit: `Add matrices, complex, units, statistics, number theory`.

### Task 4.2: Advanced CAS — sums, products, eigenvalues, ODEs

**Interfaces (in `cas.rs` unless noted):**
- `pub fn sum_series(expr: &Expr, var: &str, lo: i64, hi: i64, env: &Env, ctx: &Context) -> Result<Value, CalcError>` and `product_series` — evaluate with integer bindings.
- `pub fn eigenvalues(matrix: &[[f64; 4]]) -> Result<Vec<Complex<f64>>, CalcError>` — numeric: Hessenberg/QR iteration (Householder + Francis double-shift is overkill; implement QR iteration on the matrix with deflation, sufficient for ≤4×4 tests, symmetric and small general cases) — use `num-complex`-free local `C64 { re, im }` struct in `cas.rs`.
- `pub fn solve_ode(dy_dx: &Expr, x_var: &str, y_var: &str, x0: f64, y0: f64, x1: f64, steps: usize, env: &Env, ctx: &Context) -> Result<Vec<(f64, f64)>, CalcError>` — RK4 with `eval_f64`.

- [ ] Tests: sum `k` 1..10 = 55; product `k` 1..5 = 120; eigenvalues of [[2,0],[0,3]] = {2, 3}; eigenvalues of [[0,-1],[1,0]] ≈ ±i; ODE `y = x` with y0=0 at x=1 → y ≈ 0.5 (RK4, tol 1e-6).
- [ ] Implement; test; commit: `Add sums/products, eigenvalues, ODE solver`.

### Task 4.3: RPN stack programs

**Files:** Create `crates/calc-core/src/programs.rs`; Modify `eval.rs` (`Env::programs`, `define_program`, `lookup_program`), `stack.rs` (`Calculator::run_program`).

**Interfaces:**
- `pub enum ProgramOp { Push(Value), Variable(String), Call(String), Binary(BinOp), Neg, Dup, Drop, Swap, Enter, Store(String), Recall(String), If(usize), Else(usize), EndIf, Repeat(usize), Until, For(String, usize, usize), Next }` (jump targets resolved at parse time).
- `pub struct Program { pub name: String, pub ops: Vec<ProgramOp> }`; `pub fn parse_program(source: &str) -> Result<Program, CalcError>` — whitespace tokens: numbers, `+ - * / ^`, `NEG DUP DROP SWAP ENTER`, `STO:name`, `RCL:name`, built-in names, `IF`/`ELSE`/`ENDIF`, `REPEAT`/`UNTIL`, `FOR name lo hi`/`NEXT` (lo/hi are expressions evaluated at entry).
- `pub fn execute_program(program: &Program, calc: &mut Calculator) -> Result<(), CalcError>` — runs on `calc.stack`/`calc.env` with a 100,000-step limit (`CalcError::StepLimit`, new variant).

- [ ] Tests: program summing 1..5 into a variable via `FOR`; `IF` picks max of two stack values; infinite `REPEAT` hits `StepLimit`.
- [ ] Implement; test; commit: `Add RPN stack programs`.

### Task 4.4: Workspace persistence

**Files:** Create `crates/calc-core/src/workspace.rs`; Add deps `serde`, `serde_json` to `calc-core`.

**Interfaces:**
- `pub struct Workspace { pub stack: Vec<String>, pub variables: std::collections::BTreeMap<String, String>, pub functions: std::collections::BTreeMap<String, String>, pub programs: std::collections::BTreeMap<String, String>, pub plots: Vec<String>, pub precision: u32, pub angle_mode: String }` (values stored as expression strings; precision as decimal digits, 0 = Double).
- `pub fn save_workspace(path: &str, calc: &Calculator, plots: &[String]) -> Result<(), CalcError>` (writes JSON via `serde_json`; `CalcError::Io(String)` new variant).
- `pub fn load_workspace(path: &str) -> Result<(Calculator, Vec<String>), CalcError>` — re-evaluates stored strings; bad lines → `CalcError::Parse`/`Io`.

- [ ] Tests: round-trip preserves stack top values, a variable, a function `f(x)=x^2`, a program, plots, precision 34, angle mode.
- [ ] Implement; test; commit: `Add workspace save/load (JSON)`.

---

## Plan 5 — UI (`crates/calc-ui`)

### Task 5.1: Workspace + keypad app (layout B)

**Files:** Root `Cargo.toml` (add `crates/calc-ui` member — root is now a workspace with members `["crates/calc-core", "crates/calc-ui"]`); Create `crates/calc-ui/Cargo.toml` (deps: `eframe = "0.32"`, `calc-core = { path = "../calc-core" }`), `src/main.rs`, `src/app.rs`, `src/keypad.rs`.

**Interfaces:** `CalcApp { calc: Calculator, entry: String, soft_menu: SoftMenu, history: Vec<String>, plot_exprs: Vec<String>, viewport: Viewport, cas_input: String, cas_result: String, precision_digits: u32, status: String }`; `SoftMenu` variants `Calc/Trig/CAS/Graph/Programs` with 5 labels each; `KeyAction` enum + `apply_key(&mut CalcApp, KeyAction)` (unit-tested: digits append to entry, `Enter` evaluates entry via `enter_expr` and appends history, `Del` pops a char, `Op` evaluates entry then pushes binary op on stack, `Shift` toggles f/g labels). Left panel: LCD stack (top 4 levels, greenish background, monospace), soft-menu row, HP-coloured keypad (light keys, blue `f`/`g`, dark `ENTER`, red `ON`). Keyboard events mapped to the same `KeyAction`s.

- [ ] Tests (headless): digit/enter sequence evaluates `2 + 3 * 4` → history ends with `14`; `Op` after entry applies to stack; shift toggles labels.
- [ ] Implement; `cargo test -p calc-ui`, `cargo build -p calc-ui`; commit: `Add calc-ui keypad app (layout B)`.

### Task 5.2: Graph pane

**Interfaces:** Right panel tab `Graph`: viewport controls (xmin/xmax/ymin/ymax text fields, Zoom In/Out, Reset), "Add current entry as function plot" button, plot list with delete; `egui::Painter` rendering: axes/grid, sampled polylines via `sample_curve` (function curves from `plot_exprs`), trace readout on hover (nearest sample).

- [ ] Build; manual run check via `cargo run -p calc-ui` (no automated UI test; rendering logic reuses tested core sampler).
- [ ] Implement; build; commit: `Add graph pane to calc-ui`.

### Task 5.3: CAS pane + autosave/export-import

**Interfaces:** Right panel tab `CAS`: input field + buttons `d/dx`, `∫`, `simplify`, `expand`, `factor`, `solve`, `limit`, `series` calling `calc_core::cas::*` and showing result in `cas_result`. Tab `History`: list of entries. Settings row: precision selector (Double/25/34/50/100), angle mode toggle, Save/Load (path field, default `workspace.json`), autosave on state change (write `workspace.json` in the current directory, debounced by egui frame check).

- [ ] Build + `cargo test --workspace`; commit: `Add CAS pane, history, autosave/export-import`.

---

## Rulings (decided autonomously, user authorised best judgement 2026-12-25)

- **Execution native, not subagent-driven** for Plans 2–5: ~20 tasks across 4 subsystems; the user authorised blanket execution. Per-task commits and full test runs replace per-task reviewers; a final verification pass runs before finishing.
- **No `rayon`**: adaptive `f64` sampling is the speed win; thread-parallel sampling is deferred.
- **No `rug`**: `malachite` only, as in Plan 1.
- **CAS scope honesty**: integration covers a documented table (polynomials, trig, exp/ln, power, `1/(1+x²)`, sums/constants) and returns `Unsupported` otherwise — no silent wrong answers. Eigenvalues are numeric (QR iteration) for ≤4×4.
- **Programs**: whitespace-token RPN with `IF/ELSE/ENDIF`, `REPEAT/UNTIL`, `FOR/NEXT`, `STO:`/`RCL:` — no graphical program editor in Plan 5.
- **Persistence**: JSON in the current directory for autosave; export/import is the same format via a path field (no OS file dialog dependency).
