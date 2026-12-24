//! The concentric [`menu`].

use std::fmt;
use std::rc::Rc;

use crate::Theme;
use crate::metric;
use triton_design::color::STATE_LAYER;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::shape::{SIZE, nested};
use triton_design::typography::TypeStyle;
use triton_engine::style::Edges;
use triton_engine::ui::{
    ClickHandler, Element, InputEvent, Key, LocalEventCtx, NodeKey, OverlayPlacement, OverlaySpec,
    WidgetStateStore, box_, icon, row, text,
};

use crate::surface::{Orientation, divider, panel};

// ── Menu ─────────────────────────────────────────────────────────────────────

/// Inset between a menu panel's edge and its rows, giving the concentric
/// full-pill rows the board calls for.
const MENU_PAD: f32 = metric::menu::PAD;
/// Hover tint on menu rows (Containers board `.mi.hov`: `primary` at 16%).
const MENU_HOVER_ALPHA: f32 = metric::menu::HOVER_ALPHA;
/// Press tint sits one state-layer step stronger than hover.
const MENU_PRESS_ALPHA: f32 = metric::menu::PRESS_ALPHA;
/// Content and behavior of a [`menu`] panel.
#[derive(Debug)]
pub struct Menu<M> {
    /// Hit-test key for the panel itself (padding clicks stop here, so a press
    /// started inside the menu can never release onto content beneath it).
    pub key: NodeKey,
    /// Fixed panel width in logical px; row content clips are the caller's
    /// concern (labels should stay short per the board grammar).
    pub width: f32,
    pub entries: Vec<MenuEntry<M>>,
}

impl<M> Default for Menu<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            width: metric::menu::WIDTH,
            entries: Vec::new(),
        }
    }
}

/// One row of a [`menu`]: either an interactive [`MenuItem`] or a
/// [`Separator`](MenuEntry::Separator) hairline between sections.
#[derive(Debug)]
pub enum MenuEntry<M> {
    Item(MenuItem<M>),
    /// 1px [`divider`] in the on-glass tone, inset like the board's
    /// `margin: 6px 14px` rule.
    Separator,
}

/// Widget-local click handler for a [`MenuItem`] that needs access to
/// [`LocalEventCtx`] (widget state, focus, clipboard) and may optionally emit a
/// message.
pub type MenuActionHandler<M> = Rc<dyn Fn(&mut LocalEventCtx<'_>) -> Option<M>>;

/// Content and behavior of a single `.mi` menu row.
pub struct MenuItem<M> {
    /// Hit-test key.
    pub key: NodeKey,
    /// Optional leading glyph (`on_surface_variant` per `.mi .t-ms`).
    pub icon: Option<Icon>,
    pub label: String,
    /// Optional trailing keyboard shortcut hint (e.g. `"Ctrl+C"`), rendered in
    /// `Google Sans Flex` (`TypeStyle::LABEL_S`, never monospace).
    pub shortcut: Option<String>,
    /// Muted content and no click — M3 disabled alpha throughout.
    pub disabled: bool,
    /// Destructive entry (`error` content — the board's "Move to Trash" row).
    pub danger: bool,
    /// Paints the chevron without a nested panel: the row leads to more that
    /// its owner shows in place (the tray's dbusmenu levels).
    pub leads_on: bool,
    /// `Some` on a check or radio entry; `Some(true)` paints a trailing check.
    pub checked: Option<bool>,
    /// The keyboard's cursor is on this row: it wears the hover tint.
    pub highlighted: bool,
    /// Item activation message; suppressed while `disabled`.
    pub on_click: Option<ClickHandler<M>>,
    /// Widget-local activation handler (takes precedence over `on_click` when
    /// set); suppressed while `disabled`.
    pub on_click_action: Option<MenuActionHandler<M>>,
}

impl<M> fmt::Debug for MenuItem<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MenuItem")
            .field("key", &self.key)
            .field("icon", &self.icon)
            .field("label", &self.label)
            .field("shortcut", &self.shortcut)
            .field("disabled", &self.disabled)
            .field("danger", &self.danger)
            .field("leads_on", &self.leads_on)
            .field("checked", &self.checked)
            .field("highlighted", &self.highlighted)
            .field("on_click", &self.on_click.is_some())
            .field("on_click_action", &self.on_click_action.is_some())
            .finish()
    }
}

impl<M> Default for MenuItem<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            icon: None,
            label: String::new(),
            shortcut: None,
            disabled: false,
            danger: false,
            leads_on: false,
            checked: None,
            highlighted: false,
            on_click: None,
            on_click_action: None,
        }
    }
}

impl<M: 'static> MenuItem<M> {
    /// Resolve `on_click_action` (preferred) or `on_click` into a single
    /// unified [`MenuActionHandler`].
    fn take_action(&mut self) -> Option<MenuActionHandler<M>> {
        self.on_click_action.take().or_else(|| {
            self.on_click
                .take()
                .map(|click| -> MenuActionHandler<M> { Rc::new(move |_cx| Some(click.call())) })
        })
    }
}

/// `.mi` context/dropdown menu: a Glass panel with a small inset, so rows
/// land on the concentric full-pill radius — hover paints
/// `primary` at 16% and press a step stronger.
///
/// The panel is [`Element::input_opaque`]: clicks on its padding cannot bleed
/// through to whatever the menu floats above.
pub fn menu<M: 'static>(theme: &Theme, spec: Menu<M>) -> Element<M> {
    crate::require_key(spec.key, "menu");
    menu_panel(theme, spec.key, spec.width, menu_rows(theme, spec.entries))
}

pub(crate) fn menu_panel<M>(
    theme: &Theme,
    key: NodeKey,
    width: f32,
    rows: Vec<Element<M>>,
) -> Element<M> {
    panel(Material::Glass, metric::menu::RADIUS, theme)
        .id(key)
        .w(width)
        .max_size_full()
        .p(Edges::all(MENU_PAD))
        .input_opaque()
        .children(rows)
        .scroll_y()
}

/// Attach an engine-anchored [`menu`] popover to `trigger` via
/// [`OverlaySpec::popover`]. When `open` is `false`, returns `trigger`
/// unchanged; when `true`, renders the menu on `OverlayLayer::Popover`
/// anchored to `trigger` with automatic viewport flip/clamp and outside-click
/// / `Esc` dismissal.
pub fn with_popover_menu<M: 'static>(
    trigger: Element<M>,
    open: bool,
    placement: OverlayPlacement,
    spec: Menu<M>,
    on_dismiss: impl Into<ClickHandler<M>>,
    theme: &Theme,
) -> Element<M> {
    if !open {
        return trigger;
    }
    let panel = menu(theme, spec);
    let overlay = OverlaySpec::popover(placement, panel).on_dismiss(on_dismiss);
    trigger.portal(overlay)
}

/// Widget-local open state for [`with_context_menu`].
#[derive(Debug, Clone, Copy, Default)]
struct ContextMenuState {
    pos: Option<(f32, f32)>,
}

/// Attach a right-click context [`menu`] to `trigger` backed by engine
/// [`WidgetStateStore`] — zero app-level `Model` state required.
///
/// Right-clicking `trigger` opens the menu at the pointer position via
/// [`OverlaySpec::context_menu`] with automatic viewport clamping, focus
/// trapping, `Up`/`Down`/`Home`/`End`/`Enter`/`Space` keyboard navigation,
/// click-outside & `Esc` dismissal, and automatic dismissal when any item is
/// activated.
///
/// State is stored under `trigger`'s own mounted [`NodeKey`] (falling back to
/// mounting `key` when `trigger` is unkeyed) so widget-state GC preserves the
/// open menu across redraws and cleans it up when `trigger` unmounts. Returns
/// `trigger` unchanged when `entries` is empty.
pub fn with_context_menu<M: 'static>(
    mut trigger: Element<M>,
    key: NodeKey,
    width: f32,
    entries: Vec<MenuEntry<M>>,
    state: &WidgetStateStore,
    theme: &Theme,
) -> Element<M> {
    if entries.is_empty() {
        return trigger;
    }
    let state_key = match trigger.node_key() {
        Some(existing) => existing,
        None => {
            trigger = trigger.id(key);
            key
        }
    };
    let open_pos = state
        .peek::<ContextMenuState>(state_key)
        .and_then(|s| s.pos);
    let mut trigger = trigger.on_secondary_click_local(move |pos, cx| {
        cx.state.set(state_key, ContextMenuState { pos: Some(pos) });
        cx.mark_dirty();
    });

    if let Some(pos) = open_pos {
        let wrapped: Vec<MenuEntry<M>> = entries
            .into_iter()
            .map(|entry| match entry {
                MenuEntry::Separator => MenuEntry::Separator,
                MenuEntry::Item(mut item) => {
                    if !item.disabled
                        && let Some(inner) = item.take_action()
                    {
                        item.on_click_action = Some(Rc::new(move |cx| {
                            cx.state.set(state_key, ContextMenuState { pos: None });
                            cx.mark_dirty();
                            inner(cx)
                        }));
                    }
                    MenuEntry::Item(item)
                }
            })
            .collect();
        let panel = menu(
            theme,
            Menu {
                key: key.child("menu"),
                width,
                entries: wrapped,
            },
        );
        trigger = trigger.portal(OverlaySpec::context_menu(pos, panel).on_dismiss_local(
            move |cx| {
                cx.state.set(state_key, ContextMenuState { pos: None });
            },
        ));
    }

    trigger
}

/// A [`menu`]'s rows without its panel, for a card that holds a menu among
/// other things (the tray).
pub fn menu_rows<M: 'static>(theme: &Theme, entries: Vec<MenuEntry<M>>) -> Vec<Element<M>> {
    let row_radius = nested(metric::menu::RADIUS, MENU_PAD);
    let nav_keys: Rc<Vec<NodeKey>> = Rc::new(
        entries
            .iter()
            .filter_map(|entry| match entry {
                MenuEntry::Item(item)
                    if !item.disabled
                        && (item.on_click.is_some() || item.on_click_action.is_some()) =>
                {
                    Some(item.key)
                }
                _ => None,
            })
            .collect(),
    );
    entries
        .into_iter()
        .map(|entry| match entry {
            MenuEntry::Separator => box_()
                .w_full()
                .px(metric::menu::SEPARATOR_X)
                .py(metric::menu::SEPARATOR_Y)
                .child(divider(Orientation::Horizontal, theme)),
            MenuEntry::Item(item) => menu_row(item, row_radius, &nav_keys, theme),
        })
        .collect()
}

fn menu_row<M: 'static>(
    mut item: MenuItem<M>,
    row_radius: f32,
    nav_keys: &Rc<Vec<NodeKey>>,
    theme: &Theme,
) -> Element<M> {
    let action = (!item.disabled).then(|| item.take_action()).flatten();
    let MenuItem {
        key,
        icon: lead,
        label,
        shortcut,
        disabled,
        danger,
        leads_on,
        checked,
        highlighted,
        ..
    } = item;
    crate::require_key(key, "menu item");
    let s = &theme.scheme;
    let trail = if leads_on {
        Some(Icon::ChevronRight)
    } else if checked == Some(true) {
        Some(Icon::Check)
    } else {
        None
    };

    let (label_c, detail_c) = if disabled {
        let muted = s.on_surface.with_alpha(STATE_LAYER.disabled_content);
        (muted, muted)
    } else if danger {
        let error = s.error;
        (error, error)
    } else {
        (s.on_surface, s.on_surface_variant)
    };

    let mut el = row()
        .id(key)
        .w_full()
        .h(metric::menu::ROW)
        .px(metric::menu::ROW_PAD)
        .gap(metric::menu::GAP)
        .items_center()
        .rounded(row_radius)
        .smoothing(0.0) // full-pill rows keep true semicircular ends
        .child_opt(lead.map(|g| icon(g, IconStyle::Outlined, SIZE.icon_m, detail_c)))
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .child(text(label, TypeStyle::LABEL_M, label_c).truncate()),
        )
        .child_opt(shortcut.map(|hint| {
            text(hint, TypeStyle::LABEL_S, detail_c).flex_shrink(0.0)
        }))
        .child_opt(trail.map(|glyph| icon(glyph, IconStyle::Outlined, SIZE.icon_m, detail_c)));

    let hover = s.primary.with_alpha(MENU_HOVER_ALPHA);
    if highlighted && !disabled {
        el = el.bg(hover);
    }
    if disabled {
        el = el.cursor(triton_engine::CursorShape::NotAllowed);
    } else {
        // `input_opaque` keeps the row hit-visible for hover/press feedback
        // even without a click handler, and a press started
        // on it can never release onto content beneath the menu.
        el = el
            .input_opaque()
            .cursor(triton_engine::CursorShape::Pointer)
            .hover_bg(hover)
            .press_bg(s.primary.with_alpha(MENU_PRESS_ALPHA));
        if let Some(action) = action {
            let on_key_action = Rc::clone(&action);
            let keys = Rc::clone(nav_keys);
            el = el
                .focusable()
                .focus_ring(2.0, s.primary)
                .on_click_action(move |cx| action(cx))
                .on_key_action(move |ev, cx| match ev {
                    InputEvent::KeyDown {
                        key: Key::Enter | Key::Space,
                        ..
                    } => (true, on_key_action(cx)),
                    InputEvent::KeyDown { key: Key::Down, .. } if !keys.is_empty() => {
                        let next = keys
                            .iter()
                            .position(|&k| k == key)
                            .map_or(0, |i| (i + 1) % keys.len());
                        cx.interaction.last_input_was_keyboard = true;
                        cx.set_focus(Some(keys[next]));
                        cx.scroll_into_view(keys[next]);
                        (true, None)
                    }
                    InputEvent::KeyDown { key: Key::Up, .. } if !keys.is_empty() => {
                        let next = keys
                            .iter()
                            .position(|&k| k == key)
                            .map_or(keys.len() - 1, |i| (i + keys.len() - 1) % keys.len());
                        cx.interaction.last_input_was_keyboard = true;
                        cx.set_focus(Some(keys[next]));
                        cx.scroll_into_view(keys[next]);
                        (true, None)
                    }
                    InputEvent::KeyDown { key: Key::Home, .. } if !keys.is_empty() => {
                        cx.interaction.last_input_was_keyboard = true;
                        cx.set_focus(Some(keys[0]));
                        cx.scroll_into_view(keys[0]);
                        (true, None)
                    }
                    InputEvent::KeyDown { key: Key::End, .. } if !keys.is_empty() => {
                        cx.interaction.last_input_was_keyboard = true;
                        cx.set_focus(Some(keys[keys.len() - 1]));
                        cx.scroll_into_view(keys[keys.len() - 1]);
                        (true, None)
                    }
                    _ => (false, None),
                });
        }
    }

    el
}
