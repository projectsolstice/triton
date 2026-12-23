//! Overlays & Feedback page: `Tooltip` (450ms cold delay + 0ms warm handoff
//! with `Google Sans Flex` shortcut badges), `PopoverMenu` (`menu` in engine
//! anchored portal), `ToastOverlay` queue, and `AlertDialog` modal focus trap.

use crate::pages::grounded_card;
use crate::{DemoAlert, DemoMsg, DemoState};
use triton_design::icon::Icon;
use triton_design::shape::SPACE;
use triton_design::typography::TypeStyle;
use triton_engine::ViewContext;
use triton_engine::style::Edges;
use triton_engine::ui::{Element, NodeKey, OverlayPlacement, OverlaySpec, col, row, text};
use triton_kit::{
    ActionRow, Button, ButtonSize, ButtonTone, IconButton, Menu, MenuEntry, MenuItem,
    PreferencesGroup, PreferencesPage, Theme, Tooltip, action_row, button, icon_button, menu,
    preferences_group, preferences_page, with_tooltip,
};

pub fn view(state: &DemoState, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<DemoMsg> {
    let s = &theme.scheme;
    let d = state.density;

    // 1. Tooltip warm-handoff toolbar strip (450ms first hover -> 0ms adjacent).
    let tool_specs = [
        (
            "demo-tip-copy",
            Icon::ContentCopy,
            "Copy Selection",
            "Ctrl+C",
        ),
        (
            "demo-tip-paste",
            Icon::ContentPaste,
            "Paste Clipboard",
            "Ctrl+V",
        ),
        ("demo-tip-undo", Icon::Undo, "Undo Last Edit", "Ctrl+Z"),
        ("demo-tip-redo", Icon::Redo, "Redo Edit", "Ctrl+Shift+Z"),
        ("demo-tip-search", Icon::Search, "Quick Search", "Ctrl+K"),
    ];
    let mut tip_bar = row().items_center().gap(SPACE[1]);
    for (id, glyph, label, shortcut) in tool_specs {
        let key = NodeKey::named(id);
        let label_owned = label.to_owned();
        let btn = icon_button(
            theme,
            ctx.widgets(),
            IconButton::new(key, glyph)
                .tone(ButtonTone::Neutral)
                .size(ButtonSize::M)
                .on_click(move || DemoMsg::toast(format!("Triggered {label_owned}"))),
        );
        tip_bar = tip_bar.child(with_tooltip(
            btn,
            key,
            Tooltip::new(label)
                .shortcut(shortcut)
                .placement(OverlayPlacement::TopCenter),
            theme,
            ctx,
        ));
    }

    let tooltip_card = grounded_card(theme)
        .p(Edges::xy(16.0, 14.0))
        .gap(SPACE[2])
        .child(
            col()
                .gap(2.0)
                .child(text("Tooltip Warm Handoff", TypeStyle::LABEL_L, s.on_surface))
                .child(
                    text(
                        "First hover waits 450ms; moving across adjacent buttons opens immediately (0ms). Shortcut hints render in Google Sans Flex.",
                        TypeStyle::BODY_S,
                        s.on_surface_variant,
                    )
                    .text_wrap(),
                ),
        )
        .child(tip_bar);

    // 2. PopoverMenu anchored via engine overlay portal.
    let mut menu_trigger = button(
        theme,
        ctx.widgets(),
        Button::new("demo-popover-trigger", "Open Menu")
            .tone(ButtonTone::Tonal)
            .size(ButtonSize::S)
            .trail_icon(Icon::ExpandMore)
            .on_click(|| DemoMsg::TogglePopoverMenu),
    );
    if state.popover_open {
        let pop = menu(
            theme,
            Menu {
                key: NodeKey::named("demo-popover-menu"),
                width: 224.0,
                entries: vec![
                    MenuEntry::Item(MenuItem {
                        key: NodeKey::named("demo-pm-new"),
                        icon: Some(Icon::Add),
                        label: "New Workspace".to_owned(),
                        on_click: Some(
                            (|| DemoMsg::PopoverAction("Created new workspace".to_owned())).into(),
                        ),
                        ..MenuItem::default()
                    }),
                    MenuEntry::Item(MenuItem {
                        key: NodeKey::named("demo-pm-dup"),
                        icon: Some(Icon::ContentCopy),
                        label: "Duplicate Preset".to_owned(),
                        on_click: Some(
                            (|| DemoMsg::PopoverAction("Duplicated preset".to_owned())).into(),
                        ),
                        ..MenuItem::default()
                    }),
                    MenuEntry::Separator,
                    MenuEntry::Item(MenuItem {
                        key: NodeKey::named("demo-pm-del"),
                        icon: Some(Icon::Delete),
                        label: "Reset Gallery".to_owned(),
                        danger: true,
                        on_click: Some((|| DemoMsg::OpenAlert(DemoAlert::Destructive)).into()),
                        ..MenuItem::default()
                    }),
                ],
            },
        );
        menu_trigger = menu_trigger.portal(
            OverlaySpec::popover(OverlayPlacement::BottomEnd, pop)
                .on_dismiss(|| DemoMsg::ClosePopoverMenu),
        );
    }

    let toast_buttons = row()
        .gap(SPACE[1])
        .child(button(
            theme,
            ctx.widgets(),
            Button::new("demo-push-toast-undo", "Undo Toast")
                .tone(ButtonTone::Tonal)
                .size(ButtonSize::S)
                .on_click(|| DemoMsg::undo_toast("Archived workspace snapshot")),
        ))
        .child(button(
            theme,
            ctx.widgets(),
            Button::new("demo-push-toast-plain", "Info Toast")
                .tone(ButtonTone::Outlined)
                .size(ButtonSize::S)
                .on_click(|| DemoMsg::toast("Theme synchronized with system palette")),
        ));

    let alert_buttons = row()
        .gap(SPACE[1])
        .child(button(
            theme,
            ctx.widgets(),
            Button::new("demo-open-alert-std", "Standard")
                .tone(ButtonTone::Tonal)
                .size(ButtonSize::S)
                .on_click(|| DemoMsg::OpenAlert(DemoAlert::Standard)),
        ))
        .child(button(
            theme,
            ctx.widgets(),
            Button::new("demo-open-alert-dest", "Destructive")
                .tone(ButtonTone::Destructive)
                .size(ButtonSize::S)
                .on_click(|| DemoMsg::OpenAlert(DemoAlert::Destructive)),
        ));

    // 3. Managed overlays & dialogs group.
    let overlays_group = preferences_group(
        theme,
        PreferencesGroup::new()
            .title("Anchored Popovers, Toasts & Modals")
            .description("Rendered through triton-engine's OverlayLayer stack with Esc dismissal and modal focus trapping.")
            .density(d)
            .row(action_row(
                theme,
                ctx,
                ActionRow::new("demo-ov-menu", "PopoverMenu")
                    .subtitle("Material::Glass menu anchored cleanly to its trigger button")
                    .icon(Icon::MoreHoriz)
                    .density(d)
                    .trailing(menu_trigger),
            ))
            .row(action_row(
                theme,
                ctx,
                ActionRow::new("demo-ov-toast", "ToastOverlay (Non-Blocking)")
                    .subtitle("Pauses countdown on hover, supports inline Undo action, never steals focus")
                    .icon(Icon::Notifications)
                    .density(d)
                    .trailing(toast_buttons),
            ))
            .row(action_row(
                theme,
                ctx,
                ActionRow::new("demo-ov-alert", "AlertDialog (Managed Modal)")
                    .subtitle("Material::Thick card over scrim with focus trap, Esc dismiss, and enforced accent restraint")
                    .icon(Icon::Warning)
                    .density(d)
                    .trailing(alert_buttons),
            )),
    );

    preferences_page(
        theme,
        ctx,
        PreferencesPage::new("demo-scroll-overlays")
            .density(d)
            .group(tooltip_card)
            .group(overlays_group),
    )
}
