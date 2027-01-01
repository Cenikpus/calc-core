//! Workspace persistence: save, load, and throttled autosave.

use super::*;
use calc_core::workspace::{load_workspace, save_workspace_with_sources};

impl CalcApp {
    pub(crate) fn autosave(&mut self, force: bool) {
        if !self.dirty && !force {
            return;
        }
        if !force && self.last_autosave.elapsed().as_secs() < 1 {
            return;
        }
        // Throttle attempts, not just successes: stamp the attempt
        // before I/O so a failing save is not retried every frame.
        self.last_autosave = Instant::now();
        self.autosave_attempts += 1;
        if save_workspace_with_sources(
            &self.path,
            &self.calc,
            &self.plot_strings(),
            &self.program_sources,
        )
        .is_ok()
        {
            self.dirty = false;
        }
    }

    fn plot_strings(&self) -> Vec<String> {
        self.plots
            .iter()
            .map(|p| format!("{}: {}", p.kind.prefix(), p.expr))
            .collect()
    }

    pub(crate) fn save(&mut self) {
        match save_workspace_with_sources(
            &self.path,
            &self.calc,
            &self.plot_strings(),
            &self.program_sources,
        ) {
            Ok(()) => {
                self.status = format!("Saved to {}", self.path);
                self.dirty = false;
            }
            Err(e) => self.status = format!("Error: {e}"),
        }
    }

    pub(crate) fn load(&mut self) {
        match load_workspace(&self.path) {
            Ok((calc, plots, sources)) => {
                self.calc = calc;
                self.program_sources = sources;
                self.entry.clear();
                self.entry_cursor = 0;
                self.root_markers.clear();
                self.shift = ShiftMode::None;
                self.alpha = AlphaMode::Off;
                self.dirty = false;
                self.plots = plots
                    .iter()
                    .filter_map(|s| {
                        super::actions::split_plot_prefix(s).map(|(kind, expr)| PlotEntry {
                            kind,
                            label: if kind == PlotKind::Function {
                                expr.clone()
                            } else {
                                s.clone()
                            },
                            expr,
                        })
                    })
                    .collect();
                self.status = format!("Loaded from {}", self.path);
            }
            Err(e) => self.status = format!("Error: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keypad::KeyAction;

    #[test]
    fn load_clears_entry_shift_and_alpha() {
        let path = std::env::temp_dir()
            .join(format!("calc-ui-load-test-{}.json", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let mut app = CalcApp {
            path: path.clone(),
            ..Default::default()
        };
        app.apply_key(KeyAction::Digit('7'));
        app.apply_key(KeyAction::Enter);
        app.save();
        app.entry = "99".to_string();
        app.shift = ShiftMode::F;
        app.alpha = AlphaMode::Locked;
        app.load();
        assert_eq!(app.entry, "");
        assert_eq!(app.shift, ShiftMode::None);
        assert_eq!(app.alpha, AlphaMode::Off);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn save_load_round_trips_all_plot_kinds() {
        let path = std::env::temp_dir()
            .join(format!("calc-ui-plots-test-{}.json", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let mut app = CalcApp {
            path: path.clone(),
            plots: vec![
                PlotEntry {
                    kind: PlotKind::Function,
                    label: "x ^ 2".to_string(),
                    expr: "x ^ 2".to_string(),
                },
                PlotEntry {
                    kind: PlotKind::Parametric,
                    label: "parametric: cos(t), sin(t)".to_string(),
                    expr: "cos(t), sin(t)".to_string(),
                },
                PlotEntry {
                    kind: PlotKind::Polar,
                    label: "polar: 1".to_string(),
                    expr: "1".to_string(),
                },
                PlotEntry {
                    kind: PlotKind::Implicit,
                    label: "implicit: x ^ 2 + y ^ 2 - 1".to_string(),
                    expr: "x ^ 2 + y ^ 2 - 1".to_string(),
                },
                PlotEntry {
                    kind: PlotKind::Sequence,
                    label: "sequence: n ^ 2".to_string(),
                    expr: "n ^ 2".to_string(),
                },
            ],
            ..Default::default()
        };
        app.save();
        let mut loaded = CalcApp {
            path: path.clone(),
            ..Default::default()
        };
        loaded.load();
        assert_eq!(loaded.plots.len(), 5, "status was {:?}", loaded.status);
        let kinds: Vec<PlotKind> = loaded.plots.iter().map(|p| p.kind).collect();
        assert_eq!(
            kinds,
            vec![
                PlotKind::Function,
                PlotKind::Parametric,
                PlotKind::Polar,
                PlotKind::Implicit,
                PlotKind::Sequence,
            ]
        );
        assert_eq!(loaded.plots[1].expr, "cos(t), sin(t)");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn autosave_throttles_failed_attempts() {
        let mut app = CalcApp {
            path: "no-such-dir-calc-ui-test/workspace.json".to_string(),
            ..Default::default()
        };
        app.last_autosave = Instant::now() - std::time::Duration::from_secs(2);
        app.dirty = true;
        app.autosave(false);
        assert_eq!(app.autosave_attempts, 1);
        assert!(app.dirty, "failed save must stay dirty");
        app.autosave(false);
        assert_eq!(
            app.autosave_attempts, 1,
            "second attempt within throttle window must not retry I/O"
        );
    }
}
