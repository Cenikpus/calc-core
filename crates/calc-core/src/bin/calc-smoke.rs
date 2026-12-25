use calc_core::Calculator;
use std::io::{self, BufRead};

fn main() {
    let stdin = io::stdin();
    let mut calc = Calculator::new();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { continue };
        if line.trim().is_empty() {
            continue;
        }
        match calc.enter_expr(&line) {
            Ok(value) => println!("{value}"),
            Err(err) => eprintln!("Error: {err}"),
        }
    }
}
