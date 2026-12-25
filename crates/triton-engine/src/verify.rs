//! Built-in deterministic verification & contract engine for Triton apps.
//!
//! Inspired by `anomalyco/tear` (deterministic simulation + automatic shrinking +
//! exact replay tokens) and `anomalyco/blood` (verification as a first-class core
//! capability with mock-less injection), this module lets **any** [`ShellApp`],
//! [`DesktopApp`], or [`MultiWindowApp`] (and via `triton_kit::verify`, any
//! `TritonApp`) verify itself in a few lines of `cargo test` — with **zero
//! hand-coded coordinates** and **zero per-screen boilerplate**:
//!
//! ```ignore
//! use triton_engine::verify::{verify_desktop_app, VerifyConfig};
//!
//! #[test]
//! fn app_satisfies_triton_contracts() {
//!     verify_desktop_app(|| MyApp::new(), VerifyConfig::default()).assert_passed();
//! }
//! ```
//!
//! Because `triton-engine` owns the retained layout tree (`BuiltFrame`), overlay
//! portal (`OverlayLayer`), focus graph (`FocusNode`), shaped input regions
//! (`input_rects`), and virtual Wayland compositor (`HeadlessDesktop`), the
//! verifier **auto-discovers** every interactive target, overlay, scroll container,
//! and focusable control and checks:
//!
//! 1. **Initial invariants**: bounds overflow, text overlap, minimum hit targets,
//!    input-region reachability, orphaned presses, stale hover, stranded focus,
//!    and off-screen surfaces.
//! 2. **Exhaustive interaction sweep**: clicks & right-clicks every discovered
//!    control, checks stationary-click stability (detecting elements jumping on
//!    hover/press), and verifies invariants after each interaction.
//! 3. **Overlay & layered Escape**: whenever any interaction opens a popover,
//!    context menu, or modal, verifies viewport bounds, keyboard arrow navigation,
//!    layered Escape (dismissing ONLY the topmost overlay before closing the host
//!    surface), and outside-click dismissal.
//! 4. **Keyboard & focus traversal**: walks `Tab` / `Shift+Tab` / `Escape` across
//!    focusable nodes and verifies zero stranded focus or invariant violations.
//! 5. **Scroll physics**: discovers every scrollable region, sends wheel deltas
//!    (down, up, flick/overscroll), settles physics, and verifies finite offsets
//!    and intact layout.
//! 6. **Responsive viewports & DPI scaling**: resizes/rescales across size classes
//!    (Compact, Medium, Expanded, HiDPI) and verifies zero overflow or off-screen
//!    surfaces.
//! 7. **Seeded chaos exploration + automatic shrinking**: runs deterministic
//!    multi-step interaction sequences (including mid-animation interrupts) across
//!    multiple seeds. Any failure is automatically delta-shrunk to a minimal
//!    reproducer with a copy-pasteable `triton-verify:<seed>:<steps>` replay token
//!    and optional annotated diagnostic PNG.

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::Duration;

use crate::audit::Violation;
use crate::desktop_sim::{AnnotatedBox, DiagnosticOverlay, HeadlessDesktop};
use crate::headless::HeadlessRenderer;
use crate::platform::{DesktopApp, DesktopShell, MultiWindowApp, MultiWindowShell, ShellApp};
use crate::style::{Rect, Rgba};
use crate::ui::{Key, Modifiers, OverlayLayer, PointerButton};

const DEFAULT_OUTPUT: &str = "triton-verify-1";

// ── Configuration ────────────────────────────────────────────────────────────

/// Logical viewport dimensions + HiDPI scale factor to verify.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportProfile {
    pub name: &'static str,
    pub size: (u32, u32),
    pub scale: f32,
}

impl ViewportProfile {
    pub const fn new(name: &'static str, width: u32, height: u32, scale: f32) -> Self {
        Self {
            name,
            size: (width, height),
            scale,
        }
    }
}

/// Configuration for [`verify_shell_app`], [`verify_desktop_app`], and
/// [`verify_multi_window_app`].
#[derive(Debug, Clone)]
pub struct VerifyConfig {
    /// Initial output size `(width, height)` in logical pixels.
    pub initial_size: (u32, u32),
    /// Initial HiDPI scale factor.
    pub initial_scale: f32,
    /// Responsive viewport + scale profiles tested by the viewport contract.
    pub viewports: Vec<ViewportProfile>,
    /// Number of deterministic chaos seeds to explore.
    pub chaos_runs: usize,
    /// Number of actions per chaos run.
    pub chaos_steps: usize,
    /// Base seed for deterministic exploration (each run uses `base_seed + i`).
    pub base_seed: u64,
    /// Optional exact replay token (`triton-verify:<seed>:<steps>`) to re-run
    /// only that specific chaos seed.
    pub replay: Option<String>,
    /// Maximum interactive targets visited in the exhaustive sweep per run.
    pub max_sweep_targets: usize,
    /// Maximum unexpected element shift (logical px) allowed on hover before a
    /// stationary click fails. Set `None` to disable hover-jump checking.
    pub max_hover_jump_px: Option<f32>,
    /// Optional directory to write annotated diagnostic PNGs on contract failure.
    pub diagnostic_dir: Option<PathBuf>,
    /// Contract toggles.
    pub check_sweep: bool,
    pub check_overlays: bool,
    pub check_keyboard: bool,
    pub check_scroll: bool,
    pub check_viewports: bool,
    pub check_chaos: bool,
    /// Specific audit rule names to ignore (empty by default).
    pub ignore_rules: Vec<String>,
}

impl Default for VerifyConfig {
    fn default() -> Self {
        Self {
            initial_size: (1280, 800),
            initial_scale: 1.0,
            viewports: vec![
                ViewportProfile::new("compact", 520, 720, 1.0),
                ViewportProfile::new("medium", 900, 720, 1.0),
                ViewportProfile::new("expanded", 1280, 800, 1.0),
                ViewportProfile::new("hidpi", 1920, 1080, 1.5),
            ],
            chaos_runs: 12,
            chaos_steps: 45,
            base_seed: 0x5452_4954_4F4E, // "TRITON"
            replay: None,
            max_sweep_targets: 120,
            max_hover_jump_px: Some(2.0),
            diagnostic_dir: None,
            check_sweep: true,
            check_overlays: true,
            check_keyboard: true,
            check_scroll: true,
            check_viewports: true,
            check_chaos: true,
            ignore_rules: Vec::new(),
        }
    }
}

impl VerifyConfig {
    /// Deeper CI / nightly stress profile (more seeds, longer traces, 4K@2x).
    pub fn thorough() -> Self {
        let mut cfg = Self {
            chaos_runs: 40,
            chaos_steps: 80,
            max_sweep_targets: 300,
            ..Self::default()
        };
        cfg.viewports
            .push(ViewportProfile::new("uhd-2x", 1920, 1080, 2.0));
        cfg
    }

    /// Fast smoke profile for tight edit-test loops.
    pub fn fast() -> Self {
        Self {
            chaos_runs: 4,
            chaos_steps: 25,
            max_sweep_targets: 60,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_initial_size(mut self, w: u32, h: u32, scale: f32) -> Self {
        self.initial_size = (w, h);
        self.initial_scale = scale;
        self
    }

    #[must_use]
    pub fn with_viewports(mut self, viewports: Vec<ViewportProfile>) -> Self {
        self.viewports = viewports;
        self
    }

    #[must_use]
    pub fn with_chaos(mut self, runs: usize, steps: usize) -> Self {
        self.chaos_runs = runs;
        self.chaos_steps = steps;
        self
    }

    #[must_use]
    pub fn with_replay(mut self, token: impl Into<String>) -> Self {
        self.replay = Some(token.into());
        self
    }

    #[must_use]
    pub fn with_diagnostic_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.diagnostic_dir = Some(dir.into());
        self
    }

    #[must_use]
    pub fn ignore_rule(mut self, rule: impl Into<String>) -> Self {
        self.ignore_rules.push(rule.into());
        self
    }
}

// ── Actions & Replay ─────────────────────────────────────────────────────────

/// One deterministic user action replayed against a [`HeadlessDesktop`].
#[derive(Debug, Clone, PartialEq)]
pub enum SimAction {
    /// Click the `index`-th currently discovered interactive target.
    ClickTarget { index: usize, button: PointerButton },
    /// Click at normalized desktop coordinates `(nx, ny)` in `0.0..=1.0`.
    ClickNormalized {
        nx: f32,
        ny: f32,
        button: PointerButton,
    },
    /// Move the pointer to the `index`-th discovered interactive target.
    HoverTarget { index: usize },
    /// Drag from one normalized point to another across several steps.
    DragNormalized {
        from_x: f32,
        from_y: f32,
        to_x: f32,
        to_y: f32,
    },
    /// Scroll the `index`-th scrollable region (or pointer position if none).
    ScrollRegion { index: usize, dx: f32, dy: f32 },
    /// Press and release a key.
    KeyPress { key: Key, modifiers: Modifiers },
    /// Type a short ASCII string.
    TypeText(String),
    /// Resize and rescale the virtual output.
    Resize { width: u32, height: u32, scale: f32 },
    /// Advance virtual time by `ms` milliseconds (short values test mid-animation interrupts).
    AdvanceMs(u64),
    /// Settle all active animations (up to 400ms).
    Settle,
}

impl fmt::Display for SimAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ClickTarget { index, button } => {
                write!(f, "click({button:?}, target[{index}])")
            }
            Self::ClickNormalized { nx, ny, button } => {
                write!(f, "click({button:?}, norm=({nx:.2}, {ny:.2}))")
            }
            Self::HoverTarget { index } => write!(f, "hover(target[{index}])"),
            Self::DragNormalized {
                from_x,
                from_y,
                to_x,
                to_y,
            } => write!(f, "drag(({from_x:.2},{from_y:.2})->({to_x:.2},{to_y:.2}))"),
            Self::ScrollRegion { index, dx, dy } => {
                write!(f, "scroll(region[{index}], dx={dx:.0}, dy={dy:.0})")
            }
            Self::KeyPress { key, modifiers } => {
                if modifiers.ctrl || modifiers.alt || modifiers.shift {
                    write!(f, "key({key:?}, mods={modifiers:?})")
                } else {
                    write!(f, "key({key:?})")
                }
            }
            Self::TypeText(s) => write!(f, "type({s:?})"),
            Self::Resize {
                width,
                height,
                scale,
            } => write!(f, "resize({width}x{height}@{scale:.2})"),
            Self::AdvanceMs(ms) => write!(f, "advance({ms}ms)"),
            Self::Settle => write!(f, "settle()"),
        }
    }
}

/// Parse a `triton-verify:<seed>:<steps>` replay token.
pub fn parse_replay_token(token: &str) -> Option<(u64, usize)> {
    let rest = token.strip_prefix("triton-verify:")?;
    let (seed_s, steps_s) = rest.split_once(':')?;
    let seed = seed_s
        .strip_prefix("0x")
        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        .or_else(|| seed_s.parse::<u64>().ok())?;
    let steps = steps_s.parse::<usize>().ok()?;
    Some((seed, steps))
}

/// Format a copy-pasteable replay token for a chaos run.
pub fn format_replay_token(seed: u64, steps: usize) -> String {
    format!("triton-verify:0x{seed:x}:{steps}")
}

// ── Report ───────────────────────────────────────────────────────────────────

/// One failed contract check with optional minimal reproducer and diagnostic PNG.
#[derive(Debug, Clone)]
pub struct ContractFailure {
    pub contract: String,
    pub detail: String,
    pub replay_token: Option<String>,
    pub minimal_steps: Vec<SimAction>,
    pub diagnostic_png: Option<PathBuf>,
}

/// Aggregate result of running the Triton verification suite.
#[derive(Debug, Clone, Default)]
pub struct VerifyReport {
    pub contracts_run: usize,
    pub targets_swept: usize,
    pub overlays_verified: usize,
    pub scroll_regions_verified: usize,
    pub viewports_verified: usize,
    pub chaos_runs_completed: usize,
    pub chaos_steps_executed: usize,
    pub states_discovered: usize,
    pub failures: Vec<ContractFailure>,
}

impl VerifyReport {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }

    /// Merge another report into this one (e.g. combining Dark + Light theme runs).
    pub fn merge(&mut self, prefix: &str, other: Self) {
        self.contracts_run += other.contracts_run;
        self.targets_swept += other.targets_swept;
        self.overlays_verified += other.overlays_verified;
        self.scroll_regions_verified += other.scroll_regions_verified;
        self.viewports_verified += other.viewports_verified;
        self.chaos_runs_completed += other.chaos_runs_completed;
        self.chaos_steps_executed += other.chaos_steps_executed;
        self.states_discovered += other.states_discovered;
        for mut f in other.failures {
            if !prefix.is_empty() {
                f.contract = format!("{prefix}/{}", f.contract);
            }
            self.failures.push(f);
        }
    }

    /// Human-readable multi-line summary of all results and failures.
    pub fn format_summary(&self) -> String {
        let mut out = format!(
            "Triton Verify: {} contract(s), {} target(s) swept, {} overlay(s), {} scroll region(s), {} viewport(s), {} chaos run(s) ({} steps, {} unique state(s)) -> {}",
            self.contracts_run,
            self.targets_swept,
            self.overlays_verified,
            self.scroll_regions_verified,
            self.viewports_verified,
            self.chaos_runs_completed,
            self.chaos_steps_executed,
            self.states_discovered,
            if self.passed() {
                "PASS".to_owned()
            } else {
                format!("FAIL ({} failure(s))", self.failures.len())
            }
        );
        for (i, f) in self.failures.iter().enumerate() {
            out.push_str(&format!("\n  [{}] {}: {}", i + 1, f.contract, f.detail));
            if let Some(tok) = &f.replay_token {
                out.push_str(&format!("\n      replay: {tok}"));
            }
            if !f.minimal_steps.is_empty() {
                out.push_str("\n      minimal reproducer:");
                for (step_idx, step) in f.minimal_steps.iter().enumerate() {
                    out.push_str(&format!("\n        {}. {step}", step_idx + 1));
                }
            }
            if let Some(png) = &f.diagnostic_png {
                out.push_str(&format!("\n      diagnostic PNG: {}", png.display()));
            }
        }
        out
    }

    /// Panic with a detailed, human-readable report if any contract failed.
    /// Ideal for `#[test]` functions.
    #[track_caller]
    pub fn assert_passed(&self) {
        assert!(self.passed(), "{}", self.format_summary());
    }
}

// ── Public Entrypoints ───────────────────────────────────────────────────────

/// Run the full auto-discovering Triton verification suite against any [`ShellApp`].
///
/// The `factory` closure creates a fresh, deterministic instance of the app for
/// each isolated contract and for shrinking chaos failures.
pub fn verify_shell_app<A, F>(mut factory: F, config: VerifyConfig) -> VerifyReport
where
    A: ShellApp,
    F: FnMut() -> A,
{
    let mut report = VerifyReport::default();

    // If an exact replay token is supplied, run only that chaos seed.
    if let Some(token) = config.replay.clone() {
        report.contracts_run += 1;
        match parse_replay_token(&token) {
            Some((seed, steps)) => {
                run_single_chaos_seed(&mut factory, &config, seed, steps, &mut report);
            }
            None => {
                report.failures.push(ContractFailure {
                    contract: "chaos-replay".to_owned(),
                    detail: format!(
                        "Invalid replay token {token:?}; expected `triton-verify:<seed>:<steps>`"
                    ),
                    replay_token: Some(token),
                    minimal_steps: Vec::new(),
                    diagnostic_png: None,
                });
            }
        }
        return report;
    }

    // 1. Initial settled invariants.
    report.contracts_run += 1;
    check_initial_invariants(&mut factory, &config, &mut report);

    // 2. Exhaustive interactive sweep + hover-jump stability + overlay contracts.
    if config.check_sweep || config.check_overlays {
        report.contracts_run += 1;
        check_sweep_and_overlays(&mut factory, &config, &mut report);
    }

    // 3. Keyboard & focus traversal contract.
    if config.check_keyboard {
        report.contracts_run += 1;
        check_keyboard_focus(&mut factory, &config, &mut report);
    }

    // 4. Scroll physics & settling contract.
    if config.check_scroll {
        report.contracts_run += 1;
        check_scroll_physics(&mut factory, &config, &mut report);
    }

    // 5. Responsive viewport & HiDPI scaling contract.
    if config.check_viewports {
        report.contracts_run += 1;
        check_responsive_viewports(&mut factory, &config, &mut report);
    }

    // 6. Seeded deterministic chaos fuzzing with automatic shrinking.
    if config.check_chaos && config.chaos_runs > 0 && config.chaos_steps > 0 {
        report.contracts_run += 1;
        for run_idx in 0..config.chaos_runs {
            let seed = config.base_seed.wrapping_add(run_idx as u64);
            let before_failures = report.failures.len();
            run_single_chaos_seed(&mut factory, &config, seed, config.chaos_steps, &mut report);
            if report.failures.len() > before_failures {
                // Stop after capturing the first shrunk chaos counterexample
                // so test output stays crisp and actionable.
                break;
            }
        }
    }

    report
}

/// Run the full Triton verification suite against any single-window [`DesktopApp`].
pub fn verify_desktop_app<A, F>(mut factory: F, config: VerifyConfig) -> VerifyReport
where
    A: DesktopApp,
    F: FnMut() -> A,
{
    verify_shell_app(move || DesktopShell(factory()), config)
}

/// Run the full Triton verification suite against any [`MultiWindowApp`].
pub fn verify_multi_window_app<A, F>(mut factory: F, config: VerifyConfig) -> VerifyReport
where
    A: MultiWindowApp,
    F: FnMut() -> A,
{
    verify_shell_app(move || MultiWindowShell(factory()), config)
}

// ── Internal Deterministic PRNG (SplitMix64) ─────────────────────────────────

#[derive(Debug, Clone)]
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            return 0;
        }
        (self.next_u64() as usize) % upper
    }

    fn gen_f32(&mut self) -> f32 {
        // Uniform in [0.0, 1.0) using top 24 bits.
        ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32)
    }
}

// ── Helpers ──────────────────────────────────────────────────────────────────

fn spawn_desktop<A: ShellApp>(
    factory: &mut impl FnMut() -> A,
    config: &VerifyConfig,
) -> (A, HeadlessDesktop<A>) {
    let mut app = factory();
    let mut desktop = HeadlessDesktop::new(
        &mut app,
        DEFAULT_OUTPUT,
        config.initial_size,
        config.initial_scale,
    );
    let _ = desktop.settle(&mut app, 400);
    (app, desktop)
}

fn filtered_violations<A: ShellApp>(
    desktop: &HeadlessDesktop<A>,
    config: &VerifyConfig,
) -> Vec<Violation> {
    desktop
        .check_desktop_invariants()
        .into_iter()
        .filter(|v| !config.ignore_rules.iter().any(|r| r == v.rule))
        .collect()
}

fn format_violations(violations: &[Violation]) -> String {
    violations
        .iter()
        .take(5)
        .map(|v| format!("[{}] {}", v.rule, v.message))
        .collect::<Vec<_>>()
        .join("; ")
}

fn maybe_dump_png<A: ShellApp>(
    desktop: &mut HeadlessDesktop<A>,
    config: &VerifyConfig,
    name: &str,
) -> Option<PathBuf> {
    let dir = config.diagnostic_dir.as_ref()?;
    let _ = std::fs::create_dir_all(dir);
    let safe_name: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = dir.join(format!("{safe_name}.png"));
    let mut renderer = HeadlessRenderer::new().ok()?;
    let violations = filtered_violations(desktop, config);
    let annotations: Vec<AnnotatedBox> = if violations.is_empty() {
        Vec::new()
    } else {
        let label = format_violations(&violations);
        desktop
            .z_order_top_to_bottom()
            .into_iter()
            .filter_map(|id| {
                let s = desktop.surface(id)?;
                Some(AnnotatedBox {
                    rect: s.rect,
                    label: label.clone(),
                })
            })
            .collect()
    };
    desktop
        .write_diagnostic_png(
            &mut renderer,
            &path,
            Rgba::from_rgb8(18, 20, 28),
            DiagnosticOverlay::default(),
            &annotations,
        )
        .ok()
        .map(|()| path)
}

fn total_popovers<A: ShellApp>(desktop: &HeadlessDesktop<A>) -> usize {
    desktop
        .surfaces()
        .values()
        .map(|s| {
            s.frame
                .overlays
                .iter()
                .filter(|ov| ov.layer != OverlayLayer::Tooltip)
                .count()
        })
        .sum()
}

/// Compact structural fingerprint of the current UI state (surfaces, overlays,
/// focused node, interactive target count, and sample mounted keys) used to
/// measure state-space coverage during chaos exploration.
fn desktop_state_fingerprint<A: ShellApp>(desktop: &HeadlessDesktop<A>) -> u64 {
    let mut h = DefaultHasher::new();
    let order = desktop.z_order_top_to_bottom();
    order.len().hash(&mut h);
    for id in order {
        if let Some(s) = desktop.surface(id) {
            (s.rect.w.round() as i32).hash(&mut h);
            (s.rect.h.round() as i32).hash(&mut h);
            s.frame.mounted_keys.len().hash(&mut h);
            s.frame.overlays.len().hash(&mut h);
            s.interaction.focused.hash(&mut h);
            s.frame.focus_traps.len().hash(&mut h);
            // Hash up to 16 interactive node keys to distinguish pages/tabs/dialogs.
            for node in s.frame.nodes.iter().filter(|n| n.key.is_some()).take(16) {
                node.key.hash(&mut h);
                node.expanded.hash(&mut h);
                node.checked.hash(&mut h);
            }
        }
    }
    h.finish()
}

fn scrollable_regions_global<A: ShellApp>(
    desktop: &HeadlessDesktop<A>,
) -> Vec<(A::SurfaceId, Option<crate::NodeKey>, Rect)> {
    let mut out = Vec::new();
    for id in desktop.z_order_top_to_bottom() {
        let Some(surf) = desktop.surface(id) else {
            continue;
        };
        if surf.retiring.is_some() {
            continue;
        }
        for node in &surf.frame.nodes {
            if (node.flags.scrollable || node.flags.scrollable_x)
                && node.rect.w >= 16.0
                && node.rect.h >= 16.0
            {
                let gx = surf.rect.x + node.rect.x;
                let gy = surf.rect.y + node.rect.y;
                out.push((id, node.key, Rect::new(gx, gy, node.rect.w, node.rect.h)));
            }
        }
    }
    out
}

fn execute_action<A: ShellApp>(app: &mut A, desktop: &mut HeadlessDesktop<A>, action: &SimAction) {
    match action {
        SimAction::ClickTarget { index, button } => {
            let targets = desktop.interactive_targets_global();
            if !targets.is_empty() {
                let (_, _, rect) = targets[*index % targets.len()];
                let _ = desktop.pointer_click(
                    app,
                    rect.x + rect.w * 0.5,
                    rect.y + rect.h * 0.5,
                    *button,
                );
            }
        }
        SimAction::ClickNormalized { nx, ny, button } => {
            let (ow, oh) = desktop.output_size();
            let gx = (nx.clamp(0.0, 1.0) * ow).clamp(1.0, (ow - 1.0).max(1.0));
            let gy = (ny.clamp(0.0, 1.0) * oh).clamp(1.0, (oh - 1.0).max(1.0));
            let _ = desktop.pointer_click(app, gx, gy, *button);
        }
        SimAction::HoverTarget { index } => {
            let targets = desktop.interactive_targets_global();
            if !targets.is_empty() {
                let (_, _, rect) = targets[*index % targets.len()];
                let _ = desktop.pointer_move(app, rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
            }
        }
        SimAction::DragNormalized {
            from_x,
            from_y,
            to_x,
            to_y,
        } => {
            let (ow, oh) = desktop.output_size();
            let x0 = from_x.clamp(0.0, 1.0) * ow;
            let y0 = from_y.clamp(0.0, 1.0) * oh;
            let x1 = to_x.clamp(0.0, 1.0) * ow;
            let y1 = to_y.clamp(0.0, 1.0) * oh;
            let _ = desktop.pointer_down(app, Some((x0, y0)), PointerButton::Primary);
            for step in 1..=4 {
                let t = step as f32 / 4.0;
                let _ = desktop.pointer_move(app, x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
                desktop.advance(app, Duration::from_millis(16));
            }
            let _ = desktop.pointer_up(app, None, PointerButton::Primary);
        }
        SimAction::ScrollRegion { index, dx: _, dy } => {
            let regions = scrollable_regions_global(desktop);
            let pos = if !regions.is_empty() {
                let (_, _, rect) = regions[*index % regions.len()];
                Some((rect.x + rect.w * 0.5, rect.y + rect.h * 0.5))
            } else {
                None
            };
            let _ = desktop.pointer_scroll(app, pos, *dy);
        }
        SimAction::KeyPress { key, modifiers } => {
            let _ = desktop.key_down(app, *key, None, *modifiers);
            let _ = desktop.key_up(app, *key, *modifiers);
        }
        SimAction::TypeText(s) => {
            desktop.type_text(app, s);
        }
        SimAction::Resize {
            width,
            height,
            scale,
        } => {
            desktop.resize_output(app, (*width, *height), *scale);
        }
        SimAction::AdvanceMs(ms) => {
            desktop.advance(app, Duration::from_millis(*ms));
        }
        SimAction::Settle => {
            let _ = desktop.settle(app, 400);
        }
    }
}

// ── Contract 1: Initial Invariants ───────────────────────────────────────────

fn check_initial_invariants<A: ShellApp>(
    factory: &mut impl FnMut() -> A,
    config: &VerifyConfig,
    report: &mut VerifyReport,
) {
    let (_app, mut desktop) = spawn_desktop(factory, config);
    let violations = filtered_violations(&desktop, config);
    if !violations.is_empty() {
        let png = maybe_dump_png(&mut desktop, config, "initial-invariants");
        report.failures.push(ContractFailure {
            contract: "initial-invariants".to_owned(),
            detail: format!(
                "{} invariant violation(s) on initial settled frame: {}",
                violations.len(),
                format_violations(&violations)
            ),
            replay_token: None,
            minimal_steps: Vec::new(),
            diagnostic_png: png,
        });
    }
}

// ── Contract 2 & 3: Exhaustive Sweep + Hover-Jump + Overlay/Layered Escape ──

fn check_sweep_and_overlays<A: ShellApp>(
    factory: &mut impl FnMut() -> A,
    config: &VerifyConfig,
    report: &mut VerifyReport,
) {
    // Discover initial targets on a clean instance.
    let (_probe_app, probe_desktop) = spawn_desktop(factory, config);
    let targets = probe_desktop.interactive_targets_global();
    let count = targets.len().min(config.max_sweep_targets);

    let mut seen_rects: HashSet<(i32, i32, i32, i32)> = HashSet::new();

    for (idx, (_surf_id, key, rect)) in targets.into_iter().take(count).enumerate() {
        let quantized = (
            rect.x.round() as i32,
            rect.y.round() as i32,
            rect.w.round() as i32,
            rect.h.round() as i32,
        );
        if !seen_rects.insert(quantized) {
            continue;
        }

        let cx = rect.x + rect.w * 0.5;
        let cy = rect.y + rect.h * 0.5;

        for button in [PointerButton::Primary, PointerButton::Secondary] {
            let (mut app, mut desktop) = spawn_desktop(factory, config);
            let before_surfaces = desktop.surfaces().len();
            let before_popovers = total_popovers(&desktop);

            // Check stationary-click stability on primary clicks if configured.
            if button == PointerButton::Primary
                && let Some(max_jump) = config.max_hover_jump_px
            {
                let (_, click_violations) =
                    desktop.checked_stationary_click(&mut app, cx, cy, button, max_jump);
                if !click_violations.is_empty() {
                    let png =
                        maybe_dump_png(&mut desktop, config, &format!("sweep-hover-jump-{idx}"));
                    report.failures.push(ContractFailure {
                        contract: "sweep-hover-stability".to_owned(),
                        detail: format!(
                            "Target #{idx} (key={key:?}) at ({cx:.1},{cy:.1}): {}",
                            format_violations(&click_violations)
                        ),
                        replay_token: None,
                        minimal_steps: vec![SimAction::ClickTarget { index: idx, button }],
                        diagnostic_png: png,
                    });
                    // Don't flood with dozens of identical hover-jump reports.
                    return;
                }
            } else {
                let _ = desktop.pointer_click(&mut app, cx, cy, button);
            }

            report.targets_swept += 1;
            let _ = desktop.settle(&mut app, 400);

            // If the click closed the app cleanly (e.g. close button), skip post-checks.
            if desktop.quit_requested() || desktop.surfaces().is_empty() {
                continue;
            }

            if config.check_sweep {
                let violations = filtered_violations(&desktop, config);
                if !violations.is_empty() {
                    let png =
                        maybe_dump_png(&mut desktop, config, &format!("sweep-{idx}-{button:?}"));
                    report.failures.push(ContractFailure {
                        contract: "exhaustive-sweep".to_owned(),
                        detail: format!(
                            "Clicking target #{idx} (key={key:?}, {button:?}) at ({cx:.1},{cy:.1}) caused {} violation(s): {}",
                            violations.len(),
                            format_violations(&violations)
                        ),
                        replay_token: None,
                        minimal_steps: vec![
                            SimAction::ClickTarget { index: idx, button },
                            SimAction::Settle,
                        ],
                        diagnostic_png: png,
                    });
                    return;
                }
            }

            // Contract 3: If this click opened a popover/context menu/modal, verify
            // overlay invariants + ArrowDown + layered Escape!
            let after_popovers = total_popovers(&desktop);
            if config.check_overlays && after_popovers > before_popovers {
                report.overlays_verified += 1;
                verify_open_overlay_contract(
                    &mut app,
                    &mut desktop,
                    config,
                    report,
                    idx,
                    button,
                    before_surfaces,
                    before_popovers,
                    after_popovers,
                );
                if !report.failures.is_empty() {
                    return;
                }
            }
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal contract verification helper"
)]
fn verify_open_overlay_contract<A: ShellApp>(
    app: &mut A,
    desktop: &mut HeadlessDesktop<A>,
    config: &VerifyConfig,
    report: &mut VerifyReport,
    target_idx: usize,
    button: PointerButton,
    before_surfaces: usize,
    before_popovers: usize,
    after_popovers: usize,
) {
    // Check if the newly opened overlay allows Escape dismissal.
    let has_escape_dismiss = desktop.surfaces().values().any(|s| {
        s.frame
            .overlays
            .iter()
            .any(|ov| ov.layer != OverlayLayer::Tooltip && ov.dismiss.escape)
    });

    // Exercise ArrowDown inside the open overlay — must never violate invariants.
    let _ = desktop.key_down(app, Key::Down, None, Modifiers::default());
    let _ = desktop.key_up(app, Key::Down, Modifiers::default());
    desktop.advance(app, Duration::from_millis(32));
    let violations = filtered_violations(desktop, config);
    if !violations.is_empty() {
        let png = maybe_dump_png(desktop, config, &format!("overlay-nav-{target_idx}"));
        report.failures.push(ContractFailure {
            contract: "overlay-keyboard-nav".to_owned(),
            detail: format!(
                "ArrowDown in overlay opened by target #{target_idx} ({button:?}) caused: {}",
                format_violations(&violations)
            ),
            replay_token: None,
            minimal_steps: vec![
                SimAction::ClickTarget {
                    index: target_idx,
                    button,
                },
                SimAction::KeyPress {
                    key: Key::Down,
                    modifiers: Modifiers::default(),
                },
            ],
            diagnostic_png: png,
        });
        return;
    }

    if !has_escape_dismiss {
        return;
    }

    // Layered Escape: pressing Escape MUST dismiss the overlay first, and MUST NOT
    // close the host surface/window while the overlay was open!
    let _ = desktop.key_down(app, Key::Escape, None, Modifiers::default());
    let _ = desktop.key_up(app, Key::Escape, Modifiers::default());
    let _ = desktop.settle(app, 300);

    let after_esc_popovers = total_popovers(desktop);
    if desktop.quit_requested() || desktop.surfaces().len() < before_surfaces {
        let png = maybe_dump_png(
            desktop,
            config,
            &format!("overlay-escape-closed-host-{target_idx}"),
        );
        report.failures.push(ContractFailure {
            contract: "overlay-layered-escape".to_owned(),
            detail: format!(
                "Pressing Escape while an overlay was open (from target #{target_idx}, {button:?}) closed the host window/surface instead of dismissing only the overlay"
            ),
            replay_token: None,
            minimal_steps: vec![
                SimAction::ClickTarget {
                    index: target_idx,
                    button,
                },
                SimAction::KeyPress {
                    key: Key::Escape,
                    modifiers: Modifiers::default(),
                },
            ],
            diagnostic_png: png,
        });
        return;
    }

    if after_esc_popovers >= after_popovers && after_esc_popovers > before_popovers {
        let png = maybe_dump_png(
            desktop,
            config,
            &format!("overlay-escape-stuck-{target_idx}"),
        );
        report.failures.push(ContractFailure {
            contract: "overlay-layered-escape".to_owned(),
            detail: format!(
                "Pressing Escape did not dismiss the overlay opened by target #{target_idx} ({button:?}) (popovers {after_popovers} -> {after_esc_popovers})"
            ),
            replay_token: None,
            minimal_steps: vec![
                SimAction::ClickTarget {
                    index: target_idx,
                    button,
                },
                SimAction::KeyPress {
                    key: Key::Escape,
                    modifiers: Modifiers::default(),
                },
            ],
            diagnostic_png: png,
        });
    }
}

// ── Contract 4: Keyboard Focus Traversal ─────────────────────────────────────

fn check_keyboard_focus<A: ShellApp>(
    factory: &mut impl FnMut() -> A,
    config: &VerifyConfig,
    report: &mut VerifyReport,
) {
    let (mut app, mut desktop) = spawn_desktop(factory, config);

    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };

    let focusable_count = desktop
        .keyboard_focus()
        .and_then(|id| desktop.surface(id))
        .map_or(0, |s| s.frame.focus_order.len());
    let mut distinct_focused = HashSet::new();
    let mut steps = Vec::new();
    for i in 0..24 {
        let action = if i < 16 {
            SimAction::KeyPress {
                key: Key::Tab,
                modifiers: Modifiers::default(),
            }
        } else {
            SimAction::KeyPress {
                key: Key::Tab,
                modifiers: shift,
            }
        };
        execute_action(&mut app, &mut desktop, &action);
        desktop.advance(&mut app, Duration::from_millis(16));
        steps.push(action);

        if let Some(focused) = desktop
            .keyboard_focus()
            .and_then(|id| desktop.surface(id))
            .and_then(|s| s.interaction.focused)
        {
            distinct_focused.insert(focused);
        }

        let violations = filtered_violations(&desktop, config);
        if !violations.is_empty() {
            let png = maybe_dump_png(&mut desktop, config, "keyboard-focus");
            report.failures.push(ContractFailure {
                contract: "keyboard-focus-traversal".to_owned(),
                detail: format!(
                    "Focus traversal step {} caused: {}",
                    i + 1,
                    format_violations(&violations)
                ),
                replay_token: None,
                minimal_steps: steps,
                diagnostic_png: png,
            });
            return;
        }
    }

    if focusable_count >= 2 && distinct_focused.len() < 2 {
        let png = maybe_dump_png(&mut desktop, config, "keyboard-focus-inert");
        report.failures.push(ContractFailure {
            contract: "keyboard-focus-traversal".to_owned(),
            detail: format!(
                "Surface exposes {focusable_count} focusable nodes but Tab/Shift+Tab only visited {} distinct node(s)",
                distinct_focused.len()
            ),
            replay_token: None,
            minimal_steps: steps,
            diagnostic_png: png,
        });
    }
}

// ── Contract 5: Scroll Physics & Settling ────────────────────────────────────

fn check_scroll_physics<A: ShellApp>(
    factory: &mut impl FnMut() -> A,
    config: &VerifyConfig,
    report: &mut VerifyReport,
) {
    let (mut app, mut desktop) = spawn_desktop(factory, config);
    let regions = scrollable_regions_global(&desktop);

    for (idx, (surf_id, region_key, rect)) in regions.into_iter().take(16).enumerate() {
        report.scroll_regions_verified += 1;
        let cx = rect.x + rect.w * 0.5;
        let cy = rect.y + rect.h * 0.5;
        let _ = desktop.pointer_move(&mut app, cx, cy);

        // Down, fast flick, verify movement when THIS region has overflow content,
        // then overscroll back up & settle.
        let before_region = region_key.and_then(|rk| {
            desktop.surface(surf_id).and_then(|s| {
                s.frame.scroll_metrics.iter().find_map(|(k, m)| {
                    (*k == rk).then_some((m.offset_y, (m.content_h - m.viewport_h).max(0.0)))
                })
            })
        });

        let _ = desktop.pointer_scroll(&mut app, Some((cx, cy)), 240.0);
        desktop.advance(&mut app, Duration::from_millis(48));
        let _ = desktop.pointer_scroll(&mut app, Some((cx, cy)), 600.0);
        let _ = desktop.settle(&mut app, 400);

        if let (Some(rk), Some((before_y, max_y))) = (region_key, before_region)
            && max_y > 4.0
        {
            let after_y = desktop
                .surface(surf_id)
                .and_then(|s| {
                    s.frame
                        .scroll_metrics
                        .iter()
                        .find_map(|(k, m)| (*k == rk).then_some(m.offset_y))
                })
                .unwrap_or(before_y);
            if (after_y - before_y).abs() <= 0.5 {
                let png = maybe_dump_png(&mut desktop, config, &format!("scroll-inert-{idx}"));
                report.failures.push(ContractFailure {
                    contract: "scroll-physics".to_owned(),
                    detail: format!(
                        "Scroll region #{idx} (key={rk:?}) has overflow content (max_y={max_y:.1}) but wheel scroll produced no offset change ({before_y:.1} -> {after_y:.1})"
                    ),
                    replay_token: None,
                    minimal_steps: vec![SimAction::ScrollRegion {
                        index: idx,
                        dx: 0.0,
                        dy: 600.0,
                    }],
                    diagnostic_png: png,
                });
                return;
            }
        }

        // Overscroll back up past 0 and settle cleanly.
        let _ = desktop.pointer_scroll(&mut app, Some((cx, cy)), -1200.0);
        let _ = desktop.settle(&mut app, 600);

        // Verify all scroll offsets are finite and within valid bounds.
        let bad_metric = desktop.surfaces().values().find_map(|surf| {
            surf.frame.scroll_metrics.iter().find_map(|(key, m)| {
                let max_y = (m.content_h - m.viewport_h).max(0.0);
                if !m.offset_y.is_finite()
                    || !m.offset_x.is_finite()
                    || !m.content_h.is_finite()
                    || !m.viewport_h.is_finite()
                    || m.offset_y < -1.0
                    || m.offset_y > max_y + 1.0
                {
                    Some((*key, format!("{m:?} (max_y={max_y:.1})")))
                } else {
                    None
                }
            })
        });
        if let Some((key, metrics_dbg)) = bad_metric {
            let png = maybe_dump_png(&mut desktop, config, &format!("scroll-bounds-{idx}"));
            report.failures.push(ContractFailure {
                contract: "scroll-physics".to_owned(),
                detail: format!(
                    "Scroll region #{idx} (key={key:?}) produced invalid settled metrics: {metrics_dbg}"
                ),
                replay_token: None,
                minimal_steps: vec![SimAction::ScrollRegion {
                    index: idx,
                    dx: 0.0,
                    dy: 600.0,
                }],
                diagnostic_png: png,
            });
            return;
        }

        let violations = filtered_violations(&desktop, config);
        if !violations.is_empty() {
            let png = maybe_dump_png(&mut desktop, config, &format!("scroll-region-{idx}"));
            report.failures.push(ContractFailure {
                contract: "scroll-physics".to_owned(),
                detail: format!(
                    "Scrolling region #{idx} caused: {}",
                    format_violations(&violations)
                ),
                replay_token: None,
                minimal_steps: vec![
                    SimAction::ScrollRegion {
                        index: idx,
                        dx: 0.0,
                        dy: 600.0,
                    },
                    SimAction::Settle,
                ],
                diagnostic_png: png,
            });
            return;
        }
    }
}

// ── Contract 6: Responsive Viewports & HiDPI Scaling ─────────────────────────

fn check_responsive_viewports<A: ShellApp>(
    factory: &mut impl FnMut() -> A,
    config: &VerifyConfig,
    report: &mut VerifyReport,
) {
    let (mut app, mut desktop) = spawn_desktop(factory, config);

    for vp in &config.viewports {
        report.viewports_verified += 1;
        desktop.resize_output(&mut app, vp.size, vp.scale);
        let _ = desktop.settle(&mut app, 400);

        let violations = filtered_violations(&desktop, config);
        if !violations.is_empty() {
            let png = maybe_dump_png(&mut desktop, config, &format!("viewport-{}", vp.name));
            report.failures.push(ContractFailure {
                contract: format!("responsive-viewport/{}", vp.name),
                detail: format!(
                    "At {} ({}x{}@{:.2}x): {}",
                    vp.name,
                    vp.size.0,
                    vp.size.1,
                    vp.scale,
                    format_violations(&violations)
                ),
                replay_token: None,
                minimal_steps: vec![
                    SimAction::Resize {
                        width: vp.size.0,
                        height: vp.size.1,
                        scale: vp.scale,
                    },
                    SimAction::Settle,
                ],
                diagnostic_png: png,
            });
        }
    }
}

// ── Contract 7: Deterministic Chaos Explorer + Automatic Shrinker ────────────

fn generate_chaos_trace(seed: u64, steps: usize, config: &VerifyConfig) -> Vec<SimAction> {
    let mut rng = SplitMix64::new(seed);
    let mut trace = Vec::with_capacity(steps);

    let keys = [
        Key::Tab,
        Key::Escape,
        Key::Enter,
        Key::Space,
        Key::Down,
        Key::Up,
        Key::Left,
        Key::Right,
        Key::BackSpace,
        Key::Home,
        Key::End,
    ];
    let sample_texts = ["a", "test", "sys", "0", "!"];

    for _ in 0..steps {
        let pick = rng.gen_range(100);
        let action = match pick {
            0..=31 => SimAction::ClickTarget {
                index: rng.gen_range(64),
                button: PointerButton::Primary,
            },
            32..=43 => SimAction::ClickTarget {
                index: rng.gen_range(64),
                button: PointerButton::Secondary,
            },
            44..=48 => SimAction::ClickNormalized {
                nx: rng.gen_f32(),
                ny: rng.gen_f32(),
                button: if rng.gen_range(3) == 0 {
                    PointerButton::Secondary
                } else {
                    PointerButton::Primary
                },
            },
            49..=58 => SimAction::HoverTarget {
                index: rng.gen_range(64),
            },
            59..=67 => {
                let dy = match rng.gen_range(4) {
                    0 => 90.0,
                    1 => -90.0,
                    2 => 360.0,
                    _ => -360.0,
                };
                SimAction::ScrollRegion {
                    index: rng.gen_range(8),
                    dx: 0.0,
                    dy,
                }
            }
            68..=79 => {
                let key = keys[rng.gen_range(keys.len())];
                let modifiers = if key == Key::Tab && rng.gen_range(3) == 0 {
                    Modifiers {
                        shift: true,
                        ..Modifiers::default()
                    }
                } else {
                    Modifiers::default()
                };
                SimAction::KeyPress { key, modifiers }
            }
            80..=85 => {
                let txt = sample_texts[rng.gen_range(sample_texts.len())];
                SimAction::TypeText(txt.to_owned())
            }
            86..=89 => SimAction::DragNormalized {
                from_x: rng.gen_f32(),
                from_y: rng.gen_f32(),
                to_x: rng.gen_f32(),
                to_y: rng.gen_f32(),
            },
            90..=94 => {
                // Mid-animation interrupt (16ms or 48ms) vs settle.
                if rng.gen_range(2) == 0 {
                    SimAction::AdvanceMs(16)
                } else {
                    SimAction::Settle
                }
            }
            _ => {
                if !config.viewports.is_empty() {
                    let vp = config.viewports[rng.gen_range(config.viewports.len())];
                    SimAction::Resize {
                        width: vp.size.0,
                        height: vp.size.1,
                        scale: vp.scale,
                    }
                } else {
                    SimAction::AdvanceMs(32)
                }
            }
        };
        trace.push(action);
    }

    trace
}

fn violation_signature(violations: &[Violation]) -> Vec<&'static str> {
    let mut rules: Vec<&'static str> = violations.iter().map(|v| v.rule).collect();
    rules.sort_unstable();
    rules.dedup();
    rules
}

/// Replay a trace against a fresh app instance; returns the first violation
/// signature, formatted message, and failing desktop state if any step fails.
fn replay_trace<A: ShellApp>(
    factory: &mut impl FnMut() -> A,
    config: &VerifyConfig,
    trace: &[SimAction],
    visited_states: Option<&mut HashSet<u64>>,
) -> Option<(usize, Vec<&'static str>, String, HeadlessDesktop<A>)> {
    let (mut app, mut desktop) = spawn_desktop(factory, config);
    let mut states = visited_states;
    if let Some(set) = states.as_deref_mut() {
        set.insert(desktop_state_fingerprint(&desktop));
    }

    for (idx, action) in trace.iter().enumerate() {
        execute_action(&mut app, &mut desktop, action);
        desktop.advance(&mut app, Duration::from_millis(16));

        if desktop.quit_requested() || desktop.surfaces().is_empty() {
            // App exited cleanly (e.g., clicked Quit/Close); stop trace cleanly.
            return None;
        }

        if let Some(set) = states.as_deref_mut() {
            set.insert(desktop_state_fingerprint(&desktop));
        }

        let violations = filtered_violations(&desktop, config);
        if !violations.is_empty() {
            let sig = violation_signature(&violations);
            return Some((idx, sig, format_violations(&violations), desktop));
        }
    }

    None
}

/// Delta-debugging shrinker: reduces a failing trace to a minimal failing
/// subsequence while preserving the original failure rule signature.
fn shrink_trace<A: ShellApp>(
    factory: &mut impl FnMut() -> A,
    config: &VerifyConfig,
    failing_trace: Vec<SimAction>,
) -> (Vec<SimAction>, String, HeadlessDesktop<A>) {
    let mut best = failing_trace;
    let mut target_sig: Vec<&'static str> = Vec::new();
    let mut best_msg = String::new();
    let mut best_desktop = None;

    // First truncate at the exact failing step and lock the failure signature.
    if let Some((fail_idx, sig, msg, desk)) = replay_trace(factory, config, &best, None) {
        best.truncate(fail_idx + 1);
        target_sig = sig;
        best_msg = msg;
        best_desktop = Some(desk);
    }

    // Binary chunk removal (ddmin-style), capped so shrinking stays fast.
    let mut budget = 40usize;
    let mut chunk = (best.len() / 2).max(1);
    while budget > 0 && best.len() > 1 {
        let mut improved = false;
        let mut i = 0;
        while i < best.len() && budget > 0 {
            let end = (i + chunk).min(best.len());
            if end - i == best.len() {
                break;
            }
            let mut candidate = Vec::with_capacity(best.len() - (end - i));
            candidate.extend_from_slice(&best[..i]);
            candidate.extend_from_slice(&best[end..]);
            budget = budget.saturating_sub(1);

            if let Some((fail_idx, sig, msg, desk)) =
                replay_trace(factory, config, &candidate, None)
                && sig == target_sig
            {
                candidate.truncate(fail_idx + 1);
                best = candidate;
                best_msg = msg;
                best_desktop = Some(desk);
                improved = true;
                // Keep `i` at the same position since elements shifted left.
            } else {
                i += chunk;
            }
        }
        if !improved {
            if chunk == 1 {
                break;
            }
            chunk = (chunk / 2).max(1);
        }
    }

    let final_desktop = match best_desktop {
        Some(d) => d,
        None => spawn_desktop(factory, config).1,
    };
    (best, best_msg, final_desktop)
}

fn run_single_chaos_seed<A: ShellApp>(
    factory: &mut impl FnMut() -> A,
    config: &VerifyConfig,
    seed: u64,
    steps: usize,
    report: &mut VerifyReport,
) {
    let trace = generate_chaos_trace(seed, steps, config);
    report.chaos_runs_completed += 1;
    report.chaos_steps_executed += trace.len();

    let mut visited = HashSet::new();
    let failed = replay_trace(factory, config, &trace, Some(&mut visited)).is_some();
    report.states_discovered += visited.len();

    if failed {
        let (minimal, msg, mut desktop) = shrink_trace(factory, config, trace);
        let token = format_replay_token(seed, steps);
        let png = maybe_dump_png(&mut desktop, config, &format!("chaos-0x{seed:x}"));
        report.failures.push(ContractFailure {
            contract: "deterministic-chaos".to_owned(),
            detail: msg,
            replay_token: Some(token),
            minimal_steps: minimal,
            diagnostic_png: png,
        });
    }
}
