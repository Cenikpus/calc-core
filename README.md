# MagiCalc

A desktop graphing calculator in the HP-48GX tradition, written in
Rust. RPN stack entry with an algebraic expression line, exact rational
arithmetic at selectable precision, a CAS (differentiate, integrate,
simplify, expand, factor, solve, limits, series), function graphing,
units, matrices, complex numbers, and RPN stack programs.

## Build and run

Requires a Rust toolchain (edition 2024 workspace).

```sh
cargo build --release -p calc-ui
./target/release/calc-ui.exe        # Windows
./target/release/calc-ui            # Linux / macOS (untested)
```

The window opens at 1100×920 with the keypad on the left and the
Graph / CAS / History / MODES pane on the right.

There is also a small line-oriented smoke binary for the engine:

```sh
printf '2 + 3 * 4\n1/3 + 1/6\n' | cargo run -q -p calc-core --bin calc-smoke
```

## Documentation

- [User manual](docs/USER_MANUAL.md) — keypad, stack, expressions,
  functions, CAS, graphing, programs, units, and saving.

## Project layout

| Crate | Contents |
|---|---|
| `crates/calc-core` | Headless engine: parser, evaluator, RPN stack, CAS, graphing, programs, units, persistence |
| `crates/calc-ui` | `eframe`/`egui` desktop app: HP-48SX-style keypad, panes, Typst typesetting of CAS results |

## Tests

```sh
cargo test --workspace
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
```

## License

MagiCalc is released under the [MIT License](LICENSE).

The embedded DejaVu Sans font (`crates/calc-ui/assets/DejaVuSans.ttf`)
is under the Bitstream Vera License.
