//! Headless engine for the HP-48GX-style graphing calculator.
//!
//! No UI dependency: parsing, selectable-precision numerics, the RPN
//! stack machine, and (from later plans) CAS and graphing live here.

pub mod cas;
pub mod error;
pub mod eval;
pub mod expr;
pub mod graph;
pub mod number;
pub mod parser;
pub mod programs;
pub mod special;
pub mod stack;
pub mod units;
pub mod workspace;

pub use eval::Value;
pub use stack::Calculator;
