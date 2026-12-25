//! Downstream-style Triton verification test for `triton-demo`.
//!
//! Demonstrates how any `TritonApp` (like `triton-demo` or `crucible`) gets
//! exhaustive control sweeps, hover-stability checks, overlay & layered Escape
//! contracts, keyboard focus traversal, scroll physics, responsive viewports,
//! and seeded chaos fuzzing with automatic shrinking in just a few lines.

#![forbid(unsafe_code)]

use triton_demo::DemoApp;
use triton_kit::verify::{KitVerifyConfig, verify_triton_app};

#[test]
fn demo_app_satisfies_triton_contracts() {
    let report = verify_triton_app(DemoApp::new, KitVerifyConfig::fast());
    println!("{}", report.format_summary());
    report.assert_passed();
}
