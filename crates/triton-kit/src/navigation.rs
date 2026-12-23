//! Adaptive desktop navigation skeletons (Phase 2 · #106):
//! - [`SplitView`] / [`split_view`]: docked `Material::Mica` sidebar (with
//!   unfocused window settling, `primary_container` active pill `SplitNavItem`s,
//!   and quiet section headers) beside a grounded solid `surface` content canvas.
//!   Auto-collapses into a drill-in stack on `SizeClass::Compact` and supports
//!   an optional trailing inspector pane.
//! - [`NavigationStack`] & [`NavigationView`] / [`navigation_view`]: push/pop
//!   page stack with automatic [`HeaderBar`] back button, `Esc` / `Alt+Left` /
//!   mouse-back pop support, and interruptible spring slide/fade transitions.

use crate::surface::{
    Orientation, ScrollArea, ScrollAreaOptions, ScrollExtent, divider, scroll_area,
};
use crate::theme::{MaterialExt, StateLayerExt};
use crate::toolbar::{
    FullscreenChrome, HeaderBar, ToolbarStyle, ToolbarView, header_bar, toolbar_view,
};
use crate::{ButtonSize, ButtonTone, IconButton, Theme, icon_button};
use std::time::{Duration, Instant};
use triton_design::color::Color;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::motion::{PRESS_SCALE, Spring};
use triton_design::shape::{CORNER_SMOOTHING, Density, RADII, SIZE, SPACE};
use triton_design::typography::TypeStyle;

use triton_engine::style::{Edges, SubtreeTransform};
use triton_engine::ui::{
    ClickHandler, CursorShape, DragPhase, Element, InputEvent, Key, NodeKey, Shortcut, box_, col,
    icon, row, text,
};
use triton_engine::{SizeClass, ViewContext};

/// Default docked sidebar width in logical px.
pub const SPLIT_SIDEBAR_WIDTH: f32 = 240.0;
/// Default trailing inspector pane width in logical px.
pub const SPLIT_INSPECTOR_WIDTH: f32 = 280.0;

// ── SplitView nav items & section headers ────────────────────────────────────

/// Quiet uppercase section header inside a [`SplitView`] sidebar.
pub fn split_section_header<M>(label: impl Into<String>, theme: &Theme) -> Element<M> {
    row()
        .w_full()
        .h(26.0)
        .p(Edges::new(SPACE[1], 10.0, 0.0, 10.0))
        .items_center()
        .child(text(
            label.into(),
            TypeStyle::LABEL_S,
            theme.scheme.on_surface_variant,
        ))
}

/// One navigation item in a [`SplitView`] sidebar.
pub struct SplitNavItem<M> {
    pub key: NodeKey,
    pub icon: Option<Icon>,
    pub label: String,
    pub trailing: Option<Element<M>>,
    pub active: bool,
    pub density: Density,
    pub on_click: ClickHandler<M>,
}

impl<M> SplitNavItem<M> {
    pub fn new(
        key: impl Into<NodeKey>,
        label: impl Into<String>,
        active: bool,
        on_click: impl Into<ClickHandler<M>>,
    ) -> Self {
        Self {
            key: key.into(),
            icon: None,
            label: label.into(),
            trailing: None,
            active,
            density: Density::Default,
            on_click: on_click.into(),
        }
    }

    #[must_use]
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
        self
    }

    #[must_use]
    pub fn trailing(mut self, el: Element<M>) -> Self {
        self.trailing = Some(el);
        self
    }

    #[must_use]
    pub fn density(mut self, density: Density) -> Self {
        self.density = density;
        self
    }
}

/// One entry in a [`SplitView`] sidebar.
pub enum SplitSidebarEntry<M> {
    /// Non-interactive section heading (skipped by keyboard navigation and
    /// never triggers compact drill-in).
    Section(String),
    /// Actionable navigation item (supports click, Enter/Space, Up/Down focus
    /// traversal, and automatic compact drill-in).
    Nav(SplitNavItem<M>),
    /// Arbitrary custom element (left untouched by SplitView).
    Custom(Element<M>),
}

impl<M> From<SplitNavItem<M>> for SplitSidebarEntry<M> {
    fn from(item: SplitNavItem<M>) -> Self {
        Self::Nav(item)
    }
}

/// Build a [`SplitNavItem`] with `primary_container` active pill (settling to
/// `surface_container_high` when `!ctx.window_focused`).
pub fn split_nav_item<M: 'static>(
    theme: &Theme,
    ctx: &ViewContext<'_>,
    spec: SplitNavItem<M>,
) -> Element<M> {
    build_split_nav_item(theme, ctx, spec, None, None, None)
}

fn build_split_nav_item<M: 'static>(
    theme: &Theme,
    ctx: &ViewContext<'_>,
    spec: SplitNavItem<M>,
    compact_split_key: Option<NodeKey>,
    prev_nav: Option<NodeKey>,
    next_nav: Option<NodeKey>,
) -> Element<M> {
    crate::require_key(spec.key, "split_nav_item");
    let s = &theme.scheme;
    let focused = ctx.window_focused;
    let h = spec.density.nav_item();

    let (fill, ink, icon_style) = if spec.active {
        if focused {
            (
                s.primary_container,
                s.on_primary_container,
                IconStyle::Filled,
            )
        } else {
            (s.surface_container_high, s.on_surface, IconStyle::Filled)
        }
    } else {
        (
            Color::TRANSPARENT,
            s.on_surface_variant,
            IconStyle::Outlined,
        )
    };

    let on_click = spec.on_click;
    let on_key_click = on_click.clone();
    row()
        .id(spec.key)
        .w_full()
        .h(h)
        .px(10.0)
        .gap(SPACE[1])
        .items_center()
        .rounded(RADII.full)
        .smoothing(CORNER_SMOOTHING)
        .bg(fill)
        .state_layers(fill, ink)
        .press_scale(PRESS_SCALE)
        .cursor(CursorShape::Pointer)
        .focusable()
        .focus_ring(2.0, s.primary)
        .on_click_action(move |cx| {
            if let Some(sk) = compact_split_key {
                cx.state
                    .get_or_default::<SplitCompactState>(sk)
                    .showing_content = true;
                cx.mark_dirty();
            }
            Some(on_click.call())
        })
        .on_key_action(move |ev, cx| match ev {
            InputEvent::KeyDown {
                key: Key::Enter | Key::Space,
                ..
            } => {
                if let Some(sk) = compact_split_key {
                    cx.state
                        .get_or_default::<SplitCompactState>(sk)
                        .showing_content = true;
                    cx.mark_dirty();
                }
                (true, Some(on_key_click.call()))
            }
            InputEvent::KeyDown { key: Key::Down, .. } => {
                if let Some(next) = next_nav {
                    cx.set_focus(Some(next));
                    cx.scroll_into_view(next);
                    (true, None)
                } else {
                    (false, None)
                }
            }
            InputEvent::KeyDown { key: Key::Up, .. } => {
                if let Some(prev) = prev_nav {
                    cx.set_focus(Some(prev));
                    cx.scroll_into_view(prev);
                    (true, None)
                } else {
                    (false, None)
                }
            }
            _ => (false, None),
        })
        .child_opt(spec.icon.map(|g| icon(g, icon_style, SIZE.icon_m, ink)))
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .child(text(spec.label, TypeStyle::LABEL_L, ink).truncate()),
        )
        .child_opt(spec.trailing)
}

// ── SplitView ────────────────────────────────────────────────────────────────

#[derive(Debug, Default)]
struct SplitCompactState {
    /// On `SizeClass::Compact`, whether the user drilled into the content pane.
    showing_content: bool,
}

#[derive(Debug, Default)]
struct SplitResizeState {
    width: Option<f32>,
    drag_start_width: f32,
    last_click_at: Option<Instant>,
}

/// Adaptive master-detail [`SplitView`] with a docked `Material::Mica` sidebar
/// (settling to opaque `surface_container_low` when unfocused) beside a solid
/// `surface` content canvas, plus optional trailing inspector pane, optional
/// draggable resize dividers (Phase 5 · #119), and automatic
/// `SizeClass::Compact` drill-in collapse.
pub struct SplitView<M> {
    pub key: NodeKey,
    pub sidebar_width: f32,
    /// Optional `(min, max)` logical width bounds enabling a draggable sidebar
    /// divider with `EwResize` cursor and double-click reset to `sidebar_width`.
    pub sidebar_resize_bounds: Option<(f32, f32)>,
    pub sidebar_header: Option<Element<M>>,
    pub sidebar_entries: Vec<SplitSidebarEntry<M>>,
    pub content: Element<M>,
    /// Optional trailing inspector pane (shown on `Expanded` when `show_inspector` is true).
    pub inspector: Option<Element<M>>,
    pub inspector_width: f32,
    /// Optional `(min, max)` logical width bounds enabling a draggable
    /// inspector divider with `EwResize` cursor and double-click reset.
    pub inspector_resize_bounds: Option<(f32, f32)>,
    pub show_inspector: bool,
    /// Optional explicit override for compact drill-in state (`Some(true)` = content,
    /// `Some(false)` = sidebar, `None` = managed automatically in `WidgetStateStore`).
    pub compact_show_content: Option<bool>,
    /// Callback emitted when the user navigates back from the content pane in
    /// controlled compact mode (`Alt+Left` / `Escape`).
    pub on_compact_back: Option<ClickHandler<M>>,
}

impl<M> SplitView<M> {
    pub fn new(
        key: impl Into<NodeKey>,
        sidebar_entries: Vec<SplitSidebarEntry<M>>,
        content: Element<M>,
    ) -> Self {
        Self {
            key: key.into(),
            sidebar_width: SPLIT_SIDEBAR_WIDTH,
            sidebar_resize_bounds: None,
            sidebar_header: None,
            sidebar_entries,
            content,
            inspector: None,
            inspector_width: SPLIT_INSPECTOR_WIDTH,
            inspector_resize_bounds: None,
            show_inspector: true,
            compact_show_content: None,
            on_compact_back: None,
        }
    }

    #[must_use]
    pub fn sidebar_width(mut self, width: f32) -> Self {
        self.sidebar_width = width;
        self
    }

    /// Enable interactive resizing of the sidebar pane between `min_w` and
    /// `max_w` logical px (`EwResize` cursor, double-click resets to default).
    #[must_use]
    pub fn resizable_sidebar(mut self, min_w: f32, max_w: f32) -> Self {
        self.sidebar_resize_bounds = Some((min_w.max(120.0), max_w.max(min_w.max(120.0))));
        self
    }

    #[must_use]
    pub fn sidebar_header(mut self, header: Element<M>) -> Self {
        self.sidebar_header = Some(header);
        self
    }

    #[must_use]
    pub fn inspector(mut self, inspector: Element<M>) -> Self {
        self.inspector = Some(inspector);
        self
    }

    #[must_use]
    pub fn inspector_width(mut self, width: f32) -> Self {
        self.inspector_width = width;
        self
    }

    /// Enable interactive resizing of the trailing inspector pane between
    /// `min_w` and `max_w` logical px (`EwResize` cursor, double-click resets).
    #[must_use]
    pub fn resizable_inspector(mut self, min_w: f32, max_w: f32) -> Self {
        self.inspector_resize_bounds = Some((min_w.max(160.0), max_w.max(min_w.max(160.0))));
        self
    }

    #[must_use]
    pub fn show_inspector(mut self, show: bool) -> Self {
        self.show_inspector = show;
        self
    }

    #[must_use]
    pub fn compact_show_content(mut self, show: Option<bool>) -> Self {
        self.compact_show_content = show;
        self
    }

    #[must_use]
    pub fn on_compact_back(mut self, on_back: impl Into<ClickHandler<M>>) -> Self {
        self.on_compact_back = Some(on_back.into());
        self
    }
}

/// Build an adaptive [`SplitView`].
pub fn split_view<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: SplitView<M>,
) -> Element<M> {
    crate::require_key(spec.key, "split_view");
    let key = spec.key;
    let s = &theme.scheme;
    let size_class = ctx.size_class();
    let focused = ctx.window_focused;

    let compact_drill_key =
        (size_class == SizeClass::Compact && spec.compact_show_content.is_none()).then_some(key);

    // Collect ordered nav item keys so Up/Down arrow keys traverse only
    // actionable navigation items (skipping section headers and custom nodes).
    let nav_keys: Vec<NodeKey> = spec
        .sidebar_entries
        .iter()
        .filter_map(|entry| match entry {
            SplitSidebarEntry::Nav(item) => Some(item.key),
            SplitSidebarEntry::Section(_) | SplitSidebarEntry::Custom(_) => None,
        })
        .collect();

    let render_sidebar_entries = |ctx: &ViewContext<'_>, entries: Vec<SplitSidebarEntry<M>>| {
        let mut nav_idx = 0usize;
        entries
            .into_iter()
            .map(|entry| match entry {
                SplitSidebarEntry::Section(label) => split_section_header(label, theme),
                SplitSidebarEntry::Custom(el) => el,
                SplitSidebarEntry::Nav(item) => {
                    let prev = nav_idx
                        .checked_sub(1)
                        .and_then(|i| nav_keys.get(i).copied());
                    let next = nav_keys.get(nav_idx + 1).copied();
                    nav_idx += 1;
                    build_split_nav_item(theme, ctx, item, compact_drill_key, prev, next)
                }
            })
            .collect::<Vec<_>>()
    };

    let sidebar_resize = PaneResizeConfig::new(
        key.child("sidebar-resize"),
        spec.sidebar_width,
        spec.sidebar_resize_bounds,
        1.0,
    );
    let inspector_resize = PaneResizeConfig::new(
        key.child("inspector-resize"),
        spec.inspector_width,
        spec.inspector_resize_bounds,
        -1.0,
    );
    let effective_sidebar_w = sidebar_resize.resolve_width(ctx);
    let effective_inspector_w = inspector_resize.resolve_width(ctx);

    let build_sidebar = |ctx: &mut ViewContext<'_>, full_width: bool, items: Vec<Element<M>>| {
        let scroll = scroll_area(
            ScrollArea {
                key: key.child("sidebar-scroll"),
                extent: ScrollExtent::Fill,
                options: ScrollAreaOptions {
                    gap: 2.0,
                    bleed: SPACE[1],
                    ..ScrollAreaOptions::default()
                },
            },
            theme,
            ctx.widgets(),
            items,
        );

        let mut pane = col()
            .id(key.child("sidebar"))
            .h_full()
            .p(Edges::all(SPACE[1]))
            .gap(SPACE[1])
            .child_opt(spec.sidebar_header.map(|h| h.flex_shrink(0.0)))
            .child(scroll);

        if full_width {
            pane = pane.w_full().flex_1();
        } else {
            pane = pane.w(effective_sidebar_w).flex_shrink(0.0);
        }

        // Focused: wallpaper-tinted Material::Mica; unfocused: calm opaque surface_container_low.
        if focused {
            pane.material(Material::Mica, theme)
        } else {
            pane.bg(s.surface_container_low)
        }
    };

    if size_class == SizeClass::Compact {
        let showing_content = spec
            .compact_show_content
            .unwrap_or_else(|| ctx.state::<SplitCompactState>(key).showing_content);
        if showing_content {
            let mut pane = col()
                .id(key)
                .w_full()
                .h_full()
                .flex_1()
                .bg(s.surface)
                .child(spec.content);
            if let Some(on_back) = spec.on_compact_back {
                let on_esc = on_back.clone();
                pane = pane
                    .shortcut(Shortcut::alt(Key::Left), on_back)
                    .shortcut(Shortcut::plain(Key::Escape), on_esc);
            } else {
                pane = pane
                    .shortcut_local(Shortcut::alt(Key::Left), move |cx| {
                        cx.state
                            .get_or_default::<SplitCompactState>(key)
                            .showing_content = false;
                        cx.mark_dirty();
                    })
                    .shortcut_local(Shortcut::plain(Key::Escape), move |cx| {
                        cx.state
                            .get_or_default::<SplitCompactState>(key)
                            .showing_content = false;
                        cx.mark_dirty();
                    });
            }
            return pane;
        }

        let items = render_sidebar_entries(ctx, spec.sidebar_entries);
        return col()
            .id(key)
            .w_full()
            .h_full()
            .flex_1()
            .child(build_sidebar(ctx, true, items));
    }

    let items = render_sidebar_entries(ctx, spec.sidebar_entries);
    let sidebar_el = build_sidebar(ctx, false, items);
    let content_el = col()
        .id(key.child("content"))
        .flex_1()
        .min_w(0.0)
        .h_full()
        .bg(s.surface)
        .child(spec.content);

    let show_inspector = spec.show_inspector && size_class == SizeClass::Expanded;
    let inspector_pair = (show_inspector).then_some(spec.inspector).flatten();

    let sidebar_divider = sidebar_resize.build_divider(theme, ctx.interaction);

    let mut root = row()
        .id(key)
        .w_full()
        .h_full()
        .flex_1()
        .child(sidebar_el)
        .child(sidebar_divider)
        .child(content_el);

    if let Some(inspector) = inspector_pair {
        let inspector_divider = inspector_resize.build_divider(theme, ctx.interaction);
        root = root.child(inspector_divider).child(
            col()
                .id(key.child("inspector"))
                .w(effective_inspector_w)
                .h_full()
                .flex_shrink(0.0)
                .bg(s.surface_container_low)
                .child(inspector),
        );
    }

    root
}

#[derive(Debug, Clone, Copy)]
struct PaneResizeConfig {
    key: NodeKey,
    default_width: f32,
    bounds: Option<(f32, f32)>,
    sign: f32,
}

impl PaneResizeConfig {
    fn new(key: NodeKey, default_width: f32, bounds: Option<(f32, f32)>, sign: f32) -> Self {
        Self {
            key,
            default_width,
            bounds,
            sign,
        }
    }

    fn resolve_width(&self, ctx: &mut ViewContext<'_>) -> f32 {
        if let Some((min_w, max_w)) = self.bounds {
            ctx.state::<SplitResizeState>(self.key)
                .width
                .unwrap_or(self.default_width)
                .clamp(min_w, max_w)
        } else {
            self.default_width
        }
    }

    fn build_divider<M: 'static>(
        &self,
        theme: &Theme,
        interaction: &triton_engine::InteractionState,
    ) -> Element<M> {
        let Some((min_w, max_w)) = self.bounds else {
            return divider(Orientation::Vertical, theme);
        };
        let handle_key = self.key;
        let default_width = self.default_width;
        let sign = self.sign;
        let active = interaction.is_dragging(handle_key) || interaction.is_hovered(handle_key);
        let line_color = if active {
            theme.scheme.primary
        } else {
            theme.scheme.outline_variant
        };
        let line_w = if active { 2.0 } else { 1.0 };

        // 1px layout slot holding the visible hairline + an overlaid 24px
        // pointer hit target (HIG Audit §1 minimum touch/pointer target).
        let hit_strip = row()
            .id(handle_key)
            .absolute()
            .inset_xy(-11.5, 0.0)
            .w(24.0)
            .h_full()
            .justify_center()
            .cursor(CursorShape::EwResize)
            .input_opaque()
            .on_drag_local(move |ev, cx| {
                let st = cx.state.get_or_default::<SplitResizeState>(handle_key);
                match ev.phase {
                    DragPhase::Start => {
                        st.drag_start_width = st.width.unwrap_or(default_width).clamp(min_w, max_w);
                    }
                    DragPhase::Move => {
                        let dx = (ev.pos.0 - ev.origin.0) * sign;
                        let next = (st.drag_start_width + dx).clamp(min_w, max_w);
                        if st.width.is_none_or(|w| (w - next).abs() > 0.25) {
                            st.width = Some(next);
                            cx.mark_dirty();
                        }
                    }
                    DragPhase::End | DragPhase::Cancel => {}
                }
            })
            .on_click_local(move |cx| {
                let st = cx.state.get_or_default::<SplitResizeState>(handle_key);
                let is_double = st.last_click_at.is_some_and(|prev| {
                    cx.now.saturating_duration_since(prev) <= Duration::from_millis(350)
                });
                if is_double {
                    st.width = Some(default_width.clamp(min_w, max_w));
                    st.last_click_at = None;
                    cx.mark_dirty();
                } else {
                    st.last_click_at = Some(cx.now);
                }
            })
            .child(box_().w(line_w).h_full().bg(line_color));

        box_().w(1.0).h_full().flex_shrink(0.0).child(hit_strip)
    }
}

/// Programmatically switch a [`SplitView`] back to the sidebar on `SizeClass::Compact`
/// (useful for wiring a compact HeaderBar back button).
pub fn split_view_show_sidebar(
    ctx: &mut triton_engine::LocalEventCtx<'_>,
    key: impl Into<NodeKey>,
) {
    ctx.state
        .get_or_default::<SplitCompactState>(key.into())
        .showing_content = false;
    ctx.mark_dirty();
}

// ── NavigationStack & NavigationView ─────────────────────────────────────────

/// Generic push/pop navigation stack for multi-level drill-in flows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationStack<P> {
    pages: Vec<P>,
}

impl<P> NavigationStack<P> {
    /// Create a stack starting at `root`.
    pub fn new(root: P) -> Self {
        Self { pages: vec![root] }
    }

    /// Push a new page onto the top of the stack.
    pub fn push(&mut self, page: P) {
        self.pages.push(page);
    }

    /// Pop the top page if deeper than root; never empties the stack.
    pub fn pop(&mut self) -> Option<P> {
        if self.pages.len() > 1 {
            self.pages.pop()
        } else {
            None
        }
    }

    /// Pop back to the root page, returning how many pages were popped.
    pub fn pop_to_root(&mut self) -> usize {
        let removed = self.pages.len().saturating_sub(1);
        self.pages.truncate(1);
        removed
    }

    /// Replace the current top page.
    pub fn replace_top(&mut self, page: P) {
        if let Some(top) = self.pages.last_mut() {
            *top = page;
        } else {
            self.pages.push(page);
        }
    }

    /// The currently visible (top) page.
    pub fn current(&self) -> &P {
        self.pages
            .last()
            .expect("NavigationStack always contains at least its root page")
    }

    /// Number of pages currently on the stack (`>= 1`).
    pub fn depth(&self) -> usize {
        self.pages.len()
    }

    /// Whether [`Self::pop`] can navigate back.
    pub fn can_pop(&self) -> bool {
        self.pages.len() > 1
    }

    /// Slice of all pages from root to top.
    pub fn pages(&self) -> &[P] {
        &self.pages
    }
}

#[derive(Debug, Default)]
struct NavTransitionState {
    last_depth: usize,
    direction: f32,
}

/// Specification for rendering the top page inside a [`navigation_view`].
pub struct NavigationView<M> {
    pub key: NodeKey,
    pub title: String,
    pub subtitle: Option<String>,
    pub depth: usize,
    pub can_pop: bool,
    pub pop_on_escape: bool,
    pub density: Density,
    pub show_window_controls: bool,
    pub toolbar_style: ToolbarStyle,
    pub fullscreen_chrome: FullscreenChrome,
    pub scroll_key: Option<NodeKey>,
    pub header_start: Vec<Element<M>>,
    pub header_center: Option<Element<M>>,
    pub header_end: Vec<Element<M>>,
    pub content: Element<M>,
    pub on_pop: ClickHandler<M>,
}

impl<M> NavigationView<M> {
    pub fn new(
        key: impl Into<NodeKey>,
        title: impl Into<String>,
        depth: usize,
        content: Element<M>,
        on_pop: impl Into<ClickHandler<M>>,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            subtitle: None,
            depth: depth.max(1),
            can_pop: depth > 1,
            pop_on_escape: true,
            density: Density::Default,
            show_window_controls: false,
            toolbar_style: ToolbarStyle::Flat,
            fullscreen_chrome: FullscreenChrome::AutoHide,
            scroll_key: None,
            header_start: Vec::new(),
            header_center: None,
            header_end: Vec::new(),
            content,
            on_pop: on_pop.into(),
        }
    }

    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    #[must_use]
    pub fn pop_on_escape(mut self, pop: bool) -> Self {
        self.pop_on_escape = pop;
        self
    }

    #[must_use]
    pub fn density(mut self, density: Density) -> Self {
        self.density = density;
        self
    }

    #[must_use]
    pub fn show_window_controls(mut self, show: bool) -> Self {
        self.show_window_controls = show;
        self
    }

    #[must_use]
    pub fn toolbar_style(mut self, style: ToolbarStyle) -> Self {
        self.toolbar_style = style;
        self
    }

    #[must_use]
    pub fn fullscreen_chrome(mut self, chrome: FullscreenChrome) -> Self {
        self.fullscreen_chrome = chrome;
        self
    }

    #[must_use]
    pub fn scroll_key(mut self, scroll_key: impl Into<NodeKey>) -> Self {
        self.scroll_key = Some(scroll_key.into());
        self
    }

    #[must_use]
    pub fn header_start(mut self, item: Element<M>) -> Self {
        self.header_start.push(item);
        self
    }

    #[must_use]
    pub fn header_center(mut self, center: Element<M>) -> Self {
        self.header_center = Some(center);
        self
    }

    #[must_use]
    pub fn header_end(mut self, item: Element<M>) -> Self {
        self.header_end.push(item);
        self
    }
}

/// Build a Libadwaita-class [`NavigationView`] with automatic [`HeaderBar`]
/// back button, `Esc` / `Alt+Left` / mouse-back pop support, and interruptible
/// spring slide/fade transitions.
pub fn navigation_view<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: NavigationView<M>,
) -> Element<M> {
    crate::require_key(spec.key, "navigation_view");
    let key = spec.key;

    // Detect depth change to trigger directional spring slide/fade.
    let (depth_changed, dir) = {
        let st = ctx.state::<NavTransitionState>(key);
        if st.last_depth == 0 {
            st.last_depth = spec.depth;
            st.direction = 0.0;
            (false, 0.0)
        } else if st.last_depth != spec.depth {
            st.direction = if spec.depth > st.last_depth {
                1.0
            } else {
                -1.0
            };
            st.last_depth = spec.depth;
            (true, st.direction)
        } else {
            (false, st.direction)
        }
    };

    // Seed the spring ONLY on depth changes; sample the live track on every
    // subsequent frame so the transition smoothly advances to 1.0 and stays
    // interruptible if the user pushes/pops mid-flight.
    let slide_key = key.child("slide");
    let progress = if depth_changed {
        ctx.anim
            .spring_with_velocity(slide_key, 0.0, 1.0, 0.0, Spring::SPATIAL, 0.005)
    } else {
        ctx.anim.spring(slide_key, 1.0, Spring::SPATIAL)
    };
    let swipe_x = if spec.can_pop && !ctx.anim.reduce_motion() {
        ctx.interaction.swipe_back_offset_for(key)
    } else {
        0.0
    };
    let offset_x = if ctx.anim.reduce_motion() {
        0.0
    } else {
        (1.0 - progress) * 24.0 * dir + swipe_x
    };
    let alpha = progress.clamp(0.0, 1.0);

    // ToolbarView below owns the scroll-under frosting + hairline so HeaderBar
    // never stacks Glass on Glass.
    let mut hb = HeaderBar::new(key.child("header"))
        .title(spec.title)
        .density(spec.density)
        .show_window_controls(spec.show_window_controls);

    if let Some(sub) = spec.subtitle {
        hb = hb.subtitle(sub);
    }
    if let Some(center) = spec.header_center {
        hb = hb.center(center);
    }
    if spec.can_pop {
        hb = hb.start(icon_button(
            theme,
            ctx.widgets(),
            IconButton {
                key: key.child("back"),
                icon: Icon::ArrowBack,
                size: ButtonSize::S,
                tone: ButtonTone::Text,
                on_click: Some(spec.on_pop.clone()),
                ..IconButton::default()
            },
        ));
    }
    for item in spec.header_start {
        hb = hb.start(item);
    }
    for item in spec.header_end {
        hb = hb.end(item);
    }

    let top_bar = header_bar(theme, ctx, hb);

    let animated_body = col()
        .w_full()
        .h_full()
        .flex_1()
        .min_h(0.0)
        .transform(SubtreeTransform::translation(offset_x, 0.0).with_opacity(alpha))
        .child(spec.content);

    let mut tb = ToolbarView::new(key.child("toolbar"), animated_body)
        .style(spec.toolbar_style)
        .fullscreen_chrome(spec.fullscreen_chrome)
        .top_bar(top_bar);
    if let Some(sk) = spec.scroll_key {
        tb = tb.scroll_key(sk);
    }

    let mut root = col()
        .id(key)
        .w_full()
        .h_full()
        .flex_1()
        .min_h(0.0)
        .child(toolbar_view(theme, ctx, tb));
    if spec.can_pop {
        let pop_alt = spec.on_pop.clone();
        let pop_mouse = spec.on_pop.clone();
        root = root
            .shortcut(Shortcut::alt(Key::Left), pop_alt)
            .on_back_click(pop_mouse);
        if spec.pop_on_escape {
            root = root.shortcut(Shortcut::plain(Key::Escape), spec.on_pop);
        }
    }
    root
}
