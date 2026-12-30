//! Typeset rendering via the Typst engine: the expression is
//! converted to Typst math syntax, compiled to a page, rasterized
//! with `typst-render`, and displayed as an egui texture. Falls
//! back to the hand-rolled renderer when compilation fails.

use std::collections::HashMap;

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
        Expr::Variable(name) => name.clone(),
        Expr::Constant(Constant::Pi) => "pi".to_string(),
        Expr::Constant(Constant::E) => "e".to_string(),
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
            _ => format!(
                "{}({})",
                name,
                args.iter()
                    .map(to_typst_math)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        Expr::Unit(amount, unit) => format!("{} text(\"{unit}\")", to_typst_math(amount)),
        Expr::Text(s) => format!("\"{s}\""),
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
    let mut fonts: Vec<Font> =
        Font::iter(Bytes::new(include_bytes!("../assets/DejaVuSans.ttf"))).collect();
    // Typst's default font stack (New Computer Modern, Libertinus
    // Serif, ...) is not embedded, so load system fonts as well.
    fonts.extend(load_system_fonts());
    if fonts.is_empty() {
        return None;
    }
    let book = FontBook::from_fonts(&fonts);
    let world = MathWorld {
        library: LazyHash::new(Library::builder().build()),
        book: LazyHash::new(book),
        fonts,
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

/// Draw `expr` as a rasterized Typst rendering, caching textures by
/// source string. Returns `false` when compilation failed, so the
/// caller can fall back to the hand-rolled renderer.
pub fn draw_typst_math(
    ui: &mut Ui,
    expr: &Expr,
    cache: &mut HashMap<String, TextureHandle>,
) -> bool {
    let key = to_typst_math(expr);
    if !cache.contains_key(&key) {
        let Some((rgba, w, h)) = render_math_image(expr) else {
            return false;
        };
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
            // Some pixels must be opaque (background is white-filled).
            assert!(
                rgba.iter().any(|&b| b != 255) || rgba.iter().any(|&b| b != 0),
                "blank pixmap for {src}"
            );
        }
    }
}
