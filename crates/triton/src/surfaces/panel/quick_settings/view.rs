use super::*;
pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let body = match view.page {
        Page::Main => match view.edit_draft {
            Some(draft) => edit_page(draft, view.dragging, state, ctx),
            None => main_page(state, ctx),
        },
        Page::Wifi => pages::wifi(view, state, ctx),
        Page::Bluetooth => pages::bluetooth(view, state, ctx),
        Page::Tailscale => pages::tailscale(view, state, ctx),
        Page::Sound => pages::sound(state, ctx),
        Page::Power => pages::power(state, ctx),
        Page::Caffeinate => pages::caffeinate(state, ctx),
        Page::Vpn => pages::vpn(state, ctx),
    };
    let element = col()
        .id(NodeKey::named("qs-panel"))
        .w(m::WIDTH)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .child(body);

    Card {
        element,
        hints: Vec::new(),
        placement: Placement::Hang,
        backdrop: ShellMessage::DismissPanel,
        on_key: Box::new(|press: &KeyPress| match press.key {
            triton_engine::Key::BackSpace if !press.ctrl => Some(ShellMessage::PanelBack),
            _ => None,
        }),
    }
}

pub(super) fn message(message: QsMessage) -> impl Fn() -> ShellMessage + 'static {
    move || ShellMessage::QuickSettings(message.clone())
}

fn main_page(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let system = &state.system;
    let mut page = col().gap(m::GAP).child(header(state, ctx));
    if let Some(grid) = tiles(state, ctx) {
        page = page.child(grid);
    }
    let mut sliders = col().gap(m::TILE_GAP);
    if let Some(percent) = system.brightness {
        let angle = if ctx.anim.reduce_motion() {
            0.0
        } else {
            let target = (f32::from(percent) / 100.0) * std::f32::consts::FRAC_PI_2;
            ctx.anim.spring(
                NodeKey::named("qs-brightness-sun"),
                target,
                triton_design::motion::Spring::SPATIAL_FAST,
            )
        };
        let lead = level_icon(Icon::BrightnessHigh, theme)
            .transform(triton_engine::SubtreeTransform::rotation(angle));
        sliders = sliders.child(level_row(
            "qs-brightness",
            lead,
            LevelSpec::range(percent, 1, 100),
            QsMessage::SetBrightness,
            theme,
            ctx,
        ));
    }
    for monitor in &system.monitors {
        let bus = monitor.bus;
        let lead = level_icon(Icon::Monitor, theme);
        sliders = sliders.child(labeled_level_row(
            &format!("qs-monitor-{bus}"),
            &monitor.name,
            lead,
            LevelSpec::percent(monitor.percent, 100),
            move |percent| QsMessage::SetMonitorBrightness(bus, percent),
            theme,
            ctx,
        ));
    }
    if let Some(light) = system.power.keyboard_light {
        let lead = level_icon(Icon::Keyboard, theme);
        let percent = u32::from(light.level) * 100 / u32::from(light.max);
        let steps = (light.max > 0 && light.max <= 10).then(|| u32::from(light.max));
        sliders = sliders.child(level_row(
            "qs-keyboard-light",
            lead,
            LevelSpec {
                percent: u8::try_from(percent).unwrap_or(100),
                min: 0,
                max: 100,
                steps,
            },
            QsMessage::SetKeyboardLight,
            theme,
            ctx,
        ));
    }
    if system.audio.available {
        let muted = system.audio.muted;
        let lead = mute_button(muted, theme, ctx);
        sliders = sliders.child(level_row(
            "qs-volume",
            lead,
            LevelSpec::percent(
                if muted { 0 } else { system.audio.volume },
                state.max_volume(),
            ),
            QsMessage::SetVolume,
            theme,
            ctx,
        ));
    }
    let any_level = system.brightness.is_some()
        || !system.monitors.is_empty()
        || system.power.keyboard_light.is_some()
        || system.audio.available;
    if any_level {
        page = page.child(sliders);
    }
    page
}

/// Title and, on a machine with a battery, its charge and time left.
fn header(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let mut button = |key: &'static str, glyph, msg| {
        icon_button(
            theme,
            ctx.widgets(),
            IconButton::new(key, glyph)
                .tone(ButtonTone::Veil)
                .size(ButtonSize::M)
                .on_click(message(msg)),
        )
    };
    let edit = button("qs-edit", Icon::Edit, QsMessage::StartEdit);
    let settings = button("qs-settings", Icon::Settings, QsMessage::Settings);
    let power = button("qs-power", Icon::PowerSettingsNew, QsMessage::Power);
    row()
        .h(SIZE.control_m)
        .gap(m::TILE_GAP)
        .items_center()
        .child(row().flex_1().child(text(
            "Quick settings",
            TypeStyle::TITLE_L,
            theme.scheme.on_surface,
        )))
        .child(edit)
        .child(settings)
        .child(power)
}

/// Whether `id` has matching hardware or service on this machine.
fn tile_available(id: TileId, system: &SystemState) -> bool {
    match id {
        TileId::Wifi => system.network.wifi_present,
        TileId::Bluetooth => system.bluetooth.present,
        TileId::Tailscale => system.tailscale.is_some(),
        TileId::Sound => system.audio.available,
        TileId::Vpn => !system.network.vpns.is_empty(),
        TileId::NightLight => system.night_light.is_some(),
        TileId::DarkMode | TileId::Caffeinate | TileId::Reading(_) => true,
        TileId::Power => system.power.active_profile.is_some(),
        TileId::AutoRotate => system.orientation.is_some(),
        TileId::Airplane => system.airplane.is_some(),
    }
}

/// Arrange `cells` into a two-column grid with `m::TILE_GAP`.
fn two_column_grid(mut cells: Vec<Element<ShellMessage>>) -> Element<ShellMessage> {
    let mut grid = col().gap(m::TILE_GAP);
    while !cells.is_empty() {
        let rest = cells.split_off(cells.len().min(2));
        grid = grid.child(row().gap(m::TILE_GAP).children(cells));
        cells = rest;
    }
    grid
}

fn edit_page(
    draft: Tiles,
    dragging: Option<TileDrag>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let width = (m::WIDTH - 2.0 * m::PAD - m::TILE_GAP) / 2.0;

    let reset = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new("qs-edit-reset", Icon::RestartAlt)
            .tone(ButtonTone::Veil)
            .size(ButtonSize::M)
            .disabled(draft == Tiles::default())
            .on_click(message(QsMessage::ResetTiles)),
    );
    let cancel = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new("qs-edit-cancel", Icon::Close)
            .tone(ButtonTone::Veil)
            .size(ButtonSize::M)
            .on_click(message(QsMessage::CancelEdit)),
    );
    let done = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new("qs-edit-done", Icon::Check)
            .tone(ButtonTone::Filled)
            .size(ButtonSize::M)
            .on_click(message(QsMessage::FinishEdit)),
    );
    let head = row()
        .h(SIZE.control_m)
        .gap(m::TILE_GAP)
        .items_center()
        .child(
            row()
                .flex_1()
                .child(text("Edit tiles", TypeStyle::TITLE_L, scheme.on_surface)),
        )
        .child(reset)
        .child(cancel)
        .child(done);

    let hint = text(
        "Drag tiles or use arrows to reorder",
        TypeStyle::BODY_S,
        scheme.on_surface_variant,
    );

    let active_ids = draft.shown();
    let active_len = active_ids.len();
    let active_grid = if active_ids.is_empty() {
        triton_kit::status_page(
            theme,
            triton_kit::StatusPage::new("No tiles")
                .icon(Icon::GridView)
                .description("Tap a tile below to add it")
                .compact(true),
        )
    } else {
        let cells: Vec<Element<ShellMessage>> = active_ids
            .into_iter()
            .enumerate()
            .map(|(at, id)| edit_tile_cell(id, at, active_len, width, dragging, state, ctx))
            .collect();
        col()
            .id(NodeKey::named("qs-edit-grid"))
            .max_h(m::EDIT_GRID_MAX)
            .scroll_y()
            .child(two_column_grid(cells))
    };

    let mut page = col().gap(m::GAP).child(head).child(hint).child(active_grid);

    let hidden: Vec<TileId> = TileId::ALL
        .into_iter()
        .filter(|id| !draft.is_shown(*id))
        .collect();
    if !hidden.is_empty() {
        let add_cells: Vec<Element<ShellMessage>> = hidden
            .into_iter()
            .map(|id| {
                row().w(width).child(
                    button(
                        theme,
                        ctx.widgets(),
                        Button::new(format!("qs-edit-add-{}", id.name()), id.title())
                            .tone(ButtonTone::Veil)
                            .size(ButtonSize::S)
                            .lead_icon(id.icon())
                            .on_click(message(QsMessage::SetTile(id, true))),
                    )
                    .w_full(),
                )
            })
            .collect();
        page = page.child(
            col()
                .gap(m::TILE_GAP)
                .child(text(
                    "Add tiles",
                    TypeStyle::LABEL_M,
                    scheme.on_surface_variant,
                ))
                .child(
                    col()
                        .id(NodeKey::named("qs-edit-library"))
                        .max_h(m::EDIT_LIBRARY_MAX)
                        .scroll_y()
                        .child(two_column_grid(add_cells)),
                ),
        );
    }

    page
}

fn edit_tile_cell(
    id: TileId,
    at: usize,
    active_len: usize,
    width: f32,
    dragging: Option<TileDrag>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let available = tile_available(id, &state.system);
    let is_dragging = dragging.is_some_and(|d| d.tile == id);
    let (bg, fg, border) = if is_dragging {
        (
            scheme.primary_container,
            scheme.on_primary_container,
            scheme.primary,
        )
    } else if available {
        (theme.veil(), scheme.on_surface, scheme.outline_variant)
    } else {
        (
            theme.veil(),
            scheme.on_surface_variant,
            scheme.outline_variant,
        )
    };
    let origin = dragging
        .filter(|d| d.tile == id)
        .map_or(at, |d| d.origin_index);
    let col_step = (width + m::TILE_GAP).max(1.0);
    let row_step = (m::EDIT_TILE_H + m::TILE_GAP).max(1.0);
    let name = id.name();

    let prev = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new(format!("qs-edit-prev-{name}"), Icon::ChevronLeft)
            .tone(ButtonTone::Veil)
            .size(ButtonSize::S)
            .disabled(at == 0)
            .on_click(message(QsMessage::RaiseTile(id))),
    );
    let next = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new(format!("qs-edit-next-{name}"), Icon::ChevronRight)
            .tone(ButtonTone::Veil)
            .size(ButtonSize::S)
            .disabled(at + 1 >= active_len)
            .on_click(message(QsMessage::LowerTile(id))),
    );
    let remove = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new(format!("qs-edit-remove-{name}"), Icon::Remove)
            .tone(ButtonTone::Veil)
            .size(ButtonSize::S)
            .on_click(message(QsMessage::SetTile(id, false))),
    );

    let title_row = row()
        .w_full()
        .gap(m::TILE_GAP)
        .items_center()
        .child(icon(id.icon(), IconStyle::Outlined, SIZE.icon_s, fg))
        .child(
            col()
                .flex_1()
                .min_w(0.0)
                .child(text(id.title(), TypeStyle::LABEL_M, fg).truncate())
                .child_opt((!available).then(|| {
                    text("Unavailable", TypeStyle::BODY_S, scheme.on_surface_variant).truncate()
                })),
        );

    let actions = row()
        .w_full()
        .gap(m::TILE_GAP)
        .items_center()
        .child(prev)
        .child(next)
        .child(box_().flex_1())
        .child(remove);

    col()
        .id(NodeKey::named(&format!("qs-edit-tile-{name}")))
        .w(width)
        .min_h(m::EDIT_TILE_H)
        .p(Edges::all(m::EDIT_TILE_PAD))
        .gap(m::TILE_GAP)
        .justify_between()
        .rounded(RADII.md)
        .smoothing(CORNER_SMOOTHING)
        .bg(bg)
        .border(1.0, border)
        .state_layers(bg, fg)
        .on_drag_gesture(move |ev| match ev.phase {
            DragPhase::Start => Some(qs(QsMessage::TileDragStart(id, at))),
            DragPhase::Move => {
                let target = triton_engine::ui::reorder::grid_target(
                    origin,
                    active_len,
                    2,
                    ev.delta(),
                    (col_step, row_step),
                );
                Some(qs(QsMessage::TileDragMove(target)))
            }
            DragPhase::End => Some(qs(QsMessage::TileDragEnd)),
            DragPhase::Cancel => Some(qs(QsMessage::TileDragCancel)),
        })
        .child(title_row)
        .child(actions)
}

struct Tile {
    key: &'static str,
    glyph: Icon,
    mark: Option<pages::TailscaleMark>,
    title: &'static str,
    subtitle: String,
    on: bool,
    /// What a tap on the tile sends.
    toggle: ShellMessage,
    page: Option<Page>,
}

/// When Caffeinate ends, as the clock reads: `Until 14:30`.
fn awake_until(state: &ShellState) -> Option<String> {
    let crate::prefs::Timed::Until(end) = state.prefs.keep_awake else {
        return None;
    };
    crate::surfaces::panel::until_label(end, state.prefs.twelve_hour)
}

/// Caffeinate's state in a sentence, while it is on.
pub(crate) fn awake_status(state: &ShellState) -> Option<String> {
    match state.prefs.keep_awake {
        crate::prefs::Timed::Off => None,
        crate::prefs::Timed::On => Some("On until turned off".to_owned()),
        crate::prefs::Timed::Until(_) => awake_until(state).map(|until| format!("On · {until}")),
    }
}

fn on_off(on: bool) -> String {
    if on { "On" } else { "Off" }.to_owned()
}

fn tile_list(state: &ShellState) -> Vec<Tile> {
    state
        .prefs
        .qs_tiles
        .shown()
        .into_iter()
        .filter_map(|id| tile(id, state))
        .collect()
}

/// `id`'s tile, or nothing when the machine has none to show.
fn tile(id: TileId, state: &ShellState) -> Option<Tile> {
    let system = &state.system;
    let net = &system.network;
    Some(match id {
        TileId::Wifi => {
            if !net.wifi_present {
                return None;
            }
            let on = net.wifi_enabled;
            Tile {
                key: "qs-wifi",
                glyph: if on { Icon::Wifi } else { Icon::WifiOff },
                mark: None,
                title: "Wi-Fi",
                subtitle: net
                    .active_wifi()
                    .filter(|_| on)
                    .map_or_else(|| on_off(on), |ap| ap.ssid.clone()),
                on,
                toggle: qs(QsMessage::ToggleWifi),
                page: Some(Page::Wifi),
            }
        }
        TileId::Bluetooth => {
            let bt = &system.bluetooth;
            if !bt.present {
                return None;
            }
            let on = bt.powered;
            Tile {
                key: "qs-bluetooth",
                glyph: if on {
                    Icon::Bluetooth
                } else {
                    Icon::BluetoothDisabled
                },
                mark: None,
                title: "Bluetooth",
                subtitle: bt
                    .connected()
                    .next()
                    .filter(|_| on)
                    .map_or_else(|| on_off(on), |d| d.name.clone()),
                on,
                toggle: qs(QsMessage::ToggleBluetooth),
                page: Some(Page::Bluetooth),
            }
        }
        TileId::Tailscale => {
            let ts = system.tailscale.as_ref()?;
            let on = ts.is_active();
            let subtitle = match ts.state {
                triton_services::TailscaleState::Running => {
                    if let Some(exit) = ts.active_exit_node() {
                        format!("Exit: {}", exit.hostname)
                    } else {
                        let online = ts.online_count();
                        if online > 0 {
                            format!("On · {online} online")
                        } else {
                            "Connected".to_owned()
                        }
                    }
                }
                triton_services::TailscaleState::Starting => "Connecting…".to_owned(),
                triton_services::TailscaleState::NeedsLogin
                | triton_services::TailscaleState::NeedsMachineAuth => "Log in".to_owned(),
                triton_services::TailscaleState::Stopped
                | triton_services::TailscaleState::NoState => "Off".to_owned(),
            };
            Tile {
                key: "qs-tailscale",
                glyph: Icon::VpnKey,
                mark: Some(pages::tailscale_mark_state(ts)),
                title: "Tailscale",
                subtitle,
                on,
                toggle: qs(QsMessage::ToggleTailscale),
                page: Some(Page::Tailscale),
            }
        }
        TileId::Sound => {
            let audio = &system.audio;
            if !audio.available {
                return None;
            }
            let on = !audio.muted;
            Tile {
                key: "qs-sound",
                glyph: if on { Icon::VolumeUp } else { Icon::VolumeOff },
                mark: None,
                title: "Sound",
                subtitle: if on {
                    audio
                        .default_output()
                        .map_or_else(|| on_off(true), |d| d.label.clone())
                } else {
                    "Muted".to_owned()
                },
                on,
                toggle: qs(QsMessage::ToggleMute),
                page: Some(Page::Sound),
            }
        }
        TileId::Vpn => {
            let vpns = &net.vpns;
            if vpns.is_empty() {
                return None;
            }
            let active = vpns.iter().find(|vpn| vpn.state != LinkState::Idle);
            Tile {
                key: "qs-vpn",
                glyph: Icon::VpnKey,
                mark: None,
                title: "VPN",
                subtitle: match active {
                    Some(vpn) if vpn.state == LinkState::Connecting => "Connecting…".to_owned(),
                    Some(vpn) => vpn.name.clone(),
                    None => on_off(false),
                },
                on: active.is_some(),
                toggle: qs(QsMessage::ToggleVpn),
                page: (vpns.len() > 1).then_some(Page::Vpn),
            }
        }
        TileId::NightLight => {
            let on = system.night_light?;
            Tile {
                key: "qs-night",
                glyph: Icon::Nightlight,
                mark: None,
                title: "Night light",
                subtitle: on_off(on),
                on,
                toggle: qs(QsMessage::ToggleNightLight),
                page: None,
            }
        }
        TileId::DarkMode => {
            let dark = state.theme.variant == Variant::Dark;
            Tile {
                key: "qs-dark",
                glyph: Icon::DarkMode,
                mark: None,
                title: "Dark mode",
                subtitle: on_off(dark),
                on: dark,
                toggle: qs(QsMessage::ToggleDarkMode),
                page: None,
            }
        }
        TileId::Power => {
            let profile = system.power.active_profile?;
            Tile {
                key: "qs-power-mode",
                glyph: profile_icon(profile),
                mark: None,
                title: "Power",
                subtitle: profile.label().to_owned(),
                on: profile != PowerProfile::Balanced,
                toggle: qs(QsMessage::TogglePowerMode),
                page: Some(Page::Power),
            }
        }
        TileId::Caffeinate => Tile {
            key: "qs-caffeinate",
            glyph: Icon::Coffee,
            mark: None,
            title: "Caffeinate",
            subtitle: awake_until(state).unwrap_or_else(|| on_off(state.prefs.keep_awake.on())),
            on: state.prefs.keep_awake.on(),
            toggle: qs(QsMessage::ToggleKeepAwake),
            page: Some(Page::Caffeinate),
        },
        TileId::AutoRotate => {
            system.orientation?;
            let on = !state.prefs.rotation_lock;
            Tile {
                key: "qs-rotate",
                glyph: Icon::ScreenRotation,
                mark: None,
                title: "Auto rotate",
                subtitle: on_off(on),
                on,
                toggle: qs(QsMessage::ToggleAutoRotate),
                page: None,
            }
        }
        TileId::Airplane => {
            let on = system.airplane?;
            Tile {
                key: "qs-airplane",
                glyph: Icon::AirplanemodeActive,
                mark: None,
                title: "Airplane mode",
                subtitle: on_off(on),
                on,
                toggle: qs(QsMessage::ToggleAirplane),
                page: None,
            }
        }
        TileId::Reading(device) => reading_tile(device, state)?,
    })
}

/// One of the machine's readings: its figures, lit while one is high, and
/// its graph a tap away in the same popout.
fn reading_tile(device: Device, state: &ShellState) -> Option<Tile> {
    let shown = BarStats {
        cpu: device == Device::Cpu,
        cpu_temp: device == Device::Cpu,
        memory: device == Device::Memory,
        gpu: device == Device::Gpu,
        network: device == Device::Network,
        disk: device == Device::Disk,
    };
    let (_, figures) = crate::monitor::bar_readings(shown, state.system.stats.as_deref())
        .into_iter()
        .next()?;
    // Figures not read yet say nothing, unless none is read.
    let subtitle = figures
        .iter()
        .filter(|f| f.text != "—")
        .map(|f| match f.arrow {
            Some(crate::monitor::Arrow::Down) => format!("↓ {}", f.text),
            Some(crate::monitor::Arrow::Up) => format!("↑ {}", f.text),
            None => f.text.clone(),
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let subtitle = if subtitle.is_empty() {
        "—".to_owned()
    } else {
        subtitle
    };
    Some(Tile {
        key: match device {
            Device::Cpu => "qs-reading-cpu",
            Device::Memory => "qs-reading-memory",
            Device::Gpu => "qs-reading-gpu",
            Device::Network => "qs-reading-network",
            Device::Disk => "qs-reading-disk",
        },
        glyph: device.icon(),
        mark: None,
        title: device.name(),
        subtitle,
        on: figures
            .iter()
            .any(|f| f.level != crate::monitor::Level::Calm),
        toggle: ShellMessage::StatsClicked(device),
        page: None,
    })
}

fn qs(message: QsMessage) -> ShellMessage {
    ShellMessage::QuickSettings(message)
}

pub(crate) fn profile_icon(profile: PowerProfile) -> Icon {
    match profile {
        PowerProfile::PowerSaver => Icon::BatterySaver,
        PowerProfile::Balanced => Icon::Balance,
        PowerProfile::Performance => Icon::Bolt,
    }
}

/// The two-column toggle grid, or nothing without any toggle.
fn tiles(state: &ShellState, ctx: &mut ViewContext<'_>) -> Option<Element<ShellMessage>> {
    let width = (m::WIDTH - 2.0 * m::PAD - m::TILE_GAP) / 2.0;
    let cells: Vec<Element<ShellMessage>> = tile_list(state)
        .into_iter()
        .map(|tile| {
            let tile_key = tile.key;
            let toggle_msg = tile.toggle.clone();
            let toggle_for_menu = tile.toggle;
            let sub_page = tile.page;
            let on = tile.on;
            let spec = ToggleTile {
                key: NodeKey::named(tile_key),
                icon: tile.glyph,
                lead: tile.mark.map(|mark| {
                    Box::new(move |fg| pages::tailscale_mark(mark, SIZE.icon_l, fg))
                        as Box<dyn FnOnce(triton_engine::Rgba) -> Element<ShellMessage>>
                }),
                title: tile.title.to_owned(),
                subtitle: Some(tile.subtitle),
                on,
                on_click: Some(ClickHandler::new(move || toggle_msg.clone())),
                on_sub_page: sub_page.map(|page| ClickHandler::new(message(QsMessage::Show(page)))),
            };
            let mut menu_entries = vec![MenuEntry::Item(MenuItem {
                key: NodeKey::named(&format!("{tile_key}-ctx-toggle")),
                icon: Some(tile.glyph),
                label: if on { "Turn off" } else { "Turn on" }.to_owned(),
                on_click: Some(ClickHandler::new(move || toggle_for_menu.clone())),
                ..MenuItem::default()
            })];
            if let Some(page) = sub_page {
                menu_entries.push(MenuEntry::Item(MenuItem {
                    key: NodeKey::named(&format!("{tile_key}-ctx-details")),
                    icon: Some(Icon::ChevronRight),
                    label: "Details".to_owned(),
                    on_click: Some(ClickHandler::new(message(QsMessage::Show(page)))),
                    ..MenuItem::default()
                }));
            }
            menu_entries.push(MenuEntry::Separator);
            menu_entries.push(MenuEntry::Item(MenuItem {
                key: NodeKey::named(&format!("{tile_key}-ctx-settings")),
                icon: Some(Icon::Settings),
                label: "Settings".to_owned(),
                on_click: Some(ClickHandler::new(message(QsMessage::Settings))),
                ..MenuItem::default()
            }));
            let tile_el = with_context_menu(
                toggle_tile(&state.theme, ctx.anim, spec),
                NodeKey::named(&format!("{tile_key}-ctx")),
                triton_kit::metric::menu::WIDTH,
                menu_entries,
                ctx.state,
                &state.theme,
            );
            // A long network or device name must not widen its column.
            row().w(width).child(tile_el)
        })
        .collect();
    if cells.is_empty() {
        return None;
    }
    Some(two_column_grid(cells))
}

/// The square a slider's leading glyph sits in.
fn level_icon(glyph: Icon, theme: &Theme) -> Element<ShellMessage> {
    box_()
        .size(SIZE.control_m, SIZE.control_m)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .child(icon(
            glyph,
            IconStyle::Outlined,
            SIZE.icon_l,
            theme.scheme.on_surface_variant,
        ))
}

/// The volume row's glyph doubles as the mute button.
fn mute_button(muted: bool, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    icon_button(
        theme,
        ctx.widgets(),
        IconButton {
            key: NodeKey::named("qs-mute"),
            icon: if muted {
                Icon::VolumeOff
            } else {
                Icon::VolumeUp
            },
            toggled: false,
            tone: ButtonTone::Text,
            size: ButtonSize::M,
            disabled: false,
            on_click: Some(ClickHandler::new(message(QsMessage::ToggleMute))),
        },
    )
}

#[derive(Clone, Copy)]
struct LevelSpec {
    percent: u8,
    min: u8,
    max: u8,
    steps: Option<u32>,
}

impl LevelSpec {
    const fn percent(percent: u8, max: u8) -> Self {
        Self {
            percent,
            min: 0,
            max,
            steps: None,
        }
    }

    const fn range(percent: u8, min: u8, max: u8) -> Self {
        Self {
            percent,
            min,
            max,
            steps: None,
        }
    }
}

/// A leading control plus an on-glass slider filling the rest of the panel.
fn level_row(
    key: &str,
    lead: Element<ShellMessage>,
    level: LevelSpec,
    msg: impl Fn(u8) -> QsMessage + 'static,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let width = m::WIDTH - 2.0 * m::PAD - SIZE.control_m - m::TILE_GAP;
    let min = f32::from(level.min);
    let span = f32::from(level.max.saturating_sub(level.min).max(1));
    let ratio = (f32::from(level.percent.clamp(level.min, level.max)) - min) / span;
    let mut spec =
        triton_kit::Slider::new(NodeKey::named(key), ratio, width).surface(SliderSurface::OnGlass);
    if let Some(steps) = level.steps {
        spec = spec.stepped(steps);
    }
    row()
        .gap(m::TILE_GAP)
        .items_center()
        .child(lead)
        .child(slider(spec, theme, ctx.widgets(), move |v| {
            let percent = (min + v.clamp(0.0, 1.0) * span).round() as u8;
            ShellMessage::QuickSettings(msg(percent))
        }))
}

/// An external monitor slider with its model name and tabular percentage readout.
fn labeled_level_row(
    key: &str,
    label: &str,
    lead: Element<ShellMessage>,
    level: LevelSpec,
    msg: impl Fn(u8) -> QsMessage + 'static,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let quiet = theme.scheme.on_surface_variant;
    let caption = row()
        .w_full()
        .p(Edges::new(0.0, 0.0, 0.0, SIZE.control_m + m::TILE_GAP))
        .justify_between()
        .items_center()
        .child(text(label.to_owned(), TypeStyle::BODY_S, quiet).truncate())
        .child(text(
            format!("{}%", level.percent),
            triton_engine::FontSpec::from(TypeStyle::BODY_S).tabular(),
            quiet,
        ));
    col()
        .child(caption)
        .child(level_row(key, lead, level, msg, theme, ctx))
}
