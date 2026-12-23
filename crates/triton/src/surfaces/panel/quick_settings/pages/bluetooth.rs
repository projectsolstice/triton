use super::*;
pub(crate) fn bluetooth(
    view: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (trailing, body) = bluetooth_content(state, view.device.as_deref(), PANEL, ctx);
    page(
        "qs-page-bluetooth",
        "Bluetooth",
        trailing,
        body,
        &state.theme,
        ctx,
    )
}

/// The Bluetooth switch, and the devices, or the one `open` at length.
pub(crate) fn bluetooth_content(
    state: &ShellState,
    open: Option<&str>,
    host: Host,
    ctx: &mut ViewContext<'_>,
) -> (Rows, Element<ShellMessage>) {
    let bt = &state.system.bluetooth;
    let theme = &state.theme;
    let trailing = vec![switch(
        triton_kit::Switch {
            key: NodeKey::named("qs-bluetooth-switch"),
            checked: bt.powered,
            disabled: false,
        },
        theme,
        ctx.widgets(),
        message(QsMessage::ToggleBluetooth),
    )];
    let body = if !bt.powered {
        placeholder(Icon::BluetoothDisabled, "Bluetooth is off", "", theme)
    } else if bt.devices.is_empty() {
        let title = if bt.discovering {
            "Searching…"
        } else {
            "No devices found"
        };
        placeholder(
            Icon::Bluetooth,
            title,
            "Put your device in pairing mode",
            theme,
        )
    } else if let Some(device) = open.and_then(|id| bt.devices.iter().find(|d| d.id == id)) {
        device_details(device, state, host, ctx)
    } else {
        device_list(&bt.devices, host, theme, ctx)
    };
    (trailing, body)
}

/// Group paired/connected devices ("My devices") separately from unpaired
/// nearby devices so your own headphones/input devices are never buried.
fn device_list(
    devices: &[BluetoothDevice],
    host: Host,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let mut mine = Rows::new();
    let mut nearby = Rows::new();
    for device in devices {
        if device.paired || device.state != LinkState::Idle {
            mine.push(device_row(device, theme, ctx));
        } else {
            nearby.push(device_row(device, theme, ctx));
        }
    }
    let both = !mine.is_empty() && !nearby.is_empty();
    let mut sections = col().gap(m::GAP);
    if !mine.is_empty() {
        if both {
            sections = sections.child(section("My devices", host, theme));
        }
        sections = sections.child(list_group(host.fill, theme, mine));
    }
    if !nearby.is_empty() {
        if both {
            sections = sections.child(section("Nearby", host, theme));
        }
        sections = sections.child(list_group(host.fill, theme, nearby));
    }
    if !host.scrolls {
        return sections;
    }
    scroll_area(
        triton_kit::ScrollArea {
            key: NodeKey::named("qs-bluetooth-list"),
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

/// One device at length: how it connects, its sound, and forgetting it
/// (dux-shell's `BluetoothDetail.qml`).
fn device_details(
    device: &BluetoothDevice,
    state: &ShellState,
    host: Host,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let id = device.id.clone();
    let back = icon_action(
        "qs-device-back",
        Icon::ArrowBack,
        false,
        QsMessage::DeviceDetails(None),
        theme,
        ctx,
    );
    let head = row()
        .gap(m::GAP)
        .items_center()
        .child(back)
        .child(icon(
            kind_icon(device.kind),
            IconStyle::Outlined,
            SIZE.icon_m,
            theme.scheme.on_surface_variant,
        ))
        .child(row().flex_1().min_w(0.0).child(list_row_text(
            &device.name,
            Some(&device_status(device)),
            false,
            theme,
        )));
    let connected = device.state == LinkState::Connected;
    let mut rows = vec![entry(
        NodeKey::named("qs-device-link"),
        if connected {
            Icon::BluetoothDisabled
        } else {
            Icon::BluetoothConnected
        },
        if connected { "Disconnect" } else { "Connect" },
        None,
        None,
        false,
        QsMessage::ToggleDevice(id.clone()),
        theme,
    )];
    if device.paired {
        let trusted = device.trusted;
        let toggle = QsMessage::TrustDevice(id.clone(), !trusted);
        rows.push(list_row(
            triton_kit::ListRow {
                key: Some(NodeKey::named("qs-device-trust")),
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
                        key: NodeKey::named("qs-device-trust-switch"),
                        checked: trusted,
                        disabled: false,
                    },
                    theme,
                    ctx.widgets(),
                    message(toggle),
                ),
            ],
        ));
    }
    let mut body = col()
        .gap(m::GAP)
        .child(head)
        .child(list_group(host.fill, theme, rows));
    let card = device
        .address
        .as_deref()
        .and_then(|address| state.system.audio.bluetooth_card(address))
        .filter(|card| connected && card.profiles.len() > 1);
    if let Some(card) = card {
        body = body.child(section("Sound", host, theme)).child(list_group(
            host.fill,
            theme,
            profile_rows(card, theme),
        ));
    }
    if device.paired {
        let forget = button(
            theme,
            ctx.widgets(),
            Button::new("qs-device-forget", "Forget this device")
                .lead_icon(Icon::Delete)
                .tone(ButtonTone::Destructive)
                .size(ButtonSize::S)
                .on_click(message(QsMessage::ForgetDevice(id))),
        );
        body = body.child(row().justify_end().child(forget));
    }
    body
}

fn kind_icon(kind: DeviceKind) -> Icon {
    match kind {
        DeviceKind::Audio => Icon::Headphones,
        DeviceKind::Phone => Icon::Smartphone,
        DeviceKind::Computer => Icon::LaptopMac,
        DeviceKind::Keyboard => Icon::Keyboard,
        DeviceKind::Mouse => Icon::Mouse,
        DeviceKind::Gamepad => Icon::SportsEsports,
        DeviceKind::Other => Icon::Bluetooth,
    }
}

fn device_status(device: &BluetoothDevice) -> String {
    match (device.state, device.battery) {
        (LinkState::Connected, Some(battery)) => format!("Connected · {battery}%"),
        (LinkState::Connected, None) => "Connected".to_owned(),
        (LinkState::Connecting, _) => "Connecting…".to_owned(),
        (LinkState::Idle, _) if device.failed && device.paired => "Couldn't connect".to_owned(),
        (LinkState::Idle, _) if device.failed => "Pairing failed".to_owned(),
        (LinkState::Idle, Some(battery)) if device.paired => format!("Paired · {battery}%"),
        (LinkState::Idle, _) if device.paired => "Paired".to_owned(),
        (LinkState::Idle, _) => "Available".to_owned(),
    }
}

/// A click connects or disconnects; a paired device's own button opens it.
fn device_row(
    device: &BluetoothDevice,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let connected = device.state == LinkState::Connected;
    let color = if connected {
        theme.scheme.on_secondary_container
    } else {
        theme.scheme.on_surface_variant
    };
    let status = device_status(device);
    let lead = if device.failed {
        icon(
            Icon::Error,
            IconStyle::Outlined,
            SIZE.icon_m,
            theme.scheme.error,
        )
    } else {
        icon(
            kind_icon(device.kind),
            IconStyle::Outlined,
            SIZE.icon_m,
            color,
        )
    };
    let more = device.paired.then(|| {
        icon_button(
            theme,
            ctx.widgets(),
            IconButton::new(format!("qs-device-more-{}", device.id), Icon::ChevronRight)
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .on_click(message(QsMessage::DeviceDetails(Some(device.id.clone())))),
        )
    });
    let mut children = vec![
        lead,
        row().flex_1().min_w(0.0).child(list_row_text(
            &device.name,
            Some(&status),
            connected,
            theme,
        )),
    ];
    children.extend(connected.then(|| icon(Icon::Check, IconStyle::Outlined, SIZE.icon_m, color)));
    children.extend(more);
    let id = device.id.clone();
    let row_el = list_row(
        triton_kit::ListRow {
            key: Some(NodeKey::named(&format!("qs-device-{id}"))),
            selected: connected,
            on_click: Some(ClickHandler::new(message(QsMessage::ToggleDevice(
                id.clone(),
            )))),
            below: None,
        },
        theme,
        children,
    );
    let mut menu_entries = vec![MenuEntry::Item(MenuItem {
        key: NodeKey::named(&format!("qs-bt-ctx-link-{id}")),
        icon: Some(if connected {
            Icon::BluetoothDisabled
        } else {
            Icon::BluetoothConnected
        }),
        label: if connected { "Disconnect" } else { "Connect" }.to_owned(),
        on_click: Some(ClickHandler::new(message(QsMessage::ToggleDevice(
            id.clone(),
        )))),
        ..MenuItem::default()
    })];
    if device.paired {
        menu_entries.push(MenuEntry::Item(MenuItem {
            key: NodeKey::named(&format!("qs-bt-ctx-details-{id}")),
            icon: Some(Icon::Settings),
            label: "Device details".to_owned(),
            on_click: Some(ClickHandler::new(message(QsMessage::DeviceDetails(Some(
                id.clone(),
            ))))),
            ..MenuItem::default()
        }));
        menu_entries.push(MenuEntry::Separator);
        menu_entries.push(MenuEntry::Item(MenuItem {
            key: NodeKey::named(&format!("qs-bt-ctx-forget-{id}")),
            icon: Some(Icon::Delete),
            label: "Forget device".to_owned(),
            danger: true,
            on_click: Some(ClickHandler::new(message(QsMessage::ForgetDevice(
                id.clone(),
            )))),
            ..MenuItem::default()
        }));
    }
    with_context_menu(
        row_el,
        NodeKey::named(&format!("qs-bt-ctx-{id}")),
        triton_kit::metric::menu::WIDTH,
        menu_entries,
        ctx.state,
        theme,
    )
}
