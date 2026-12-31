//! Computer algebra system: symbolic simplification, differentiation,
//! integration, solving, limits, series, and polynomial factorization.
//!
//! Works on the shared `Expr` AST. Polynomial arithmetic is exact over
//! `Rational`. Operations outside the supported table return
//! `CalcError::Unsupported` rather than a silently wrong answer.

pub mod common;
pub mod diff;
pub mod integrate;
pub mod limits;
pub mod poly;
pub mod simplify;
pub mod solve;

pub use diff::{differentiate, differentiate_with_angle};
pub use integrate::integrate;
pub use limits::{limit, limit_directional, series, series_with_angle, LimitDirection};
pub use poly::{expand, factor, poly_from_expr, poly_to_expr, Poly};
pub use simplify::simplify;
pub use solve::{
    eigenvalues, product_series, solve, solve_eq, solve_inequality, solve_ode, solve_symbolic,
    solve_with_angle, sum_series, Ineq, SolutionInterval, C64,
};
