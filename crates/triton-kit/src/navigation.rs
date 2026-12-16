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
use crate::toolbar::{HeaderBar, ToolbarStyle, ToolbarView, header_bar, toolbar_view};
use crate::{ButtonSize, ButtonTone, IconButton, Theme, icon_button};
use triton_design::color::Color;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::motion::{PRESS_SCALE, Spring};
use triton_design::shape::{CORNER_SMOOTHING, Density, RADII, SIZE, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::style::{Edges, SubtreeTransform};
use triton_engine::ui::{
    ClickHandler, CursorShape, Element, InputEvent, Key, NodeKey, Shortcut, col, icon, row, text,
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

/// Build a [`SplitNavItem`] with `primary_container` active pill (settling to
/// `surface_container_high` when `!ctx.window_focused`).
pub fn split_nav_item<M: 'static>(
    theme: &Theme,
    ctx: &ViewContext<'_>,
    spec: SplitNavItem<M>,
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

    let on_key_click = spec.on_click.clone();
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
        .on_click(spec.on_click)
        .on_key(move |ev| match ev {
            InputEvent::KeyDown {
                key: Key::Enter | Key::Space,
                ..
            } => Some(on_key_click.call()),
            _ => None,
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

/// Adaptive master-detail [`SplitView`] with a docked `Material::Mica` sidebar
/// (settling to opaque `surface_container_low` when unfocused) beside a solid
/// `surface` content canvas, plus optional trailing inspector pane and automatic
/// `SizeClass::Compact` drill-in collapse.
pub struct SplitView<M> {
    pub key: NodeKey,
    pub sidebar_width: f32,
    pub sidebar_header: Option<Element<M>>,
    pub sidebar_items: Vec<Element<M>>,
    pub content: Element<M>,
    /// Optional trailing inspector pane (shown on `Expanded` when `show_inspector` is true).
    pub inspector: Option<Element<M>>,
    pub inspector_width: f32,
    pub show_inspector: bool,
    /// Optional explicit override for compact drill-in state (`Some(true)` = content,
    /// `Some(false)` = sidebar, `None` = managed automatically in `WidgetStateStore`).
    pub compact_show_content: Option<bool>,
}

impl<M> SplitView<M> {
    pub fn new(
        key: impl Into<NodeKey>,
        sidebar_items: Vec<Element<M>>,
        content: Element<M>,
    ) -> Self {
        Self {
            key: key.into(),
            sidebar_width: SPLIT_SIDEBAR_WIDTH,
            sidebar_header: None,
            sidebar_items,
            content,
            inspector: None,
            inspector_width: SPLIT_INSPECTOR_WIDTH,
            show_inspector: true,
            compact_show_content: None,
        }
    }

    #[must_use]
    pub fn sidebar_width(mut self, width: f32) -> Self {
        self.sidebar_width = width;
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
            pane = pane.w(spec.sidebar_width).flex_shrink(0.0);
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
            return col()
                .id(key)
                .w_full()
                .h_full()
                .flex_1()
                .bg(s.surface)
                .shortcut_local(Shortcut::alt(Key::Left), move |cx| {
                    cx.state
                        .get_or_default::<SplitCompactState>(key)
                        .showing_content = false;
                })
                .shortcut_local(Shortcut::plain(Key::Escape), move |cx| {
                    cx.state
                        .get_or_default::<SplitCompactState>(key)
                        .showing_content = false;
                })
                .child(spec.content);
        }

        // Clicking any sidebar item in Compact mode drills into the content pane.
        let wrapped_items = spec
            .sidebar_items
            .into_iter()
            .map(|item| {
                item.on_click_local(move |cx| {
                    cx.state
                        .get_or_default::<SplitCompactState>(key)
                        .showing_content = true;
                })
            })
            .collect();

        return col()
            .id(key)
            .w_full()
            .h_full()
            .flex_1()
            .child(build_sidebar(ctx, true, wrapped_items));
    }

    let sidebar_el = build_sidebar(ctx, false, spec.sidebar_items);
    let content_el = col()
        .id(key.child("content"))
        .flex_1()
        .min_w(0.0)
        .h_full()
        .bg(s.surface)
        .child(spec.content);

    let show_inspector = spec.show_inspector && size_class == SizeClass::Expanded;
    let inspector_pair = (show_inspector).then_some(spec.inspector).flatten();

    let mut root = row()
        .id(key)
        .w_full()
        .h_full()
        .flex_1()
        .child(sidebar_el)
        .child(divider(Orientation::Vertical, theme))
        .child(content_el);

    if let Some(inspector) = inspector_pair {
        root = root.child(divider(Orientation::Vertical, theme)).child(
            col()
                .id(key.child("inspector"))
                .w(spec.inspector_width)
                .h_full()
                .flex_shrink(0.0)
                .bg(s.surface_container_low)
                .child(inspector),
        );
    }

    root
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
    pub density: Density,
    pub show_window_controls: bool,
    pub scroll_key: Option<NodeKey>,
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
            density: Density::Default,
            show_window_controls: false,
            scroll_key: None,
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
    pub fn scroll_key(mut self, scroll_key: impl Into<NodeKey>) -> Self {
        self.scroll_key = Some(scroll_key.into());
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
    let dir = {
        let st = ctx.state::<NavTransitionState>(key);
        if st.last_depth == 0 {
            st.last_depth = spec.depth;
            st.direction = 0.0;
        } else if st.last_depth != spec.depth {
            st.direction = if spec.depth > st.last_depth {
                1.0
            } else {
                -1.0
            };
            st.last_depth = spec.depth;
        }
        st.direction
    };

    // Animate offset from ±24px -> 0px per depth step via Spring::SPATIAL.
    let slide_key = key.child(("slide", spec.depth));
    let progress = ctx.anim.spring_with_velocity(
        slide_key,
        if dir == 0.0 { 1.0 } else { 0.0 },
        1.0,
        0.0,
        Spring::SPATIAL,
        0.001,
    );
    let offset_x = (1.0 - progress) * 24.0 * dir;
    let alpha = progress.clamp(0.0, 1.0);

    let mut hb = HeaderBar::new(key.child("header"))
        .title(spec.title)
        .density(spec.density)
        .show_window_controls(spec.show_window_controls)
        .scrolled(spec.scroll_key.is_some_and(|sk| !ctx.is_scrolled_top(sk)));

    if let Some(sub) = spec.subtitle {
        hb = hb.subtitle(sub);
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
        .style(ToolbarStyle::Flat)
        .top_bar(top_bar);
    if let Some(sk) = spec.scroll_key {
        tb = tb.scroll_key(sk);
    }

    let mut root = toolbar_view(theme, ctx, tb);
    if spec.can_pop {
        let pop_alt = spec.on_pop.clone();
        let pop_esc = spec.on_pop.clone();
        let pop_mouse = spec.on_pop;
        root = root
            .shortcut(Shortcut::alt(Key::Left), pop_alt)
            .shortcut(Shortcut::plain(Key::Escape), pop_esc)
            .on_back_click(pop_mouse);
    }
    root
}
