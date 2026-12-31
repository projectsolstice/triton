//! `triton-engine`: Triton's owned Wayland + GLES3 UI toolkit.
//!
//! Architecture:
//! - `platform`: SCTK 0.21 + calloop + dynamic EGL/`wl_egl` multi-surface layer-shell host.
//! - `gpu`: GLES3 (`glow`) SDF uber-quad renderer (smooth corners, per-corner radii,
//!   inner borders, Glass 1px top highlight, soft drop shadows, scissor clipping, premultiplied alpha)
//!   plus instanced glyph rendering and `EGL_BUFFER_AGE_KHR` partial damage.
//! - `text`: `cosmic-text` + `swash` shaping and resettable/LRU shelf glyph atlas.
//! - [`ui`]: 100% safe declarative element builder API (`col`, `row`, `box_`, `text`, `icon`,
//!   `image`, `path`) backed by a retained Taffy layout tree, automatic (rotation-aware)
//!   hit-testing, hover/press/drag/focus/scroll, blur-region reporting, and a subtree transform
//!   stack (translate, scale, rotate, opacity).
//! - [`anim`]: springs, cubic-Bézier tweens, delays/stagger, presence, keyframes, clocks and
//!   shakes over any [`Animatable`] value.
//! - [`vector`]: Bézier [`Path`]s (SVG data, trim, morph, motion along a path) and
//!   linear / radial / conic [`Gradient`]s, rasterized into cached coverage masks.
//!
//! `unsafe` is FFI only, each module allowing it on its own: `platform/egl.rs` and
//! `platform/wl_egl.rs` (EGL and `wl_egl_window`), `platform/memory.rs` (glibc's allocator knobs), `gpu/mod.rs` and `gpu/offscreen.rs`
//! (GL calls, and the instance structs handed to GL as bytes), and `text/mod.rs` and
//! `text/ramp.rs` (atlas texture uploads). Everything else is safe.
//!
//! `platform`, `gpu`, `text`, `damage` and `timer` are private: the runtime is
//! reached through [`run`] and [`ShellApp`], text through [`TextEngine`], and
//! what a frame draws through [`draw`], for tests.
//!
//! **Start with `crates/triton-engine/GUIDE.md`** (compiled as doctests) for usage.
//!
//! Styled Material 3 Futura components live in `triton-kit`, keeping `triton-engine`
//! strictly shell-agnostic.
//!
//! ## Subtree transform design
//! Animated panels apply a hierarchical [`style::SubtreeTransform`] (translate + scale + rotate + opacity)
//! directly during quad/glyph emission, with glyph rasterization scale quantized to `0.125` steps
//! and positions computed at true floating-point scale. This keeps SDF corners, borders, and text
//! razor-sharp at arbitrary fractional display scales (e.g. 1.75×) without allocating per-panel
//! offscreen FBOs or thrashing the glyph atlas, while the resettable shelf atlas guarantees bounded
//! VRAM across long-running sessions.

// Compile and run every example in the engine guide as a doctest so the
// guide can never drift from the API.
#[cfg(doctest)]
#[doc = include_str!("../GUIDE.md")]
pub struct EngineGuide;

pub mod a11y;
pub mod anim;
pub mod audit;
mod damage;
pub mod desktop_sim;
pub mod draw;
pub mod error;
mod gpu;
pub mod headless;
pub mod image;
mod platform;
#[cfg(feature = "portal")]
pub mod portal;
#[cfg(feature = "portal")]
pub mod services;
pub mod style;
mod text;
mod timer;
pub mod ui;
pub mod vector;
pub mod verify;

pub use a11y::{A11yBridge, A11yNode, A11yNodeId, A11yRole, A11yStates, A11yTree, A11yTreeDiff};
pub use anim::{Animatable, Animator, Direction, Keyframes, Presence, Repeat, Transition};
pub use desktop_sim::{
    AnnotatedBox, DiagnosticOverlay, HeadlessDesktop, PointerTarget, SimSurface,
};
pub use error::EngineError;
pub use headless::{
    CompositeLayer, HeadlessRenderer, HeadlessSession, Script, ScriptEvent, ScriptEventKind,
    ScriptOutcome, ScriptTarget, composite_surfaces, encode_png, place_surface, write_png,
};
pub use image::{
    DRM_FORMAT_MOD_INVALID, DmaBufData, DmaBufPlane, ImageData, ImageFit, ImageId, ImageStore,
    ImageStyle,
};
mod preferences;
pub use platform::memory::{trim_allocator, tune_allocator};
pub use platform::{
    ActivationPayload, AppCommand, DesktopApp, DesktopShell, DesktopWindow, EventReceiver,
    EventSender, FileDropEvent, InputGrab, MultiWindowApp, MultiWindowShell, OutputInfo, Placement,
    PopupParent, PopupSpec, SessionLockEvent, ShellApp, SingleInstance, SingleInstanceGuard,
    SingleInstanceOutcome, SizeClass, SurfaceAnchor, SurfaceKeyboard, SurfaceKind, SurfaceLayer,
    SurfaceMargin, SurfaceMetrics, SurfaceSize, SurfaceSpec, ViewContext, WidgetContext,
    WindowGeometry, WindowId, WindowSpec, WindowStateStore, event_channel, parse_uri_list, run,
    run_desktop, run_desktop_with_events, run_multi_window, run_multi_window_with_events,
    run_with_events,
};
#[cfg(feature = "portal")]
pub use portal::{
    FileDialogRequest, FileFilter, PortalError, SaveFileRequest, open_directory, open_file_dialog,
    open_uri, save_file_dialog, spawn_file_dialog, spawn_open_directory, spawn_open_uri,
    spawn_save_file_dialog,
};
pub use preferences::{ButtonLayout, ColorPreference, DesktopPreferences, WindowButton};
pub use style::{Corners, DropShadow, Edges, FontSpec, Rect, Rgba, SubtreeTransform};
pub use text::{ShapedHitMap, TextEngine};
pub use triton_design::motion::{Easing, Motion, Spring};
pub use ui::{
    ActiveOverlay, AxisPhysics, BlurRect, BuiltFrame, Chord, CursorShape, DispatchResult,
    DragEvent, DragPhase, Element, EngineAction, FocusNode, InputEvent, InteractionState, Key,
    LayoutTree, LocalEventCtx, Modifiers, NodeFlags, NodeInfo, NodeKey, NodeKind, OverlayAlign,
    OverlayAnchor, OverlayDismiss, OverlayLayer, OverlayPlacement, OverlaySpec, PathContent,
    PointerButton, PointerDownLocal, PopupPromotion, RawInputEvent, ResizeEdge, ScrollAlign,
    ScrollDelta, ScrollMetrics, ScrollPhysics, ScrollUpdate, ScrollbarStyle, Shortcut,
    ShortcutBinding, SwipeBackState, TextAlign, TextOverflow, VirtualGrid, VirtualList,
    VirtualScrollState, WidgetStateStore, box_, col, detect_popup_overflow, icon, image,
    measure_tree, measure_tree_keyed, path, place_overlay, polyline, row, text, virtual_grid,
    virtual_list, virtual_list_variable, virtual_scroll_to_index,
};
pub use vector::{ColorStop, Gradient, LineJoin, Paint, Path, Stroke};
