//! Graphing: curve definitions and sampling to polylines.
//!
//! Sampling runs in `f64` (`eval_f64`) by default for speed, with
//! adaptive subdivision where the curve bends or jumps. The `*_precise`
//! entry points evaluate at the selected `Context` precision instead and
//! convert only the output coordinates to `f64` for display.

use crate::error::CalcError;
use crate::eval::{eval, eval_f64, AngleMode, Context, Env, Value};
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

fn eval_at(
    expr: &Expr,
    var: &str,
    value: f64,
    env: &Env,
    ctx: &Context,
    precise: bool,
) -> Result<f64, CalcError> {
    if !precise {
        let mut bindings = HashMap::new();
        for (name, value) in env.variables() {
            if let Ok(f) = value_to_f64_local(value) {
                bindings.insert(name.clone(), f);
            }
        }
        bindings.insert(var.to_string(), value);
        return eval_f64(expr, &bindings, ctx.angle_mode);
    }
    let mut child = env.clone();
    child.define_variable(var, Value::Real(Real::from_f64(value, ctx.precision)?));
    match eval(expr, &child, ctx)? {
        Value::Real(r) => Ok(r.to_f64_lossy()),
        Value::Rational(r) => Ok(r.to_real(Precision::Double).to_f64_lossy()),
        _ => Err(CalcError::DomainError(
            "non-numeric value in graph expression".to_string(),
        )),
    }
}

fn sample_function(
    expr: &Expr,
    vp: &Viewport,
    env: &Env,
    ctx: &Context,
    precise: bool,
) -> Result<Vec<Polyline>, CalcError> {
    let mut samples: Vec<(f64, Option<f64>)> = Vec::with_capacity(INITIAL_INTERVALS + 1);
    for i in 0..=INITIAL_INTERVALS {
        let x = vp.xmin + (vp.xmax - vp.xmin) * i as f64 / INITIAL_INTERVALS as f64;
        let y = eval_at(expr, "x", x, env, ctx, precise)
            .ok()
            .filter(|y| y.is_finite());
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
            let need = match (y0, y1) {
                (Some(a), Some(b)) => {
                    let xm = 0.5 * (x0 + x1);
                    match eval_at(expr, "x", xm, env, ctx, precise).ok() {
                        Some(ym) if ym.is_finite() => {
                            (ym - 0.5 * (a + b)).abs() > 0.01 * height || (b - a).abs() > height
                        }
                        _ => true,
                    }
                }
                _ => true,
            };
            if need {
                refined = true;
                let xm = 0.5 * (x0 + x1);
                let ym = eval_at(expr, "x", xm, env, ctx, precise)
                    .ok()
                    .filter(|y| y.is_finite());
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
    let mut points = Vec::new();
    for n in 1..=SEQUENCE_POINTS {
        if let Ok(y) = eval_at(expr, "n", n as f64, env, ctx, precise) {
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
            let (x_expr, y_expr) = (x.clone(), y.clone());
            let (env, ctx) = (env.clone(), *ctx);
            Ok(sample_parameterized(
                &move |t| {
                    let px = eval_at(&x_expr, "t", t, &env, &ctx, precise)?;
                    let py = eval_at(&y_expr, "t", t, &env, &ctx, precise)?;
                    Ok((px, py))
                },
                *tmin,
                *tmax,
            ))
        }
        Curve::Polar(expr, tmin, tmax) => {
            let (expr, env, ctx) = (expr.clone(), env.clone(), *ctx);
            Ok(sample_parameterized(
                &move |t| {
                    let r = eval_at(&expr, "t", t, &env, &ctx, precise)?;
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

fn implicit_value(expr: &Expr, x: f64, y: f64, env: &Env, ctx: &Context, precise: bool) -> f64 {
    // Evaluate expr(x, y) with both bindings; failure counts as no sign.
    if !precise {
        let mut bindings = HashMap::new();
        for (name, value) in env.variables() {
            if let Ok(f) = value_to_f64_local(value) {
                bindings.insert(name.clone(), f);
            }
        }
        bindings.insert("x".to_string(), x);
        bindings.insert("y".to_string(), y);
        eval_f64(expr, &bindings, ctx.angle_mode).unwrap_or(f64::NAN)
    } else {
        let mut child = env.clone();
        child.define_variable(
            "x",
            Value::Real(
                Real::from_f64(x, ctx.precision)
                    .unwrap_or_else(|_| Real::from_integer(0, ctx.precision)),
            ),
        );
        child.define_variable(
            "y",
            Value::Real(
                Real::from_f64(y, ctx.precision)
                    .unwrap_or_else(|_| Real::from_integer(0, ctx.precision)),
            ),
        );
        match eval(expr, &child, ctx) {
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
    const COLS: usize = 80;
    const ROWS: usize = 60;
    let xs: Vec<f64> = (0..=COLS)
        .map(|i| vp.xmin + (vp.xmax - vp.xmin) * i as f64 / COLS as f64)
        .collect();
    let ys: Vec<f64> = (0..=ROWS)
        .map(|j| vp.ymin + (vp.ymax - vp.ymin) * j as f64 / ROWS as f64)
        .collect();
    // values[j][i]
    let mut values: Vec<Vec<f64>> = Vec::with_capacity(ROWS + 1);
    for &y in &ys {
        let mut row = Vec::with_capacity(COLS + 1);
        for &x in &xs {
            row.push(implicit_value(expr, x, y, env, ctx, precise));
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
pub fn find_roots(
    expr: &Expr,
    vp: &Viewport,
    env: &Env,
    ctx: &Context,
) -> Result<Vec<f64>, CalcError> {
    find_roots_var(expr, "x", vp, env, ctx)
}

/// Find roots of `expr(var) = 0` over the viewport's x-range.
pub fn find_roots_var(
    expr: &Expr,
    var: &str,
    vp: &Viewport,
    env: &Env,
    ctx: &Context,
) -> Result<Vec<f64>, CalcError> {
    const INTERVALS: usize = 200;
    let mut roots = Vec::new();
    let mut prev_x = vp.xmin;
    let mut prev_y = eval_at(expr, var, prev_x, env, ctx, false).ok();
    // A root exactly at the left boundary.
    if prev_y == Some(0.0) {
        roots.push(prev_x);
    }
    for i in 1..=INTERVALS {
        let x = vp.xmin + (vp.xmax - vp.xmin) * i as f64 / INTERVALS as f64;
        let y = eval_at(expr, var, x, env, ctx, false).ok();
        if let (Some(a), Some(b)) = (prev_y, y) {
            if a.is_finite() && b.is_finite() && a != 0.0 && (a < 0.0) != (b < 0.0) {
                let mut lo = prev_x;
                let mut hi = x;
                let mut flo = a;
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    match eval_at(expr, var, mid, env, ctx, false) {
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
                if let Ok(residual) = eval_at(expr, var, root, env, ctx, false) {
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
