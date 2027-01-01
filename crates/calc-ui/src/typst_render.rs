//! Typeset rendering via the Typst engine: the expression is
//! converted to Typst math syntax, compiled to a page, rasterized
//! with `typst-render`, and displayed as an egui texture. Falls
//! back to the hand-rolled renderer when compilation fails.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use calc_core::expr::{BinOp, Constant, Expr};
use eframe::egui::{self, TextureHandle, TextureOptions, Ui, Vec2};
use typst::diag::{FileError, FileResult};
use typst::foundations::Bytes;
use typst::foundations::Datetime;
use typst::syntax::{FileId, Source};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};

/// Load every font file from the Windows system font directory.
/// Returns an empty vec on non-Windows platforms or when the
/// directory cannot be read.
fn load_system_fonts() -> Vec<Font> {
    #[cfg(windows)]
    {
        let Some(windir) = std::env::var_os("WINDIR") else {
            return Vec::new();
        };
        let mut fonts = Vec::new();
        if let Ok(entries) = std::fs::read_dir(std::path::Path::new(&windir).join("Fonts")) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                    continue;
                };
                if !matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc") {
                    continue;
                }
                if let Ok(bytes) = std::fs::read(&path) {
                    fonts.extend(Font::iter(Bytes::new(bytes)));
                }
            }
        }
        fonts
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Fonts and their book, loaded once: reading every file in
/// `%WINDIR%\Fonts` on each cache miss was the dominant cost of a
/// failed render.
pub fn cached_fonts() -> &'static (Vec<Font>, FontBook) {
    static FONTS: OnceLock<(Vec<Font>, FontBook)> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut fonts: Vec<Font> =
            Font::iter(Bytes::new(include_bytes!("../assets/DejaVuSans.ttf"))).collect();
        // Typst's default font stack (New Computer Modern, Libertinus
        // Serif, ...) is not embedded, so load system fonts as well.
        fonts.extend(load_system_fonts());
        let book = FontBook::from_fonts(&fonts);
        (fonts, book)
    })
}

fn failed_keys() -> &'static Mutex<HashSet<String>> {
    static FAILED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    FAILED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Whether `key` previously failed to compile, so the caller can
/// fall back immediately instead of retrying every frame.
pub fn typst_failed(key: &str) -> bool {
    failed_keys()
        .lock()
        .map(|set| set.contains(key))
        .unwrap_or(false)
}

pub fn mark_typst_failed(key: &str) {
    if let Ok(mut set) = failed_keys().lock() {
        set.insert(key.to_string());
    }
}

/// Escape `s` for interpolation inside a Typst string literal.
fn escape_typst_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out
}

fn is_valid_typst_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A name safe to interpolate as a Typst math identifier; anything
/// else degrades to a quoted `text(...)` instead of breaking the
/// compilation with a raw `"` or other metacharacter.
fn typst_identifier_or_text(name: &str) -> String {
    if is_valid_typst_identifier(name) {
        name.to_string()
    } else {
        format!("text(\"{}\")", escape_typst_string(name))
    }
}

struct MathWorld {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    source: Source,
}

impl World for MathWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    fn main(&self) -> FileId {
        self.source.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.source.id() {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(std::path::PathBuf::from("main.typ")))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.source.id() {
            Ok(Bytes::from_string(self.source.text().to_string()))
        } else {
            Err(FileError::NotFound(std::path::PathBuf::from("main.typ")))
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<typst::foundations::Duration>) -> Option<Datetime> {
        None
    }
}

/// Convert an `Expr` to Typst math syntax.
pub fn to_typst_math(expr: &Expr) -> String {
    match expr {
        Expr::Number(n) => match n.to_string().split_once('/') {
            Some((num, den)) => format!("frac({num}, {den})"),
            None => n.to_string(),
        },
        Expr::Variable(name) => typst_identifier_or_text(name),
        Expr::Constant(Constant::Pi) => "pi".to_string(),
        Expr::Constant(Constant::E) => "e".to_string(),
        Expr::Constant(Constant::SpeedOfLight) => "c".to_string(),
        Expr::Constant(Constant::Planck) => "h".to_string(),
        Expr::Constant(Constant::ReducedPlanck) => "hbar".to_string(),
        Expr::Constant(Constant::Gravitational) => "G".to_string(),
        Expr::Constant(Constant::Boltzmann) => "k_B".to_string(),
        Expr::Constant(Constant::ElementaryCharge) => "q_e".to_string(),
        Expr::Constant(Constant::Avogadro) => "N_A".to_string(),
        Expr::Constant(Constant::VacuumPermittivity) => "varepsilon_0".to_string(),
        Expr::Constant(Constant::VacuumPermeability) => "mu_0".to_string(),
        Expr::Constant(Constant::ElectronMass) => "m_e".to_string(),
        Expr::Neg(operand) => match operand.as_ref() {
            Expr::BinOp { .. } => format!("-({})", to_typst_math(operand)),
            _ => format!("-{}", to_typst_math(operand)),
        },
        Expr::BinOp { op, lhs, rhs } => match op {
            BinOp::Add => format!(
                "{} + {}",
                to_typst_math_paren(lhs, *op, true),
                to_typst_math_paren(rhs, *op, false)
            ),
            BinOp::Sub => format!(
                "{} - {}",
                to_typst_math_paren(lhs, *op, true),
                to_typst_math_paren(rhs, *op, false)
            ),
            BinOp::Mul => {
                let l = to_typst_math_paren(lhs, *op, true);
                let r = to_typst_math_paren(rhs, *op, false);
                if juxtaposable(lhs, rhs) {
                    format!("{l}{r}")
                } else {
                    format!("{l} {r}")
                }
            }
            BinOp::Div => format!("frac({}, {})", to_typst_math(lhs), to_typst_math(rhs)),
            BinOp::Pow => format!(
                "{}^({})",
                to_typst_math_paren(lhs, *op, true),
                to_typst_math(rhs)
            ),
        },
        Expr::Call { name, args } => match name.as_str() {
            "sqrt" if args.len() == 1 => format!("sqrt({})", to_typst_math(&args[0])),
            "exp" if args.len() == 1 => format!("e^({})", to_typst_math(&args[0])),
            "abs" if args.len() == 1 => format!("|{}|", to_typst_math(&args[0])),
            "log10" if args.len() == 1 => format!("log_(10)({})", to_typst_math(&args[0])),
            "gamma" if args.len() == 1 => format!("Gamma({})", to_typst_math(&args[0])),
            _ => {
                if is_valid_typst_identifier(name) {
                    format!(
                        "{}({})",
                        name,
                        args.iter()
                            .map(to_typst_math)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                } else {
                    // An invalid call name cannot be a Typst function;
                    // render it as text rather than breaking the source.
                    typst_identifier_or_text(name)
                }
            }
        },
        Expr::Unit(amount, unit) => {
            format!(
                "{} text(\"{}\")",
                to_typst_math(amount),
                escape_typst_string(unit)
            )
        }
        Expr::Text(s) => format!("\"{}\"", escape_typst_string(s)),
        Expr::Matrix(rows) => {
            let body = rows
                .iter()
                .map(|row| row.iter().map(to_typst_math).collect::<Vec<_>>().join(", "))
                .collect::<Vec<_>>()
                .join("; ");
            format!("mat({body})")
        }
    }
}

fn juxtaposable(lhs: &Expr, rhs: &Expr) -> bool {
    let unit = |e: &Expr| {
        matches!(
            e,
            Expr::Variable(_)
                | Expr::Constant(_)
                | Expr::Call { .. }
                | Expr::BinOp {
                    op: BinOp::Add | BinOp::Sub | BinOp::Pow,
                    ..
                }
        )
    };
    if matches!(lhs, Expr::Number(_)) {
        unit(rhs)
    } else if matches!(rhs, Expr::Number(_)) {
        unit(lhs)
    } else {
        unit(lhs) && unit(rhs)
    }
}

fn to_typst_math_paren(expr: &Expr, parent: BinOp, is_left: bool) -> String {
    if needs_parens(expr, parent, is_left) {
        format!("({})", to_typst_math(expr))
    } else {
        to_typst_math(expr)
    }
}

fn needs_parens(child: &Expr, parent: BinOp, is_left: bool) -> bool {
    match child {
        Expr::BinOp { op, .. } => {
            let child_prec = op.precedence();
            let parent_prec = parent.precedence();
            if child_prec < parent_prec {
                return true;
            }
            if child_prec > parent_prec {
                return false;
            }
            match parent {
                BinOp::Pow => is_left,
                _ => !is_left,
            }
        }
        Expr::Neg(_) => parent == BinOp::Pow && is_left,
        _ => false,
    }
}

/// Compile and rasterize `expr` as Typst math. Returns
/// `(rgba bytes, width, height)` on success.
fn render_math_image(expr: &Expr) -> Option<(Vec<u8>, u32, u32)> {
    let math = to_typst_math(expr);
    let source_text = format!(
        "#set page(width: auto, height: auto, margin: 12pt)\n#set text(size: 22pt)\n${math}$"
    );
    let source = Source::detached(source_text);
    let (fonts, book) = cached_fonts();
    if fonts.is_empty() {
        return None;
    }
    let world = MathWorld {
        library: LazyHash::new(Library::builder().build()),
        book: LazyHash::new(book.clone()),
        fonts: fonts.clone(),
        source,
    };
    let compiled = typst::compile::<typst_layout::PagedDocument>(&world);
    let document = compiled.output.ok()?;
    let page = document.pages().first()?;
    let pixmap = typst_render::render(
        page,
        &typst_render::RenderOptions {
            pixel_per_pt: typst::utils::Scalar::new(3.0),
            render_bleed: false,
        },
    );
    Some((pixmap.data().to_vec(), pixmap.width(), pixmap.height()))
}

/// Upper bound on cached math textures; evict the oldest entry
/// (arbitrary first key) rather than growing without bound.
const MAX_MATH_CACHE: usize = 64;

/// Draw `expr` as a rasterized Typst rendering, caching textures by
/// source string. Returns `false` when compilation failed, so the
/// caller can fall back to the hand-rolled renderer.
pub fn draw_typst_math(
    ui: &mut Ui,
    expr: &Expr,
    cache: &mut HashMap<String, TextureHandle>,
) -> bool {
    let key = to_typst_math(expr);
    if typst_failed(&key) {
        return false;
    }
    if !cache.contains_key(&key) {
        let Some((rgba, w, h)) = render_math_image(expr) else {
            mark_typst_failed(&key);
            return false;
        };
        if cache.len() >= MAX_MATH_CACHE {
            if let Some(oldest) = cache.keys().next().cloned() {
                cache.remove(&oldest);
            }
        }
        let image = egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &rgba);
        let handle = ui.ctx().load_texture("math", image, TextureOptions::LINEAR);
        cache.insert(key.clone(), handle);
    }
    if let Some(handle) = cache.get(&key) {
        let [w, h] = handle.size();
        let (rect, _) = ui.allocate_exact_size(
            Vec2::new(w as f32 / 3.0, h as f32 / 3.0),
            egui::Sense::hover(),
        );
        ui.painter().image(
            handle.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use calc_core::parser::parse;

    #[test]
    fn render_fraction_not_clipped() {
        let expr = parse("6 * (x + 2 / 3)").unwrap();
        let (rgba, w, h) = render_math_image(&expr).unwrap();
        // Find rows/columns containing non-white pixels.
        let mut top = h;
        let mut bottom = 0;
        let mut left = w;
        let mut right = 0;
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                if rgba[i] < 250 || rgba[i + 1] < 250 || rgba[i + 2] < 250 {
                    top = top.min(y);
                    bottom = bottom.max(y);
                    left = left.min(x);
                    right = right.max(x);
                }
            }
        }
        eprintln!("pixmap {w}x{h} ink rows {top}..={bottom} cols {left}..={right}");
        assert!(top > 0, "ink touches top edge (clipped)");
        assert!(bottom + 1 < h, "ink touches bottom edge (clipped)");
        assert!(left > 0, "ink touches left edge (clipped)");
        assert!(right + 1 < w, "ink touches right edge (clipped)");
    }

    #[test]
    fn to_typst_math_escapes_text_and_names() {
        let text = Expr::Text("a\"b\\c\n".to_string());
        assert_eq!(to_typst_math(&text), "\"a\\\"b\\\\c\\n\"");

        let unit = Expr::Unit(
            Box::new(Expr::Number(
                calc_core::number::Rational::from_i64(5, 1).unwrap(),
            )),
            "m\"s".to_string(),
        );
        let out = to_typst_math(&unit);
        assert!(out.contains("text(\"m\\\"s\")"), "unit output was {out:?}");

        let call = Expr::Call {
            name: "f\"oo".to_string(),
            args: vec![],
        };
        let out = to_typst_math(&call);
        assert!(!out.contains("f\"oo"), "call output was {out:?}");

        let var = Expr::Variable("x\"".to_string());
        let out = to_typst_math(&var);
        assert!(!out.contains("x\""), "variable output was {out:?}");
    }

    #[test]
    fn typst_failed_negative_cache_roundtrip() {
        mark_typst_failed("unique-test-key-xyz-12345");
        assert!(typst_failed("unique-test-key-xyz-12345"));
        assert!(!typst_failed("unique-test-key-xyz-99999"));
    }

    #[test]
    fn cached_fonts_returns_same_instance() {
        let a = cached_fonts();
        let b = cached_fonts();
        assert!(std::ptr::eq(a, b), "fonts must be loaded once");
        assert!(!a.0.is_empty(), "embedded DejaVu must be present");
    }

    #[test]
    fn render_math_image_smoke() {
        for src in [
            "6 * (x + 2 / 3)",
            "28 * x ^ 6 + 9 * x ^ 2",
            "sin(x) / x",
            "sqrt(x ^ 2 + 1)",
            "1 / (x + 1)",
            "exp(x) + ln(x)",
            "[[1, 2], [3, 4]]",
        ] {
            let expr = parse(src).unwrap();
            let (rgba, w, h) =
                render_math_image(&expr).unwrap_or_else(|| panic!("render failed for {src}"));
            assert!(w > 0 && h > 0, "empty pixmap for {src}");
            // Ink pixels are darker than the white background.
            let ink = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[0] < 250 || px[1] < 250 || px[2] < 250)
                .count();
            assert!(ink > 0, "blank pixmap for {src}");
        }
    }
}
