//! First-class deterministic verification for [`TritonApp`] and
//! [`TritonMultiWindowApp`] applications (e.g. `triton-demo`, `crucible`).
//!
//! Built on [`triton_engine::verify`], this module lets any downstream desktop
//! application verify its entire UI in 3 lines of `cargo test` — across themes,
//! responsive size classes, exhaustive control sweeps, overlay & layered Escape
//! contracts, keyboard focus traversal, scroll physics, and seeded chaos
//! exploration with automatic shrinking:
//!
//! ```ignore
//! use triton_kit::verify::{KitVerifyConfig, verify_triton_app};
//!
//! #[test]
//! fn app_passes_triton_verification() {
//!     verify_triton_app(|| MyApp::new(), KitVerifyConfig::default()).assert_passed();
//! }
//! ```

#![forbid(unsafe_code)]

use crate::app_window::{
    ApplicationHost, LiveThemeWatcher, MultiWindowHost, TritonApp, TritonMultiWindowApp,
};
use crate::theme::Theme;

pub use triton_engine::verify::{
    ContractFailure, SimAction, VerifyConfig, VerifyReport, ViewportProfile, format_replay_token,
    parse_replay_token, verify_desktop_app, verify_multi_window_app, verify_shell_app,
};

/// Verification profile for [`TritonApp`] / [`TritonMultiWindowApp`].
#[derive(Debug, Clone)]
pub struct KitVerifyConfig {
    /// Underlying engine verification settings (viewports, chaos runs/steps,
    /// hover-jump tolerance, diagnostic PNG dir, replay token, rule ignores).
    pub engine: VerifyConfig,
    /// Themes to verify the app under (defaults to Dark + Light).
    pub themes: Vec<(&'static str, Theme)>,
    /// Whether to run with `reduce_motion = false` (default) or `true`.
    pub reduce_motion: bool,
}

impl Default for KitVerifyConfig {
    fn default() -> Self {
        Self {
            engine: VerifyConfig::default(),
            themes: vec![("dark", Theme::dark()), ("light", Theme::light())],
            reduce_motion: false,
        }
    }
}

impl KitVerifyConfig {
    /// Fast smoke profile (Dark theme only, fewer chaos runs) for tight loops.
    pub fn fast() -> Self {
        Self {
            engine: VerifyConfig::fast(),
            themes: vec![("dark", Theme::dark())],
            reduce_motion: false,
        }
    }

    /// Deep CI / nightly profile (Dark + Light, 40 chaos runs × 80 steps, 4K@2x).
    pub fn thorough() -> Self {
        Self {
            engine: VerifyConfig::thorough(),
            themes: vec![("dark", Theme::dark()), ("light", Theme::light())],
            reduce_motion: false,
        }
    }

    #[must_use]
    pub fn with_engine(mut self, engine: VerifyConfig) -> Self {
        self.engine = engine;
        self
    }

    #[must_use]
    pub fn with_themes(mut self, themes: Vec<(&'static str, Theme)>) -> Self {
        self.themes = themes;
        self
    }

    #[must_use]
    pub fn with_reduce_motion(mut self, reduce_motion: bool) -> Self {
        self.reduce_motion = reduce_motion;
        self
    }
}

fn run_themed<F>(config: KitVerifyConfig, mut run_for_theme: F) -> VerifyReport
where
    F: FnMut(Theme, bool, VerifyConfig) -> VerifyReport,
{
    let mut aggregate = VerifyReport::default();
    let themes = if config.themes.is_empty() {
        vec![("dark", Theme::dark())]
    } else {
        config.themes
    };

    for (theme_name, theme) in themes {
        let mut engine_cfg = config.engine.clone();
        if let Some(dir) = &engine_cfg.diagnostic_dir {
            engine_cfg.diagnostic_dir = Some(dir.join(theme_name));
        }
        let sub_report = run_for_theme(theme, config.reduce_motion, engine_cfg);
        aggregate.merge(theme_name, sub_report);
    }

    aggregate
}

/// Verify any single-window [`TritonApp`] across configured themes, viewports,
/// exhaustive interactive sweeps, overlays, keyboard focus, scroll physics, and
/// deterministic chaos fuzzing with automatic shrinking.
pub fn verify_triton_app<A, F>(mut factory: F, config: KitVerifyConfig) -> VerifyReport
where
    A: TritonApp,
    F: FnMut() -> A,
{
    run_themed(config, |theme, reduce_motion, engine_cfg| {
        verify_desktop_app(
            || {
                let watcher = LiveThemeWatcher::fixed(theme, reduce_motion);
                ApplicationHost::with_watcher(factory(), watcher)
            },
            engine_cfg,
        )
    })
}

/// Verify any [`TritonMultiWindowApp`] across configured themes, viewports,
/// exhaustive interactive sweeps, overlays, keyboard focus, scroll physics, and
/// deterministic chaos fuzzing with automatic shrinking.
pub fn verify_triton_multi_window_app<A, F>(mut factory: F, config: KitVerifyConfig) -> VerifyReport
where
    A: TritonMultiWindowApp,
    F: FnMut() -> A,
{
    run_themed(config, |theme, reduce_motion, engine_cfg| {
        verify_multi_window_app(
            || {
                let watcher = LiveThemeWatcher::fixed(theme, reduce_motion);
                MultiWindowHost::with_watcher(factory(), watcher)
            },
            engine_cfg,
        )
    })
}
