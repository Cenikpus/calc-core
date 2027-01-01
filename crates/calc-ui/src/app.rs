//! Calculator application state and UI (layout B: keypad left,
//! graph/CAS/history right).

mod actions;
mod legend;
mod panels;
mod persistence;

use calc_core::eval::AngleMode;
use calc_core::expr::Expr;
use calc_core::graph::{Polyline, Viewport};
use calc_core::number::Precision;
use calc_core::stack::Calculator;
use eframe::egui;
use std::collections::BTreeMap;
use std::time::Instant;

use crate::keypad::{ShiftMode, SoftMenu};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Graph,
    Cas,
    History,
    Modes,
    Units,
    Equations,
}

/// Kind of curve a plot entry draws. The prefix form
/// (`"parametric: cos(t), sin(t)"`) is what users type and what
/// persistence stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotKind {
    Function,
    Parametric,
    Polar,
    Implicit,
    Sequence,
}

impl PlotKind {
    pub fn prefix(self) -> &'static str {
        match self {
            PlotKind::Function => "function",
            PlotKind::Parametric => "parametric",
            PlotKind::Polar => "polar",
            PlotKind::Implicit => "implicit",
            PlotKind::Sequence => "sequence",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlotEntry {
    pub kind: PlotKind,
    /// Definition as typed, e.g. `"parametric: cos(t), sin(t)"`
    /// (bare expression for function plots).
    pub label: String,
    /// Body after the prefix: one expression, or `"x, y"` for
    /// parametric plots.
    pub expr: String,
}

/// Outcome of flushing the entry line into the stack.
///
/// `Plotted` (an `x`-expression was plotted and the entry restored)
/// and `Failed` must not be treated as a successful push: callers
/// that then operate on the stack top would act on a stale value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlushOutcome {
    Empty,
    Evaluated,
    Plotted,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlphaMode {
    #[default]
    Off,
    OneShot,
    Locked,
}

pub struct CalcApp {
    pub calc: Calculator,
    pub entry: String,
    /// Byte index into `entry`, always on a char boundary. Insertions
    /// go at this position and advance it; arrow keys move it while
    /// the entry is non-empty.
    pub entry_cursor: usize,
    pub shift: ShiftMode,
    pub alpha: AlphaMode,
    pub soft_menu: SoftMenu,
    pub history: Vec<String>,
    pub tab: Tab,
    pub viewport: Viewport,
    pub plots: Vec<PlotEntry>,
    /// Root markers from the Graph menu's Roots action:
    /// (plot index, x-coordinate), drawn on the x-axis.
    pub root_markers: Vec<(usize, f64)>,
    pub cas_input: String,
    pub cas_result: String,
    pub cas_result_expr: Option<Expr>,
    pub typeset_math: bool,
    pub math_cache: std::collections::HashMap<String, eframe::egui::TextureHandle>,
    pub cas_var: String,
    pub series_center: String,
    pub series_terms: String,
    pub precision_digits: u32,
    pub angle_degrees: bool,
    pub units_amount: String,
    pub units_dimension: String,
    pub units_from: String,
    pub units_to: String,
    pub units_result: String,
    pub equations_category: String,
    pub equations_selected: Option<String>,
    pub equations_values: std::collections::BTreeMap<String, String>,
    pub path: String,
    pub status: String,
    pub program_sources: BTreeMap<String, String>,
    dirty: bool,
    last_autosave: Instant,
    graph_cache: std::collections::HashMap<String, Vec<Polyline>>,
    autosave_attempts: u32,
}

impl Default for CalcApp {
    fn default() -> Self {
        CalcApp {
            calc: Calculator::new(),
            entry: String::new(),
            entry_cursor: 0,
            shift: ShiftMode::None,
            alpha: AlphaMode::Off,
            soft_menu: SoftMenu::default(),
            history: Vec::new(),
            tab: Tab::default(),
            viewport: Viewport::default(),
            plots: Vec::new(),
            root_markers: Vec::new(),
            cas_input: String::new(),
            cas_result: String::new(),
            cas_result_expr: None,
            typeset_math: true,
            math_cache: std::collections::HashMap::new(),
            cas_var: "x".to_string(),
            series_center: "0".to_string(),
            series_terms: "4".to_string(),
            precision_digits: 34,
            angle_degrees: false,
            units_amount: "1".to_string(),
            units_dimension: "Length".to_string(),
            units_from: "m".to_string(),
            units_to: "km".to_string(),
            units_result: String::new(),
            equations_category: "Math".to_string(),
            equations_selected: None,
            equations_values: std::collections::BTreeMap::new(),
            path: "workspace.json".to_string(),
            status: "Ready".to_string(),
            program_sources: BTreeMap::new(),
            dirty: false,
            last_autosave: Instant::now(),
            graph_cache: std::collections::HashMap::new(),
            autosave_attempts: 0,
        }
    }
}

impl CalcApp {
    pub(crate) fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn set_precision(&mut self, digits: u32) {
        self.precision_digits = digits;
        self.calc.ctx.precision = if digits == 0 {
            Precision::Double
        } else {
            Precision::from_digits(digits).unwrap_or(Precision::DEFAULT)
        };
        self.mark_dirty();
    }

    pub fn set_angle_degrees(&mut self, degrees: bool) {
        self.angle_degrees = degrees;
        self.calc.ctx.angle_mode = if degrees {
            AngleMode::Degrees
        } else {
            AngleMode::Radians
        };
        self.mark_dirty();
    }

    /// Select a soft-menu page, applying the tab-switching rules in
    /// one place: CAS goes to the CAS tab, GRAPH to the Graph tab,
    /// and every other page leaves the tab unchanged.
    pub fn select_soft_menu(&mut self, menu: SoftMenu) {
        self.soft_menu = menu;
        match menu {
            SoftMenu::Cas => self.tab = Tab::Cas,
            SoftMenu::Graph => self.tab = Tab::Graph,
            _ => {}
        }
        self.mark_dirty();
    }
}

impl eframe::App for CalcApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::SidePanel::left("keypad")
            .resizable(true)
            .default_width(500.0)
            .min_width(500.0)
            .max_width(500.0)
            .frame(
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(28, 28, 28))
                    .inner_margin(egui::Margin::symmetric(8, 8)),
            )
            .show(ctx, |ui| self.keypad_panel(ui));
        egui::CentralPanel::default().show(ctx, |ui| {
            self.apply_keyboard(ui);
            self.right_panel(ui);
        });
        self.autosave(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_precision_updates_context() {
        let mut app = CalcApp::default();
        app.set_precision(50);
        assert_eq!(app.precision_digits, 50);
        assert_eq!(app.calc.ctx.precision, Precision::Digits(50));
    }

    #[test]
    fn set_precision_zero_is_double() {
        let mut app = CalcApp::default();
        app.set_precision(0);
        assert_eq!(app.precision_digits, 0);
        assert_eq!(app.calc.ctx.precision, Precision::Double);
    }

    #[test]
    fn set_angle_degrees_updates_context() {
        let mut app = CalcApp::default();
        app.set_angle_degrees(true);
        assert!(app.angle_degrees);
        assert_eq!(app.calc.ctx.angle_mode, AngleMode::Degrees);
        app.set_angle_degrees(false);
        assert!(!app.angle_degrees);
        assert_eq!(app.calc.ctx.angle_mode, AngleMode::Radians);
    }

    #[test]
    fn set_precision_and_angle_mark_dirty() {
        let mut app = CalcApp::default();
        app.set_precision(50);
        assert!(app.dirty, "set_precision must mark dirty");
        app.dirty = false;
        app.set_angle_degrees(true);
        assert!(app.dirty, "set_angle_degrees must mark dirty");
    }

    #[test]
    fn select_soft_menu_switches_tabs_consistently() {
        let mut app = CalcApp::default();
        app.select_soft_menu(SoftMenu::Graph);
        assert_eq!(app.soft_menu, SoftMenu::Graph);
        assert_eq!(app.tab, Tab::Graph);

        let mut app = CalcApp::default();
        app.select_soft_menu(SoftMenu::Trig);
        assert_eq!(app.soft_menu, SoftMenu::Trig);
        assert_eq!(app.tab, Tab::Graph, "Trig must leave tab unchanged");

        let mut app = CalcApp::default();
        app.select_soft_menu(SoftMenu::Cas);
        assert_eq!(app.tab, Tab::Cas);
    }
}
