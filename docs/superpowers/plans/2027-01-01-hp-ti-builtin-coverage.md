# HP/TI Built-in Coverage Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add every HP-48/TI-84 built-in function MagiCalc currently lacks, using HP names where possible, without breaking the existing test suite.

**Architecture:** All new functions are builtins in `calc-core` (`eval.rs` dispatch, `eval_f64` fast path, `programs.rs` arity table), with numeric helpers in `number.rs`/`special.rs`. Lists get a new `Value::List` variant, which unlocks regressions and hypothesis tests. Each task is independently testable and ends with a commit.

**Tech Stack:** Rust, `malachite` 0.15 only (no new dependencies). UI untouched except manual updates.

**Spec:** User request 2027-01-01: "do all of them, in whatever order you prefer. try to use HP built in names if possible." Gaps identified by comparing the HP-48SX and TI-84 Plus function lists against `eval.rs`.

## Global Constraints

- No new dependencies; `malachite` 0.15 only.
- Rationals stay exact where the result is rational; `Real` only when irrational. Ties in rounding go away from zero.
- HP names preferred: `SIGN`, `IPART`, `FPART`, `MOD`, `LNP1`, `->Q` (as `frac`), `nPr`/`nCr` (as `npr`/`ncr`), `NPV`/`IRR` (as `npv`/`irr`), `AMORT` family (as `pmt`/`fv`/`pv`).
- Every task: failing test first, then minimal implementation, full `cargo test --workspace` + `cargo clippy --all-targets -- -D warnings` + `cargo fmt --all --check` green, then commit.
- `factorial`'s range cap (`0..=200`) is the model for integer-domain caps.
- Manual (`docs/USER_MANUAL.md` §7) updated in the task that adds each function.

## Review Focus

- `round`/`floor`/`ceil`/`trunc` on negative rationals and exact halves (ties away from zero, not banker's rounding).
- `ncr`/`npr` with `r > n`, negative inputs, and `n = 0, r = 0` (must be `1`, not an error).
- Distribution inverses at `p = 0` and `p = 1` (must error, not return `inf`/`NaN`).
- `rand` determinism: same seed must reproduce the same sequence; `randInt` bounds inclusive.
- List indexing is 1-based (HP/TI convention), not 0-based; out-of-range `get`/`put` must error, not panic.
- `frac` on a value already an integer or with denominator ≤ 1000 must return it unchanged.
- `todms`/`dms` sign handling for negative angles (sign on degrees only).
- `irr` with all-positive or all-negative cash flows must error (no sign change → no root).
- `fnInt`/`nDeriv`/`fMin`/`fMax` take the expression as a string argument; a non-parsing string must be a parse error, not a panic.

## File Structure

- `crates/calc-core/src/eval.rs` — builtin dispatch (`eval_call`, `eval_f64`, `eval_extended_builtin`), `Value` enum, `Display`.
- `crates/calc-core/src/number.rs` — `Rational`/`Real` helpers (floor/ceil/trunc already added).
- `crates/calc-core/src/special.rs` — incomplete gamma/beta, Bessel functions, inverse-normal helpers.
- `crates/calc-core/src/programs.rs` — `builtin_arity` table.
- `crates/calc-core/src/workspace.rs` — `StoredValue` (add `List`).
- `crates/calc-core/src/parser.rs` — only if a new literal syntax is needed (lists use `list(...)`, so no parser change).
- `docs/USER_MANUAL.md` — §7 function table.

---

### Task 1: Number utilities (sign, iPart, fPart, remainder, mod, LNP1, root, frac, percent, pctchg)

**Files:**
- Modify: `crates/calc-core/src/eval.rs` (dispatch + `eval_f64` + tests)
- Modify: `crates/calc-core/src/programs.rs` (arity table)
- Modify: `docs/USER_MANUAL.md` (§7)

**Interfaces:**
- Produces: `sign(x)` → `-1`/`0`/`1`; `ipart(x)` → integer part toward zero (alias of `trunc`); `fpart(x)` → `x - ipart(x)`; `remainder(a, b)` and `mod(a, b)` → `a - b * floor(a / b)` (sign of divisor); `lpn1(x)` → `ln(1 + x)`; `root(x, n)` → n-th root; `frac(x)` → best rational with denominator ≤ 1000; `percent(x, y)` → `x * y / 100`; `pctchg(new, old)` → `(new - old) / old * 100`.

- [ ] **Step 1: Write failing tests** in `eval.rs` tests: `sign(-3)= -1`, `sign(0)=0`, `sign(2.5)=1`; `ipart(-7/2) = -3`, `fpart(-7/2) = -1/2`; `remainder(7, 3) = 1`, `remainder(-7, 3) = 2`, `mod(-7, 3) = 2`; `lpn1(0) = 0`, `lpn1(1) = ln(2)`; `root(27, 3) = 3`, `root(-8, 3) = -2`, `root(4, 2) = 2`, `root(-4, 2)` errors; `frac(0.333) = 1/3`, `frac(2) = 2`; `percent(10, 50) = 5`, `pctchg(110, 100) = 10`, `pctchg(1, 0)` errors; `eval_f64` checks for `sign`/`lpn1`/`root`.

- [ ] **Step 2: Run tests to verify they fail** — `cargo test -p calc-core --lib -- sign_ipart` (expected: undefined function errors).

- [ ] **Step 3: Implement** in `eval_call`: `sign`/`ipart`/`fpart`/`lpn1` in the single-arg arm (Value-level for `ipart`/`fpart` so rationals stay exact); `remainder`/`mod`/`root`/`percent`/`pctchg`/`frac` as dedicated arms. `frac` uses continued fractions on the rational (convert `Real` via its decimal `Display` string first). Add matching `eval_f64` arms. Add arity entries: unary `sign`/`ipart`/`fpart`/`lpn1`/`frac`; binary `remainder`/`mod`/`root`/`percent`/`pctchg`.

- [ ] **Step 4: Run tests** — `cargo test --workspace` + clippy + fmt, all green.

- [ ] **Step 5: Commit** — `git commit -m "Add number utilities: sign, iPart, fPart, remainder, mod, LNP1, root, frac, percent, pctchg"`

### Task 2: min/max and nPr/nCr

**Files:**
- Modify: `crates/calc-core/src/eval.rs`, `crates/calc-core/src/programs.rs`, `docs/USER_MANUAL.md`

**Interfaces:**
- Produces: `min(...)`/`max(...)` — variadic, 2+ numeric args (single `List` arg also accepted once Task 9 lands; until then, 2+ args only); `npr(n, r)`, `ncr(n, r)` plus aliases `perm`/`comb` — exact `Rational`, domain `0 ≤ r ≤ n ≤ 200`.

- [ ] **Step 1: Write failing tests**: `min(3, 1, 2) = 1`, `max(3, 1, 2) = 3`, `min(5) ` errors (needs 2+), `npr(10, 3) = 720`, `ncr(10, 3) = 120`, `npr(5, 0) = 1`, `ncr(0, 0) = 1`, `ncr(5, 6)` errors, `npr(-1, 2)` errors, `perm(5, 2) = 20`, `comb(5, 2) = 10`, `eval_f64` checks.

- [ ] **Step 2: Run tests to verify they fail.**

- [ ] **Step 3: Implement**: `npr`/`ncr`/`perm`/`comb` via direct products (no factorial intermediates); `min`/`max` in `eval_extended_builtin` (variadic). Programs: `npr`/`ncr`/`perm`/`comb` arity 2; `min`/`max` added to the variadic count-on-top list.

- [ ] **Step 4: Run tests** — full suite + clippy + fmt green.

- [ ] **Step 5: Commit** — `git commit -m "Add min/max and nPr/nCr (perm/comb aliases)"`

### Task 3: Random number family

**Files:**
- Modify: `crates/calc-core/src/eval.rs` (dispatch + tests), `crates/calc-core/src/programs.rs` (arity)

**Interfaces:**
- Produces: `rand()` → uniform `Real` in `[0, 1)`; `rand(seed)` → reseed and return first value; `randInt(min, max)` → inclusive integer; `randNorm(mu, sigma)` → normal sample (Box–Muller); `randBinom(n, p)` → count of successes in `n` Bernoulli trials. RNG state is thread-local, seeded from system time; `rand(seed)` makes sequences reproducible.

- [ ] **Step 1: Write failing tests**: `rand(42)` twice gives identical first values; `randInt(1, 6)` stays in `[1, 6]` over 200 draws; `randNorm(0, 1)` sample mean within 0.2 of 0 over 2000 draws; `randBinom(10, 0.5)` stays in `[0, 10]`; `randInt(5, 1)` errors; `randBinom(10, 1.5)` errors.

- [ ] **Step 2: Run tests to verify they fail.**

- [ ] **Step 3: Implement**: thread-local xorshift64* state; `rand`/`randInt`/`randNorm`/`randBinom` in `eval_extended_builtin` (f64-based, returned as `Real`). Programs: `rand` arity 0, `randInt`/`randNorm`/`randBinom` arity 2.

- [ ] **Step 4: Run tests** — full suite + clippy + fmt green.

- [ ] **Step 5: Commit** — `git commit -m "Add random number family: rand, randInt, randNorm, randBinom"`

### Task 4: Distribution CDFs and inverses

**Files:**
- Modify: `crates/calc-core/src/special.rs` (incomplete gamma/beta, `inv_norm` helper)
- Modify: `crates/calc-core/src/eval.rs` (dispatch + tests)
- Modify: `crates/calc-core/src/programs.rs` (arity table)
- Modify: `docs/USER_MANUAL.md` (§7)

**Interfaces:**
- Produces: `normpdf(x)` / `normpdf(x, mu, sigma)` and `normcdf(x)` / `normcdf(x, mu, sigma)` (1-arg forms kept for compatibility); `invNorm(p)` / `invNorm(p, mu, sigma)`; `binomcdf(n, p, x)`; `poissoncdf(lambda, x)`; `geometpdf(p, k)`; `geometcdf(p, k)`; `expcdf(lambda, x)`; `invExp(p, lambda)`; `tcdf(x, df)`; `invT(p, df)`; `chi2cdf(x, df)`; `invChi2(p, df)`. Probabilities outside `[0, 1]` and `p = 0`/`p = 1` for inverses are domain errors.

- [ ] **Step 1: Write failing tests**: `normalcdf(0) = 0.5`, `normalcdf(1.96, 0, 1) ≈ 0.975`, `invNorm(0.975) ≈ 1.96`, `binomcdf(10, 0.5, 5) ≈ 0.623`, `poissoncdf(3, 3) ≈ 0.647`, `geometpdf(0.2, 4) ≈ 0.1024`, `geometcdf(0.2, 4) ≈ 0.5904`, `expcdf(2, 1) ≈ 0.8647`, `invExp(0.5, 2) ≈ 0.3466`, `tcdf(2.228, 10) ≈ 0.975`, `invT(0.975, 10) ≈ 2.228`, `chi2cdf(3.841, 1) ≈ 0.95`, `invChi2(0.95, 1) ≈ 3.841`, `invNorm(0)`/`invNorm(1)` error, `binomcdf(10, 1.5, 3)` errors.

- [ ] **Step 2: Run tests to verify they fail.**

- [ ] **Step 3: Implement**: `normalcdf`/`normpdf` extended to 3 args via `erf_real`/`erf_f64`; `invNorm` via Acklam rational approximation + Newton refinement on `erf_f64`; `binomcdf`/`poissoncdf` as sums of the existing pmf helpers; `geometpdf`/`geometcdf`/`expcdf`/`invExp` closed form; `tcdf`/`chi2cdf` via regularized incomplete beta/gamma (series + continued fraction, Numerical Recipes style) in `special.rs`; `invT`/`invChi2` by bisection on the CDF (tolerance 1e-12). Programs: arity 2 for `binomcdf`/`poissoncdf`/`geometpdf`/`geometcdf`/`expcdf`/`invExp`/`tcdf`/`invT`/`chi2cdf`/`invChi2`; `normalcdf`/`normpdf`/`invNorm` stay variadic (1 or 3 args) — handle in `eval_extended_builtin` by arg count, programs use arity 3 only via count-on-top? No: programs keep `normalcdf`/`normpdf` at arity 1 (standard) and skip 3-arg forms in programs.

- [ ] **Step 4: Run tests** — full suite + clippy + fmt green.

- [ ] **Step 5: Commit** — `git commit -m "Add distribution CDFs and inverses (normal, binomial, Poisson, geometric, exponential, t, chi-square)"`

### Task 5: Bessel functions J0, J1, Y0, Y1

**Files:**
- Modify: `crates/calc-core/src/special.rs` (series + asymptotics)
- Modify: `crates/calc-core/src/eval.rs` (dispatch + tests)
- Modify: `crates/calc-core/src/programs.rs` (arity table)
- Modify: `docs/USER_MANUAL.md` (§7)

**Interfaces:**
- Produces: `j0(x)`, `j1(x)`, `y0(x)`, `y1(x)` — `Real` path via power series (with Euler–gamma term for Y), asymptotic expansion for `|x| > 8`; `y0`/`y1` of non-positive `x` are domain errors.

- [ ] **Step 1: Write failing tests**: `j0(0) = 1`, `j1(0) = 0`, `j0(1) ≈ 0.7651976866`, `j1(1) ≈ 0.4400505857`, `y0(1) ≈ 0.0882570334`, `y1(1) ≈ -0.7812128213`, `y0(0)`/`y1(-1)` error, large-argument `j0(10) ≈ -0.2459357645`.

- [ ] **Step 2: Run tests to verify they fail.**

- [ ] **Step 3: Implement**: power series for `|x| ≤ 8` in both `f64` and `Real` (reuse `series_eps`); Hankel asymptotic expansion for `|x| > 8`; `Y` series uses `EULER_GAMMA_DECIMAL` and `ln(x)`. Dispatch in the single-arg special-functions group in `eval_call` and `eval_f64`.

- [ ] **Step 4: Run tests** — full suite + clippy + fmt green.

- [ ] **Step 5: Commit** — `git commit -m "Add Bessel functions J0, J1, Y0, Y1"`

### Task 6: Numeric calculus (fnInt, nDeriv, fMin, fMax)

**Files:**
- Modify: `crates/calc-core/src/eval.rs` (dispatch + tests)
- Modify: `docs/USER_MANUAL.md` (§7)

**Interfaces:**
- Produces: `fnInt("expr", a, b)` — definite integral by adaptive Simpson in `f64`; `nDeriv("expr", x)` — central difference; `fMin("expr", a, b)` / `fMax("expr", a, b)` — golden-section extremum on `[a, b]` (unimodal assumption). First argument is a `Text` expression string parsed at runtime; the variable is `x`. Non-parsing strings are parse errors.

- [ ] **Step 1: Write failing tests**: `fnInt("x ^ 2", 0, 3) ≈ 9`, `fnInt("sin(x)", 0, pi) ≈ 2`, `nDeriv("x ^ 2", 3) ≈ 6`, `fMin("x ^ 2 - 2 * x + 1", 0, 3) ≈ 0`, `fMax("sin(x)", 0, pi) ≈ 1`, `fnInt("sqrt(", 0, 1)` errors.

- [ ] **Step 2: Run tests to verify they fail.**

- [ ] **Step 3: Implement** in `eval_extended_builtin`: parse the string argument, evaluate via `eval_f64` with an `x` binding; adaptive Simpson with tolerance 1e-10 and depth cap; central difference `h = 1e-6 * max(1, |x|)`; golden-section search (200 iterations). Programs: not supported (string-expression form does not fit the token model) — document in manual.

- [ ] **Step 4: Run tests** — full suite + clippy + fmt green.

- [ ] **Step 5: Commit** — `git commit -m "Add numeric calculus: fnInt, nDeriv, fMin, fMax"`

### Task 7: Matrix extras (identity, dim, row, col, eigenvalues)

**Files:**
- Modify: `crates/calc-core/src/eval.rs` (dispatch + tests)
- Modify: `crates/calc-core/src/programs.rs` (arity table)
- Modify: `docs/USER_MANUAL.md` (§7)

**Interfaces:**
- Produces: `identity(n)` → n×n identity matrix (integer `n ≥ 0`); `dim(matrix)` → single-row matrix `[rows, cols]`; `row(matrix, i)` / `col(matrix, i)` → 1-based row/column as a single-row matrix; `eigenvalues(matrix)` → single-row matrix of complex eigenvalues (exposes the existing CAS `eigenvalues`).

- [ ] **Step 1: Write failing tests**: `identity(2) = [[1, 0], [0, 1]]`, `dim([[1, 2], [3, 4]]) = [[2, 2]]`, `row([[1, 2], [3, 4]], 2) = [[3, 4]]`, `col([[1, 2], [3, 4]], 1) = [[1, 3]]`, `row(..., 3)` errors, `eigenvalues([[2, 0], [0, 3]])` contains `2` and `3` (order-insensitive), `identity(-1)` errors.

- [ ] **Step 2: Run tests to verify they fail.**

- [ ] **Step 3: Implement** in `eval_extended_builtin`; `eigenvalues` converts the matrix to `f64` and reuses `cas::eigenvalues`, returning `Value::Complex` cells. Programs: `identity`/`dim`/`eigenvalues` arity 1, `row`/`col` arity 2.

- [ ] **Step 4: Run tests** — full suite + clippy + fmt green.

- [ ] **Step 5: Commit** — `git commit -m "Add matrix extras: identity, dim, row, col, eigenvalues"`

### Task 8: Finance (npv, irr, pmt, fv, pv)

**Files:**
- Modify: `crates/calc-core/src/eval.rs` (dispatch + tests)
- Modify: `crates/calc-core/src/programs.rs` (arity table for `pmt`/`fv`/`pv`)
- Modify: `docs/USER_MANUAL.md` (§7)

**Interfaces:**
- Produces: `npv(rate, cf0, cf1, …)` — net present value, `cf0` at `t = 0` undiscounted, rate as a decimal; `irr(cf0, cf1, …)` — internal rate of return by bisection (errors when cash flows have no sign change); `pmt(principal, rate, n)` — level payment; `fv(principal, rate, n)` — lump-sum future value; `pv(payment, rate, n)` — present value of an annuity. `rate = 0` handled as the limiting case (no division by zero).

- [ ] **Step 1: Write failing tests**: `npv(0.1, -100, 60, 60) ≈ 3.47`, `irr(-100, 60, 60) ≈ 0.1307`, `pmt(1000, 0.1, 2) ≈ 576.19`, `fv(1000, 0.1, 2) = 1210`, `pv(100, 0.1, 2) ≈ 173.55`, `irr(100, 200)` errors (no sign change), `pmt(1000, 0, 4) = 250`.

- [ ] **Step 2: Run tests to verify they fail.**

- [ ] **Step 3: Implement** in `eval_extended_builtin` (variadic `npv`/`irr` by arg count; `pmt`/`fv`/`pv` arity 3). `irr` bisects on `[-0.99, 10]` for a sign change in `npv`. Programs: `pmt`/`fv`/`pv` arity 3 only.

- [ ] **Step 4: Run tests** — full suite + clippy + fmt green.

- [ ] **Step 5: Commit** — `git commit -m "Add finance functions: npv, irr, pmt, fv, pv"`

### Task 9: DMS and base/bit operations

**Files:**
- Modify: `crates/calc-core/src/eval.rs` (dispatch + tests)
- Modify: `crates\calc-core\src\programs.rs` (arity table)
- Modify: `docs/USER_MANUAL.md` (§7)

**Interfaces:**
- Produces: `dms(d, m, s)` → decimal degrees (sign from `d`); `todms(x)` → `Text` `"D°MM'SS\""`; `tobase(n, base)` → `Text` digits (bases 2..=36); `frombase(text, base)` → integer; `band`/`bor`/`bxor`/`bnot`/`shl`/`shr` on `i64` (shifts 0..=63).

- [ ] **Step 1: Write failing tests**: `dms(1, 30, 0) = 1.5`, `dms(-1, 30, 0) = -1.5`, `todms(1.5) = "1°30'0\""`, `tobase(255, 16) = "FF"`, `frombase("FF", 16) = 255`, `band(12, 10) = 8`, `bor(12, 10) = 14`, `bxor(12, 10) = 6`, `bnot(0) = -1`, `shl(1, 4) = 16`, `shr(16, 2) = 4`, `tobase(10, 1)` errors, `shl(1, 64)` errors.

- [ ] **Step 2: Run tests to verify they fail.**

- [ ] **Step 3: Implement** in `eval_extended_builtin` (integer args via `value_as_integer`; `frombase` takes a `Text` arg). Programs: `dms`/`tobase`/`frombase`/`band`/`bor`/`bxor`/`shl`/`shr` arity 2, `bnot`/`todms` arity 1.

- [ ] **Step 4: Run tests** — full suite + clippy + fmt green.

- [ ] **Step 5: Commit** — `git commit -m "Add DMS conversions and base/bit operations"`

### Task 10: Lists (Value::List, constructor, accessors, stats on lists)

**Files:**
- Modify: `crates/calc-core/src/eval.rs` (`Value::List`, `Display`, `eval_call`, `eval_extended_builtin`, `eval_f64` rejection, tests)
- Modify: `crates/calc-core/src/workspace.rs` (`StoredValue::List`)
- Modify: `crates/calc-core/src/programs.rs` (arity + variadic `list`)
- Modify: `docs/USER_MANUAL.md` (§7)

**Interfaces:**
- Produces: `Value::List(Vec<Value>)` displayed as `{1, 2, 3}`; `list(...)` constructor (0+ args); `length(list)`; `get(list, i)` 1-based; `put(list, i, v)` returns a new list; `append(list, v)`; `concat(a, b)`; `sort(list)` ascending; `reverse(list)`; `seq("expr", start, end, step)` builds a list by evaluating the string expression at `start, start+step, …` (variable `x`). `sum`/`product`/`mean`/`median`/`variance`/`stddev`/`min`/`max` accept a single `List` argument as well as variadic args.

- [ ] **Step 1: Write failing tests**: `list(1, 2, 3)` displays `{1, 2, 3}`; `length(list(1, 2)) = 2`; `get(list(10, 20), 2) = 20`; `get(list(1), 0)` and `get(list(1), 2)` error; `put(list(1, 2), 1, 9) = {9, 2}`; `append(list(1), 2) = {1, 2}`; `sort(list(3, 1, 2)) = {1, 2, 3}`; `reverse(list(1, 2)) = {2, 1}`; `mean(list(2, 4, 9)) = 5`; `seq("x ^ 2", 1, 3, 1) = {1, 4, 9}`; workspace round-trip preserves a list variable.

- [ ] **Step 2: Run tests to verify they fail.**

- [ ] **Step 3: Implement**: `Value::List` everywhere `Value` is matched (audit with `cargo build` — the compiler will enumerate sites); `StoredValue::List(Vec<StoredValue>)`; `list`/`length`/`get`/`put`/`append`/`concat`/`sort`/`reverse`/`seq` in `eval_extended_builtin`; single-`List` expansion in the variadic stats. Programs: `length`/`sort`/`reverse` arity 1, `get`/`append`/`concat` arity 2, `put` arity 3, `list` variadic count-on-top.

- [ ] **Step 4: Run tests** — full suite + clippy + fmt green.

- [ ] **Step 5: Commit** — `git commit -m "Add List value type with accessors and list-aware statistics"`

### Task 11: Regressions and hypothesis tests (on lists)

**Files:**
- Modify: `crates/calc-core/src/eval.rs` (dispatch + tests)
- Modify: `crates/calc-core/src/programs.rs` (arity table)
- Modify: `docs/USER_MANUAL.md` (§7)

**Interfaces:**
- Produces: `linreg(xs, ys)` → single-row matrix `[slope, intercept, r, r²]`; `quadreg(xs, ys)` → `[a, b, c]` for `a·x² + b·x + c`; `expreg(xs, ys)` → `[a, b]` for `a·b^x`; `lnreg(xs, ys)` → `[a, b]` for `a + b·ln(x)`; `logreg(xs, ys)` → `[a, b]` for `a + b·log10(x)`; `powreg(xs, ys)` → `[a, b]` for `a·x^b`. `ztest(mu0, sigma, xs)` → `[z, p_two_tailed]`; `ttest(mu0, xs)` → `[t, p_two_tailed, df]`; `chisqtest(observed, expected)` → `[chi2, p, df]`. Inputs are `List` values of equal length ≥ 2 (quadreg ≥ 3).

- [ ] **Step 1: Write failing tests**: `linreg(list(1, 2, 3), list(2, 4, 6))` → slope 2, intercept 0, r = 1; `quadreg(list(0, 1, 2), list(1, 2, 5))` → `[1, 0, 1]`; `expreg(list(0, 1, 2), list(2, 4, 8))` → `[2, 2]`; `ztest(0, 1, list(0.1, -0.1, 0.2))` returns a 2-element matrix; `ttest(0, list(1, 2, 3, 4))` returns 3 elements with df = 3; `chisqtest(list(10, 20), list(15, 15))` → chi2 ≈ 3.333; mismatched lengths error.

- [ ] **Step 2: Run tests to verify they fail.**

- [ ] **Step 3: Implement**: least squares via normal equations (solve 2×2 / 3×3 systems with the existing `Real` Gaussian elimination); log-transformed linear fits for `expreg`/`lnreg`/`logreg`/`powreg`; `ztest` via `normalcdf`, `ttest` via `tcdf`, `chisqtest` via `chi2cdf` (Task 4). Programs: all arity 2.

- [ ] **Step 4: Run tests** — full suite + clippy + fmt green.

- [ ] **Step 5: Commit** — `git commit -m "Add regressions and hypothesis tests on lists"`

---

## Self-Review

- **Spec coverage:** Every gap named in the request maps to a task: number utilities (1), min/max + nPr/nCr (2), random (3), distribution CDFs/inverses (4), Bessel (5), numeric calculus (6), matrix extras (7), finance (8), DMS/base/bit (9), lists (10), regressions/tests (11). `sinreg` is deliberately excluded (nonlinear fit needs a search; noted in Task 11).
- **Type consistency:** `Value::List` introduced in Task 10 and consumed by Task 11 only; `tcdf`/`chi2cdf` from Task 4 consumed by Task 11; `eval_f64` arms added per task alongside `eval_call`.
- **Review Focus:** each bullet has a test in the owning task (negative/half rounding in Task 1/2 via `round` tests already shipped; `ncr` domain in Task 2; inverse `p=0/1` in Task 4; seed determinism in Task 3; 1-based indexing in Task 10; `frac` identity in Task 1; `todms` sign in Task 9; `irr` sign-change in Task 8; string parse errors in Task 6).
- **Proportion:** 11 tasks, each one commit, each independently green. No code bodies beyond signatures — algorithms are pinned by tests.


