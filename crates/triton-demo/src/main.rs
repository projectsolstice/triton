//! `triton-demo` binary: interactive Wayland widget gallery by default, plus
//! headless `--snap`, `--tree`, and `--audit` modes for CI and visual review.

#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;
use triton_demo::data::DataMode;
use triton_demo::pages::DemoPage;
use triton_demo::theme_seeds::SeedPreset;
use triton_demo::{DEFAULT_SIZE, DemoApp, DemoState};
use triton_design::color::Variant;
use triton_design::shape::Density;
use triton_engine::{HeadlessRenderer, HeadlessSession, audit, write_png};
use triton_kit::run_triton_app;

#[derive(Debug, Parser)]
#[command(
    name = "triton-demo",
    about = "Interactive Libadwaita-class widget gallery and living reference spec for triton-kit"
)]
struct Cli {
    /// Render offscreen PNG snapshot(s) into DIR without Wayland.
    #[arg(long)]
    snap: Option<PathBuf>,

    /// Dump semantic `tree_json()` into DIR without Wayland.
    #[arg(long)]
    tree: Option<PathBuf>,

    /// Run headless runtime physics & layout audit without Wayland.
    #[arg(long)]
    audit: bool,

    /// Page(s) to render in headless mode (defaults to all 8 pages when omitted).
    #[arg(long = "page")]
    pages: Vec<String>,

    /// Color variant: `dark` or `light` (repeatable; defaults to `dark`).
    #[arg(long = "variant")]
    variants: Vec<String>,

    /// Wallpaper seed preset: cobalt, sage, terracotta, slate, amethyst.
    #[arg(long, default_value = "cobalt")]
    seed: String,

    /// Density tier: `default` or `compact`.
    #[arg(long, default_value = "default")]
    density: String,

    /// Copy dataset: `normal` or `worst`.
    #[arg(long, default_value = "normal")]
    data: String,

    /// Show the trailing Token Inspector pane (visible on Expanded widths).
    #[arg(long)]
    inspector: bool,

    /// Logical window size WIDTHxHEIGHT (e.g. `1180x780` or `520x720`).
    #[arg(long)]
    size: Option<String>,

    /// Logical-to-physical scale factor for snapshots.
    #[arg(long, default_value_t = 1.5)]
    scale: f32,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let headless = cli.snap.is_some() || cli.tree.is_some() || cli.audit;
    if !headless {
        if let Err(err) = run_triton_app(DemoApp::new()) {
            eprintln!("triton-demo: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    match run_headless(&cli) {
        Ok(0) => ExitCode::SUCCESS,
        Ok(violations) => {
            eprintln!("triton-demo: {violations} audit violation(s)");
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!("triton-demo: {err}");
            ExitCode::FAILURE
        }
    }
}

fn parse_size(raw: &str) -> Result<(u32, u32), String> {
    let (w, h) = raw
        .split_once('x')
        .or_else(|| raw.split_once('X'))
        .ok_or_else(|| format!("invalid --size {raw:?}; expected WIDTHxHEIGHT"))?;
    let w: u32 = w
        .parse()
        .map_err(|_| format!("invalid width in --size {raw:?}"))?;
    let h: u32 = h
        .parse()
        .map_err(|_| format!("invalid height in --size {raw:?}"))?;
    Ok((w.max(320), h.max(320)))
}

fn parse_variant(raw: &str) -> Result<Variant, String> {
    match raw.to_ascii_lowercase().as_str() {
        "dark" => Ok(Variant::Dark),
        "light" => Ok(Variant::Light),
        _ => Err(format!(
            "unknown --variant {raw:?} (expected dark or light)"
        )),
    }
}

fn run_headless(cli: &Cli) -> Result<usize, String> {
    let pages: Vec<DemoPage> = if cli.pages.is_empty() {
        DemoPage::ALL.to_vec()
    } else {
        cli.pages
            .iter()
            .map(|p| DemoPage::from_slug(p).ok_or_else(|| format!("unknown --page {p:?}")))
            .collect::<Result<_, _>>()?
    };

    let variants: Vec<Variant> = if cli.variants.is_empty() {
        vec![Variant::Dark]
    } else {
        cli.variants
            .iter()
            .map(|v| parse_variant(v))
            .collect::<Result<_, _>>()?
    };

    let seed =
        SeedPreset::from_slug(&cli.seed).ok_or_else(|| format!("unknown --seed {:?}", cli.seed))?;
    let density = match cli.density.to_ascii_lowercase().as_str() {
        "default" => Density::Default,
        "compact" => Density::Compact,
        other => return Err(format!("unknown --density {other:?}")),
    };
    let data_mode =
        DataMode::from_slug(&cli.data).ok_or_else(|| format!("unknown --data {:?}", cli.data))?;
    let (w, h) = match &cli.size {
        Some(raw) => parse_size(raw)?,
        None => DEFAULT_SIZE,
    };

    if let Some(dir) = &cli.snap {
        fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    if let Some(dir) = &cli.tree {
        fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }

    let mut renderer = if cli.snap.is_some() {
        Some(HeadlessRenderer::new().map_err(|e| format!("headless EGL init: {e}"))?)
    } else {
        None
    };

    let mut total_violations = 0usize;
    for variant in variants {
        for &page in &pages {
            let mut state = DemoState::new();
            state.page = page;
            state.variant = variant;
            state.seed = seed;
            state.density = density;
            state.data_mode = data_mode;
            state.show_inspector = cli.inspector;
            let app = DemoApp::with_state(state);

            let mut session = HeadlessSession::new((w as f32, h as f32), cli.scale);
            session.set_window_tiled(true);
            for _ in 0..45 {
                let _ = session.render(|ctx| app.build_view(ctx));
                session.advance(Duration::from_millis(16));
            }
            let _ = session.render(|ctx| app.build_view(ctx));

            let var_name = match variant {
                Variant::Dark => "dark",
                Variant::Light => "light",
            };
            let stem = format!("{}-{var_name}", page.slug());

            if cli.audit {
                let hits = audit::check_all(session.frame(), w as f32);
                for v in &hits {
                    eprintln!("AUDIT [{stem}]: {v}");
                }
                total_violations += hits.len();
            }

            if let Some(dir) = &cli.tree {
                let path = dir.join(format!("{stem}.json"));
                let json = session.tree_json();
                fs::write(&path, json).map_err(|e| format!("write {}: {e}", path.display()))?;
            }

            if let (Some(dir), Some(gpu)) = (&cli.snap, renderer.as_mut()) {
                let path = dir.join(format!("{stem}.png"));
                let backdrop = app.state.active_theme().scheme.surface;
                let (pw, ph, rgba) = gpu
                    .render_rgba_with_backdrop(&mut session, backdrop)
                    .map_err(|e| format!("render {stem}: {e}"))?;
                write_png(&path, pw, ph, &rgba)
                    .map_err(|e| format!("write {}: {e}", path.display()))?;
            }
        }
    }

    Ok(total_violations)
}
