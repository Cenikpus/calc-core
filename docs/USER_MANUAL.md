# MagiCalc User Manual

MagiCalc is a desktop graphing calculator modelled on the HP-48GX.
It has an RPN stack, an algebraic entry line, exact rational
arithmetic, a CAS, graphing, units, and stack programs.

## Quick start

1. Type `2 + 3 * 4` and press **ENTER** — the stack shows `14`.
2. Type `1/3`, press **ENTER**, type `1/6`, press **ENTER**, then
   press `+` — the result is the exact fraction `1/2`.
3. Type `sin(pi / 2)` and press **ENTER** — `1`.
4. Type `x ^ 2 - 1` and press **ENTER** — it plots (an expression
   in `x` cannot be evaluated without a value for `x`). Then open
   the GRAPH soft menu and press **Roots** to find `±1`.
5. Type `42`, press **ENTER**, then type `a` and press **STO** to
   store the stack top, then type `a` and press **RCL** to push it
   back.

## 1. The window

- **Left panel (keypad):** the LCD stack display (four levels plus the
  entry line) and the keypad, with a soft-menu row above the keys.
- **Right panel:** tabs for **Graph**, **CAS**, **History**,
  **MODES**, **Units**, and **Equations**, plus a **Path:** field
  naming the workspace file used by Save/Load/autosave (default
  `workspace.json`).
- **History tab:** lists successful evaluations as
  `expression = result`, newest first. Plotted functions and failed
  evaluations are not recorded.
- **Status line:** reports the last result or error. Errors never
  destroy the entry line — fix the expression and press ENTER again.

The stack display uses HP-48 ordering: the newest value is at the
bottom as `1:`, older values move up to `2:`, `3:`, `4:`.

## 2. Entry line and stack

Type an expression in the entry line and press **ENTER** (or **EVAL**)
to evaluate it onto the stack. The entry line shows a `|` cursor;
arrow keys move it while the entry is non-empty (see §4).

### ENTER

- With an entry: evaluates it and pushes the result. Unbalanced
  parentheses are closed automatically.
- With an entry containing `x` that cannot be evaluated (undefined
  `x`): the expression is **plotted** instead and stays in the entry
  line (§9).
- With an empty entry: **duplicates** the top of the stack (same as
  DUP).

### Operators and stack keys

- `+`, `−`, `*`, `/`, `^` (the `y^x` key) act on the stack: the entry
  is flushed first, then the operator combines the top two values.
  While you are building an expression that contains a letter or an
  opening bracket/paren (e.g. `x^3`, `sin(x)`, `[[1, 2], [3, 4]]`),
  an operator is appended to the entry instead.
- `x²`, `x³`, `sqrt`, `cubrt`, `1/x` act on the stack top (flushing
  the entry first). `real` converts the stack top to high-precision
  decimal form, discarding exact rational representation.
- `DUP` duplicates level 1; `DROP` discards level 1; `SWAP` swaps
  levels 1 and 2; `DEL` with an empty entry also drops level 1.
- `+/-` negates: with an entry it wraps it as `-(...)`; with an empty
  entry it negates the stack top.
- `CLEAR` clears the entry **and** the stack (plot definitions
  survive). `f` + `CLEAR` (`C`) clears only the entry.
- `ON` is power-only: it just reports `ON` in the status line.
- `.` inserts a decimal point, at most one per number segment.
- `EEX` inserts `E` for scientific notation, e.g. `1E5`.

## 3. The keypad

Rows (left to right). The first column holds the shift keys.

| Row | Keys |
|---|---|
| 1 | GRAPH, CAS, HISTORY, MODES, CONST, UNIT |
| 2 | MTH, PRG, VAR, STO, RCL, EQNS |
| 3 | `(`, `)`, DEF, REAL, EEX, EVAL |
| 4 | sin, cos, tan, `1/x`, `y^x`, EXP |
| 5 | `x²`, `x³`, sqrt, cubrt, LOG, ABS |
| 6 | `e^x`, π, `=`, `'`, `x`, SWAP |
| 7 | ENTER (wide), `+/-`, DEL, CLEAR, DROP |
| 8 | alpha, 7, 8, 9, `/`, DUP |
| 9 | `f`, 4, 5, 6, `*`, `:` |
| 10 | `g`, 1, 2, 3, `−`, LOAD |
| 11 | ON, 0, `.`, SPC, `+`, SAVE |

### Shift keys `f` and `g`

`f` (purple) and `g` (green) are toggles. Press one, then a key:
the key's shifted legend (upper left for `f`, upper right for `g`)
is used, and the shift clears. Pressing the same shift again turns
it off. An armed shift on a key with no shifted legend is a no-op
and cancels the shift.

Shifted legends:

| Key | `f` | `g` |
|---|---|---|
| `(` | `[` | `{` |
| `)` | `]` | `}` |
| `y^x` | `10^x` | — |
| LOG | `ln(` | — |
| `'` | `"` (double quote) | — |
| CLEAR | `C` (clear entry) | — |

`sin`/`cos`/`tan` have no shifts; hyperbolic and inverse trig live
in the TRIG soft menu (§3.1).

### Alpha mode

`alpha` cycles **off → one-shot → locked → off**. In alpha mode,
pressing a key with an alpha letter (shown on the key's right) types
that letter instead of its normal action; one-shot turns off after
one letter. Letters are assigned A–Z in row order starting at row 3
(`(` is A, `)` is B, …), skipping ENTER, alpha, `f`, `g`, and ON.
The alphabet runs out before the last rows, so CLEAR, DROP, the
digit keys, and the bottom rows have no alpha letter. Use alpha for
variable names in STO/RCL and program/function definitions.

### Soft menu

Above the keypad is a soft-menu row. The `▶` key cycles pages:
**VAR (Calc) → MTH (Trig) → CAS → GRAPH → PRG (Programs) → CONST**,
then back. The top-row keys GRAPH, CAS, MTH, PRG, VAR, CONST select
pages directly; CAS and GRAPH also switch the right pane to their
tab.

| Page | Buttons | Effect |
|---|---|---|
| VAR (Calc) | ALPHA, STO, RCL, DEFINE, pfact | Alpha mode; store/recall (§6); define a function; insert `pfact(` |
| MTH (Trig) | sinh, cosh, tanh, sinh-1, cosh-1, tanh-1, sec, csc, cot, sec-1, csc-1, cot-1 | Insert the function name with `(` |
| CAS | d/dx, int, simplify, expand, factor | Run the CAS operation on the entry line and switch to the CAS tab (§8) |
| GRAPH | Plot, Roots, Zoom+, Zoom−, Reset | Plot the entry as `y = f(x)`; find roots of all plots (markers on the x-axis); zoom in/out about the centre; reset the view (§9) |
| PRG (Programs) | Define, Run, Save, Load, Autosave | Define/run a program (§10); save/load the workspace (§11) |
| CONST | pi, e, c, h, hbar, G, kB, qe, NA, eps0, mu0, me | Insert the constant's name; ENTER evaluates it. Hover for the full name. |

## 4. Keyboard

The physical keyboard mirrors the keypad when no text field has focus:

- Digits, `.`, `+`, `−`, `/`, `=`, `:`, `,`, `'`, space, `Enter`,
  `Backspace`, `Delete`, `Esc` (clears the entry).
  `Backspace` deletes the character before the cursor (or drops the
  stack top when the entry is empty); `Delete` deletes the character
  at the cursor (or drops the stack top when the entry is empty).
- Letters type lowercase, or uppercase when Shift is held or alpha
  mode is on (one-shot alpha turns off after one letter).
- `Shift+8` = `*`, `Shift+7` = `/`, `Shift+9` = `(`, `Shift+0` = `)`,
  `Shift+1`…`Shift+5` = `! @ # $ %`, `Shift+'` = `"`; `^`, `{`, `}`
  type directly.
- Arrow keys: with a non-empty entry, `←`/`→` move the cursor and
  `↑`/`↓` jump to the start/end. With an empty entry on the Graph
  tab, they pan the viewport by 10%.
- `Ctrl+V` pastes clipboard text into the entry at the cursor
  (control characters such as newlines are stripped).

## 5. Expressions and numbers

- Precedence: `^` binds tightest (right-associative), then unary
  minus (so `-2^2` is `-(2^2)`), then `*` `/`, then `+` `−`.
  Parentheses override.
- Implicit multiplication: `2x`, `2(x + 1)`, `3pi`, `sin(x)cos(x)`
  all work. Commas are optional inside matrix literals.
- Numbers may be integers, decimals, or scientific notation
  (`1.5E-3`). Fractions are written as divisions: `1/3`.
- **Exactness:** integer and fraction arithmetic stays exact as a
  rational number (`1/3 + 1/6` gives `1/2`). Irrational operations
  (`sqrt(2)`, `sin(1)`, …) produce a high-precision decimal (`Real`)
  printed at the current precision.
- **MODES tab:** angle mode **Radians** (default) or **Degrees**;
  precision **Double** (f64), **25**, **34** (default), **50**, or
  **100** digits. Changing precision affects new evaluations.
- `pi` and `e` are constants. Physical constants (reserved names,
  not variables): `c`, `h`, `hbar`, `G`, `kB`, `qe`, `NA`, `eps0`,
  `mu0`, `me` (CODATA 2018; `c`, `h`, `kB`, `qe`, `NA` exact by SI
  definition).

## 6. Variables and user functions

- **STO:** type a variable name in the entry line, press STO. The
  stack top is stored under that name; the stack is left unchanged.
- **RCL:** type a name, press RCL to push its value.
- **Define a function:** type `f(x) = x ^ 2` in the entry line and
  press DEF (or the VAR-menu DEFINE). Parameters shadow globals.
  Call it as `f(3)`.
- **DEF** dispatches on the entry: containing `=` defines a
  function; containing `:` defines a program (§10); anything else
  reports what was expected.

## 7. Built-in functions

Trig and hyperbolic (angle mode applies to trig and its inverses):

`sin`, `cos`, `tan`, `sec`, `csc`, `cot`, `asin`, `acos`, `atan`,
`arcsec`, `arccsc`, `arccot`, `sinh`, `cosh`, `tanh`, `asinh`,
`acosh`, `atanh`

Other math:

| Function | Meaning |
|---|---|
| `exp(x)`, `ln(x)`, `log10(x)`, `sqrt(x)`, `abs(x)` | exponential, natural log, base-10 log, square root, absolute value |
| `real(x)` | force a numeric value into high-precision decimal (`Real`) form |
| `round(x)`, `round(x, n)` | nearest integer, or `n` decimal places (negative `n` rounds to tens/hundreds); ties away from zero |
| `floor(x)`, `ceil(x)`, `trunc(x)` | greatest integer ≤ `x`, smallest integer ≥ `x`, integer part toward zero |
| `sign(x)`, `ipart(x)`, `fpart(x)` | −1/0/1; integer part toward zero; fractional part |
| `remainder(a, b)`, `mod(a, b)` | `a − b·floor(a/b)` (sign of divisor) |
| `lpn1(x)` | `ln(1 + x)`, accurate near 0 |
| `root(x, n)` | n-th root (negative `x` only for odd `n`) |
| `frac(x)` | best rational approximation, denominator ≤ 1000 |
| `percent(x, y)`, `pctchg(new, old)` | `x·y/100`; `(new − old)/old·100` |
| `min(...)`, `max(...)` | smallest / largest of 2+ numeric arguments |
| `npr(n, r)`, `ncr(n, r)` (aliases `perm`, `comb`) | permutations / combinations, exact, `0 ≤ r ≤ n ≤ 200` |
| `rand()`, `rand(seed)` | uniform in `[0, 1)`; `rand(seed)` reseeds for reproducibility |
| `randInt(min, max)`, `randNorm(mu, sigma)`, `randBinom(n, p)` | random integer (inclusive), normal, and binomial samples |
| `log(x)`, `log(x, base)` | natural log, or log to the given base (rewritten to `ln` when parsed; in programs it is the natural log only) |
| `factorial(n)`, `gcd(a, b)`, `lcm(a, b)`, `prime(n)`, `pfact(n)` | factorial, greatest/least common divisor, primality test (returns `true`/`false`), prime factorization (as a single-row matrix) |
| `sum(...)`, `product(...)`, `mean(...)`, `median(...)`, `variance(...)`, `stddev(...)` | statistics over any number of arguments (`variance`/`stddev` are population: divide by `n`) |
| `normpdf(x)`, `normcdf(x)` | standard normal density / cumulative (mean 0, σ 1) |
| `binompmf(k, n, p)`, `poissonpmf(k, lambda)` | binomial / Poisson probabilities |
| `gamma(x)`, `digamma(x)`, `erf(x)`, `erfi(x)`, `ei(x)`, `ci(x)`, `si(x)`, `fresnelc(x)`, `fresnels(x)`, `lambertw(x)` | special functions (principal branch for `lambertw`; poles such as `gamma(0)` are errors) |
| `normpdf(x)`, `normpdf(x, mu, sigma)`, `normcdf(x)`, `normcdf(x, mu, sigma)`, `invNorm(p)`, `invNorm(p, mu, sigma)` | normal density / CDF / inverse CDF |
| `binomcdf(n, p, x)`, `poissoncdf(lambda, x)`, `geometpdf(p, k)`, `geometcdf(p, k)`, `expcdf(lambda, x)`, `invExp(p, lambda)` | binomial, Poisson, geometric, exponential distributions |
| `tcdf(x, df)`, `invT(p, df)`, `chi2cdf(x, df)`, `invChi2(p, df)` | Student's t and chi-square distributions |
| `j0(x)`, `j1(x)`, `y0(x)`, `y1(x)` | Bessel functions of the first and second kind (Y of non-positive argument is an error) |
| `fnInt("expr", a, b)`, `nDeriv("expr", x)`, `fMin("expr", a, b)`, `fMax("expr", a, b)` | numeric definite integral, derivative, and extremum (expression as a string, variable `x`) |
| `npv(rate, cf0, cf1, …)`, `irr(cf0, cf1, …)` | net present value / internal rate of return (rate as a decimal) |
| `pmt(principal, rate, n)`, `fv(principal, rate, n)`, `pv(payment, rate, n)` | level payment, lump-sum future value, annuity present value |
| `dms(d, m, s)`, `todms(x)` | decimal degrees from degrees/minutes/seconds; `D°MM'SS"` text |
| `list(...)`, `length`, `get`, `put`, `append`, `concat`, `sort`, `reverse`, `seq("expr", a, b, step)` | one-dimensional lists `{1, 2, 3}` (1-based indexing); `sum`/`mean`/`min`/`max`/… accept a single list |
| `linreg`, `quadreg`, `expreg`, `lnreg`, `logreg`, `powreg` | regressions on two lists, returning a single-row matrix of coefficients (plus `r`, `r²` for `linreg`) |
| `ztest(mu0, sigma, xs)`, `ttest(mu0, xs)`, `chisqtest(observed, expected)` | hypothesis tests returning `[statistic, p-value]` (plus `df` for `ttest`/`chisqtest`) |
| `tobase(n, base)`, `frombase(text, base)` | integer ↔ digit string, bases 2–36 |
| `band`, `bor`, `bxor`, `bnot`, `shl`, `shr` | bitwise operations on integers (shifts 0–63) |
| `complex(a, b)`, `re(z)`, `im(z)`, `conj(z)` | complex numbers |
| `convert(amount, "from", "to")` | unit conversion, e.g. `convert(1, "km", "m")` → `1000` |

Matrices (see §7.1): `det`, `inv`, `transpose`, `trace`, `identity`, `dim`, `row`, `col`, `eigenvalues`.

The LOG key inserts `log10(` and its `f` shift inserts `ln(`; type
`log` for the natural log (or `log(x, base)` for another base).

### 7.1 Matrices

Literals: `[[1, 2], [3, 4]]` (commas optional, so `[[1 2] [3 4]]`
works too); `{1, 2}` is a single-row matrix. `+`, `−`, `*`, and
scalar × matrix stay exact when every entry is rational. `det` and
`inv` use floating-point elimination, so their results print with
trailing decimals (e.g. `-2.0000000000000000000000000000000000`).
Ragged matrices and dimension mismatches are errors.

## 8. Units

Write a unit as a suffix on a number: `5_km`, `500_m`, `25_C`.
Supported units:

| Dimension | Units |
|---|---|
| Length | mm, cm, m, km, in, ft, yd, mi |
| Mass | mg, g, kg, t, oz, lb |
| Time | ms, s, min, h, d |
| Energy | J, kJ, cal, kcal, Wh |
| Volume | mL, L, floz, cup, pt, qt, gal |
| Temperature | K, C, F |

Units of the same dimension add and convert exactly; compound units
such as `m/s` and `kg*m/s^2` work. Temperature is affine
(`25_C` is not `25` kelvin-scaled). Unknown units are errors.
`convert` (§7) converts between units of the same dimension.

The **UNIT** key (top row) opens the **Units tab**: pick a dimension
(Length, Mass, Time, Energy, Volume, Temperature), an amount, and
from/to units, then press **Convert** (or Enter). Results are shown
as decimals at the current precision, unlike entry-line `convert`,
which keeps exact fractions. Incompatible units and bad amounts
report an error instead of a result.

## 9. CAS

Two ways in: the **CAS soft menu** (d/dx, int, simplify, expand,
factor — operates on the entry line), or the **CAS tab**, which adds:

- **Variable** selector: `x`, `y`, `z`, `t` (used by d/dx, int,
  solve, limits, series).
- **ineq**: solve an inequality such as `x ^ 2 - 4 > 0` (also `<`,
  `>=`, `<=`); returns solution intervals, unbounded ends shown as
  `-inf` / `inf`. Always solves for `x`, ignoring the variable
  selector.
- **solve**: solve an expression (`x ^ 2 - 4`) or an equation
  (`x ^ 2 = 4`) for the selected variable. Trig/exp/ln equations
  give principal solutions; polynomials of degree ≥ 3 use a
  numerical method and may return complex roots.
- **limit x→0**, **limit x→0+**, **limit x→0−**, **limit x→inf**:
  limits at 0 (two-sided/one-sided) and at infinity. Divergent
  limits report `inf` / `-inf`.
- **series**: Taylor series with a centre and term count (defaults
  centre `0`, 4 terms), shown with a `+ ...` remainder marker.
- **typeset** checkbox renders results with proper math typesetting
  (falling back to a built-in renderer if typesetting fails); the
  **LaTeX** button shows the result as LaTeX text instead.

The limit buttons are labelled `limit x→0` etc. but use the selected
variable. When the CAS-tab Expression field is empty, operations use
the entry line instead.

Honest limits: `simplify` does **not** factor plain polynomial sums
(`x^2 - 1` stays expanded — use `factor` for that); only genuine
quotients get common factors cancelled. `int` and `solve` cover a
broad but not exhaustive set of forms and report an error rather
than guessing when they cannot handle an expression.

## 10. Graphing

- Type a function of `x` and press **ENTER** (or GRAPH-menu **Plot**)
  to add it. The function stays in the entry line; duplicates are
  rejected. The Graph tab lists plots with their colours.
- Other curve types use a prefix, then ENTER or **Plot**:

  | Prefix | Form | Example |
  |---|---|---|
  | *(none)* / `function:` | `y = f(x)` | `x ^ 2 - 1` |
  | `parametric:` | `x(t), y(t)` | `parametric: cos(t), sin(t)` |
  | `polar:` | `r(t)` | `polar: 1 + sin(3 * t)` |
  | `implicit:` | `f(x, y) = 0` | `implicit: x ^ 2 + y ^ 2 - 1` |
  | `sequence:` | `a(n)` | `sequence: n ^ 2` |

  Parametric and polar curves use `t ∈ [0, 2π]`; sequences plot
  `n = 1..100`. Validation requires the driving variable(s):
  function (`x`), parametric (both `t`), implicit (`x` and `y`),
  sequence (`n`); a polar expression need only parse (a constant
  gives a circle).
- Drag the `x:` / `y:` range fields to set the viewport, or use the
  arrow keys / on-screen arrows to pan by 10%, **Zoom+**/**Zoom−**
  (halve/double the span about the centre), and **Reset** for the
  default `[-10, 10] × [-10, 10]`. **Clear plots** removes all plots.
- GRAPH-menu **Roots** finds roots of every plotted *function* in
  the current view and draws coloured markers on the x-axis;
  non-function plots are skipped. Panning, zooming, or resetting
  clears the markers. Hovering the graph shows the nearest sample
  point.

## 11. Programs

Programs are RPN routines: `name: <tokens...>`, whitespace separated.
Tokens: numbers, `+ - * / ^`, `NEG DUP DROP SWAP ENTER`,
`STO:name`, `RCL:name`, built-in function names, variable names,
string literals (`"yd"` or `'yd'`), comparisons (`=`, `<>`, `<`,
`<=`, `>`, `>=`), and control flow:

- `IF ... ELSE ... ENDIF` (condition popped from the stack)
- `REPEAT ... UNTIL` (repeat while the popped condition is false)
- `FOR name lo hi ... NEXT`

Every fixed-arity built-in is available as a token, popping its
arguments from the stack (last argument on top), including
`convert` (value, from-unit text, to-unit text). The variadic
`mean`/`variance`/`stddev`/`median`/`sum`/`product` take a
count-on-top convention: push the values, then push how many there
are, then the builtin name.

Define with the entry line (`name: 1 2 +`) via DEF or PRG-menu
Define; run by typing the name and pressing PRG-menu Run. Execution
is capped at 100,000 steps.

Example:

```
sum: 0 STO:sum FOR k 1 5 RCL:sum RCL:k + STO:sum NEXT
```

## 12. Saving and loading

- **SAVE** (key or PRG menu) writes the workspace to the Path field
  (default `workspace.json` in the current directory); **LOAD**
  restores it. Autosave writes the same file whenever state changes,
  at most once per second; the PRG-menu **Autosave** button forces
  an immediate save.
- Saved: stack, variables, functions, programs, plots, precision,
  and angle mode. Loading clears the entry line, shifts, and alpha
  state.
- A missing or corrupt file reports an error and leaves the current
  session untouched.

## 13. Limitations

- No 3D graphing, wireless, or exam modes.
- `det`/`inv` are floating-point (see §7.1).
- `simplify`, `int`, and `solve` are partial: unsupported forms
  produce an error rather than a best-effort answer.
- `lambertw` returns the principal branch only.
- `ON` does not power the calculator off or on; it is a status key.
- This manual covers the desktop app. The engine additionally
  exposes `eigenvalues`, `sums`/`products`, `solve_ode`, precise
  sampling, and curve intersections, which have no UI yet.

## 14. Troubleshooting

Errors appear in the status line and never destroy the entry line.

| Message | Meaning |
|---|---|
| `parse error at position N: …` | Malformed expression — check brackets, commas, and trailing operators. |
| `undefined variable: name` | A variable was used before STO (or, for `x`, the expression was plotted instead). |
| `undefined function: name` | No built-in or user function with that name. |
| `function name expects N argument(s), got M` | Wrong number of arguments. |
| `domain error: …` | Outside the function's domain: `sqrt(-1)`, `ln(0)`, `gamma(0)`, unknown unit, matrix dimension mismatch, … |
| `division by zero` | A divisor evaluated to zero. |
| `stack underflow` | An operation needs more stack values than are present. |
| `unsupported CAS operation: …` | The CAS cannot handle this form; try a different formulation. |
| `step limit exceeded` | A program ran past 100,000 steps (usually an infinite loop). |
| `io error: …` | Save/load failed (missing file, bad path, corrupt workspace). |

## 15. Equation library

The **EQNS** key (top row) opens the **Equations tab**: pick a
category — Math, Geometry, Trigonometry, Physics, Chemistry,
Finance, Statistics, Electrical, Fluids — and press an equation to
select it. One input field appears per variable the formula uses;
fill in values and press **Insert with values** to insert the
substituted expression, or **Insert as written** to keep variables
symbolic (blank fields stay symbolic either way). Press ENTER to
evaluate. Equations insert as expressions, not `=` statements, so
they evaluate rather than defining anything. (A few formulas use
uppercase variables — `A`/`B`/`C`, `H` — because bare `c` and `h`
are reserved for the speed of light and Planck constant.)
