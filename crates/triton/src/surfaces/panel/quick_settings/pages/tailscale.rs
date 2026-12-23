//! Quick Settings Tailscale drill page, exit node picker, and 3×3 dot mark.

use super::*;
use triton_design::shape::{CORNER_SMOOTHING, SPACE};
use triton_engine::{Edges, OverlayPlacement, Path, Rgba, box_, path};
use triton_kit::{
    Menu, MenuEntry, MenuItem, SegmentedItem, SegmentedStyle, segmented_animated, with_popover_menu,
};
use triton_services::{Tailscale, TailscalePeer, TailscaleState};

const OPERATOR_CMD: &str = "sudo tailscale set --operator=$USER";
const DOT_SIZE: f32 = 8.0;
const EMPTY_MARK_SIZE: f32 = 32.0;

/// Visual state of Tailscale's 3×3 dot mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TailscaleMark {
    /// All nine dots dimmed (off or logged out).
    Off,
    /// Center dot lit (connecting).
    Connecting,
    /// The T (middle row + bottom center) lit (connected).
    Connected,
}

/// Map `Tailscale` connection state to its 3×3 dot mark state.
pub(crate) fn tailscale_mark_state(ts: &Tailscale) -> TailscaleMark {
    match ts.state {
        TailscaleState::Running => TailscaleMark::Connected,
        TailscaleState::Starting => TailscaleMark::Connecting,
        TailscaleState::NeedsLogin
        | TailscaleState::NeedsMachineAuth
        | TailscaleState::Stopped
        | TailscaleState::NoState => TailscaleMark::Off,
    }
}

/// Tailscale's 3×3 dot mark, drawn at `size × size` in `color`.
pub(crate) fn tailscale_mark<M: 'static>(
    state: TailscaleMark,
    size: f32,
    color: Rgba,
) -> Element<M> {
    // SVG paths share a 24×24 view box. Only the center and the three
    // remaining dots of the T change brightness with connection state.
    const BACKGROUND: &str = "
        M1 4a3 3 0 1 0 6 0a3 3 0 1 0 -6 0Z
        M9 4a3 3 0 1 0 6 0a3 3 0 1 0 -6 0Z
        M17 4a3 3 0 1 0 6 0a3 3 0 1 0 -6 0Z
        M1 20a3 3 0 1 0 6 0a3 3 0 1 0 -6 0Z
        M17 20a3 3 0 1 0 6 0a3 3 0 1 0 -6 0Z";
    const CENTER: &str = "M9 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0Z";
    const ARMS_AND_STEM: &str = "
        M1 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0Z
        M17 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0Z
        M9 20a3 3 0 1 0 6 0a3 3 0 1 0 -6 0Z";

    let dim = color.with_alpha(color.a * 0.35);
    let layer = |data, lit| {
        path(Path::svg(data))
            .view_box(24.0, 24.0)
            .absolute()
            .inset_xy(0.0, 0.0)
            .size(size, size)
            .fill(if lit { color } else { dim })
    };
    box_()
        .size(size, size)
        .flex_shrink(0.0)
        .child(layer(BACKGROUND, false))
        .child(layer(CENTER, state != TailscaleMark::Off))
        .child(layer(ARMS_AND_STEM, state == TailscaleMark::Connected))
}

pub(crate) fn tailscale(
    view: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let Some(ts) = state.system.tailscale.as_ref() else {
        let body = placeholder(
            Icon::VpnKey,
            "Tailscale is not running",
            "Start tailscaled to manage your tailnet",
            theme,
        );
        return page(
            "qs-page-tailscale",
            "Tailscale",
            Vec::new(),
            body,
            theme,
            ctx,
        );
    };

    if view.tailscale_exit_picker && ts.can_operate {
        return exit_node_picker(ts, theme, ctx);
    }

    let mark = tailscale_mark_state(ts);
    let mark_color = if ts.is_running() {
        theme.scheme.primary
    } else {
        theme.scheme.on_surface_variant
    };

    let trailing = vec![switch(
        triton_kit::Switch {
            key: NodeKey::named("qs-tailscale-switch"),
            checked: ts.is_active(),
            disabled: !ts.can_operate,
        },
        theme,
        ctx.widgets(),
        message(QsMessage::ToggleTailscale),
    )];

    let body = match ts.state {
        TailscaleState::NeedsLogin | TailscaleState::NeedsMachineAuth => logged_out(ts, theme, ctx),
        TailscaleState::Stopped | TailscaleState::NoState => stopped(ts, view, theme, ctx),
        TailscaleState::Starting | TailscaleState::Running => {
            running_body(ts, view, state, theme, ctx)
        }
    };

    page_with_header(
        "qs-page-tailscale",
        "Tailscale",
        Some(tailscale_mark(mark, SIZE.icon_m, mark_color)),
        QsMessage::Show(Page::Main),
        trailing,
        body,
        theme,
        ctx,
    )
}

fn logged_out(ts: &Tailscale, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let label = if ts.state == TailscaleState::NeedsMachineAuth {
        "Machine approval required"
    } else {
        "Not signed in to a tailnet"
    };
    let cta = if ts.auth_url.is_some() {
        "Open login page"
    } else {
        "Log in"
    };
    let login = button(
        theme,
        ctx.widgets(),
        Button::new("qs-tailscale-login", cta)
            .lead_icon(Icon::OpenInNew)
            .tone(ButtonTone::Filled)
            .size(ButtonSize::M)
            .on_click(message(QsMessage::TailscaleLogin)),
    );
    col()
        .w_full()
        .py(SPACE[4])
        .gap(SPACE[2])
        .items_center()
        .child(tailscale_mark(
            TailscaleMark::Off,
            EMPTY_MARK_SIZE,
            theme.scheme.on_surface_variant,
        ))
        .child(text(
            label,
            TypeStyle::BODY_M,
            theme.scheme.on_surface_variant,
        ))
        .child(login)
}

fn stopped(
    ts: &Tailscale,
    view: &State,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let mut body = col().gap(m::GAP);
    if !ts.can_operate {
        body = body.child(operator_banner(view, theme, ctx));
    }
    body.child(
        col()
            .w_full()
            .py(SPACE[4])
            .gap(SPACE[1])
            .items_center()
            .child(tailscale_mark(
                TailscaleMark::Off,
                EMPTY_MARK_SIZE,
                theme.scheme.on_surface_variant,
            ))
            .child(text(
                "Tailscale is off",
                TypeStyle::TITLE_M,
                theme.scheme.on_surface,
            ))
            .child(text(
                "Turn it on to connect to your tailnet",
                TypeStyle::BODY_S,
                theme.scheme.on_surface_variant,
            )),
    )
}

fn operator_banner(
    view: &State,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let fg = theme.scheme.on_surface;
    let copied = view.tailscale_copied.as_deref() == Some(OPERATOR_CMD);
    let copy_btn = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new(
            "qs-tailscale-op-copy",
            if copied {
                Icon::Check
            } else {
                Icon::ContentCopy
            },
        )
        .tone(ButtonTone::Veil)
        .size(ButtonSize::S)
        .on_click(message(QsMessage::TailscaleCopy(OPERATOR_CMD.to_owned()))),
    );
    let cmd_box = row()
        .w_full()
        .p(Edges::new(SPACE[1], SPACE[1], SPACE[1], SPACE[2]))
        .gap(SPACE[1])
        .items_center()
        .rounded(RADII.xs)
        .smoothing(CORNER_SMOOTHING)
        .bg(theme.veil())
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .child(text(OPERATOR_CMD, TypeStyle::MONO, fg).truncate()),
        )
        .child(copy_btn);
    let heading = row()
        .w_full()
        .gap(SPACE[1])
        .items_center()
        .child(icon(
            Icon::Info,
            IconStyle::Outlined,
            SIZE.icon_s,
            theme.scheme.tertiary,
        ))
        .child(
            text(
                "Triton can see Tailscale but can't change it. Run once:",
                TypeStyle::BODY_S,
                fg,
            )
            .text_wrap()
            .flex_1(),
        );
    col()
        .w_full()
        .p(Edges::all(SPACE[2]))
        .gap(SPACE[1])
        .rounded(RADII.md)
        .smoothing(CORNER_SMOOTHING)
        .bg(theme.veil_hi())
        .child(heading)
        .child(cmd_box)
}

fn running_body(
    ts: &Tailscale,
    view: &State,
    state: &ShellState,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let mut body = col().gap(m::GAP);
    if !ts.can_operate {
        body = body.child(operator_banner(view, theme, ctx));
    }

    // Top veil group: this device, exit node, allow LAN access.
    let mut top_rows = Rows::new();
    if let Some(self_node) = ts.self_node.as_ref() {
        top_rows.push(self_device_row(self_node, view, theme, ctx));
    }
    let exit_label = ts
        .active_exit_node()
        .map_or_else(|| "None".to_owned(), |p| p.hostname.clone());
    if ts.can_operate {
        top_rows.push(entry(
            NodeKey::named("qs-tailscale-exit"),
            Icon::AltRoute,
            "Exit node",
            Some(&exit_label),
            Some(Icon::ChevronRight),
            false,
            QsMessage::TailscaleExitPicker(true),
            theme,
        ));
    } else {
        top_rows.push(list_row(
            triton_kit::ListRow {
                key: Some(NodeKey::named("qs-tailscale-exit")),
                selected: false,
                on_click: None,
                below: None,
            },
            theme,
            [
                icon(
                    Icon::AltRoute,
                    IconStyle::Outlined,
                    SIZE.icon_m,
                    theme.scheme.on_surface_variant,
                ),
                row().flex_1().min_w(0.0).child(list_row_text(
                    "Exit node",
                    Some(&exit_label),
                    false,
                    theme,
                )),
            ],
        ));
    }
    top_rows.push(allow_lan_row(ts, theme, ctx));
    body = body.child(list_group(ListFill::Veil, theme, top_rows));

    // Mutually exclusive Online (default) / All segmented filter + tailnet label.
    let online_count = ts.online_count();
    let total_count = ts.peers.len();
    let filter_seg = segmented_animated(
        "qs-tailscale-filter",
        SegmentedStyle::Veil,
        Some(usize::from(view.tailscale_all)),
        theme,
        ctx.anim,
        vec![
            SegmentedItem::new()
                .label(format!("Online {online_count}"))
                .on_click(message(QsMessage::TailscaleFilterAll(false))),
            SegmentedItem::new()
                .label(format!("All {total_count}"))
                .on_click(message(QsMessage::TailscaleFilterAll(true))),
        ],
    );
    let mut filter_bar = row()
        .w_full()
        .gap(SPACE[1])
        .items_center()
        .child(row().flex_1().min_w(0.0).child(filter_seg));
    if !ts.tailnet.is_empty() {
        filter_bar = filter_bar.child(
            text(
                ts.tailnet.clone(),
                TypeStyle::LABEL_S,
                theme.scheme.on_surface_variant,
            )
            .truncate(),
        );
    }
    body = body.child(filter_bar);

    // Filtered peer list.
    let peers: Vec<&TailscalePeer> = ts
        .peers
        .iter()
        .filter(|p| view.tailscale_all || p.online)
        .collect();
    if peers.is_empty() {
        let subtitle = if total_count > 0 {
            "Switch to All to see offline devices"
        } else {
            "Other machines on your tailnet appear here"
        };
        body = body.child(placeholder(Icon::Lan, "No devices online", subtitle, theme));
    } else {
        let rows: Rows = peers
            .into_iter()
            .map(|peer| peer_row(peer, view, state, theme, ctx))
            .collect();
        body = body.child(list("qs-tailscale-peers", rows, PANEL, theme, ctx));
    }

    body
}

fn self_device_row(
    self_node: &TailscalePeer,
    view: &State,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let copied =
        !self_node.ip.is_empty() && view.tailscale_copied.as_deref() == Some(self_node.ip.as_str());
    let copy_action = (!self_node.ip.is_empty()).then(|| {
        icon_button(
            theme,
            ctx.widgets(),
            IconButton::new(
                "qs-tailscale-self-copy",
                if copied {
                    Icon::Check
                } else {
                    Icon::ContentCopy
                },
            )
            .tone(ButtonTone::Veil)
            .size(ButtonSize::S)
            .on_click(message(QsMessage::TailscaleCopy(self_node.ip.clone()))),
        )
    });
    let title_line = row()
        .gap(SPACE[0])
        .items_center()
        .min_w(0.0)
        .child(
            text(
                self_node.hostname.clone(),
                TypeStyle::LABEL_L,
                theme.scheme.on_surface,
            )
            .truncate(),
        )
        .child(text(
            "· this device",
            TypeStyle::BODY_S,
            theme.scheme.on_surface_variant,
        ));
    let sub_text = if copied {
        format!("Copied {}", self_node.ip)
    } else {
        self_node.ip.clone()
    };
    let text_col = col()
        .flex_1()
        .min_w(0.0)
        .child(title_line)
        .child(text(sub_text, TypeStyle::MONO, theme.scheme.on_surface_variant).truncate());
    let mut children = vec![
        icon(
            peer_icon(self_node),
            IconStyle::Outlined,
            SIZE.icon_m,
            theme.scheme.primary,
        ),
        text_col,
    ];
    children.extend(copy_action);
    list_row(
        triton_kit::ListRow {
            key: Some(NodeKey::named("qs-tailscale-self")),
            selected: false,
            on_click: (!self_node.ip.is_empty()).then(|| {
                ClickHandler::new(message(QsMessage::TailscaleCopy(self_node.ip.clone())))
            }),
            below: None,
        },
        theme,
        children,
    )
}

fn allow_lan_row(
    ts: &Tailscale,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let next = !ts.allow_lan_access;
    list_row(
        triton_kit::ListRow {
            key: Some(NodeKey::named("qs-tailscale-lan")),
            selected: false,
            on_click: ts
                .can_operate
                .then(|| ClickHandler::new(message(QsMessage::SetTailscaleAllowLan(next)))),
            below: None,
        },
        theme,
        [
            icon(
                Icon::Lan,
                IconStyle::Outlined,
                SIZE.icon_m,
                theme.scheme.on_surface_variant,
            ),
            row().flex_1().min_w(0.0).child(list_row_text(
                "Allow LAN access",
                Some("While using an exit node"),
                false,
                theme,
            )),
            switch(
                triton_kit::Switch {
                    key: NodeKey::named("qs-tailscale-lan-switch"),
                    checked: ts.allow_lan_access,
                    disabled: !ts.can_operate,
                },
                theme,
                ctx.widgets(),
                message(QsMessage::SetTailscaleAllowLan(next)),
            ),
        ],
    )
}

fn peer_row(
    peer: &TailscalePeer,
    view: &State,
    state: &ShellState,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let menu_open = view.tailscale_peer_menu.as_deref() == Some(peer.id.as_str());
    let copied = !peer.ip.is_empty() && view.tailscale_copied.as_deref() == Some(peer.ip.as_str());
    let subtitle = if copied {
        format!("Copied {}", peer.ip)
    } else {
        peer_subtitle(peer, state.clock.timestamp(ctx.now))
    };
    let dot_color = if !peer.online {
        theme.scheme.outline
    } else if peer.direct {
        theme.scheme.primary
    } else {
        theme.scheme.tertiary
    };
    let dot = box_()
        .size(DOT_SIZE, DOT_SIZE)
        .flex_shrink(0.0)
        .pill(DOT_SIZE)
        .bg(dot_color);
    let more = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new(format!("qs-ts-more-{}", peer.id), Icon::MoreHoriz)
            .tone(ButtonTone::Veil)
            .size(ButtonSize::S)
            .toggled(menu_open)
            .on_click(message(QsMessage::TailscalePeerMenu(Some(peer.id.clone())))),
    );

    let mut entries = Vec::new();
    if menu_open {
        if !peer.ip.is_empty() {
            entries.push(MenuEntry::Item(MenuItem {
                key: NodeKey::named(&format!("qs-ts-copy-ip-{}", peer.id)),
                icon: Some(Icon::ContentCopy),
                label: "Copy IP".to_owned(),
                on_click: Some(ClickHandler::new(message(QsMessage::TailscaleCopy(
                    peer.ip.clone(),
                )))),
                ..MenuItem::default()
            }));
        }
        if !peer.dns_name.is_empty() {
            entries.push(MenuEntry::Item(MenuItem {
                key: NodeKey::named(&format!("qs-ts-copy-dns-{}", peer.id)),
                icon: Some(Icon::Link),
                label: "MagicDNS".to_owned(),
                on_click: Some(ClickHandler::new(message(QsMessage::TailscaleCopy(
                    peer.dns_name.clone(),
                )))),
                ..MenuItem::default()
            }));
        }
        if peer.online {
            let target = if !peer.dns_name.is_empty() {
                peer.dns_name.clone()
            } else {
                peer.ip.clone()
            };
            if !target.is_empty() {
                entries.push(MenuEntry::Item(MenuItem {
                    key: NodeKey::named(&format!("qs-ts-ssh-{}", peer.id)),
                    icon: Some(Icon::Terminal),
                    label: "SSH".to_owned(),
                    on_click: Some(ClickHandler::new(message(QsMessage::TailscaleSsh(target)))),
                    ..MenuItem::default()
                }));
            }
        }
    }
    let more = with_popover_menu(
        more,
        menu_open && !entries.is_empty(),
        OverlayPlacement::BottomEnd,
        Menu {
            key: NodeKey::named(&format!("qs-ts-peer-menu-{}", peer.id)),
            entries,
            ..Menu::default()
        },
        message(QsMessage::TailscalePeerMenu(None)),
        theme,
    );

    list_row(
        triton_kit::ListRow {
            key: Some(NodeKey::named(&format!("qs-ts-peer-{}", peer.id))),
            selected: false,
            on_click: (!peer.ip.is_empty())
                .then(|| ClickHandler::new(message(QsMessage::TailscaleCopy(peer.ip.clone())))),
            below: None,
        },
        theme,
        [
            icon(
                peer_icon(peer),
                IconStyle::Outlined,
                SIZE.icon_m,
                theme.scheme.on_surface_variant,
            ),
            row().flex_1().min_w(0.0).child(list_row_text(
                &peer.hostname,
                Some(&subtitle),
                false,
                theme,
            )),
            dot,
            more,
        ],
    )
}

fn exit_node_picker(
    ts: &Tailscale,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let none_active = ts.exit_node_id.is_none();
    let mut rows = vec![entry(
        NodeKey::named("qs-ts-exit-none"),
        Icon::Cancel,
        "None",
        None,
        none_active.then_some(Icon::Check),
        none_active,
        QsMessage::SetTailscaleExitNode(None),
        theme,
    )];
    for peer in ts.exit_node_options() {
        let active = ts.exit_node_id.as_deref() == Some(peer.id.as_str()) || peer.exit_node;
        let sub = exit_node_subtitle(peer);
        rows.push(entry(
            NodeKey::named(&format!("qs-ts-exit-{}", peer.id)),
            peer_icon(peer),
            &peer.hostname,
            Some(&sub),
            active.then_some(Icon::Check),
            active,
            QsMessage::SetTailscaleExitNode(Some(peer.id.clone())),
            theme,
        ));
    }
    let body = list("qs-ts-exit-list", rows, PANEL, theme, ctx);
    page_with_header(
        "qs-page-tailscale-exit",
        "Exit node",
        None,
        QsMessage::TailscaleExitPicker(false),
        Vec::new(),
        body,
        theme,
        ctx,
    )
}

fn exit_node_subtitle(peer: &TailscalePeer) -> String {
    match (peer.location.as_str(), peer.latency_ms) {
        ("", Some(ms)) => format!("{ms} ms"),
        (loc, Some(ms)) => format!("{loc} · {ms} ms"),
        (loc, None) if !loc.is_empty() => loc.to_owned(),
        _ if peer.online => "Online".to_owned(),
        _ => "Offline".to_owned(),
    }
}

pub(crate) fn peer_icon(peer: &TailscalePeer) -> Icon {
    if peer.tags.iter().any(|t| t.contains("server")) {
        return Icon::HardDrive;
    }
    match peer.os.to_ascii_lowercase().as_str() {
        "android" | "ios" => Icon::Smartphone,
        "windows" => Icon::DesktopWindows,
        "macos" => Icon::LaptopMac,
        _ => Icon::LaptopMac,
    }
}

fn peer_subtitle(peer: &TailscalePeer, now: jiff::Timestamp) -> String {
    let suffix = if peer.online {
        if peer.direct {
            "direct".to_owned()
        } else if !peer.relay.is_empty() {
            format!("via relay ({})", peer.relay)
        } else {
            "online".to_owned()
        }
    } else if let Some(seen) = peer.last_seen {
        format!("last seen {}", relative_ago(now, seen))
    } else {
        "offline".to_owned()
    };
    if peer.ip.is_empty() {
        suffix
    } else {
        format!("{} · {suffix}", peer.ip)
    }
}

fn relative_ago(now: jiff::Timestamp, then: jiff::Timestamp) -> String {
    let secs = now.as_second().saturating_sub(then.as_second()).max(0);
    if secs < 60 {
        "just now".to_owned()
    } else if secs < 3_600 {
        format!("{} m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{} h ago", secs / 3_600)
    } else {
        format!("{} d ago", secs / 86_400)
    }
}
