//! The Bar & Shell page.

use crate::metric::settings as m;
use crate::prefs::REVEAL_DELAYS;
use crate::settings::blocks::{Elements, Setting, chevron, choice, group, send, toggle};
use crate::settings::{OpenList, SettingsMsg, Subpage};
use crate::shell::ShellMessage;
use crate::state::{BarMode, DockMode, ShellState};
use crate::surfaces::bar_layout::{BarItem, BarLayout, Section, SectionDir};
use crate::surfaces::panel::quick_settings::Tiles;
use std::time::Duration;
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;

use triton_engine::ui::DragPhase;
use triton_engine::{Edges, Element, NodeKey, ViewContext, box_, col, icon, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, IconButton, StateLayerExt, StatusPage, button, icon_button,
    status_page,
};

pub(super) fn body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let choices = [
        (
            BarMode::Autohide,
            "Auto-hide",
            "Show when the pointer reaches the top edge",
        ),
        (BarMode::Pinned, "Pinned", "Always visible"),
        (BarMode::Hidden, "Hidden", "Show with Super+B"),
    ];
    let cards = row().gap(m::ROW_GAP).children(
        choices
            .into_iter()
            .map(|(mode, title, caption)| bar_choice(mode, title, caption, state)),
    );
    let mut page = vec![group(
        "Bar",
        [col().p(Edges::all(m::ROW_PAD)).child(cards)],
        state,
    )];
    if state.prefs.bar_mode == BarMode::Autohide {
        page.push(group("", [reveal_delay(state)], state));
    }
    page.push(dock_section(state, ctx));

    let bar_count: usize = Section::ALL
        .into_iter()
        .map(|s| state.prefs.bar_layout.section(s).len())
        .sum();
    let tile_count = state.prefs.qs_tiles.shown().len();
    let customize = [
        Setting::new("Bar items")
            .glyph(Icon::Toolbar)
            .subtitle(format!("{bar_count} items"))
            .control(chevron(state))
            .on_click(
                NodeKey::named("settings-bar-items-nav"),
                SettingsMsg::OpenSubpage(Subpage::BarItems),
            )
            .build(state),
        Setting::new("Quick Settings tiles")
            .glyph(Icon::GridView)
            .subtitle(format!("{tile_count} tiles"))
            .control(chevron(state))
            .on_click(
                NodeKey::named("settings-qs-tiles-nav"),
                SettingsMsg::OpenSubpage(Subpage::QuickSettingsTiles),
            )
            .build(state),
    ];
    page.push(group("Customize", customize, state));
    page
}

/// Bar Items drill-in sub-page: live mini-preview, Left/Center/Right sections,
/// and System Readings toggles.
pub(super) fn items_body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let mut page = vec![bar_items_overview(state, ctx)];
    for section in Section::ALL {
        page.push(bar_section_group(section, state, ctx));
    }
    page.push(readings(state, ctx));
    page
}

/// Quick Settings Tiles drill-in sub-page.
pub(super) fn qs_tiles_body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    vec![qs_tiles(state, ctx)]
}

fn section_meta(section: Section) -> (&'static str, &'static str) {
    match section {
        Section::Left => ("left", "Left section"),
        Section::Centre => ("center", "Center section"),
        Section::Right => ("right", "Right section"),
    }
}

/// Vertical drop slots `(section, index, center_y)` across Left, Center, and
/// Right sections for cross-section drag-to-reorder.
fn bar_drop_slots(layout: &BarLayout) -> Vec<(Section, usize, f32)> {
    let has_off = BarItem::ALL
        .iter()
        .any(|item| layout.section_of(*item).is_none());
    let mut slots = Vec::new();
    let mut y = 0.0_f32;
    for section in Section::ALL {
        let items = layout.section(section);
        if items.is_empty() {
            slots.push((section, 0, y + m::ROW_HEIGHT * 0.5));
            y += m::ROW_HEIGHT;
        } else {
            for i in 0..items.len() {
                slots.push((section, i, y + (i as f32 + 0.5) * m::ROW_HEIGHT));
            }
            y += items.len() as f32 * m::ROW_HEIGHT;
        }
        if has_off {
            y += m::ROW_HEIGHT;
        }
        y += m::ROW_GAP + m::HEADING_GAP + m::ROW_HEIGHT * 0.5;
    }
    slots
}

/// Live mini-preview of the three bar sections, plus a reset action.
fn bar_items_overview(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let layout = &state.prefs.bar_layout;

    let island = |items: Vec<BarItem>| {
        let icons = items.into_iter().map(|item| {
            icon(
                item.icon(),
                IconStyle::Outlined,
                SIZE.icon_s,
                scheme.on_surface,
            )
        });
        row()
            .h(SIZE.control_s)
            .px(m::HEADING_GAP)
            .gap(m::HEADING_GAP)
            .items_center()
            .rounded(SIZE.control_s * 0.5)
            .bg(scheme.surface_container_highest)
            .children(icons)
    };
    let left_items = layout.section(Section::Left);
    let centre_items = layout.section(Section::Centre);
    let right_items = layout.section(Section::Right);

    let left_slot = row()
        .flex_1()
        .min_w(0.0)
        .items_center()
        .child_opt((!left_items.is_empty()).then(|| island(left_items)));
    let centre_slot =
        row()
            .gap(m::HEADING_GAP * 0.5)
            .items_center()
            .children(centre_items.into_iter().map(|item| {
                box_()
                    .h(SIZE.control_s)
                    .px(m::HEADING_GAP)
                    .items_center()
                    .justify_center()
                    .rounded(SIZE.control_s * 0.5)
                    .bg(scheme.surface_container_highest)
                    .child(icon(
                        item.icon(),
                        IconStyle::Outlined,
                        SIZE.icon_s,
                        scheme.on_surface,
                    ))
            }));
    let right_slot = row()
        .flex_1()
        .min_w(0.0)
        .justify_end()
        .items_center()
        .child_opt((!right_items.is_empty()).then(|| island(right_items)));

    let preview = row()
        .w_full()
        .p(Edges::all(m::HEADING_GAP))
        .gap(m::HEADING_GAP)
        .items_center()
        .rounded(RADII.md)
        .bg(scheme.surface_container_high)
        .child(left_slot)
        .child(centre_slot)
        .child(right_slot);

    let reset = (*layout != BarLayout::default()).then(|| {
        button(
            theme,
            ctx.widgets(),
            Button::new("settings-bar-reset", "Reset")
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .lead_icon(Icon::RestartAlt)
                .on_click(send(SettingsMsg::BarReset)),
        )
    });
    let footer = row()
        .w_full()
        .gap(m::HEADING_GAP)
        .items_center()
        .child(
            row().flex_1().min_w(0.0).child(
                text(
                    "Drag rows to reorder, use arrows to move between sections, or remove with ×.",
                    TypeStyle::BODY_S,
                    scheme.on_surface_variant,
                )
                .text_wrap(),
            ),
        )
        .child_opt(reset);

    group(
        "Bar items",
        [col()
            .p(Edges::all(m::ROW_PAD))
            .gap(m::ROW_GAP)
            .child(preview)
            .child(footer)],
        state,
    )
}

/// One bar section (Left, Center, or Right): its widgets in order, plus an
/// inline "+ Add widget" picker for hidden items.
fn bar_section_group(
    section: Section,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let layout = &state.prefs.bar_layout;
    let items = layout.section(section);
    let len = items.len();
    let drag = state.settings.as_ref().and_then(|s| s.bar_drag);
    let (sec_key, sec_heading) = section_meta(section);
    let slot_layout = drag.map_or(*layout, |d| d.before);
    let slots = bar_drop_slots(&slot_layout);

    let mut rows: Vec<Element<ShellMessage>> = if items.is_empty() {
        vec![status_page(
            theme,
            StatusPage::new("No items")
                .icon(Icon::Toolbar)
                .description("Drag a widget here or use Add widget")
                .compact(true),
        )]
    } else {
        items
            .into_iter()
            .enumerate()
            .map(|(at, item)| bar_item_row(item, (section, at, len), drag, &slots, state, ctx))
            .collect()
    };

    let off: Vec<BarItem> = BarItem::ALL
        .into_iter()
        .filter(|item| layout.section_of(*item).is_none())
        .collect();
    if !off.is_empty() {
        let picker_open = state
            .settings
            .as_ref()
            .is_some_and(|s| s.list == Some(OpenList::BarAdd(section)));
        let add_btn = button(
            theme,
            ctx.widgets(),
            Button::new(
                format!("settings-bar-add-{sec_key}"),
                if picker_open { "Cancel" } else { "Add widget" },
            )
            .tone(ButtonTone::Tonal)
            .size(ButtonSize::S)
            .lead_icon(if picker_open { Icon::Close } else { Icon::Add })
            .on_click(send(SettingsMsg::Toggle(OpenList::BarAdd(section)))),
        );
        rows.push(
            row()
                .p(Edges::all(m::HEADING_GAP))
                .justify_center()
                .items_center()
                .child(add_btn),
        );
        if picker_open {
            for item in off {
                rows.push(
                    Setting::new(item.title())
                        .glyph(item.icon())
                        .on_click(
                            NodeKey::named(&format!("settings-bar-pick-{sec_key}-{}", item.name())),
                            SettingsMsg::BarPlace(item, Some(section)),
                        )
                        .build(state),
                );
            }
        }
    }

    group(sec_heading, rows, state)
}

fn bar_item_row(
    item: BarItem,
    (section, at, len): (Section, usize, usize),
    drag: Option<crate::settings::BarDrag>,
    slots: &[(Section, usize, f32)],
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let is_dragging = drag.is_some_and(|d| d.item == item);
    let (bg, fg) = if is_dragging {
        (scheme.secondary_container, scheme.on_secondary_container)
    } else {
        (scheme.surface_container, scheme.on_surface)
    };
    let item_y = slots
        .iter()
        .find(|&&(s, i, _)| s == section && i == at)
        .map_or(0.0, |&(_, _, y)| y);
    let origin_y = drag
        .filter(|d| d.item == item)
        .map_or(item_y, |d| d.origin_y);
    let slots_owned = slots.to_vec();

    let name = item.name();
    let up = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new(format!("settings-bar-raise-{name}"), Icon::ExpandLess)
            .tone(ButtonTone::Text)
            .size(ButtonSize::S)
            .disabled(at == 0)
            .on_click(send(SettingsMsg::BarRaise(item))),
    );
    let down = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new(format!("settings-bar-lower-{name}"), Icon::ExpandMore)
            .tone(ButtonTone::Text)
            .size(ButtonSize::S)
            .disabled(at + 1 >= len)
            .on_click(send(SettingsMsg::BarLower(item))),
    );
    let move_left = section.step(SectionDir::Left).map(|_| {
        icon_button(
            theme,
            ctx.widgets(),
            IconButton::new(format!("settings-bar-left-{name}"), Icon::ChevronLeft)
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .on_click(send(SettingsMsg::BarMoveSection(item, SectionDir::Left))),
        )
    });
    let move_right = section.step(SectionDir::Right).map(|_| {
        icon_button(
            theme,
            ctx.widgets(),
            IconButton::new(format!("settings-bar-right-{name}"), Icon::ChevronRight)
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .on_click(send(SettingsMsg::BarMoveSection(item, SectionDir::Right))),
        )
    });
    let remove = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new(format!("settings-bar-remove-{name}"), Icon::Close)
            .tone(ButtonTone::Text)
            .size(ButtonSize::S)
            .on_click(send(SettingsMsg::BarPlace(item, None))),
    );

    row()
        .id(NodeKey::named(&format!("settings-bar-item-{name}")))
        .min_h(m::ROW_HEIGHT)
        .px(m::ROW_PAD)
        .gap(m::HEADING_GAP)
        .items_center()
        .bg(bg)
        .state_layers(bg, fg)
        .on_drag_gesture(move |ev| match ev.phase {
            DragPhase::Start => Some(ShellMessage::Settings(SettingsMsg::BarDragStart(
                item, item_y,
            ))),
            DragPhase::Move => {
                triton_engine::ui::reorder::sectioned_target(origin_y, ev.delta().1, &slots_owned)
                    .map(|(target_section, target_index)| {
                        ShellMessage::Settings(SettingsMsg::BarDragMove(
                            target_section,
                            target_index,
                        ))
                    })
            }
            DragPhase::End => Some(ShellMessage::Settings(SettingsMsg::BarDragEnd)),
            DragPhase::Cancel => Some(ShellMessage::Settings(SettingsMsg::BarDragCancel)),
        })
        .child(icon(item.icon(), IconStyle::Outlined, SIZE.icon_m, fg))
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .child(text(item.title(), TypeStyle::BODY_L, fg).truncate()),
        )
        .child(up)
        .child(down)
        .child_opt(move_left)
        .child_opt(move_right)
        .child(remove)
}

/// Entry point into Quick Settings' in-place tile editor, with a reset action.
fn qs_tiles(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let tiles = &state.prefs.qs_tiles;
    let count = tiles.shown().len();
    let subtitle = if count == 1 {
        "1 tile configured · Drag to reorder in Quick Settings".to_owned()
    } else {
        format!("{count} tiles configured · Drag to reorder in Quick Settings")
    };
    let reset = (*tiles != Tiles::default()).then(|| {
        button(
            theme,
            ctx.widgets(),
            Button::new("settings-qs-reset", "Reset")
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .lead_icon(Icon::RestartAlt)
                .on_click(send(SettingsMsg::QsReset)),
        )
    });
    let customize = button(
        theme,
        ctx.widgets(),
        Button::new("settings-qs-customize", "Customize")
            .tone(ButtonTone::Tonal)
            .size(ButtonSize::S)
            .lead_icon(Icon::Edit)
            .on_click(send(SettingsMsg::QsEdit)),
    );
    let control = row()
        .gap(m::HEADING_GAP)
        .items_center()
        .child_opt(reset)
        .child(customize);
    group(
        "Quick Settings tiles",
        [Setting::new("Customize tiles")
            .subtitle(subtitle)
            .control(control)
            .build(state)],
        state,
    )
}

/// Which of the machine's readings the bar shows, each its own pill.
fn readings(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let shown = state.prefs.bar_stats;
    type Flip = fn(&mut crate::state::BarStats) -> &mut bool;
    let rows: [(&'static str, &str, &str, bool, Flip); 6] = [
        (
            "settings-bar-stat-cpu",
            "Processor",
            "How busy it is",
            shown.cpu,
            |s| &mut s.cpu,
        ),
        (
            "settings-bar-stat-cpu-temp",
            "Processor temperature",
            "Beside how busy it is",
            shown.cpu_temp,
            |s| &mut s.cpu_temp,
        ),
        (
            "settings-bar-stat-memory",
            "Memory",
            "How much is in use",
            shown.memory,
            |s| &mut s.memory,
        ),
        (
            "settings-bar-stat-gpu",
            "Graphics",
            "How busy it is, and how warm",
            shown.gpu,
            |s| &mut s.gpu,
        ),
        (
            "settings-bar-stat-network",
            "Network",
            "Download and upload speed",
            shown.network,
            |s| &mut s.network,
        ),
        (
            "settings-bar-stat-disk",
            "Disk space",
            "How full the system drive is",
            shown.disk,
            |s| &mut s.disk,
        ),
    ];
    let items = rows.into_iter().map(|(key, title, caption, on, flip)| {
        let mut next = shown;
        *flip(&mut next) = !on;
        let control = toggle(key, on, send(SettingsMsg::BarStats(next)), state, ctx);
        Setting::new(title)
            .subtitle(caption)
            .control(control)
            .build(state)
    });
    group("System readings", items, state)
}

/// A choice that is easier to see than to name.
fn bar_choice(
    mode: BarMode,
    title: &str,
    caption: &str,
    state: &ShellState,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let selected = state.prefs.bar_mode == mode;
    let (fill, ink) = if selected {
        (scheme.secondary_container, scheme.on_secondary_container)
    } else {
        (scheme.surface_container_high, scheme.on_surface)
    };
    let (fill, ink) = (fill, ink);
    let primary = scheme.primary;
    let mut screen = col()
        .h(m::OPTION_PREVIEW)
        .rounded(m::PREVIEW_RADIUS)
        .bg(scheme.surface_container_lowest);
    screen = match mode {
        BarMode::Pinned => screen.child(box_().w_full().h(m::STRIP).bg(primary)),
        BarMode::Autohide => screen.p(Edges::all(m::HEADING_GAP)).items_center().child(
            box_()
                .w(m::ISLAND)
                .h(m::STRIP)
                .rounded(m::STRIP * 0.5)
                .bg(primary),
        ),
        BarMode::Hidden => screen,
    };
    let name = row()
        .gap(m::HEADING_GAP)
        .items_center()
        .child_opt(selected.then(|| icon(Icon::CheckCircle, IconStyle::Filled, SIZE.icon_s, ink)))
        .child(text(title.to_owned(), TypeStyle::LABEL_L, ink));
    col()
        .id(NodeKey::named(&format!("settings-bar-{title}")))
        .flex_1()
        .min_w(0.0)
        .p(Edges::all(m::ROW_PAD))
        .gap(m::HEADING_GAP)
        .rounded(m::PREVIEW_RADIUS + m::ROW_PAD * 0.5)
        .bg(fill)
        .state_layers(fill, ink)
        .on_click(send(SettingsMsg::BarMode(mode)))
        .child(screen)
        .child(name)
        .child(
            text(
                caption.to_owned(),
                TypeStyle::BODY_S,
                scheme.on_surface_variant,
            )
            .text_wrap(),
        )
}

fn reveal_delay(state: &ShellState) -> Element<ShellMessage> {
    let held = u64::try_from(state.prefs.reveal_delay.as_millis()).unwrap_or(u64::MAX);
    let options = REVEAL_DELAYS.map(|ms| {
        let label = if ms == 0 {
            "None".to_owned()
        } else {
            format!("{ms} ms")
        };
        let msg = SettingsMsg::RevealDelay(Duration::from_millis(ms));
        (label, ms == held, msg)
    });
    Setting::new("Reveal delay")
        .subtitle("Delay before the bar appears")
        .below(choice("settings-delay", options, state))
        .build(state)
}

fn dock_section(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let modes = [
        (DockMode::Autohide, "Auto-hide"),
        (DockMode::Pinned, "Pinned"),
        (DockMode::Hidden, "Hidden"),
    ];
    let mode_options = modes.map(|(mode, label)| {
        (
            label.to_owned(),
            state.prefs.dock_mode == mode,
            SettingsMsg::DockMode(mode),
        )
    });
    let mode_row = Setting::new("Dock mode")
        .subtitle("Auto-hide shows on empty workspaces or when hovering the bottom edge")
        .below(choice("settings-dock-mode", mode_options, state))
        .build(state);

    let mut rows = vec![mode_row];
    if state.prefs.dock_mode != DockMode::Hidden {
        let on = state.prefs.dock_magnification;
        rows.push(
            Setting::new("Hover magnification")
                .subtitle("Enlarge icons under the pointer in a smooth bell curve")
                .control(toggle(
                    "settings-dock-magnification",
                    on,
                    send(SettingsMsg::DockMagnification(!on)),
                    state,
                    ctx,
                ))
                .build(state),
        );
    }
    group("Dock", rows, state)
}
