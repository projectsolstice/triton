//! `triton-sim`: Tear MBT host binary + diagnostic visual verification runner.
//!
//! - When invoked by `tear test --host ...`, serves the Tear models (`desktop-interaction`
//!   and `icon-and-launcher`) over Tear's host protocol.
//! - When invoked with `--visual-audit <dir>`, runs a deterministic desktop interaction
//!   walkthrough and writes composited diagnostic PNGs (surface bounds, shaped input
//!   regions, hit targets, focus ring, cursor, and violations) to `<dir>`.

#![forbid(unsafe_code)]

mod desktop_model;
mod icon_model;
mod menu_model;
mod scroll_model;
mod sweep;
mod ux_contracts;

use std::path::PathBuf;

use desktop_model::{DesktopAction, DesktopApp, DesktopSimTest, SimKey, SimPanel};
use icon_model::IconSimTest;
use menu_model::MenuSimTest;
use scroll_model::ScrollSimTest;
use tear_host::{ErasedTest, serve_tests};
use triton_design::color::SNAPSHOT_BACKDROP_DARK;
use triton_engine::{DiagnosticOverlay, HeadlessRenderer};
use ux_contracts::UxContractTest;

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--visual-audit") {
        let out_dir = args
            .get(pos + 1)
            .map_or_else(|| PathBuf::from("target/visual-audit"), PathBuf::from);
        if let Err(err) = run_visual_audit(&out_dir) {
            eprintln!("visual-audit failed: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    if args.iter().any(|a| a == "--sweep") {
        let summary = sweep::run_exhaustive_sweep();
        println!(
            "Exhaustive sweep: {} surfaces, {} controls tested, {} violation(s)",
            summary.surfaces_swept,
            summary.controls_tested,
            summary.violations.len()
        );
        for v in summary.violations.iter().take(30) {
            println!("  VIOLATION: {v}");
        }
        if !summary.violations.is_empty() {
            std::process::exit(1);
        }
        return Ok(());
    }

    if args.iter().any(|a| a == "--contracts") {
        let failures = ux_contracts::run_all_contracts();
        println!("Desktop UX Contracts: {} failure(s)", failures.len());
        for f in &failures {
            println!("  FAIL [{}]: {}", f.contract, f.detail);
        }
        if !failures.is_empty() {
            std::process::exit(1);
        }
        return Ok(());
    }

    let tests: Vec<Box<dyn ErasedTest>> = vec![
        Box::new(DesktopSimTest),
        Box::new(IconSimTest),
        Box::new(MenuSimTest),
        Box::new(ScrollSimTest),
        Box::new(UxContractTest),
    ];
    serve_tests(tests)
}

fn run_visual_audit(out_dir: &PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(out_dir)?;
    let mut renderer = HeadlessRenderer::new()?;
    let mut app = DesktopApp::new();

    let steps: Vec<(&str, DesktopAction)> = vec![
        ("01_idle_desktop", DesktopAction::AdvanceMs(200)),
        (
            "02_launcher_open",
            DesktopAction::TogglePanel(SimPanel::Launcher),
        ),
        (
            "03_launcher_apps_scope",
            DesktopAction::KeyPress(SimKey::Ctrl2),
        ),
        (
            "04_launcher_scroll_down",
            DesktopAction::Scroll {
                target: 0,
                delta: 24,
            },
        ),
        (
            "05_launcher_dismiss",
            DesktopAction::KeyPress(SimKey::Escape),
        ),
        (
            "06_quick_settings",
            DesktopAction::TogglePanel(SimPanel::QuickSettings),
        ),
        (
            "07_quick_settings_dismiss",
            DesktopAction::ClickDesktop {
                x: 200,
                y: 500,
                right: false,
            },
        ),
        ("08_settings_appearance", DesktopAction::OpenSettings(0)),
        ("09_osd_volume", DesktopAction::ShowOsd(0)),
    ];

    let mut total_violations = 0usize;
    let mut action_errors = 0usize;
    for (name, action) in steps {
        let res = app.apply(action);
        if res.is_err() {
            action_errors += 1;
        }
        let violations = app.desktop.check_desktop_invariants();
        total_violations += violations.len();
        let annotations: Vec<triton_engine::AnnotatedBox> = if violations.is_empty() {
            Vec::new()
        } else {
            let label = violations
                .iter()
                .take(3)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ");
            app.desktop
                .z_order_top_to_bottom()
                .into_iter()
                .filter_map(|id| {
                    let s = app.desktop.surface(id)?;
                    Some(triton_engine::AnnotatedBox {
                        rect: s.rect,
                        label: label.clone(),
                    })
                })
                .collect()
        };
        let png = out_dir.join(format!("{name}.png"));
        app.desktop.write_diagnostic_png(
            &mut renderer,
            &png,
            SNAPSHOT_BACKDROP_DARK,
            DiagnosticOverlay::default(),
            &annotations,
        )?;
        println!(
            "[{name}] action={res:?} violations={} -> {}",
            violations.len(),
            png.display()
        );
        for v in &violations {
            println!("  VIOLATION: {v}");
        }
    }
    println!(
        "Visual audit complete: {total_violations} total violation(s), {action_errors} action error(s) across snapshots in {}",
        out_dir.display()
    );
    if total_violations > 0 || action_errors > 0 {
        return Err(format!(
            "visual audit failed with {total_violations} violation(s) and {action_errors} action error(s)"
        )
        .into());
    }
    Ok(())
}
