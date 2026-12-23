use super::*;

pub(crate) fn wifi(
    view: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (trailing, body) = wifi_content(view, state, PANEL, ctx);
    page("qs-page-wifi", "Wi-Fi", trailing, body, &state.theme, ctx)
}

/// The Wi-Fi switch and scan button, and the networks.
pub(crate) fn wifi_content(
    view: &State,
    state: &ShellState,
    host: Host,
    ctx: &mut ViewContext<'_>,
) -> (Rows, Element<ShellMessage>) {
    let net = &state.system.network;
    let theme = &state.theme;
    let mut trailing = Vec::new();
    if net.wifi_enabled {
        use triton_kit::MotionExt as _;
        trailing.push(
            icon_action(
                "qs-wifi-scan",
                Icon::Sync,
                net.scanning,
                QsMessage::Scan,
                theme,
                ctx,
            )
            .cycle_rotate("qs-wifi-scan-phase", net.scanning, ctx.anim),
        );
    }
    trailing.push(switch(
        triton_kit::Switch {
            key: NodeKey::named("qs-wifi-switch"),
            checked: net.wifi_enabled,
            disabled: false,
        },
        theme,
        ctx.widgets(),
        message(QsMessage::ToggleWifi),
    ));

    let shared = state.system.wifi_share.as_ref().filter(|_| view.sharing);
    let detail_ap = view
        .network
        .as_deref()
        .and_then(|ssid| net.access_points.iter().find(|ap| ap.ssid == ssid));

    let body = if let Some(shared) = shared {
        share_card(shared, host, theme, ctx)
    } else if !net.wifi_enabled {
        placeholder(Icon::WifiOff, "Wi-Fi is off", "", theme)
    } else if let Some(name) = &net.hotspot {
        col().gap(m::GAP).child(placeholder(
            Icon::Wifi,
            "Hotspot active",
            &format!("Sharing as “{name}”"),
            theme,
        ))
    } else if let Some(ap) = detail_ap {
        network_details(ap, state, host, ctx)
    } else if net.access_points.is_empty() {
        let title = if net.scanning {
            "Searching…"
        } else {
            "No networks found"
        };
        placeholder(Icon::Wifi, title, "", theme)
    } else {
        network_list(view, state, host, ctx)
    };

    // Hotspot toggle sits cleanly below the list when not in a drill-in view.
    let body = if net.wifi_enabled && shared.is_none() && detail_ap.is_none() {
        col()
            .gap(m::GAP)
            .child(body)
            .child(hotspot_row(net.hotspot.as_deref(), host, theme, ctx))
    } else {
        body
    };

    (trailing, body)
}

/// Grouped network list: active connection, known networks, then nearby.
fn network_list(
    view: &State,
    state: &ShellState,
    host: Host,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let net = &state.system.network;
    let theme = &state.theme;

    let mut active_rows = Rows::new();
    let mut known_rows = Rows::new();
    let mut nearby_rows = Rows::new();

    if net.portal {
        active_rows.push(entry(
            NodeKey::named("qs-wifi-portal"),
            Icon::Info,
            "Sign in to network",
            None,
            Some(Icon::ChevronRight),
            false,
            QsMessage::OpenPortal,
            theme,
        ));
    }

    for ap in &net.access_points {
        let target = if ap.state != LinkState::Idle {
            &mut active_rows
        } else if ap.saved {
            &mut known_rows
        } else {
            &mut nearby_rows
        };
        target.push(network_row(ap, state, ctx));
        if let Some(join) = view.join.as_ref().filter(|j| j.ssid == ap.ssid) {
            let failed = net.failed_ssid.as_ref() == Some(&ap.ssid) && !join.submitted;
            target.push(join_row(join, failed, host, theme, ctx));
        }
    }

    let multiple_groups = usize::from(!active_rows.is_empty())
        + usize::from(!known_rows.is_empty())
        + usize::from(!nearby_rows.is_empty())
        > 1;

    let mut sections = col().gap(m::GAP);
    if !active_rows.is_empty() {
        sections = sections.child(list_group(host.fill, theme, active_rows));
    }
    if !known_rows.is_empty() {
        if multiple_groups {
            sections = sections.child(section("Known", host, theme));
        }
        sections = sections.child(list_group(host.fill, theme, known_rows));
    }
    if !nearby_rows.is_empty() {
        if multiple_groups {
            sections = sections.child(section("Available", host, theme));
        }
        sections = sections.child(list_group(host.fill, theme, nearby_rows));
    }

    if !host.scrolls {
        return sections;
    }
    scroll_area(
        triton_kit::ScrollArea {
            key: NodeKey::named("qs-wifi-list"),
            extent: ScrollExtent::AtMost(m::LIST_MAX),
            options: ScrollAreaOptions {
                bleed: m::PAD,
                ..ScrollAreaOptions::default()
            },
        },
        theme,
        ctx.widgets(),
        [sections.flex_shrink(0.0)],
    )
}

pub(crate) fn signal_icon(strength: u8) -> Icon {
    match strength {
        0..=30 => Icon::NetworkWifi1Bar,
        31..=55 => Icon::NetworkWifi2Bar,
        56..=80 => Icon::NetworkWifi3Bar,
        _ => Icon::NetworkWifi,
    }
}

/// One network row: tap to connect; connected or saved networks offer a
/// trailing chevron to open their detail view without cluttering the list.
fn network_row(
    ap: &AccessPoint,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let failed = state.system.network.failed_ssid.as_ref() == Some(&ap.ssid);
    let status = match ap.state {
        LinkState::Connected => Some("Connected"),
        LinkState::Connecting => Some("Connecting…"),
        LinkState::Idle if failed => Some("Couldn’t connect"),
        LinkState::Idle if ap.saved && !ap.autoconnect => Some("Not automatic"),
        LinkState::Idle => None,
    };
    let connected = ap.state == LinkState::Connected;
    let color = if connected {
        theme.scheme.on_secondary_container
    } else {
        theme.scheme.on_surface_variant
    };
    let glyph = |g| icon(g, IconStyle::Outlined, SIZE.icon_m, color);

    let mut children = vec![
        glyph(signal_icon(ap.strength)),
        row()
            .flex_1()
            .min_w(0.0)
            .child(list_row_text(&ap.ssid, status, connected, theme)),
    ];

    match ap.state {
        LinkState::Connected | LinkState::Connecting => {
            let label = if ap.state == LinkState::Connected {
                "Disconnect"
            } else {
                "Stop"
            };
            children.push(button(
                theme,
                ctx.widgets(),
                Button::new("qs-disconnect", label)
                    .tone(ButtonTone::Text)
                    .size(ButtonSize::S)
                    .on_click(message(QsMessage::Disconnect)),
            ));
        }
        LinkState::Idle => {
            if ap.secure {
                children.push(glyph(Icon::Lock));
            }
        }
    }

    if ap.saved || ap.state != LinkState::Idle {
        children.push(icon_button(
            theme,
            ctx.widgets(),
            IconButton::new(format!("qs-net-options-{}", ap.ssid), Icon::ChevronRight)
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .on_click(message(QsMessage::NetworkOptions(ap.ssid.clone()))),
        ));
    }

    let on_click = if ap.state == LinkState::Connected {
        QsMessage::NetworkOptions(ap.ssid.clone())
    } else {
        QsMessage::SelectNetwork(ap.ssid.clone())
    };

    let row_el = list_row(
        triton_kit::ListRow {
            key: Some(NodeKey::named(&format!("qs-net-{}", ap.ssid))),
            selected: connected,
            on_click: Some(ClickHandler::new(message(on_click))),
            below: None,
        },
        theme,
        children,
    );
    let ssid = ap.ssid.clone();
    let (link_icon, link_label, link_msg) = match ap.state {
        LinkState::Connected => (Icon::WifiOff, "Disconnect", QsMessage::Disconnect),
        LinkState::Connecting => (Icon::Close, "Stop", QsMessage::Disconnect),
        LinkState::Idle => (
            Icon::Wifi,
            "Connect",
            QsMessage::SelectNetwork(ssid.clone()),
        ),
    };
    let mut menu_entries = vec![MenuEntry::Item(MenuItem {
        key: NodeKey::named(&format!("qs-net-ctx-link-{ssid}")),
        icon: Some(link_icon),
        label: link_label.to_owned(),
        on_click: Some(ClickHandler::new(message(link_msg))),
        ..MenuItem::default()
    })];
    if ap.saved || ap.state != LinkState::Idle {
        menu_entries.push(MenuEntry::Item(MenuItem {
            key: NodeKey::named(&format!("qs-net-ctx-opts-{ssid}")),
            icon: Some(Icon::Settings),
            label: "Network options".to_owned(),
            on_click: Some(ClickHandler::new(message(QsMessage::NetworkOptions(
                ssid.clone(),
            )))),
            ..MenuItem::default()
        }));
    }
    if ap.saved {
        menu_entries.push(MenuEntry::Separator);
        menu_entries.push(MenuEntry::Item(MenuItem {
            key: NodeKey::named(&format!("qs-net-ctx-forget-{ssid}")),
            icon: Some(Icon::Delete),
            label: "Forget network".to_owned(),
            danger: true,
            on_click: Some(ClickHandler::new(message(QsMessage::Forget(ssid.clone())))),
            ..MenuItem::default()
        }));
    }
    with_context_menu(
        row_el,
        NodeKey::named(&format!("qs-net-ctx-{ssid}")),
        triton_kit::metric::menu::WIDTH,
        menu_entries,
        ctx.state,
        theme,
    )
}

/// Detail sub-view for one network (mirrors Bluetooth's `device_details`).
fn network_details(
    ap: &AccessPoint,
    state: &ShellState,
    host: Host,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let net = &state.system.network;

    let address = net
        .links
        .iter()
        .find(|l| !l.wired)
        .and_then(|l| l.addresses.iter().find(|a| !a.contains(':')))
        .map(|a| a.split('/').next().unwrap_or(a).to_owned());

    let mut facts: Vec<String> = Vec::new();
    if ap.state == LinkState::Connected {
        facts.push("Connected".to_owned());
        if let Some(d) = &net.wifi_details {
            let band = if d.frequency_mhz >= 5900 {
                "6 GHz"
            } else if d.frequency_mhz >= 4900 {
                "5 GHz"
            } else {
                "2.4 GHz"
            };
            facts.push(band.to_owned());
            if !d.security.is_empty() {
                facts.push(d.security.clone());
            }
        }
        if let Some(ip) = address {
            facts.push(ip);
        }
    } else if ap.state == LinkState::Connecting {
        facts.push("Connecting…".to_owned());
    } else if ap.saved {
        facts.push("Saved".to_owned());
    }

    let back = icon_action(
        "qs-net-back",
        Icon::ArrowBack,
        false,
        QsMessage::NetworkOptions(ap.ssid.clone()),
        theme,
        ctx,
    );
    let subtitle = (!facts.is_empty()).then(|| facts.join(" · "));
    let head = row()
        .gap(m::GAP)
        .items_center()
        .child(back)
        .child(icon(
            signal_icon(ap.strength),
            IconStyle::Outlined,
            SIZE.icon_m,
            theme.scheme.on_surface_variant,
        ))
        .child(row().flex_1().min_w(0.0).child(list_row_text(
            &ap.ssid,
            subtitle.as_deref(),
            false,
            theme,
        )));

    let mut rows = Rows::new();
    match ap.state {
        LinkState::Connected | LinkState::Connecting => {
            let label = if ap.state == LinkState::Connected {
                "Disconnect"
            } else {
                "Stop"
            };
            rows.push(entry(
                NodeKey::named("qs-disconnect"),
                Icon::WifiOff,
                label,
                None,
                None,
                false,
                QsMessage::Disconnect,
                theme,
            ));
        }
        LinkState::Idle => {
            rows.push(entry(
                NodeKey::named("qs-net-connect"),
                Icon::Wifi,
                "Connect",
                None,
                None,
                false,
                QsMessage::SelectNetwork(ap.ssid.clone()),
                theme,
            ));
        }
    }

    if ap.saved {
        let auto = ap.autoconnect;
        let toggle = QsMessage::SetAutoconnect(ap.ssid.clone(), !auto);
        rows.push(list_row(
            triton_kit::ListRow {
                key: Some(NodeKey::named(&format!("qs-wifi-auto-row-{}", ap.ssid))),
                selected: false,
                on_click: Some(ClickHandler::new(message(toggle.clone()))),
                below: None,
            },
            theme,
            [
                icon(
                    Icon::Sync,
                    IconStyle::Outlined,
                    SIZE.icon_m,
                    theme.scheme.on_surface_variant,
                ),
                row().flex_1().min_w(0.0).child(list_row_text(
                    "Connect automatically",
                    None,
                    false,
                    theme,
                )),
                switch(
                    triton_kit::Switch {
                        key: NodeKey::named(&format!("qs-wifi-auto-{}", ap.ssid)),
                        checked: auto,
                        disabled: false,
                    },
                    theme,
                    ctx.widgets(),
                    message(toggle),
                ),
            ],
        ));
        rows.push(entry(
            NodeKey::named(&format!("qs-wifi-share-{}", ap.ssid)),
            Icon::QrCode,
            "Share Wi-Fi",
            None,
            Some(Icon::ChevronRight),
            false,
            QsMessage::ShareWifi(Some(ap.ssid.clone())),
            theme,
        ));
    }

    let mut body = col()
        .gap(m::GAP)
        .child(head)
        .child(list_group(host.fill, theme, rows));

    if ap.saved {
        let forget = button(
            theme,
            ctx.widgets(),
            Button::new(format!("qs-forget-{}", ap.ssid), "Forget network")
                .lead_icon(Icon::Delete)
                .tone(ButtonTone::Destructive)
                .size(ButtonSize::S)
                .on_click(message(QsMessage::Forget(ap.ssid.clone()))),
        );
        body = body.child(row().justify_end().child(forget));
    }
    body
}

/// The hotspot switch, and its code while it is on.
fn hotspot_row(
    name: Option<&str>,
    host: Host,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let on = name.is_some();
    let note = name.map(|name| format!("Sharing as “{name}”"));
    let mut children = vec![
        icon(
            Icon::Wifi,
            IconStyle::Outlined,
            SIZE.icon_m,
            theme.scheme.on_surface_variant,
        ),
        row()
            .flex_1()
            .min_w(0.0)
            .child(list_row_text("Hotspot", note.as_deref(), false, theme)),
    ];
    if let Some(name) = name {
        children.push(icon_button(
            theme,
            ctx.widgets(),
            IconButton::new("qs-hotspot-share", Icon::QrCode)
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .on_click(message(QsMessage::ShareWifi(Some(name.to_owned())))),
        ));
    }
    children.push(switch(
        triton_kit::Switch {
            key: NodeKey::named("qs-hotspot-switch"),
            checked: on,
            disabled: false,
        },
        theme,
        ctx.widgets(),
        message(QsMessage::SetHotspot(!on)),
    ));
    list_group(
        host.fill,
        theme,
        vec![list_row(
            triton_kit::ListRow {
                key: Some(NodeKey::named("qs-hotspot")),
                selected: false,
                on_click: Some(ClickHandler::new(message(QsMessage::SetHotspot(!on)))),
                below: None,
            },
            theme,
            children,
        )],
    )
}

/// A network as a QR code phones can join from, with its key spelled out.
fn share_card(
    shared: &triton_services::WifiShare,
    host: Host,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let size = (host.width * 0.6).min(240.0);
    let code = crate::util::qr::qr(&shared.qr_text(), size, RADII.md);
    let key = shared.password.as_ref().map_or_else(
        || "No password".to_owned(),
        |p| format!("Password: {}", p.expose()),
    );
    let done = button(
        theme,
        ctx.widgets(),
        Button::new("qs-share-done", "Done")
            .tone(ButtonTone::Veil)
            .size(ButtonSize::S)
            .on_click(message(QsMessage::ShareWifi(None))),
    );
    col()
        .id(NodeKey::named("qs-share"))
        .items_center()
        .gap(m::GAP)
        .py(m::GAP)
        .child_opt(code)
        .child(text(
            shared.ssid.clone(),
            TypeStyle::TITLE_M,
            theme.scheme.on_surface,
        ))
        .child(text(
            key,
            TypeStyle::BODY_M,
            theme.scheme.on_surface_variant,
        ))
        .child(done)
}

/// The password prompt under the network being joined.
fn join_row(
    join: &Join,
    failed: bool,
    host: Host,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let field = password_field(
        theme,
        ctx.widgets(),
        &join.input,
        PasswordField {
            shake_trigger: join.failures,
            key: password_key(),
            placeholder: "Password".to_owned(),
            revealed: join.revealed,
            error: failed.then(|| "Wrong password".to_owned()),
            caps_lock_override: None,
            on_toggle_reveal: Some(ClickHandler::new(message(QsMessage::JoinReveal))),
            on_submit: Some(ClickHandler::new(message(QsMessage::JoinSubmit))),
            on_event: Some(Box::new(|event| {
                KeyPress::from_event(event)
                    .map(|press| ShellMessage::QuickSettings(QsMessage::JoinKey(press)))
            })),
            ..PasswordField::default()
        },
    );
    let identity = join.identity.as_ref().map(|identity| {
        text_input(
            theme,
            ctx.interaction,
            identity,
            TextInput {
                key: identity_key(),
                placeholder: "User name".to_owned(),
                lead_icon: None,
                radius: triton_design::shape::RADII.full,
                error: None,
                on_event: Some(Box::new(|event| {
                    KeyPress::from_event(event)
                        .map(|press| ShellMessage::QuickSettings(QsMessage::JoinIdentity(press)))
                })),
            },
        )
    });
    col()
        .p(triton_engine::Edges::xy(m::GAP, m::GAP))
        .gap(m::GAP)
        .w(host.width)
        .child_opt(identity)
        .child(field)
}
