//! Dock view: floating `Material::Glass` pill with raised-cosine bell-curve
//! hover magnification, animated running/focused indicators, anchored tooltip
//! pill, and right-click `triton-kit::menu`.

use triton_design::icon::Icon;
use triton_design::material::Material;
use triton_design::motion::Spring;
use triton_design::shape::RADII;
use triton_design::typography::TypeStyle;
use triton_engine::{
    DragPhase, Edges, Element, ImageStyle, NodeKey, OverlayPlacement, OverlaySpec,
    SubtreeTransform, ViewContext, box_, col, image, row, text,
};
use triton_kit::{Menu, MenuEntry, MenuItem, Orientation, divider, menu, panel, shadow_gutter};

use super::model::{DockEntry, build_entries, magnification_factor};
use super::{DockContextMenu, DockController, DockDrag, DockMsg};
use crate::metric::dock as m;
use crate::shell::{ShellMessage, SurfaceId};
use crate::state::{DockMode, ShellState};

const REVEAL_EPSILON: f32 = 0.001;
const DIVIDER_W: f32 = 1.0 + m::DIVIDER_PAD * 2.0;

/// Base slot/icon/gap dimensions scaled to fit the output width when the dock
/// holds many applications.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FitMetrics {
    pub slot: f32,
    pub icon: f32,
    pub gap: f32,
    pub max_content_w: f32,
}

impl FitMetrics {
    pub(crate) fn for_count(count: usize, has_separator: bool, surface_w: f32) -> Self {
        let max_pill_w = (surface_w - m::SIDE_MARGIN * 2.0).max(m::SLOT * 2.0 + m::PAD_X * 2.0);
        let max_content_w = (max_pill_w - m::PAD_X * 2.0).max(m::SLOT * 2.0);
        let sep_w = if has_separator { DIVIDER_W } else { 0.0 };
        let item_count = count + usize::from(has_separator);
        let rest_w = count as f32 * m::SLOT + item_count.saturating_sub(1) as f32 * m::GAP + sep_w;
        let fit = if rest_w > max_content_w && rest_w > sep_w {
            ((max_content_w - sep_w) / (rest_w - sep_w)).clamp(0.45, 1.0)
        } else {
            1.0
        };
        Self {
            slot: m::SLOT * fit,
            icon: m::ICON * fit,
            gap: m::GAP * fit,
            max_content_w,
        }
    }
}

/// Cap magnified scales so the expanded dock never overflows `fit.max_content_w`.
pub(crate) fn clamp_scales_to_fit(scales: &mut [f32], has_separator: bool, fit: FitMetrics) {
    let sep_w = if has_separator { DIVIDER_W } else { 0.0 };
    let item_count = scales.len() + usize::from(has_separator);
    let fixed_w = item_count.saturating_sub(1) as f32 * fit.gap + sep_w;
    let rest_slots_w = scales.len() as f32 * fit.slot;
    let extra_w: f32 = scales.iter().map(|s| (s - 1.0).max(0.0) * fit.slot).sum();
    let allowed_extra = (fit.max_content_w - fixed_w - rest_slots_w).max(0.0);
    if extra_w > allowed_extra && extra_w > 0.0 {
        let ratio = allowed_extra / extra_w;
        for s in scales.iter_mut() {
            *s = 1.0 + (*s - 1.0).max(0.0) * ratio;
        }
    }
}

impl DockController {
    /// Interactive dock region in output logical coordinates `(x, y, w, h)` so
    /// lightweight panel overlays cut out only the dock's real interactive area
    /// (the centered pill when visible, or the 8 px bottom reveal strip when
    /// Autohide is hidden) — never exposing underlying application windows.
    pub fn interactive_cutout(
        &self,
        output: crate::state::OutputKey,
        state: &ShellState,
        screen_w: f32,
        screen_h: f32,
        now: std::time::Instant,
    ) -> Option<triton_engine::Rect> {
        let mode = state.prefs.dock_mode;
        if mode == DockMode::Hidden {
            return None;
        }
        let (entries, has_separator) = build_entries(state);
        if entries.is_empty() {
            return None;
        }
        let progress = match mode {
            DockMode::Pinned => 1.0,
            DockMode::Autohide => self
                .outputs
                .get(&output)
                .map_or(0.0, |out| out.reveal_anim.sample(now).value),
            DockMode::Hidden => 0.0,
        };
        if mode == DockMode::Autohide && progress <= REVEAL_EPSILON {
            let h = m::REVEAL_ZONE.min(screen_h);
            return Some(triton_engine::Rect::new(0.0, screen_h - h, screen_w, h));
        }
        let fit = FitMetrics::for_count(entries.len(), has_separator, screen_w);
        let scales = vec![1.0_f32; entries.len()];
        let pill_w = (live_content_width(&entries, &scales, has_separator, fit) + m::PAD_X * 2.0)
            .min(screen_w);
        let pill_x = ((screen_w - pill_w) * 0.5).max(0.0);
        let h = (m::PINNED_EXCLUSIVE as f32).min(screen_h);
        Some(triton_engine::Rect::new(pill_x, screen_h - h, pill_w, h))
    }

    /// Build the Dock's declarative `triton-kit` view for `output_name`.
    pub fn view(
        &self,
        id: SurfaceId,
        output_name: &str,
        state: &ShellState,
        ctx: &mut ViewContext<'_>,
    ) -> Element<ShellMessage> {
        let mode = state.prefs.dock_mode;
        if mode == DockMode::Hidden {
            return box_();
        }

        let (entries, has_separator) = build_entries(state);
        if entries.is_empty() {
            return box_();
        }

        let (surface_w, surface_h) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);
        let progress = match mode {
            DockMode::Pinned => 1.0,
            DockMode::Autohide => self
                .outputs
                .get(&id.output)
                .map_or(0.0, |out| out.reveal_anim.sample(ctx.now).value),
            DockMode::Hidden => 0.0,
        };

        let edge_strip = (mode == DockMode::Autohide).then(|| {
            let edge_key = NodeKey::named(&format!("dock-edge-{output_name}"));
            let zone_key = NodeKey::named(&format!("dock-zone-{output_name}"));
            let out_key = id.output;
            box_()
                .id(zone_key)
                .semantic_role("edge-hotzone")
                .absolute()
                .inset_xy(0.0, (surface_h - m::REVEAL_ZONE).max(0.0))
                .w(surface_w)
                .h(m::REVEAL_ZONE)
                .bg(triton_engine::Rgba::TRANSPARENT)
                .hoverable()
                .child(
                    box_()
                        .id(edge_key)
                        .semantic_role("edge-hotzone")
                        .absolute()
                        .inset_xy(0.0, (m::REVEAL_ZONE - m::REVEAL_EDGE).max(0.0))
                        .w(surface_w)
                        .h(m::REVEAL_EDGE)
                        .hoverable()
                        .on_hover(move |inside| {
                            if inside {
                                ShellMessage::Dock(DockMsg::Edge(out_key))
                            } else {
                                ShellMessage::None
                            }
                        }),
                )
        });

        if mode == DockMode::Autohide && progress <= REVEAL_EPSILON {
            return box_().w(surface_w).h(surface_h).child_opt(edge_strip);
        }

        let menu_here = self.menu.as_ref().filter(|open| open.output == output_name);

        let fit = FitMetrics::for_count(entries.len(), has_separator, surface_w);
        let pill_key = NodeKey::named(&format!("dock-pill-{output_name}"));
        let pointer_over_pill = ctx.interaction.is_hovered_within(pill_key);
        // A pinned icon starts tracking reorder on pointer-down, even for
        // ordinary clicks. Keep magnification independent of that capture.
        let pointer_x = menu_here
            .map(|menu| menu.anchor_x)
            .or_else(|| ctx.interaction.pointer_pos.map(|(x, _)| x));
        let mag_on = state.prefs.dock_magnification && !state.prefs.reduce_motion;

        let hover_target =
            if mag_on && (menu_here.is_some() || pointer_over_pill) && pointer_x.is_some() {
                1.0_f32
            } else {
                0.0_f32
            };
        let hover_env = ctx.anim.animate(
            NodeKey::named(&format!("dock-mag-{output_name}")),
            hover_target,
            Spring::SPATIAL_FAST,
        );

        // Rest geometry centered on the output, so magnification never feeds
        // back into pointer distances and causes jitter.
        let rest_centers = rest_slot_centers(&entries, has_separator, surface_w, fit);
        let radius = (fit.slot + fit.gap) * m::MAG_RADIUS_SLOTS;

        let mut scales: Vec<f32> = Vec::with_capacity(entries.len());
        for (i, entry) in entries.iter().enumerate() {
            let factor = match pointer_x {
                Some(px) if mag_on && hover_env > 0.001 => {
                    magnification_factor((rest_centers[i] - px).abs(), radius)
                }
                _ => 0.0,
            };
            let target = 1.0 + (m::MAX_SCALE - 1.0) * factor * hover_env;
            let scale_key = NodeKey::named(&format!("dock-scale-{output_name}-{}", entry.id));
            let s = ctx.anim.animate(scale_key, target, Spring::SPATIAL_FAST);
            scales.push(s.clamp(1.0, m::MAX_SCALE));
        }
        clamp_scales_to_fit(&mut scales, has_separator, fit);

        // Icons sit dead-center vertically inside the Glass pill (`PAD_Y` above
        // and `PAD_Y` below), while running indicator dots sit cleanly inside
        // the bottom padding lane (`DOT_INSET` above the pill's bottom edge).
        let pill_h = m::PAD_Y * 2.0 + fit.slot;
        let max_slot_h = fit.slot * m::MAX_SCALE + m::PAD_Y;

        // Compute live magnified slot centers so the tooltip sits directly
        // over the hovered icon.
        let live_centers = live_slot_centers(&entries, &scales, has_separator, surface_w, fit);

        let mut slot_elements: Vec<Element<ShellMessage>> = Vec::with_capacity(entries.len() + 1);
        let pinned_count = entries.iter().filter(|e| e.pinned).count();

        for (i, entry) in entries.iter().enumerate() {
            if has_separator && i == pinned_count {
                slot_elements.push(
                    box_()
                        .w(DIVIDER_W)
                        .h(fit.slot + m::PAD_Y)
                        .items_center()
                        .justify_center()
                        .p(Edges::new(0.0, 0.0, m::PAD_Y, 0.0))
                        .child(
                            box_()
                                .h(m::DIVIDER_H)
                                .child(divider(Orientation::Vertical, &state.theme)),
                        ),
                );
            }

            let scale = scales[i];
            let mag_t = ((scale - 1.0) / (m::MAX_SCALE - 1.0)).clamp(0.0, 1.0);
            let lift = mag_t * m::MAX_LIFT;
            let slot_key = NodeKey::named(&format!("dock-item-{output_name}-{}", entry.id));
            let is_hovered = ctx.interaction.is_hovered(slot_key);
            let show_tooltip = is_hovered && menu_here.is_none() && self.dragging.is_none();
            let show_menu = menu_here.is_some_and(|open| open.app_id == entry.id);

            slot_elements.push(dock_slot(
                entry,
                slot_key,
                scale,
                lift,
                live_centers[i],
                pinned_count,
                show_tooltip,
                show_menu,
                self.dragging.as_ref(),
                fit,
                output_name,
                state,
                ctx,
            ));
        }

        // The Glass pill wraps the horizontal row width and keeps a sleek
        // rest height while magnified icons lift gracefully above its top rim.
        let content_w = live_content_width(&entries, &scales, has_separator, fit);
        let pill_w = content_w + m::PAD_X * 2.0;
        let pill_left = ((surface_w - pill_w) * 0.5).max(0.0);
        let pill_top = (surface_h - m::BOTTOM - pill_h).max(0.0);

        let glass_shelf = panel(Material::Glass, m::RADIUS, &state.theme)
            .w(pill_w)
            .h(pill_h)
            .hoverable();
        let shelf_gutter = glass_shelf
            .visual
            .shadow
            .map_or(Edges::ZERO, triton_engine::DropShadow::gutter);
        let shelf = shadow_gutter(glass_shelf).absolute().inset_xy(
            (pill_left - shelf_gutter.left).max(0.0),
            (pill_top - shelf_gutter.top).max(0.0),
        );

        let icons_row = row()
            .id(pill_key)
            .track_pointer()
            .px(m::PAD_X)
            .gap(fit.gap)
            .items_end()
            .h(max_slot_h)
            .children(slot_elements);

        // Anchor the icons_row's bottom to the pill's bottom edge so each slot
        // reserves `PAD_Y` below its icon (for the indicator dot) and icons
        // sit symmetrically with `PAD_Y` above and `PAD_Y` below at rest.
        let icons_top = (surface_h - m::BOTTOM - max_slot_h).max(0.0);
        let icons_layer = icons_row.absolute().inset_xy(pill_left, icons_top);

        let slide_y = if state.prefs.reduce_motion {
            0.0
        } else {
            (1.0 - progress) * (pill_h + m::BOTTOM)
        };

        let dock_group = box_()
            .w(surface_w)
            .h(surface_h)
            .transform(SubtreeTransform::translation(0.0, slide_y))
            .opacity(progress)
            .child(shelf)
            .child(icons_layer);

        box_()
            .w(surface_w)
            .h(surface_h)
            .child_opt(edge_strip)
            .child(dock_group)
    }
}

#[allow(clippy::too_many_arguments, reason = "per-slot dock view helper")]
fn dock_slot(
    entry: &DockEntry,
    key: NodeKey,
    scale: f32,
    lift: f32,
    center_x: f32,
    pinned_count: usize,
    show_tooltip: bool,
    show_menu: bool,
    dragging: Option<&DockDrag>,
    fit: FitMetrics,
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let slot_sz = fit.slot * scale;
    let icon_sz = fit.icon * scale;

    let picture_id = entry.icon.as_ref().and_then(|pic| state.pictures.get(pic));

    let glyph = if let Some(img_id) = picture_id {
        image(img_id, ImageStyle::default()).w(icon_sz).h(icon_sz)
    } else {
        let (bg, fg) = if entry.is_focused {
            (scheme.primary_container, scheme.on_primary_container)
        } else {
            (scheme.surface_container_highest, scheme.on_surface)
        };
        box_()
            .w(icon_sz)
            .h(icon_sz)
            .rounded(m::ICON_RADIUS)
            .bg(bg)
            .items_center()
            .justify_center()
            .child(text(entry.initial(), TypeStyle::TITLE_M, fg))
    };

    let dot_target_w = if entry.is_focused {
        m::DOT_ACTIVE_W
    } else if entry.is_running() {
        m::DOT_IDLE_W
    } else {
        0.0
    };
    let dot_w = ctx.anim.animate(
        NodeKey::named(&format!("dock-dot-{output_name}-{}", entry.id)),
        dot_target_w,
        Spring::SPATIAL_EXPRESSIVE_FAST,
    );
    let dot_color = if entry.is_urgent {
        scheme.error
    } else if entry.is_focused {
        scheme.primary
    } else {
        scheme.on_surface_variant
    };
    let dot = box_()
        .h(m::DOT_H)
        .w(dot_w.max(0.0))
        .rounded(RADII.full)
        .bg(dot_color)
        .opacity(if entry.is_running() || dot_w > 0.2 {
            1.0
        } else {
            0.0
        });

    let app_id_click = entry.id.clone();
    let app_id_mid = entry.id.clone();
    let app_id_menu = entry.id.clone();
    let out_menu = output_name.to_owned();

    // Move only the artwork so pressing never moves the hit target.
    let dipping = ctx.interaction.is_pressed(key)
        && ctx.interaction.pressed_button == Some(triton_engine::PointerButton::Primary)
        && !state.prefs.reduce_motion;
    let dip = ctx.anim.animate(
        key.child("dock dip"),
        if dipping { 2.0 } else { 0.0 },
        Spring::SPATIAL_FAST,
    );
    // Capture the live cursor X that was driving magnification right before
    // the context menu opens so magnification stays frozen at the exact same
    // positions instead of snapping to the magnified slot center.
    let menu_anchor_x = ctx.interaction.pointer_pos.map_or(center_x, |(x, _)| x);
    // Move only the artwork (both magnification lift and press dip) so neither
    // hover-lift nor pressing ever moves the hit target out from under the cursor.
    let mut button_box = box_()
        .id(key)
        .w(slot_sz)
        .h(slot_sz)
        .rounded(m::ICON_RADIUS)
        .items_center()
        .justify_center()
        .on_click(move || ShellMessage::Dock(DockMsg::Activate(app_id_click.clone())))
        .on_middle_click(move || ShellMessage::Dock(DockMsg::LaunchNew(app_id_mid.clone())))
        .on_secondary_click(move || {
            ShellMessage::Dock(DockMsg::OpenMenu(DockContextMenu {
                output: out_menu.clone(),
                app_id: app_id_menu.clone(),
                anchor_x: menu_anchor_x,
            }))
        })
        .child(glyph.transform(SubtreeTransform::translation(0.0, dip - lift)));

    if let Some(pin_idx) = entry.pin_index {
        let app_id_drag = entry.id.clone();
        let origin = dragging
            .filter(|d| d.app_id == entry.id)
            .map_or(pin_idx, |d| d.origin_index);
        let step = (fit.slot + fit.gap).max(1.0);
        button_box = button_box.on_drag_gesture(move |ev| match ev.phase {
            DragPhase::Start => Some(ShellMessage::Dock(DockMsg::DragStart {
                app_id: app_id_drag.clone(),
                origin_index: pin_idx,
            })),
            DragPhase::Move => {
                let target = triton_engine::ui::reorder::linear_target(
                    origin,
                    pinned_count,
                    ev.delta().0,
                    step,
                );
                Some(ShellMessage::Dock(DockMsg::DragMove(target)))
            }
            DragPhase::End | DragPhase::Cancel => Some(ShellMessage::Dock(DockMsg::DragEnd)),
        });
    }

    if show_tooltip {
        button_box = button_box.portal(
            OverlaySpec::tooltip(tooltip_card(&entry.name, theme)).offset(m::TOOLTIP_GAP + lift),
        );
    }
    if show_menu {
        button_box = button_box.portal(
            OverlaySpec::popover(
                OverlayPlacement::TopCenter,
                context_menu_card(entry, pinned_count, state),
            )
            .offset(m::MENU_GAP + lift)
            .on_dismiss(|| ShellMessage::Dock(DockMsg::CloseMenu)),
        );
    }

    let dot_lane = col()
        .h(m::PAD_Y)
        .w(slot_sz)
        .items_center()
        .justify_end()
        .p(Edges::new(0.0, 0.0, m::DOT_INSET, 0.0))
        .child(dot);

    col()
        .w(slot_sz)
        .items_center()
        .child(button_box)
        .child(dot_lane)
}

fn tooltip_card(label: &str, theme: &triton_kit::Theme) -> Element<ShellMessage> {
    panel(Material::Glass, m::TOOLTIP_RADIUS, theme)
        .h(m::TOOLTIP_H)
        .max_w(220.0)
        .px(m::TOOLTIP_PAD_X)
        .items_center()
        .justify_center()
        .input_transparent()
        .child(
            text(
                label.to_owned(),
                TypeStyle::LABEL_M,
                theme.scheme.on_surface,
            )
            .truncate(),
        )
}

fn context_menu_card(
    entry: &DockEntry,
    pinned_count: usize,
    state: &ShellState,
) -> Element<ShellMessage> {
    let mut items: Vec<MenuEntry<ShellMessage>> = Vec::new();

    // Open windows of this app (up to 5 so the menu stays compact).
    for win in entry.windows.iter().take(5) {
        let win_id = win.id;
        items.push(MenuEntry::Item(MenuItem {
            key: NodeKey::named(&format!("dock-menu-win-{win_id}")),
            icon: Some(Icon::WebAsset),
            label: win.title.clone(),
            checked: Some(win.is_focused),
            on_click: Some((move || ShellMessage::Dock(DockMsg::FocusWindow(win_id))).into()),
            ..Default::default()
        }));
    }
    if !entry.windows.is_empty() {
        items.push(MenuEntry::Separator);
    }

    if entry.desktop_id.is_some() {
        let id = entry.id.clone();
        items.push(MenuEntry::Item(MenuItem {
            key: NodeKey::named("dock-menu-new-window"),
            icon: Some(Icon::OpenInNew),
            label: "New Window".to_owned(),
            on_click: Some((move || ShellMessage::Dock(DockMsg::LaunchNew(id.clone()))).into()),
            ..Default::default()
        }));
    }

    let id = entry.id.clone();
    if entry.pinned {
        items.push(MenuEntry::Item(MenuItem {
            key: NodeKey::named("dock-menu-unpin"),
            icon: Some(Icon::PushPin),
            label: "Unpin from Dock".to_owned(),
            on_click: Some((move || ShellMessage::Dock(DockMsg::Unpin(id.clone()))).into()),
            ..Default::default()
        }));
    } else if entry.desktop_id.is_some() {
        items.push(MenuEntry::Item(MenuItem {
            key: NodeKey::named("dock-menu-pin"),
            icon: Some(Icon::PushPin),
            label: "Pin to Dock".to_owned(),
            on_click: Some((move || ShellMessage::Dock(DockMsg::Pin(id.clone()))).into()),
            ..Default::default()
        }));
    }

    if let Some(pin_idx) = entry.pin_index {
        if pin_idx > 0 {
            items.push(MenuEntry::Item(MenuItem {
                key: NodeKey::named("dock-menu-move-left"),
                icon: Some(Icon::ChevronLeft),
                label: "Move Left".to_owned(),
                on_click: Some(
                    (move || {
                        ShellMessage::Dock(DockMsg::MovePin {
                            from: pin_idx,
                            to: pin_idx - 1,
                        })
                    })
                    .into(),
                ),
                ..Default::default()
            }));
        }
        if pin_idx + 1 < pinned_count {
            items.push(MenuEntry::Item(MenuItem {
                key: NodeKey::named("dock-menu-move-right"),
                icon: Some(Icon::ChevronRight),
                label: "Move Right".to_owned(),
                on_click: Some(
                    (move || {
                        ShellMessage::Dock(DockMsg::MovePin {
                            from: pin_idx,
                            to: pin_idx + 1,
                        })
                    })
                    .into(),
                ),
                ..Default::default()
            }));
        }
    }

    if !entry.windows.is_empty() {
        items.push(MenuEntry::Separator);
        let id = entry.id.clone();
        let label = if entry.windows.len() == 1 {
            "Close Window"
        } else {
            "Close All Windows"
        };
        items.push(MenuEntry::Item(MenuItem {
            key: NodeKey::named("dock-menu-close"),
            icon: Some(Icon::Close),
            label: label.to_owned(),
            danger: true,
            on_click: Some((move || ShellMessage::Dock(DockMsg::CloseAll(id.clone()))).into()),
            ..Default::default()
        }));
    }

    menu(
        &state.theme,
        Menu {
            key: NodeKey::named("dock-context-menu"),
            width: m::MENU_WIDTH,
            entries: items,
        },
    )
}

fn rest_slot_centers(
    entries: &[DockEntry],
    has_separator: bool,
    surface_w: f32,
    fit: FitMetrics,
) -> Vec<f32> {
    let ones = vec![1.0_f32; entries.len()];
    live_slot_centers(entries, &ones, has_separator, surface_w, fit)
}

fn live_content_width(
    entries: &[DockEntry],
    scales: &[f32],
    has_separator: bool,
    fit: FitMetrics,
) -> f32 {
    let slots_w: f32 = scales.iter().map(|s| fit.slot * s).sum();
    let item_count = entries.len() + usize::from(has_separator);
    let gaps_w = item_count.saturating_sub(1) as f32 * fit.gap;
    let sep_w = if has_separator { DIVIDER_W } else { 0.0 };
    slots_w + gaps_w + sep_w
}

fn live_slot_centers(
    entries: &[DockEntry],
    scales: &[f32],
    has_separator: bool,
    surface_w: f32,
    fit: FitMetrics,
) -> Vec<f32> {
    let content_w = live_content_width(entries, scales, has_separator, fit);
    let pill_w = content_w + m::PAD_X * 2.0;
    let mut x = ((surface_w - pill_w) * 0.5).max(0.0) + m::PAD_X;
    let pinned_count = entries.iter().filter(|e| e.pinned).count();
    let mut centers = Vec::with_capacity(entries.len());

    for (i, &scale) in scales.iter().enumerate() {
        if has_separator && i == pinned_count {
            x += DIVIDER_W + fit.gap;
        }
        let w = fit.slot * scale;
        centers.push(x + w * 0.5);
        x += w + fit.gap;
    }
    centers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_dock_fits_within_display_width_before_and_during_magnification() {
        let surface_w = 1280.0;
        let count = 30;
        let fit = FitMetrics::for_count(count, true, surface_w);
        let mut scales = vec![1.0_f32; count];
        scales[15] = m::MAX_SCALE;
        scales[14] = 1.35;
        scales[16] = 1.35;
        clamp_scales_to_fit(&mut scales, true, fit);

        let sep_w = DIVIDER_W;
        let total_slots: f32 = scales.iter().map(|s| s * fit.slot).sum();
        let total_gaps = count as f32 * fit.gap;
        let pill_w = total_slots + total_gaps + sep_w + m::PAD_X * 2.0;
        assert!(
            pill_w <= surface_w - m::SIDE_MARGIN * 2.0 + 0.5,
            "pill_w={pill_w} exceeds display budget on {surface_w}"
        );
    }
}
