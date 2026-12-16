//! Every integration test of `triton-engine` in one binary: one link instead of one per file.

mod bench_scroll;
mod desktop_fundamentals;
mod headless;
mod layout_and_draw;
mod motion;
mod platform_seams;
mod retained_layout;
mod retained_layout_fuzz;
mod shell_requests;
mod vector_render;

// Headless renderers share the process EGL display. Dropping one terminates
// that display, so hold the guard until the renderer has been dropped.
fn lock_egl() -> std::sync::MutexGuard<'static, ()> {
    static DISPLAY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    DISPLAY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
