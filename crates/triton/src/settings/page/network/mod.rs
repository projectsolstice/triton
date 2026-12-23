//! The Wi-Fi and Network pages: separated GNOME-style, with clean drill-in
//! sub-pages for hidden/enterprise Wi-Fi, connection details (IPv4/IPv6/DNS),
//! proxy, VPN import, and Tailscale.

pub(crate) mod draft;

use self::draft::{Details, ProxyDraft};
use crate::keys::KeyPress;
use crate::metric::settings as m;
use crate::settings::blocks::{
    Elements, Setting, chevron, choice, group, host, placeholder, send, switch_row,
};
use crate::settings::{NetField, NetworkMsg, Security, SettingsMsg, State, Subpage};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::surfaces::panel::quick_settings::wifi_content;
use triton_design::icon::Icon;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, InputEvent, NodeKey, ViewContext, col, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, PasswordField, SwitchRow, TextInput, TextInputState, button,
    password_field, text_input,
};
use triton_services::{Family, IpMethod, IpProblem, Link, LinkState, Metered, ProxyMode};

type Message = Element<ShellMessage>;

fn msg(msg: NetworkMsg) -> SettingsMsg {
    SettingsMsg::Network(msg)
}

fn typed(field: NetField, event: &InputEvent) -> Option<ShellMessage> {
    let press = KeyPress::from_event(event)?;
    Some(ShellMessage::Settings(msg(NetworkMsg::Typed(field, press))))
}

fn line(
    key: &str,
    which: NetField,
    value: &TextInputState,
    hint: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    text_input(
        &state.theme,
        ctx.interaction,
        value,
        TextInput {
            key: NodeKey::named(key),
            placeholder: hint.to_owned(),
            lead_icon: None,
            radius: triton_design::shape::RADII.full,
            error: None,
            on_event: Some(Box::new(move |event: &InputEvent| typed(which, event))),
        },
    )
}

fn action(
    key: &str,
    label: &str,
    tone: ButtonTone,
    on: NetworkMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    button(
        &state.theme,
        ctx.widgets(),
        Button::new(key, label)
            .tone(tone)
            .size(ButtonSize::S)
            .on_click(send(msg(on))),
    )
}

fn error(problem: &str, state: &ShellState) -> Message {
    text(
        problem.to_owned(),
        TypeStyle::BODY_S,
        state.theme.scheme.error,
    )
}

// ── Wi-Fi page ───────────────────────────────────────────────────────────────

pub(super) fn wifi_body(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let net = &state.system.network;
    if !net.wifi_present {
        return placeholder(Icon::WifiOff, "No Wi-Fi hardware", state);
    }
    let (controls, networks) = wifi_content(&settings.controls, state, host(width), ctx);
    let head = Setting::new("Wi-Fi")
        .glyph(Icon::Wifi)
        .control(row().gap(m::ROW_GAP).items_center().children(controls))
        .build(state);
    let mut page = vec![group("", [head], state), networks];
    if net.wifi_enabled {
        let join = Setting::new("Join other network")
            .subtitle("Hidden or enterprise")
            .control(chevron(state))
            .on_click(
                NodeKey::named("settings-wifi-other"),
                SettingsMsg::OpenSubpage(Subpage::WifiJoinOther),
            )
            .build(state);
        page.push(group("", [join], state));
    }
    page
}

pub(super) fn wifi_join_other_body(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let Some(form) = settings.network.form.as_ref() else {
        return Vec::new();
    };
    let kinds = [
        (Security::Open, "Open"),
        (Security::Password, "Password"),
        (Security::Peap, "PEAP"),
        (Security::Ttls, "TTLS"),
    ]
    .map(|(kind, label)| {
        let pick = msg(NetworkMsg::Security(kind));
        (label.to_owned(), form.security == kind, pick)
    });
    let mut rows = vec![
        Setting::new("Network name")
            .below(line(
                "settings-wifi-name",
                NetField::Name,
                &form.name,
                "SSID",
                state,
                ctx,
            ))
            .build(state),
        Setting::new("Security")
            .below(choice("settings-wifi-security", kinds, state))
            .build(state),
    ];
    if form.enterprise() {
        rows.push(
            Setting::new("User name")
                .below(line(
                    "settings-wifi-identity",
                    NetField::Identity,
                    &form.identity,
                    "Identity",
                    state,
                    ctx,
                ))
                .build(state),
        );
    }
    if form.security != Security::Open {
        rows.push(
            Setting::new("Password")
                .below(password_field(
                    &state.theme,
                    ctx.widgets(),
                    &form.password,
                    PasswordField {
                        key: NodeKey::named("settings-wifi-password"),
                        placeholder: "Password".to_owned(),
                        revealed: form.revealed,
                        error: None,
                        caps_lock_override: None,
                        on_toggle_reveal: Some(ClickHandler::new(send(msg(NetworkMsg::Reveal)))),
                        on_submit: Some(ClickHandler::new(send(msg(NetworkMsg::Join)))),
                        on_event: Some(Box::new(|event| typed(NetField::Password, event))),
                        ..PasswordField::default()
                    },
                ))
                .build(state),
        );
    }
    let mut page = vec![group("", rows, state)];
    let failed = form.sent.is_some() && state.system.network.failed_ssid == form.sent;
    if failed {
        page.push(error(
            "Connection failed. Check the name and password.",
            state,
        ));
    }
    if form.request().is_some() {
        page.push(row().justify_end().child(action(
            "settings-wifi-join",
            "Connect",
            ButtonTone::Filled,
            NetworkMsg::Join,
            state,
            ctx,
        )));
    }
    page
}

// ── Network page (Wired, Connections, VPN, Proxy, Tailscale) ─────────────────

pub(super) fn body(_settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let net = &state.system.network;
    let mut page = Elements::new();

    if net.wired_present {
        let on = net.wired_connected;
        let flip = send(msg(NetworkMsg::Wired(!on)));
        let wired = triton_kit::switch_row(
            &state.theme,
            ctx,
            SwitchRow::new("settings-wired", "Wired", on, flip)
                .icon(Icon::Lan)
                .subtitle(if on { "Connected" } else { "Unplugged" }),
        );
        page.push(group("", [wired], state));
    }

    if !net.links.is_empty() {
        let links: Elements = net.links.iter().map(|l| link_row(l, state)).collect();
        page.push(group("Connections", links, state));
    }

    let mut vpns = Elements::new();
    for vpn in &net.vpns {
        let on = vpn.state != LinkState::Idle;
        let flip = send(msg(NetworkMsg::Vpn(vpn.id.clone(), !on)));
        let Some(key) = VPN_SWITCHES.get(vpns.len()) else {
            break;
        };
        let mut spec = SwitchRow::new(*key, &vpn.name, on, flip).icon(Icon::VpnKey);
        if vpn.state == LinkState::Connecting {
            spec = spec.subtitle("Connecting…");
        }
        vpns.push(triton_kit::switch_row(&state.theme, ctx, spec));
    }
    vpns.push(
        Setting::new("Import from file")
            .subtitle("OpenVPN or WireGuard")
            .control(chevron(state))
            .on_click(
                NodeKey::named("settings-vpn-import"),
                SettingsMsg::OpenSubpage(Subpage::NetworkImportVpn),
            )
            .build(state),
    );
    let proxy_sub = match net.proxy.mode {
        ProxyMode::None => "Off",
        ProxyMode::Manual => "Manual",
        ProxyMode::Auto => "Automatic",
    };
    vpns.push(
        Setting::new("Proxy")
            .subtitle(proxy_sub)
            .control(chevron(state))
            .on_click(
                NodeKey::named("settings-proxy-edit"),
                SettingsMsg::OpenSubpage(Subpage::NetworkProxy),
            )
            .build(state),
    );
    page.push(group("VPN and proxy", vpns, state));

    if let Some(ts) = state.system.tailscale.as_ref() {
        page.push(tailscale_summary(ts, state, ctx));
    }
    page
}

fn link_row(link: &Link, state: &ShellState) -> Message {
    let about = if link.addresses.is_empty() {
        "No address".to_owned()
    } else {
        link.addresses.join(" · ")
    };
    Setting::new(&link.name)
        .glyph(if link.wired { Icon::Lan } else { Icon::Wifi })
        .subtitle(about)
        .control(chevron(state))
        .on_click(
            NodeKey::named(&format!("settings-link-{}", link.id)),
            SettingsMsg::OpenSubpage(Subpage::NetworkDetails(link.id.clone())),
        )
        .build(state)
}

// ── Connection Details sub-page ──────────────────────────────────────────────

pub(super) fn details_body(
    id: &str,
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let Some(details) = settings.network.details.as_ref().filter(|d| d.id == id) else {
        return placeholder(Icon::Lan, "Connection unavailable", state);
    };
    let metered = [
        (Metered::Auto, "Automatic"),
        (Metered::Yes, "Limited"),
        (Metered::No, "Unlimited"),
    ]
    .map(|(choice, label)| {
        let pick = msg(NetworkMsg::Metered(choice));
        (label.to_owned(), details.metered == choice, pick)
    });
    let metered_row = Setting::new("Metered connection")
        .below(choice("settings-metered", metered, state))
        .build(state);

    let mut page = vec![
        group("", [metered_row], state),
        ip_group(details, Family::V4, state, ctx),
        ip_group(details, Family::V6, state, ctx),
    ];

    match details.settings().problem() {
        Some(problem) => page.push(error(problem_text(problem), state)),
        None => {
            page.push(row().justify_end().child(action(
                "settings-link-save",
                "Save",
                ButtonTone::Filled,
                NetworkMsg::SaveDetails,
                state,
                ctx,
            )));
        }
    }
    page
}

fn ip_group(
    details: &Details,
    family: Family,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let ip = details.ip(family);
    let (name, tag, example, dns_example) = match family {
        Family::V4 => ("IPv4", "4", "192.168.1.20/24", "1.1.1.1, 9.9.9.9"),
        Family::V6 => ("IPv6", "6", "fd00::20/64", "2606:4700:4700::1111"),
    };
    let methods = [
        (IpMethod::Auto, "Automatic"),
        (IpMethod::Manual, "Manual"),
        (IpMethod::Disabled, "Off"),
    ]
    .map(|(method, label)| {
        let pick = msg(NetworkMsg::Method(family, method));
        (label.to_owned(), ip.method == method, pick)
    });
    let mut rows = vec![
        Setting::new("Method")
            .below(choice(&format!("settings-ip-method-{tag}"), methods, state))
            .build(state),
    ];
    if ip.method == IpMethod::Manual {
        rows.push(
            Setting::new("Address")
                .below(line(
                    &format!("settings-ip-address-{tag}"),
                    NetField::Address(family),
                    &ip.address,
                    example,
                    state,
                    ctx,
                ))
                .build(state),
        );
        rows.push(
            Setting::new("Gateway")
                .below(line(
                    &format!("settings-ip-gateway-{tag}"),
                    NetField::Gateway(family),
                    &ip.gateway,
                    "Gateway",
                    state,
                    ctx,
                ))
                .build(state),
        );
    }
    if ip.method != IpMethod::Disabled {
        let auto = ip.auto_dns;
        let key = match family {
            Family::V4 => "settings-dns-auto-4",
            Family::V6 => "settings-dns-auto-6",
        };
        rows.push(switch_row(
            key,
            "Automatic DNS",
            None,
            auto,
            msg(NetworkMsg::AutoDns(family, !auto)),
            state,
            ctx,
        ));
        rows.push(
            Setting::new("DNS")
                .below(line(
                    &format!("settings-ip-dns-{tag}"),
                    NetField::Dns(family),
                    &ip.dns,
                    dns_example,
                    state,
                    ctx,
                ))
                .build(state),
        );
    }
    group(name, rows, state)
}

// ── Proxy sub-page ───────────────────────────────────────────────────────────

pub(super) fn proxy_body(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let Some(draft) = settings.network.proxy.as_ref() else {
        return Vec::new();
    };
    proxy_groups(draft, state, ctx)
}

fn proxy_groups(draft: &ProxyDraft, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let modes = [
        (ProxyMode::None, "Off"),
        (ProxyMode::Manual, "Manual"),
        (ProxyMode::Auto, "Automatic"),
    ]
    .map(|(mode, label)| {
        let pick = msg(NetworkMsg::ProxyMode(mode));
        (label.to_owned(), draft.mode == mode, pick)
    });
    let mut rows = vec![
        Setting::new("Mode")
            .below(choice("settings-proxy-mode", modes, state))
            .build(state),
    ];
    let fields: &[(&str, &str, NetField, &TextInputState, &str)] = match draft.mode {
        ProxyMode::None => &[],
        ProxyMode::Auto => &[(
            "Configuration URL",
            "settings-proxy-url",
            NetField::ProxyUrl,
            &draft.url,
            "https://example.com/proxy.pac",
        )],
        ProxyMode::Manual => &[
            (
                "HTTP proxy",
                "settings-proxy-http",
                NetField::ProxyHttp,
                &draft.http,
                "host:port",
            ),
            (
                "HTTPS proxy",
                "settings-proxy-https",
                NetField::ProxyHttps,
                &draft.https,
                "host:port",
            ),
            (
                "FTP proxy",
                "settings-proxy-ftp",
                NetField::ProxyFtp,
                &draft.ftp,
                "host:port",
            ),
            (
                "SOCKS host",
                "settings-proxy-socks",
                NetField::ProxySocks,
                &draft.socks,
                "host:port",
            ),
            (
                "Ignore hosts",
                "settings-proxy-ignore",
                NetField::ProxyIgnore,
                &draft.ignore,
                "localhost, 127.0.0.0/8",
            ),
        ],
    };
    for (title, key, field, value, hint) in fields {
        rows.push(
            Setting::new(*title)
                .below(line(key, *field, value, hint, state, ctx))
                .build(state),
        );
    }
    vec![
        group("", rows, state),
        row().justify_end().child(action(
            "settings-proxy-save",
            "Save",
            ButtonTone::Filled,
            NetworkMsg::SaveProxy,
            state,
            ctx,
        )),
    ]
}

// ── Import VPN sub-page ──────────────────────────────────────────────────────

pub(super) fn import_vpn_body(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let Some(open) = settings.network.import.as_ref() else {
        return Vec::new();
    };
    let mut page = Elements::new();
    if !open.found.is_empty() {
        let files: Elements = open
            .found
            .iter()
            .enumerate()
            .take(8)
            .map(|(at, path)| {
                let name = path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                Setting::new(name)
                    .subtitle(
                        path.parent()
                            .map_or_else(String::new, |p| p.display().to_string()),
                    )
                    .control(action(
                        &format!("settings-vpn-file-{at}"),
                        "Add",
                        ButtonTone::Tonal,
                        NetworkMsg::Import(Some(path.clone())),
                        state,
                        ctx,
                    ))
                    .build(state)
            })
            .collect();
        page.push(group("Detected files", files, state));
    }
    let path_row = Setting::new("File path")
        .below(line(
            "settings-vpn-path",
            NetField::ImportPath,
            &open.path,
            "/path/to/profile.ovpn or .conf",
            state,
            ctx,
        ))
        .build(state);
    page.push(group("", [path_row], state));
    if !open.path.value.trim().is_empty() {
        page.push(row().justify_end().child(action(
            "settings-vpn-path-add",
            "Add",
            ButtonTone::Filled,
            NetworkMsg::Import(None),
            state,
            ctx,
        )));
    }
    page
}

// ── Tailscale summary & sub-page ─────────────────────────────────────────────

fn tailscale_status(ts: &triton_services::Tailscale) -> String {
    use triton_services::TailscaleState;
    match ts.state {
        TailscaleState::Running => {
            let ip = ts
                .self_node
                .as_ref()
                .map(|s| s.ip.as_str())
                .filter(|s| !s.is_empty());
            match (ts.tailnet.as_str(), ip) {
                ("", Some(ip)) => ip.to_owned(),
                (net, Some(ip)) => format!("{net} · {ip}"),
                (net, None) if !net.is_empty() => net.to_owned(),
                _ => "Connected".to_owned(),
            }
        }
        TailscaleState::Starting => "Connecting…".to_owned(),
        TailscaleState::NeedsLogin => "Not signed in".to_owned(),
        TailscaleState::NeedsMachineAuth => "Machine approval required".to_owned(),
        TailscaleState::Stopped | TailscaleState::NoState => "Off".to_owned(),
    }
}

fn tailscale_summary(
    ts: &triton_services::Tailscale,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    use triton_services::TailscaleState;
    let needs_login = matches!(
        ts.state,
        TailscaleState::NeedsLogin | TailscaleState::NeedsMachineAuth
    );
    let active = ts.is_active();
    let head_control = if needs_login {
        action(
            "settings-tailscale-login",
            "Log in",
            ButtonTone::Filled,
            NetworkMsg::TailscaleLogin,
            state,
            ctx,
        )
    } else {
        triton_kit::switch(
            triton_kit::Switch {
                key: NodeKey::named("settings-tailscale-on"),
                checked: active,
                disabled: !ts.can_operate,
            },
            &state.theme,
            ctx.widgets(),
            send(msg(NetworkMsg::TailscaleToggle(!active))),
        )
    };

    let mut rows = vec![
        Setting::new("Tailscale")
            .subtitle(tailscale_status(ts))
            .control(head_control)
            .build(state),
    ];

    if !ts.can_operate {
        rows.push(
            Setting::new("Operator permission required")
                .subtitle("sudo tailscale set --operator=$USER")
                .control(action(
                    "settings-tailscale-copy-op",
                    "Copy",
                    ButtonTone::Tonal,
                    NetworkMsg::TailscaleCopyOperator,
                    state,
                    ctx,
                ))
                .build(state),
        );
    }

    if ts.is_running() {
        let exit_sub = ts.active_exit_node().map_or_else(
            || "Exit node & preferences".to_owned(),
            |p| format!("Exit node: {}", p.hostname),
        );
        rows.push(
            Setting::new("Tailscale settings")
                .subtitle(exit_sub)
                .control(chevron(state))
                .on_click(
                    NodeKey::named("settings-tailscale-more"),
                    SettingsMsg::OpenSubpage(Subpage::Tailscale),
                )
                .build(state),
        );
    }

    group("Tailscale", rows, state)
}

pub(super) fn tailscale_body(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let Some(ts) = state.system.tailscale.as_ref() else {
        return placeholder(Icon::AltRoute, "Tailscale unavailable", state);
    };
    let mut page = Elements::new();

    // Exit node group
    let exit_name = ts
        .active_exit_node()
        .map_or_else(|| "None".to_owned(), |p| p.hostname.clone());
    let exit_open = ts.can_operate && settings.network.tailscale_exit;
    let mut exit_row = Setting::new("Exit node")
        .glyph(Icon::AltRoute)
        .subtitle(exit_name);
    if ts.can_operate {
        exit_row = exit_row.control(action(
            "settings-tailscale-exit-toggle",
            if exit_open { "Done" } else { "Change" },
            ButtonTone::Tonal,
            NetworkMsg::TailscaleExitForm,
            state,
            ctx,
        ));
    }
    if exit_open {
        let mut choices = col().gap(m::ROW_GAP);
        let none_active = ts.exit_node_id.is_none();
        choices = choices.child(
            Setting::new("None")
                .control(action(
                    "settings-tailscale-exit-none",
                    if none_active { "Active" } else { "Use" },
                    if none_active {
                        ButtonTone::Filled
                    } else {
                        ButtonTone::Tonal
                    },
                    NetworkMsg::TailscaleExitNode(None),
                    state,
                    ctx,
                ))
                .build(state),
        );
        for (idx, peer) in ts.exit_node_options().enumerate() {
            let active = ts.exit_node_id.as_deref() == Some(peer.id.as_str()) || peer.exit_node;
            let mut item = Setting::new(&peer.hostname).control(action(
                &format!("settings-tailscale-exit-{idx}"),
                if active { "Active" } else { "Use" },
                if active {
                    ButtonTone::Filled
                } else {
                    ButtonTone::Tonal
                },
                NetworkMsg::TailscaleExitNode(Some(peer.id.clone())),
                state,
                ctx,
            ));
            let sub = match (peer.location.as_str(), peer.latency_ms) {
                ("", Some(ms)) => Some(format!("{ms} ms")),
                (loc, Some(ms)) => Some(format!("{loc} · {ms} ms")),
                (loc, None) if !loc.is_empty() => Some(loc.to_owned()),
                _ => None,
            };
            if let Some(sub) = sub {
                item = item.subtitle(sub);
            }
            choices = choices.child(item.build(state));
        }
        exit_row = exit_row.below(choices);
    }

    let ts_switch =
        |key: &'static str, checked: bool, on_msg: NetworkMsg, ctx: &mut ViewContext<'_>| {
            triton_kit::switch(
                triton_kit::Switch {
                    key: NodeKey::named(key),
                    checked,
                    disabled: !ts.can_operate,
                },
                &state.theme,
                ctx.widgets(),
                send(msg(on_msg)),
            )
        };

    let lan_row = Setting::new("Allow LAN access")
        .control(ts_switch(
            "settings-tailscale-lan",
            ts.allow_lan_access,
            NetworkMsg::TailscaleAllowLan(!ts.allow_lan_access),
            ctx,
        ))
        .build(state);
    page.push(group("Routing", [exit_row.build(state), lan_row], state));

    struct PrefRow {
        key: &'static str,
        title: &'static str,
        checked: bool,
        flip: fn(&mut triton_services::TailscalePrefs),
    }
    let pref_rows = [
        PrefRow {
            key: "settings-tailscale-dns",
            title: "Use Tailscale DNS",
            checked: ts.prefs.accept_dns,
            flip: |p| p.accept_dns = !p.accept_dns,
        },
        PrefRow {
            key: "settings-tailscale-routes",
            title: "Accept subnet routes",
            checked: ts.prefs.accept_routes,
            flip: |p| p.accept_routes = !p.accept_routes,
        },
        PrefRow {
            key: "settings-tailscale-shields",
            title: "Shields up",
            checked: ts.prefs.shields_up,
            flip: |p| p.shields_up = !p.shields_up,
        },
        PrefRow {
            key: "settings-tailscale-ssh",
            title: "Tailscale SSH",
            checked: ts.prefs.run_ssh,
            flip: |p| p.run_ssh = !p.run_ssh,
        },
    ];
    let prefs: Elements = pref_rows
        .into_iter()
        .map(|pref| {
            let mut next = ts.prefs;
            (pref.flip)(&mut next);
            Setting::new(pref.title)
                .control(ts_switch(
                    pref.key,
                    pref.checked,
                    NetworkMsg::TailscalePrefs(next),
                    ctx,
                ))
                .build(state)
        })
        .collect();
    page.push(group("Preferences", prefs, state));

    if ts.can_operate {
        let mut acct = Setting::new("Sign out of tailnet").control(action(
            "settings-tailscale-logout",
            "Log out",
            ButtonTone::Destructive,
            NetworkMsg::TailscaleLogout,
            state,
            ctx,
        ));
        if !ts.tailnet.is_empty() {
            acct = acct.subtitle(&ts.tailnet);
        }
        page.push(group("Account", [acct.build(state)], state));
    }

    page
}

const VPN_SWITCHES: [&str; 8] = [
    "settings-vpn-0",
    "settings-vpn-1",
    "settings-vpn-2",
    "settings-vpn-3",
    "settings-vpn-4",
    "settings-vpn-5",
    "settings-vpn-6",
    "settings-vpn-7",
];

fn problem_text(problem: IpProblem) -> &'static str {
    match problem {
        IpProblem::Address(Family::V4) => "The IPv4 address should read like 192.168.1.20/24",
        IpProblem::Address(Family::V6) => "The IPv6 address should read like fd00::20/64",
        IpProblem::Gateway(Family::V4) => "The IPv4 gateway is not an address",
        IpProblem::Gateway(Family::V6) => "The IPv6 gateway is not an address",
        IpProblem::NameServer(Family::V4) => "An IPv4 name server is not an address",
        IpProblem::NameServer(Family::V6) => "An IPv6 name server is not an address",
    }
}
