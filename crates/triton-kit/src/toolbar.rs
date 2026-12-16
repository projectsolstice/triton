//! Desktop window chrome and reading-width primitives (Libadwaita-class):
//! [`HeaderBar`], [`ToolbarView`], [`Clamp`], and [`ViewSwitcher`] / [`ViewStack`].
//!
//! Apps compose these directly (or inside [`crate::ApplicationWindow`]) so they
//! never hand-roll `HEADER_HEIGHT`, `justify_between()` titlebars, magic `720px`
//! widths, or scroll-under blur bookkeeping.

use std::time::{Duration, Instant};

use crate::theme::{MaterialExt, StateLayerExt};
use crate::{ButtonSize, ButtonTone, IconButton, Theme, icon_button};
use triton_design::color::{Color, STATE_LAYER};
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::motion::{PRESS_SCALE, Spring};
use triton_design::shape::{CORNER_SMOOTHING, Density, RADII, SIZE, SPACE, connected_corners};
use triton_design::typography::TypeStyle;
use triton_engine::style::{Corners, Edges, FontSpec};
use triton_engine::ui::{
    ClickHandler, CursorShape, DragPhase, Element, InputEvent, Key, NodeKey, box_, col, icon, row,
    text,
};
use triton_engine::{SizeClass, ViewContext};

/// Default comfortable reading / form column width (`Clamp`), in logical px.
pub const CLAMP_DEFAULT_WIDTH: f32 = 720.0;
const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(350);
const FULLSCREEN_REVEAL_STRIP: f32 = 8.0;

// ── Clamp ────────────────────────────────────────────────────────────────────

/// Centered reading-width container (`720px` default, configurable) for forms,
/// preferences pages, and reading views.
#[derive(Debug)]
pub struct Clamp<M> {
    pub max_width: f32,
    pub padding_x: f32,
    pub child: Element<M>,
}

impl<M> Clamp<M> {
    pub fn new(child: Element<M>) -> Self {
        Self {
            max_width: CLAMP_DEFAULT_WIDTH,
            padding_x: SPACE[3], // 16px
            child,
        }
    }

    #[must_use]
    pub fn max_width(mut self, max_width: f32) -> Self {
        self.max_width = max_width;
        self
    }

    #[must_use]
    pub fn padding_x(mut self, padding_x: f32) -> Self {
        self.padding_x = padding_x;
        self
    }

    /// Build the centered reading-width element.
    pub fn build(self) -> Element<M> {
        col()
            .w_full()
            .px(self.padding_x)
            .items_center()
            .child(col().w_full().max_w(self.max_width).child(self.child))
    }
}

/// Shorthand for a default `720px` centered [`Clamp`] around `child`.
pub fn clamp<M>(child: Element<M>) -> Element<M> {
    Clamp::new(child).build()
}

// ── HeaderBar ────────────────────────────────────────────────────────────────

/// Per-headerbar double-click tracker stored in [`triton_engine::WidgetStateStore`].
#[derive(Debug, Default, Clone)]
struct HeaderBarState {
    last_click: Option<Instant>,
}

/// Content and behavior of a Libadwaita-class desktop [`header_bar`].
///
/// Features true 3-slot optical centering (`start`, dead-center `title` or
/// `center` widget, `end`), automatic CSD drag-to-move and double-click
/// maximize/restore on empty space, quiet pill-to-squircle window controls,
/// unfocused window settling, and smooth scroll-under frosted `Material::Glass`
/// transition.
#[derive(Debug)]
pub struct HeaderBar<M> {
    pub key: NodeKey,
    pub density: Density,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    /// Custom center widget (e.g. [`view_switcher`]); overrides `title`/`subtitle`.
    pub center: Option<Element<M>>,
    /// Leading toolbar controls (back button, sidebar toggle, primary actions).
    pub start: Vec<Element<M>>,
    /// Trailing toolbar controls (placed before window controls).
    pub end: Vec<Element<M>>,
    /// Show native CSD minimize / maximize / close controls on the trailing edge.
    pub show_window_controls: bool,
    /// Enable CSD empty-space drag-to-move and double-click maximize/restore.
    pub draggable: bool,
    /// Whether content is currently scrolled underneath (activates frosted Glass + hairline).
    pub scrolled: bool,
    /// Render as a floating translucent Glass pill bar (for full-bleed HUD mode).
    pub floating: bool,
}

impl<M> Default for HeaderBar<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            density: Density::Default,
            title: None,
            subtitle: None,
            center: None,
            start: Vec::new(),
            end: Vec::new(),
            show_window_controls: true,
            draggable: true,
            scrolled: false,
            floating: false,
        }
    }
}

impl<M> HeaderBar<M> {
    pub fn new(key: impl Into<NodeKey>) -> Self {
        Self {
            key: key.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    #[must_use]
    pub fn center(mut self, center: Element<M>) -> Self {
        self.center = Some(center);
        self
    }

    #[must_use]
    pub fn start(mut self, item: Element<M>) -> Self {
        self.start.push(item);
        self
    }

    #[must_use]
    pub fn end(mut self, item: Element<M>) -> Self {
        self.end.push(item);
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
    pub fn draggable(mut self, draggable: bool) -> Self {
        self.draggable = draggable;
        self
    }

    #[must_use]
    pub fn scrolled(mut self, scrolled: bool) -> Self {
        self.scrolled = scrolled;
        self
    }

    #[must_use]
    pub fn floating(mut self, floating: bool) -> Self {
        self.floating = floating;
        self
    }
}

/// Build a true-centered 3-slot desktop [`HeaderBar`].
pub fn header_bar<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: HeaderBar<M>,
) -> Element<M> {
    crate::require_key(spec.key, "header_bar");
    let key = spec.key;
    let h = spec.density.header_bar();
    let pad_x = spec.density.pad_x();
    let compact = ctx.size_class() == SizeClass::Compact;
    let focused = ctx.window_focused;
    let maximized = ctx.window_maximized;
    let s = &theme.scheme;

    // Smoothly animate scroll-under frost progress (0 = flat, 1 = frosted Glass + hairline).
    let frost_target = if spec.floating || spec.scrolled {
        1.0
    } else {
        0.0
    };
    let frost = ctx
        .anim
        .spring(key.child("frost"), frost_target, Spring::EFFECTS_FAST)
        .clamp(0.0, 1.0);

    // Unfocused settling: dim title ink slightly so the active window leads visually.
    let title_ink = if focused {
        s.on_surface
    } else {
        s.on_surface.with_alpha(0.62)
    };
    let sub_ink = if focused {
        s.on_surface_variant
    } else {
        s.on_surface_variant.with_alpha(0.55)
    };

    let center_widget = spec.center.or_else(|| {
        spec.title.map(|t| {
            col()
                .items_center()
                .justify_center()
                .min_w(0.0)
                .child(text(t, TypeStyle::TITLE_M, title_ink).truncate())
                .child_opt(
                    spec.subtitle
                        .map(|sub| text(sub, TypeStyle::BODY_S, sub_ink).truncate()),
                )
        })
    });

    // Window controls (Minimize / Maximize-Restore / Close) wired straight to EngineAction.
    let mut end_items = spec.end;
    if spec.show_window_controls {
        let btn_size = match spec.density {
            Density::Default => ButtonSize::M,
            Density::Compact => ButtonSize::S,
        };
        let controls = row()
            .items_center()
            .gap(SPACE[0])
            .child(
                icon_button(
                    theme,
                    ctx.widgets(),
                    IconButton {
                        key: key.child("win-min"),
                        icon: Icon::Remove,
                        size: btn_size,
                        tone: ButtonTone::Text,
                        ..IconButton::default()
                    },
                )
                .on_click_local(|cx| cx.minimize_window()),
            )
            .child(
                icon_button(
                    theme,
                    ctx.widgets(),
                    IconButton {
                        key: key.child("win-max"),
                        icon: if maximized {
                            Icon::CloseFullscreen
                        } else {
                            Icon::OpenInFull
                        },
                        size: btn_size,
                        tone: ButtonTone::Text,
                        ..IconButton::default()
                    },
                )
                .on_click_local(|cx| cx.toggle_maximized()),
            )
            .child(
                icon_button(
                    theme,
                    ctx.widgets(),
                    IconButton {
                        key: key.child("win-close"),
                        icon: Icon::Close,
                        size: btn_size,
                        tone: ButtonTone::Text,
                        ..IconButton::default()
                    },
                )
                .on_click_local(|cx| cx.close_window()),
            );
        end_items.push(controls);
    }

    let start_slot = row()
        .items_center()
        .gap(SPACE[1])
        .flex_shrink(0.0)
        .children(spec.start);

    let end_slot = row()
        .items_center()
        .gap(SPACE[1])
        .flex_shrink(0.0)
        .children(end_items);

    // True optical centering on Medium/Expanded without overlapping side slots;
    // graceful inline yield on Compact.
    let inner = if compact {
        row()
            .w_full()
            .h(h)
            .px(pad_x)
            .gap(SPACE[1])
            .items_center()
            .child(start_slot)
            .child(
                row()
                    .flex_1()
                    .min_w(0.0)
                    .clip()
                    .justify_center()
                    .items_center()
                    .child_opt(center_widget),
            )
            .child(end_slot)
    } else {
        // Symmetric flex_1 side tracks keep the center optically at 50% of bar
        // width whenever slack exists, while constraining the center between the
        // start and end slots so long titles/switchers never overlap controls.
        row()
            .w_full()
            .h(h)
            .px(pad_x)
            .gap(SPACE[1])
            .items_center()
            .child(row().flex_1().min_w(0.0).items_center().child(start_slot))
            .child(
                row()
                    .flex_shrink(1.0)
                    .min_w(0.0)
                    .clip()
                    .items_center()
                    .justify_center()
                    .child_opt(center_widget),
            )
            .child(
                row()
                    .flex_1()
                    .min_w(0.0)
                    .items_center()
                    .justify_end()
                    .child(end_slot),
            )
    };

    let mut surface = col().id(key).w_full().flex_shrink(0.0).child(inner);

    if spec.floating {
        surface = surface
            .material(Material::Glass, theme)
            .rounded(RADII.full)
            .smoothing(0.0)
            .shadow(ShadowToken::FLOATING);
    } else {
        if frost > 0.01 {
            let glass_fill = theme.material_fill(Material::Glass);
            let bg = glass_fill.with_alpha(glass_fill.a * frost);
            surface = surface.bg(bg).blur_behind();
            if let Some(hl) = theme.material_highlight(Material::Glass) {
                surface = surface.top_highlight(hl.with_alpha(hl.a * frost));
            }
        }
        // Always reserve the 1px hairline slot so scroll-under frosting never
        // shifts layout height.
        let hairline = if frost > 0.01 {
            s.on_surface
                .with_alpha(STATE_LAYER.disabled_container * frost)
        } else {
            Color::TRANSPARENT
        };
        surface = surface.child(box_().w_full().h(1.0).bg(hairline));
    }

    if spec.draggable {
        surface = surface
            .input_opaque()
            .on_drag_local(move |ev, cx| {
                if ev.phase == DragPhase::Move {
                    let (dx, dy) = ev.delta();
                    if dx.hypot(dy) >= 4.0 {
                        cx.start_window_move();
                    }
                }
            })
            .on_click_local(move |cx| {
                let click_now = cx.now();
                let st = cx.state.get_or_default::<HeaderBarState>(key);
                let is_double = st.last_click.is_some_and(|prev| {
                    click_now.saturating_duration_since(prev) <= DOUBLE_CLICK_WINDOW
                });
                if is_double {
                    st.last_click = None;
                    cx.toggle_maximized();
                } else {
                    st.last_click = Some(click_now);
                }
            });
    }

    surface
}

// ── ToolbarView ──────────────────────────────────────────────────────────────

/// Visual mode of a [`ToolbarView`]'s top and bottom bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolbarStyle {
    /// Flat and borderless at `scroll = 0`; smoothly transitions to frosted
    /// `Material::Glass` + hairline when content scrolls underneath.
    #[default]
    Flat,
    /// Always frosted `Material::Glass` + subtle hairline.
    Raised,
    /// Bars float over a full-bleed content canvas as translucent `Glass` HUDs
    /// (for VM viewports, image/video viewers, and canvases).
    FloatingHud,
}

/// How [`ToolbarView`] behaves when `ctx.window_fullscreen` is `true`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FullscreenChrome {
    /// Hide top/bottom bars in fullscreen; reveal when the pointer hits the top edge.
    #[default]
    AutoHide,
    /// Keep bars visible in fullscreen.
    AlwaysShow,
    /// Hide bars completely in fullscreen.
    AlwaysHide,
}

#[derive(Debug, Default)]
struct FullscreenRevealState {
    revealed: bool,
}

/// Libadwaita-class `AdwToolbarView`: composes a top bar, scrollable/content
/// body, and optional bottom bar with automatic scroll-under frosting,
/// floating HUD mode, and fullscreen chrome auto-hide.
#[derive(Debug)]
pub struct ToolbarView<M> {
    pub key: NodeKey,
    pub style: ToolbarStyle,
    pub fullscreen_chrome: FullscreenChrome,
    /// Optional scroll container key whose `is_scrolled_top` / `is_scrolled_bottom`
    /// drives automatic header/footer frost state.
    pub scroll_key: Option<NodeKey>,
    pub top_bar: Option<Element<M>>,
    pub bottom_bar: Option<Element<M>>,
    pub content: Element<M>,
}

impl<M> ToolbarView<M> {
    pub fn new(key: impl Into<NodeKey>, content: Element<M>) -> Self {
        Self {
            key: key.into(),
            style: ToolbarStyle::Flat,
            fullscreen_chrome: FullscreenChrome::AutoHide,
            scroll_key: None,
            top_bar: None,
            bottom_bar: None,
            content,
        }
    }

    #[must_use]
    pub fn style(mut self, style: ToolbarStyle) -> Self {
        self.style = style;
        self
    }

    #[must_use]
    pub fn fullscreen_chrome(mut self, mode: FullscreenChrome) -> Self {
        self.fullscreen_chrome = mode;
        self
    }

    #[must_use]
    pub fn scroll_key(mut self, scroll_key: impl Into<NodeKey>) -> Self {
        self.scroll_key = Some(scroll_key.into());
        self
    }

    #[must_use]
    pub fn top_bar(mut self, bar: Element<M>) -> Self {
        self.top_bar = Some(bar);
        self
    }

    #[must_use]
    pub fn bottom_bar(mut self, bar: Element<M>) -> Self {
        self.bottom_bar = Some(bar);
        self
    }
}

/// Build a [`ToolbarView`] composing top bar + content + optional bottom bar.
pub fn toolbar_view<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: ToolbarView<M>,
) -> Element<M> {
    crate::require_key(spec.key, "toolbar_view");
    let key = spec.key;
    let s = &theme.scheme;

    let scrolled_top = spec.scroll_key.is_some_and(|sk| !ctx.is_scrolled_top(sk));
    let scrolled_bottom = spec
        .scroll_key
        .is_some_and(|sk| !ctx.is_scrolled_bottom(sk));

    let fullscreen = ctx.window_fullscreen;
    if !fullscreen {
        ctx.state::<FullscreenRevealState>(key).revealed = false;
    }
    let revealed = ctx.state::<FullscreenRevealState>(key).revealed;
    let show_bars = match (fullscreen, spec.fullscreen_chrome) {
        (false, _) | (true, FullscreenChrome::AlwaysShow) => true,
        (true, FullscreenChrome::AlwaysHide) => false,
        (true, FullscreenChrome::AutoHide) => revealed,
    };

    let auto_hide_active = fullscreen && spec.fullscreen_chrome == FullscreenChrome::AutoHide;
    let attach_auto_hide_leave = |mut el: Element<M>| -> Element<M> {
        if auto_hide_active {
            if el.key.is_none() {
                el = el.id(key.child("fs-top-bar"));
            }
            el.on_hover_local(move |hovered, cx| {
                if !hovered {
                    cx.state
                        .get_or_default::<FullscreenRevealState>(key)
                        .revealed = false;
                    cx.mark_dirty();
                }
            })
        } else {
            el
        }
    };

    let top_frost_target = if spec.style == ToolbarStyle::Raised || scrolled_top {
        1.0
    } else {
        0.0
    };
    let bottom_frost_target = if spec.style == ToolbarStyle::Raised || scrolled_bottom {
        1.0
    } else {
        0.0
    };
    let top_frost = ctx.anim.spring(
        key.child("top-frost"),
        top_frost_target,
        Spring::EFFECTS_FAST,
    );
    let bottom_frost = ctx.anim.spring(
        key.child("bottom-frost"),
        bottom_frost_target,
        Spring::EFFECTS_FAST,
    );

    let wrap_bar = |bar: Element<M>, frost: f32, bottom: bool| -> Element<M> {
        let hairline_color = if frost > 0.01 {
            s.on_surface
                .with_alpha(STATE_LAYER.disabled_container * frost)
        } else {
            Color::TRANSPARENT
        };
        let hairline = box_().w_full().h(1.0).bg(hairline_color);
        let mut container = col()
            .id(key.child(if bottom { "bottom-wrap" } else { "top-wrap" }))
            .w_full()
            .flex_shrink(0.0);
        if frost > 0.01 {
            let glass = theme.material_fill(Material::Glass);
            container = container
                .bg(glass.with_alpha(glass.a * frost))
                .blur_behind();
            if let Some(hl) = theme.material_highlight(Material::Glass) {
                container = container.top_highlight(hl.with_alpha(hl.a * frost));
            }
        }
        if bottom {
            container = container.child(hairline).child(bar);
        } else {
            container = container.child(bar).child(hairline);
        }
        container
    };

    let wrap_floating_hud = |bar: Element<M>, id: &'static str| -> Element<M> {
        box_()
            .id(key.child(id))
            .w_full()
            .material(Material::Glass, theme)
            .rounded(RADII.lg)
            .smoothing(CORNER_SMOOTHING)
            .shadow(ShadowToken::FLOATING)
            .input_opaque()
            .child(bar)
    };

    match spec.style {
        ToolbarStyle::FloatingHud => {
            let mut root = box_()
                .id(key)
                .w_full()
                .h_full()
                .flex_1()
                .child(box_().w_full().h_full().child(spec.content));
            if show_bars {
                if let Some(top) = spec.top_bar {
                    let hud_top = wrap_floating_hud(attach_auto_hide_leave(top), "hud-top");
                    root = root.child(
                        box_()
                            .absolute()
                            .inset_xy(SPACE[3], SPACE[2])
                            .w_full()
                            .child(hud_top),
                    );
                }
                if let Some(bottom) = spec.bottom_bar {
                    let hud_bottom = wrap_floating_hud(bottom, "hud-bottom");
                    root = root.child(
                        box_()
                            .absolute()
                            .inset_all(0.0)
                            .p(Edges::new(0.0, SPACE[3], SPACE[2], SPACE[3]))
                            .w_full()
                            .justify_end()
                            .child(hud_bottom),
                    );
                }
            }
            if auto_hide_active && !revealed {
                root = root.child(fullscreen_reveal_strip(key));
            }
            root
        }
        ToolbarStyle::Flat | ToolbarStyle::Raised => {
            let body = col()
                .id(key)
                .w_full()
                .h_full()
                .flex_1()
                .min_h(0.0)
                .child_opt(
                    show_bars
                        .then_some(spec.top_bar)
                        .flatten()
                        .map(|bar| wrap_bar(attach_auto_hide_leave(bar), top_frost, false)),
                )
                .child(col().w_full().flex_1().min_h(0.0).child(spec.content))
                .child_opt(
                    show_bars
                        .then_some(spec.bottom_bar)
                        .flatten()
                        .map(|bar| wrap_bar(bar, bottom_frost, true)),
                );

            if auto_hide_active && !revealed {
                box_()
                    .w_full()
                    .h_full()
                    .flex_1()
                    .child(body)
                    .child(fullscreen_reveal_strip(key))
            } else {
                body
            }
        }
    }
}

fn fullscreen_reveal_strip<M: 'static>(toolbar_key: NodeKey) -> Element<M> {
    box_()
        .id(toolbar_key.child("fs-reveal"))
        .absolute()
        .inset_all(0.0)
        .w_full()
        .h(FULLSCREEN_REVEAL_STRIP)
        .on_hover_local(move |hovered, cx| {
            if hovered {
                cx.state
                    .get_or_default::<FullscreenRevealState>(toolbar_key)
                    .revealed = true;
                cx.mark_dirty();
            }
        })
}

// ── ViewSwitcher & ViewStack ─────────────────────────────────────────────────

/// One peer view tab inside a [`ViewSwitcher`].
#[derive(Debug)]
pub struct ViewSwitcherItem<M> {
    pub key: NodeKey,
    pub label: String,
    pub icon: Option<Icon>,
    pub badge_count: Option<u32>,
    pub active: bool,
    pub on_select: ClickHandler<M>,
}

impl<M> ViewSwitcherItem<M> {
    pub fn new(
        key: impl Into<NodeKey>,
        label: impl Into<String>,
        active: bool,
        on_select: impl Into<ClickHandler<M>>,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            icon: None,
            badge_count: None,
            active,
            on_select: on_select.into(),
        }
    }

    #[must_use]
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
        self
    }

    #[must_use]
    pub fn badge(mut self, count: u32) -> Self {
        self.badge_count = (count > 0).then_some(count);
        self
    }
}

/// Connected pill-capped segmented view switcher for 2–4 top-level peer views,
/// centered in [`HeaderBar`] (or adapting cleanly on `SizeClass::Compact`).
#[derive(Debug)]
pub struct ViewSwitcher<M> {
    pub key: NodeKey,
    pub density: Density,
    pub items: Vec<ViewSwitcherItem<M>>,
}

impl<M> ViewSwitcher<M> {
    pub fn new(key: impl Into<NodeKey>, items: Vec<ViewSwitcherItem<M>>) -> Self {
        Self {
            key: key.into(),
            density: Density::Default,
            items,
        }
    }

    #[must_use]
    pub fn density(mut self, density: Density) -> Self {
        self.density = density;
        self
    }
}

/// Build a connected pill-capped [`ViewSwitcher`].
pub fn view_switcher<M: 'static>(
    theme: &Theme,
    ctx: &ViewContext<'_>,
    spec: ViewSwitcher<M>,
) -> Element<M> {
    crate::require_key(spec.key, "view_switcher");
    let count = spec.items.len();
    let h = spec.density.control();
    let compact = ctx.size_class() == SizeClass::Compact;
    let focused = ctx.window_focused;
    let s = &theme.scheme;

    let active_bg = if focused {
        s.primary_container
    } else {
        s.surface_container_high
    };
    let active_ink = if focused {
        s.on_primary_container
    } else {
        s.on_surface
    };

    let end_radius = (h * 0.5).min(RADII.connected_end);
    let cells = spec.items.into_iter().enumerate().map(|(i, item)| {
        let radii = Corners(connected_corners(i, count, end_radius));
        let fill = if item.active {
            active_bg
        } else {
            s.surface_container_high
        };
        let ink = if item.active {
            active_ink
        } else {
            s.on_surface_variant
        };
        let icon_style = if item.active {
            IconStyle::Filled
        } else {
            IconStyle::Outlined
        };
        let show_label = !compact || item.icon.is_none();
        let pad_x = if show_label { 14.0 } else { 10.0 };

        let on_key_click = item.on_select.clone();
        row()
            .id(item.key)
            .h(h)
            .px(pad_x)
            .gap(SPACE[1] * 0.75)
            .items_center()
            .justify_center()
            .rounded(radii)
            .smoothing(CORNER_SMOOTHING)
            .bg(fill)
            .state_layers(fill, ink)
            .press_scale(PRESS_SCALE)
            .cursor(CursorShape::Pointer)
            .focusable()
            .focus_ring(2.0, s.primary)
            .on_click(item.on_select)
            .on_key(move |ev| match ev {
                InputEvent::KeyDown {
                    key: Key::Enter | Key::Space,
                    ..
                } => Some(on_key_click.call()),
                _ => None,
            })
            .child_opt(item.icon.map(|g| icon(g, icon_style, SIZE.icon_m, ink)))
            .child_opt(show_label.then(|| text(item.label, TypeStyle::LABEL_M, ink)))
            .child_opt(item.badge_count.map(|n| {
                box_()
                    .h(16.0)
                    .min_w(16.0)
                    .px(4.0)
                    .rounded(RADII.full)
                    .bg(s.primary)
                    .items_center()
                    .justify_center()
                    .child(text(
                        n.to_string(),
                        FontSpec::from(TypeStyle::CAPTION).tabular(),
                        s.on_primary,
                    ))
            }))
    });

    row().id(spec.key).items_center().gap(2.0).children(cells)
}

/// One named peer page inside a [`ViewStack`].
pub struct ViewStackPage<K, M> {
    pub id: K,
    pub content: Element<M>,
}

/// Keyed peer-view container designed to pair with [`ViewSwitcher`].
///
/// Renders the selected page under a stable per-page [`NodeKey`] so scroll
/// offsets and focus keys remain isolated per peer tab across switches.
pub struct ViewStack<K, M> {
    pub key: NodeKey,
    pub active: K,
    pub pages: Vec<ViewStackPage<K, M>>,
}

impl<K: Eq + std::hash::Hash, M> ViewStack<K, M> {
    pub fn new(key: impl Into<NodeKey>, active: K) -> Self {
        Self {
            key: key.into(),
            active,
            pages: Vec::new(),
        }
    }

    #[must_use]
    pub fn page(mut self, id: K, content: Element<M>) -> Self {
        self.pages.push(ViewStackPage { id, content });
        self
    }

    #[must_use]
    pub fn pages(mut self, pages: impl IntoIterator<Item = (K, Element<M>)>) -> Self {
        for (id, content) in pages {
            self.pages.push(ViewStackPage { id, content });
        }
        self
    }
}

/// Render the active named page from a [`ViewStack`], scoped under a stable
/// per-page key so switching tabs preserves per-page scroll offsets and
/// isolates widget keys.
pub fn view_stack<K: Eq + std::hash::Hash, M>(spec: ViewStack<K, M>) -> Element<M> {
    crate::require_key(spec.key, "view_stack");
    let key = spec.key;
    let active_page = spec.pages.into_iter().find(|p| p.id == spec.active);
    let mut container = col().id(key).w_full().h_full().flex_1().min_h(0.0);
    if let Some(page) = active_page {
        container = container.child(
            col()
                .id(key.child(page.id))
                .w_full()
                .h_full()
                .flex_1()
                .min_h(0.0)
                .child(page.content),
        );
    }
    container
}
