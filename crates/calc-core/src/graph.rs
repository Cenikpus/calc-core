//! Graphing: curve definitions and sampling to polylines.
//!
//! Sampling runs in `f64` (`eval_f64`) by default for speed, with
//! adaptive subdivision where the curve bends or jumps. The `*_precise`
//! entry points evaluate at the selected `Context` precision instead and
//! convert only the output coordinates to `f64` for display.

use crate::error::CalcError;
use crate::eval::{eval_f64, eval_with_bindings, AngleMode, Context, Env, Value};
use crate::expr::Expr;
use crate::number::{Precision, Real};
use std::collections::HashMap;

/// The axis range a curve is sampled over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub xmin: f64,
    pub xmax: f64,
    pub ymin: f64,
    pub ymax: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Viewport {
            xmin: -10.0,
            xmax: 10.0,
            ymin: -10.0,
            ymax: 10.0,
        }
    }
}

/// A curve to plot.
#[derive(Debug, Clone)]
pub enum Curve {
    /// `y = expr(x)`
    Function(Expr),
    /// `x = x(t)`, `y = y(t)` for `t` in `[tmin, tmax]`
    Parametric {
        x: Expr,
        y: Expr,
        tmin: f64,
        tmax: f64,
    },
    /// `r = expr(t)` for `t` in `[tmin, tmax]`
    Polar(Expr, f64, f64),
    /// `expr(x, y) = 0`
    Implicit(Expr),
    /// Points `(n, expr(n))` for `n = 1..=100`
    Sequence(Expr),
}

impl Curve {
    pub fn function(expr: Expr) -> Self {
        Curve::Function(expr)
    }

    pub fn parametric(x: Expr, y: Expr) -> Self {
        Curve::Parametric {
            x,
            y,
            tmin: 0.0,
            tmax: 2.0 * std::f64::consts::PI,
        }
    }

    pub fn polar(expr: Expr) -> Self {
        Curve::Polar(expr, 0.0, 2.0 * std::f64::consts::PI)
    }

    pub fn implicit(expr: Expr) -> Self {
        Curve::Implicit(expr)
    }

    pub fn sequence(expr: Expr) -> Self {
        Curve::Sequence(expr)
    }
}

/// A 2D point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// A connected run of points; discontinuities split curves into several.
pub type Polyline = Vec<Point>;

const INITIAL_INTERVALS: usize = 64;
const MAX_REFINE_DEPTH: u32 = 6;
const MAX_POINTS: usize = 4096;
const PARAMETRIC_POINTS: usize = 256;
const SEQUENCE_POINTS: usize = 100;

fn value_to_f64_local(v: &Value) -> Result<f64, CalcError> {
    match v {
        Value::Real(r) => Ok(r.to_f64_lossy()),
        Value::Rational(r) => Ok(r.to_real(Precision::Double).to_f64_lossy()),
        _ => Err(CalcError::DomainError(
            "non-numeric stored value".to_string(),
        )),
    }
}

/// `f64` bindings for every numeric variable in `env`, built once per
/// curve instead of once per sample.
fn f64_base_bindings(env: &Env) -> HashMap<String, f64> {
    let mut bindings = HashMap::new();
    for (name, value) in env.variables() {
        if let Ok(f) = value_to_f64_local(value) {
            bindings.insert(name.clone(), f);
        }
    }
    bindings
}

/// Bind `var` to `value` in a reusable bindings map, reusing the
/// existing entry (and its key allocation) when present.
fn insert_binding(bindings: &mut HashMap<String, f64>, var: &str, value: f64) {
    if let Some(slot) = bindings.get_mut(var) {
        *slot = value;
    } else {
        bindings.insert(var.to_string(), value);
    }
}

fn eval_at_f64(
    expr: &Expr,
    var: &str,
    value: f64,
    bindings: &mut HashMap<String, f64>,
    angle: AngleMode,
) -> Result<f64, CalcError> {
    insert_binding(bindings, var, value);
    eval_f64(expr, bindings, angle)
}

fn eval_at_precise(
    expr: &Expr,
    var: &str,
    value: f64,
    env: &Env,
    ctx: &Context,
) -> Result<f64, CalcError> {
    let real = Real::from_f64(value, ctx.precision)?;
    match eval_with_bindings(expr, env, ctx, &[(var, Value::Real(real))])? {
        Value::Real(r) => Ok(r.to_f64_lossy()),
        Value::Rational(r) => Ok(r.to_real(Precision::Double).to_f64_lossy()),
        _ => Err(CalcError::DomainError(
            "non-numeric value in graph expression".to_string(),
        )),
    }
}

/// A viewport must be finite and strictly ordered; degenerate or
/// inverted ranges would otherwise produce duplicate/reversed
/// samples instead of an error.
fn validate_viewport(vp: &Viewport) -> Result<(), CalcError> {
    if !vp.xmin.is_finite()
        || !vp.xmax.is_finite()
        || !vp.ymin.is_finite()
        || !vp.ymax.is_finite()
        || vp.xmin >= vp.xmax
        || vp.ymin >= vp.ymax
    {
        return Err(CalcError::DomainError(format!(
            "invalid viewport: xmin={} xmax={} ymin={} ymax={}",
            vp.xmin, vp.xmax, vp.ymin, vp.ymax
        )));
    }
    Ok(())
}

fn sample_function(
    expr: &Expr,
    vp: &Viewport,
    env: &Env,
    ctx: &Context,
    precise: bool,
) -> Result<Vec<Polyline>, CalcError> {
    validate_viewport(vp)?;
    // Build the shared `f64` bindings once and reuse the map for every
    // sample; the precise path borrows `env` via `eval_with_bindings`.
    let mut bindings = f64_base_bindings(env);
    let mut eval_x = |x: f64| -> Result<f64, CalcError> {
        if precise {
            eval_at_precise(expr, "x", x, env, ctx)
        } else {
            eval_at_f64(expr, "x", x, &mut bindings, ctx.angle_mode)
        }
    };
    let mut samples: Vec<(f64, Option<f64>)> = Vec::with_capacity(INITIAL_INTERVALS + 1);
    for i in 0..=INITIAL_INTERVALS {
        let x = vp.xmin + (vp.xmax - vp.xmin) * i as f64 / INITIAL_INTERVALS as f64;
        let y = eval_x(x).ok().filter(|y| y.is_finite());
        samples.push((x, y));
    }
    // Adaptive refinement: insert midpoints where the curve bends or jumps.
    let height = (vp.ymax - vp.ymin).abs().max(1e-12);
    let mut depth = 0u32;
    while depth < MAX_REFINE_DEPTH && samples.len() < MAX_POINTS {
        depth += 1;
        let mut next: Vec<(f64, Option<f64>)> = Vec::with_capacity(samples.len() * 2);
        let mut refined = false;
        for pair in samples.windows(2) {
            let (x0, y0) = pair[0];
            let (x1, y1) = pair[1];
            next.push(pair[0]);
            // Evaluate the midpoint exactly once: its value decides
            // whether refinement is needed and, if so, is the sample.
            let xm = 0.5 * (x0 + x1);
            let ym = eval_x(xm).ok().filter(|y| y.is_finite());
            let need = match (y0, y1, ym) {
                (Some(a), Some(b), Some(ym)) => {
                    (ym - 0.5 * (a + b)).abs() > 0.01 * height || (b - a).abs() > height
                }
                _ => true,
            };
            if need {
                refined = true;
                next.push((xm, ym));
            }
        }
        next.push(*samples.last().unwrap());
        samples = next;
        if !refined {
            break;
        }
    }
    // Build polylines, breaking on non-finite values and vertical jumps
    // across the x-axis (asymptotes), where the curve leaves the viewport.
    let mut polylines: Vec<Polyline> = Vec::new();
    let mut current: Polyline = Vec::new();
    let mut prev: Option<(f64, f64)> = None;
    for (x, y) in samples {
        match y {
            None => {
                if !current.is_empty() {
                    polylines.push(std::mem::take(&mut current));
                }
                prev = None;
            }
            Some(y) => {
                if let Some((_, py)) = prev {
                    // Break on any large jump (poles on either side),
                    // not only sign-changing ones.
                    if (y - py).abs() > 1.5 * height {
                        polylines.push(std::mem::take(&mut current));
                    }
                }
                current.push(Point { x, y });
                prev = Some((x, y));
            }
        }
    }
    if !current.is_empty() {
        polylines.push(current);
    }
    Ok(polylines)
}

fn sample_parameterized(
    f: &dyn Fn(f64) -> Result<(f64, f64), CalcError>,
    tmin: f64,
    tmax: f64,
) -> Vec<Polyline> {
    let mut polylines: Vec<Polyline> = Vec::new();
    let mut current: Polyline = Vec::new();
    for i in 0..=PARAMETRIC_POINTS {
        let t = tmin + (tmax - tmin) * i as f64 / PARAMETRIC_POINTS as f64;
        match f(t) {
            Ok((x, y)) if x.is_finite() && y.is_finite() => current.push(Point { x, y }),
            _ => {
                if !current.is_empty() {
                    polylines.push(std::mem::take(&mut current));
                }
            }
        }
    }
    if !current.is_empty() {
        polylines.push(current);
    }
    polylines
}

fn sample_sequence(
    expr: &Expr,
    env: &Env,
    ctx: &Context,
    precise: bool,
) -> Result<Vec<Polyline>, CalcError> {
    let mut bindings = f64_base_bindings(env);
    let mut points = Vec::new();
    for n in 1..=SEQUENCE_POINTS {
        let y = if precise {
            eval_at_precise(expr, "n", n as f64, env, ctx)
        } else {
            eval_at_f64(expr, "n", n as f64, &mut bindings, ctx.angle_mode)
        };
        if let Ok(y) = y {
            if y.is_finite() {
                points.push(Point { x: n as f64, y });
            }
        }
    }
    Ok(if points.is_empty() {
        Vec::new()
    } else {
        vec![points]
    })
}

/// Sample `curve` over `vp` using the fast `f64` path.
pub fn sample_curve(
    curve: &Curve,
    vp: &Viewport,
    env: &Env,
    ctx: &Context,
) -> Result<Vec<Polyline>, CalcError> {
    sample_curve_inner(curve, vp, env, ctx, false)
}

/// Sample `curve` over `vp`, evaluating at `ctx.precision` (output
/// coordinates are still `f64` for display).
pub fn sample_curve_precise(
    curve: &Curve,
    vp: &Viewport,
    env: &Env,
    ctx: &Context,
) -> Result<Vec<Polyline>, CalcError> {
    sample_curve_inner(curve, vp, env, ctx, true)
}

fn sample_curve_inner(
    curve: &Curve,
    vp: &Viewport,
    env: &Env,
    ctx: &Context,
    precise: bool,
) -> Result<Vec<Polyline>, CalcError> {
    match curve {
        Curve::Function(expr) => sample_function(expr, vp, env, ctx, precise),
        Curve::Parametric { x, y, tmin, tmax } => {
            // Borrow `env`/`ctx`/`expr` and reuse one bindings map
            // (behind a RefCell, since the closure is `Fn`) across
            // all samples instead of cloning `Env` per sample.
            let bindings = std::cell::RefCell::new(f64_base_bindings(env));
            Ok(sample_parameterized(
                &move |t| {
                    if precise {
                        let px = eval_at_precise(x, "t", t, env, ctx)?;
                        let py = eval_at_precise(y, "t", t, env, ctx)?;
                        Ok((px, py))
                    } else {
                        let mut bindings = bindings.borrow_mut();
                        let px = eval_at_f64(x, "t", t, &mut bindings, ctx.angle_mode)?;
                        let py = eval_at_f64(y, "t", t, &mut bindings, ctx.angle_mode)?;
                        Ok((px, py))
                    }
                },
                *tmin,
                *tmax,
            ))
        }
        Curve::Polar(expr, tmin, tmax) => {
            let bindings = std::cell::RefCell::new(f64_base_bindings(env));
            Ok(sample_parameterized(
                &move |t| {
                    let r = if precise {
                        eval_at_precise(expr, "t", t, env, ctx)?
                    } else {
                        let mut bindings = bindings.borrow_mut();
                        eval_at_f64(expr, "t", t, &mut bindings, ctx.angle_mode)?
                    };
                    let angle = if ctx.angle_mode == AngleMode::Degrees {
                        t.to_radians()
                    } else {
                        t
                    };
                    Ok((r * angle.cos(), r * angle.sin()))
                },
                *tmin,
                *tmax,
            ))
        }
        Curve::Implicit(expr) => sample_implicit(expr, vp, env, ctx, precise),
        Curve::Sequence(expr) => sample_sequence(expr, env, ctx, precise),
    }
}

fn implicit_value(
    expr: &Expr,
    x: f64,
    y: f64,
    bindings: &mut HashMap<String, f64>,
    env: &Env,
    ctx: &Context,
    precise: bool,
) -> f64 {
    // Evaluate expr(x, y) with both bindings; failure counts as no sign.
    if !precise {
        insert_binding(bindings, "x", x);
        insert_binding(bindings, "y", y);
        eval_f64(expr, bindings, ctx.angle_mode).unwrap_or(f64::NAN)
    } else {
        let x_real = Real::from_f64(x, ctx.precision)
            .unwrap_or_else(|_| Real::from_integer(0, ctx.precision));
        let y_real = Real::from_f64(y, ctx.precision)
            .unwrap_or_else(|_| Real::from_integer(0, ctx.precision));
        match eval_with_bindings(
            expr,
            env,
            ctx,
            &[("x", Value::Real(x_real)), ("y", Value::Real(y_real))],
        ) {
            Ok(Value::Real(r)) => r.to_f64_lossy(),
            Ok(Value::Rational(r)) => r.to_real(Precision::Double).to_f64_lossy(),
            _ => f64::NAN,
        }
    }
}

fn sample_implicit(
    expr: &Expr,
    vp: &Viewport,
    env: &Env,
    ctx: &Context,
    precise: bool,
) -> Result<Vec<Polyline>, CalcError> {
    validate_viewport(vp)?;
    const COLS: usize = 80;
    const ROWS: usize = 60;
    let xs: Vec<f64> = (0..=COLS)
        .map(|i| vp.xmin + (vp.xmax - vp.xmin) * i as f64 / COLS as f64)
        .collect();
    let ys: Vec<f64> = (0..=ROWS)
        .map(|j| vp.ymin + (vp.ymax - vp.ymin) * j as f64 / ROWS as f64)
        .collect();
    // values[j][i]
    let mut bindings = f64_base_bindings(env);
    let mut values: Vec<Vec<f64>> = Vec::with_capacity(ROWS + 1);
    for &y in &ys {
        let mut row = Vec::with_capacity(COLS + 1);
        for &x in &xs {
            row.push(implicit_value(expr, x, y, &mut bindings, env, ctx, precise));
        }
        values.push(row);
    }
    let mut segments: Vec<Polyline> = Vec::new();
    for j in 0..ROWS {
        for i in 0..COLS {
            let corners = [
                (xs[i], ys[j], values[j][i]),
                (xs[i + 1], ys[j], values[j][i + 1]),
                (xs[i + 1], ys[j + 1], values[j + 1][i + 1]),
                (xs[i], ys[j + 1], values[j + 1][i]),
            ];
            // Marching squares, linear interpolation on sign-changing edges.
            let mut crossings: Vec<Point> = Vec::new();
            for k in 0..4 {
                let (ax, ay, va) = corners[k];
                let (bx, by, vb) = corners[(k + 1) % 4];
                if va.is_finite() && vb.is_finite() && (va < 0.0) != (vb < 0.0) {
                    let t = va / (va - vb);
                    crossings.push(Point {
                        x: ax + t * (bx - ax),
                        y: ay + t * (by - ay),
                    });
                }
            }
            if crossings.len() == 2 {
                segments.push(vec![crossings[0], crossings[1]]);
            } else if crossings.len() >= 4 {
                segments.push(vec![crossings[0], crossings[1]]);
                segments.push(vec![crossings[2], crossings[3]]);
            }
        }
    }
    Ok(segments)
}

/// Find roots of `expr(x) = 0` in the viewport's x-range by scanning for
/// sign changes and bisecting.
///
/// Known limitation: this detects only sign changes, so
/// even-multiplicity (tangent) roots — where the function touches
/// zero without changing sign — are missed unless a sample lands
/// exactly on the root.
pub fn find_roots(
    expr: &Expr,
    vp: &Viewport,
    env: &Env,
    ctx: &Context,
) -> Result<Vec<f64>, CalcError> {
    find_roots_var(expr, "x", vp, env, ctx)
}

/// Find roots of `expr(var) = 0` over the viewport's x-range.
///
/// Known limitation: see [`find_roots`] — even-multiplicity
/// (tangent) roots without a sign change are missed.
pub fn find_roots_var(
    expr: &Expr,
    var: &str,
    vp: &Viewport,
    env: &Env,
    ctx: &Context,
) -> Result<Vec<f64>, CalcError> {
    validate_viewport(vp)?;
    const INTERVALS: usize = 200;
    let mut roots = Vec::new();
    let mut prev_x = vp.xmin;
    let mut bindings = f64_base_bindings(env);
    let mut prev_y = eval_at_f64(expr, var, prev_x, &mut bindings, ctx.angle_mode).ok();
    // A root exactly at the left boundary.
    if prev_y == Some(0.0) {
        roots.push(prev_x);
    }
    for i in 1..=INTERVALS {
        let x = vp.xmin + (vp.xmax - vp.xmin) * i as f64 / INTERVALS as f64;
        let y = eval_at_f64(expr, var, x, &mut bindings, ctx.angle_mode).ok();
        if let (Some(a), Some(b)) = (prev_y, y) {
            if a.is_finite() && b.is_finite() && a != 0.0 && (a < 0.0) != (b < 0.0) {
                let mut lo = prev_x;
                let mut hi = x;
                let mut flo = a;
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    match eval_at_f64(expr, var, mid, &mut bindings, ctx.angle_mode) {
                        Ok(fm) if fm.is_finite() => {
                            if fm == 0.0 {
                                lo = mid;
                                hi = mid;
                                break;
                            }
                            if (flo < 0.0) != (fm < 0.0) {
                                hi = mid;
                            } else {
                                lo = mid;
                                flo = fm;
                            }
                        }
                        _ => break,
                    }
                }
                let root = 0.5 * (lo + hi);
                // Reject poles: bisection converges to an asymptote
                // too, but there the residual stays large.
                if let Ok(residual) = eval_at_f64(expr, var, root, &mut bindings, ctx.angle_mode) {
                    let scale = a.abs().max(b.abs()).max(1.0);
                    if residual.abs() <= 1e-6 * scale
                        && !roots.iter().any(|r: &f64| (r - root).abs() < 1e-9)
                    {
                        roots.push(root);
                    }
                }
            } else if b == 0.0 && !roots.iter().any(|r: &f64| (r - x).abs() < 1e-9) {
                roots.push(x);
            }
        }
        prev_x = x;
        prev_y = y;
    }
    Ok(roots)
}

/// Find x-values in the viewport where functions `a` and `b` cross.
pub fn find_intersections(
    a: &Expr,
    b: &Expr,
    vp: &Viewport,
    env: &Env,
    ctx: &Context,
) -> Result<Vec<f64>, CalcError> {
    let diff = Expr::BinOp {
        op: crate::expr::BinOp::Sub,
        lhs: Box::new(a.clone()),
        rhs: Box::new(b.clone()),
    };
    find_roots(&diff, vp, env, ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    fn ctx() -> Context {
        Context::default()
    }

    fn vp() -> Viewport {
        Viewport::default()
    }

    #[test]
    fn parabola_contains_origin_and_endpoints() {
        let curve = Curve::function(parse("x ^ 2").unwrap());
        let lines = sample_curve(&curve, &vp(), &Env::new(), &ctx()).unwrap();
        assert!(!lines.is_empty());
        let all: Vec<Point> = lines.concat();
        assert!(all.iter().any(|p| p.x.abs() < 1e-9 && p.y.abs() < 1e-9));
        assert!(all
            .iter()
            .any(|p| (p.x - 10.0).abs() < 1e-9 && (p.y - 100.0).abs() < 1e-9));
    }

    #[test]
    fn reciprocal_splits_at_zero() {
        let curve = Curve::function(parse("1 / x").unwrap());
        let lines = sample_curve(&curve, &vp(), &Env::new(), &ctx()).unwrap();
        assert!(
            lines.len() >= 2,
            "expected split at asymptote, got {}",
            lines.len()
        );
        // No single polyline may cross x = 0 (the asymptote).
        for line in &lines {
            let signs: Vec<bool> = line.iter().map(|p| p.x > 0.0).collect();
            assert!(
                signs.iter().all(|s| *s) || signs.iter().all(|s| !*s),
                "polyline crosses the asymptote: {line:?}"
            );
        }
    }

    #[test]
    fn sine_sample_is_dense() {
        let mut v = vp();
        v.xmin = 0.0;
        v.xmax = 2.0 * std::f64::consts::PI;
        let curve = Curve::function(parse("sin(x)").unwrap());
        let lines = sample_curve(&curve, &v, &Env::new(), &ctx()).unwrap();
        assert!(lines.iter().map(Vec::len).sum::<usize>() >= 10);
    }

    #[test]
    fn parametric_circle_stays_on_unit_circle() {
        let curve = Curve::parametric(parse("cos(t)").unwrap(), parse("sin(t)").unwrap());
        let lines = sample_curve(&curve, &vp(), &Env::new(), &ctx()).unwrap();
        assert!(!lines.is_empty());
        for p in lines.concat() {
            assert!(
                (p.x * p.x + p.y * p.y - 1.0).abs() < 1e-9,
                "point {p:?} off circle"
            );
        }
    }

    #[test]
    fn polar_circle_stays_on_unit_circle() {
        let curve = Curve::polar(parse("1").unwrap());
        let lines = sample_curve(&curve, &vp(), &Env::new(), &ctx()).unwrap();
        for p in lines.concat() {
            assert!(
                (p.x * p.x + p.y * p.y - 1.0).abs() < 1e-9,
                "point {p:?} off circle"
            );
        }
    }

    #[test]
    fn sequence_points() {
        let curve = Curve::sequence(parse("n ^ 2").unwrap());
        let lines = sample_curve(&curve, &vp(), &Env::new(), &ctx()).unwrap();
        let first: Vec<&Point> = lines[0].iter().take(3).collect();
        assert_eq!(first[0].x, 1.0);
        assert_eq!(first[0].y, 1.0);
        assert_eq!(first[1].y, 4.0);
        assert_eq!(first[2].y, 9.0);
    }

    #[test]
    fn implicit_circle_segments_on_circle() {
        let curve = Curve::implicit(parse("x ^ 2 + y ^ 2 - 1").unwrap());
        let lines = sample_curve(&curve, &vp(), &Env::new(), &ctx()).unwrap();
        assert!(!lines.is_empty());
        for line in &lines {
            for p in line {
                // Marching squares on a 0.25 x 0.33 grid interpolates
                // linearly, so crossing points are within ~0.05 of r=1.
                assert!(
                    (p.x * p.x + p.y * p.y - 1.0).abs() < 0.05,
                    "point {p:?} off circle"
                );
            }
        }
    }

    #[test]
    fn poles_are_not_roots() {
        let roots = find_roots(
            &parse("1 / (x - 0.05)").unwrap(),
            &vp(),
            &Env::new(),
            &ctx(),
        )
        .unwrap();
        assert!(roots.is_empty(), "asymptote reported as root: {roots:?}");
        let roots = find_roots(&parse("x + 10").unwrap(), &vp(), &Env::new(), &ctx()).unwrap();
        assert_eq!(roots.len(), 1);
        assert!((roots[0] + 10.0).abs() < 1e-9);
    }

    #[test]
    fn roots_and_intersections() {
        let roots = find_roots(&parse("x ^ 2 - 4").unwrap(), &vp(), &Env::new(), &ctx()).unwrap();
        assert_eq!(roots.len(), 2);
        assert!((roots[0] + 2.0).abs() < 1e-9);
        assert!((roots[1] - 2.0).abs() < 1e-9);
        let inter = find_intersections(
            &parse("x").unwrap(),
            &parse("x ^ 2").unwrap(),
            &vp(),
            &Env::new(),
            &ctx(),
        )
        .unwrap();
        assert_eq!(inter.len(), 2);
        assert!((inter[0]).abs() < 1e-9);
        assert!((inter[1] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn sample_function_with_env_binding_keeps_roots_and_curve() {
        use crate::number::Rational;
        let mut env = Env::new();
        env.define_variable("k", Value::Rational(Rational::from_i64(4, 1).unwrap()));
        let curve = Curve::function(parse("x ^ 2 - k").unwrap());
        let fast = sample_curve(&curve, &vp(), &env, &ctx()).unwrap();
        let precise = sample_curve_precise(&curve, &vp(), &env, &ctx()).unwrap();
        let f = fast.concat();
        let p = precise.concat();
        assert_eq!(f.len(), p.len());
        for (a, b) in f.iter().zip(&p) {
            assert!((a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
        }
        // The sample grid does not land exactly on +-2, but samples
        // bracket both roots with small |y| near them.
        assert!(f
            .iter()
            .any(|pt| (pt.x - 2.0).abs() < 0.4 && pt.y.abs() < 1.5));
        assert!(f
            .iter()
            .any(|pt| (pt.x + 2.0).abs() < 0.4 && pt.y.abs() < 1.5));
        let roots = find_roots(&parse("x ^ 2 - k").unwrap(), &vp(), &env, &ctx()).unwrap();
        assert_eq!(roots.len(), 2);
        assert!((roots[0] + 2.0).abs() < 1e-9);
        assert!((roots[1] - 2.0).abs() < 1e-9);
    }

    fn bad_viewport(xmin: f64, xmax: f64, ymin: f64, ymax: f64) -> Viewport {
        Viewport {
            xmin,
            xmax,
            ymin,
            ymax,
        }
    }

    #[test]
    fn degenerate_viewport_is_domain_error() {
        let curve = Curve::function(parse("x ^ 2").unwrap());
        for vp in [
            bad_viewport(5.0, 5.0, -10.0, 10.0),    // zero width
            bad_viewport(10.0, -10.0, -10.0, 10.0), // inverted x
            bad_viewport(-10.0, 10.0, 3.0, 3.0),    // zero height
            bad_viewport(-10.0, 10.0, 10.0, -10.0), // inverted y
            bad_viewport(f64::NAN, 10.0, -10.0, 10.0),
            bad_viewport(-10.0, f64::INFINITY, -10.0, 10.0),
            bad_viewport(-10.0, 10.0, -10.0, f64::NEG_INFINITY),
        ] {
            assert!(
                sample_curve(&curve, &vp, &Env::new(), &ctx()).is_err(),
                "sample_curve must reject viewport {vp:?}"
            );
            assert!(
                sample_curve_precise(&curve, &vp, &Env::new(), &ctx()).is_err(),
                "sample_curve_precise must reject viewport {vp:?}"
            );
            assert!(
                find_roots(&parse("x").unwrap(), &vp, &Env::new(), &ctx()).is_err(),
                "find_roots must reject viewport {vp:?}"
            );
        }
        // A valid viewport still works.
        assert!(sample_curve(&curve, &vp(), &Env::new(), &ctx()).is_ok());
        assert!(find_roots(&parse("x").unwrap(), &vp(), &Env::new(), &ctx()).is_ok());
    }

    #[test]
    fn implicit_sampling_rejects_degenerate_viewport() {
        let curve = Curve::implicit(parse("x ^ 2 + y ^ 2 - 1").unwrap());
        assert!(sample_curve(
            &curve,
            &bad_viewport(1.0, 1.0, -1.0, 1.0),
            &Env::new(),
            &ctx()
        )
        .is_err());
        assert!(sample_curve(
            &curve,
            &bad_viewport(-1.0, 1.0, 1.0, 1.0),
            &Env::new(),
            &ctx()
        )
        .is_err());
        assert!(sample_curve(&curve, &vp(), &Env::new(), &ctx()).is_ok());
    }

    #[test]
    fn precise_sampling_matches_fast() {
        let curve = Curve::function(parse("x ^ 2").unwrap());
        let fast = sample_curve(&curve, &vp(), &Env::new(), &ctx()).unwrap();
        let precise = sample_curve_precise(&curve, &vp(), &Env::new(), &ctx()).unwrap();
        let f = fast.concat();
        let p = precise.concat();
        assert_eq!(f.len(), p.len());
        for (a, b) in f.iter().zip(&p) {
            assert!((a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
        }
    }
}
