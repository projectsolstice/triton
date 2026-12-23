//! Each page of the window, one module apiece; `body` shows the one open.
//! A page with a draft of its own is a directory with `draft.rs` beside it.

pub(super) mod about;
pub(super) mod accessibility;
pub(super) mod appearance;
pub(super) mod apps;
pub(super) mod bar;
pub(super) mod bluetooth;
pub(super) mod calendar;
pub(super) mod date_time;
pub(super) mod displays;
pub(super) mod keyboard;
pub(super) mod network;
pub(super) mod notifications;
pub(super) mod pointer;
pub(super) mod power;
pub(super) mod printers;
pub(super) mod privacy;
pub(super) mod region;
pub(super) mod shortcuts;
pub(super) mod sound;
pub(super) mod system;
pub(crate) mod users;
pub(super) mod windows;

use crate::settings::blocks::{Elements, subpage_header as sub_head};
use crate::settings::{Page, SettingsMsg, State, Subpage};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_engine::{Element, ViewContext};

pub(super) fn body(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    match (settings.page, settings.subpage.as_ref()) {
        (Page::Wifi, Some(Subpage::WifiJoinOther)) => {
            network::wifi_join_other_body(settings, state, ctx)
        }
        (Page::Wifi, _) => network::wifi_body(settings, state, width, ctx),
        (Page::Network, Some(Subpage::NetworkDetails(id))) => {
            network::details_body(id, settings, state, ctx)
        }
        (Page::Network, Some(Subpage::NetworkProxy)) => network::proxy_body(settings, state, ctx),
        (Page::Network, Some(Subpage::NetworkImportVpn)) => {
            network::import_vpn_body(settings, state, ctx)
        }
        (Page::Network, Some(Subpage::Tailscale)) => network::tailscale_body(settings, state, ctx),
        (Page::Network, _) => network::body(settings, state, ctx),
        (Page::Bluetooth, _) => bluetooth::body(state, width, ctx),
        (Page::Displays, _) => displays::body(settings, state, width, ctx),
        (Page::Sound, Some(Subpage::EventSounds)) => sound::event_sounds_body(state, ctx),
        (Page::Sound, _) => sound::body(settings, state, width, ctx),
        (Page::Power, _) => power::body(state, ctx),
        (Page::Keyboard, Some(Subpage::Shortcuts)) => shortcuts::body(settings, state, width, ctx),
        (Page::Keyboard, _) => keyboard::body(settings, state, width, ctx),
        (Page::Pointer, _) => pointer::body(state, width, ctx),
        (Page::Printers, _) => printers::body(state, ctx),
        (Page::Appearance, _) => appearance::body(settings, state, width, ctx),
        (Page::Bar, Some(Subpage::BarItems)) => bar::items_body(state, ctx),
        (Page::Bar, Some(Subpage::QuickSettingsTiles)) => bar::qs_tiles_body(state, ctx),
        (Page::Bar, _) => bar::body(state, ctx),
        (Page::Calendar, _) => calendar::body(settings, state, ctx),
        (Page::Notifications, _) => notifications::body(state, ctx),
        (Page::Windows, Some(Subpage::WindowRules)) => {
            windows::rules_body(settings, state, width, ctx)
        }
        (Page::Windows, _) => windows::body(settings, state, width, ctx),
        (Page::Apps, _) => apps::body(settings, state, ctx),
        (Page::Privacy, _) => privacy::body(state, ctx),
        (Page::Accessibility, _) => accessibility::body(state, ctx),
        (Page::System, Some(Subpage::DateTime)) => date_time::body(settings, state, ctx),
        (Page::System, Some(Subpage::Region)) => region::body(settings, state, ctx),
        (Page::System, Some(Subpage::Users)) => users::body(settings, state, ctx),
        (Page::System, Some(Subpage::About)) => about::body(settings, state, ctx),
        (Page::System, _) => system::hub_body(state),
    }
}

/// Optional drill-in sub-page header replacing the top-level page heading.
pub(super) fn subpage_header(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    match (settings.page, settings.subpage.as_ref()) {
        (Page::Keyboard, Some(Subpage::Shortcuts)) => {
            shortcuts::subpage_header(settings, state, ctx).or_else(|| {
                Some(sub_head(
                    "settings-subpage-back",
                    "Keyboard Shortcuts",
                    SettingsMsg::BackSubpage,
                    None,
                    state,
                    ctx,
                ))
            })
        }
        (Page::Windows, Some(Subpage::WindowRules)) => {
            windows::subpage_header(settings, state, ctx).or_else(|| {
                Some(sub_head(
                    "settings-subpage-back",
                    "Window Rules",
                    SettingsMsg::BackSubpage,
                    None,
                    state,
                    ctx,
                ))
            })
        }
        (Page::Windows, None) => windows::subpage_header(settings, state, ctx),
        (Page::Bar, Some(Subpage::BarItems)) => Some(sub_head(
            "settings-subpage-back",
            "Bar Items",
            SettingsMsg::BackSubpage,
            None,
            state,
            ctx,
        )),
        (Page::Bar, Some(Subpage::QuickSettingsTiles)) => Some(sub_head(
            "settings-subpage-back",
            "Quick Settings Tiles",
            SettingsMsg::BackSubpage,
            None,
            state,
            ctx,
        )),
        (Page::Sound, Some(Subpage::EventSounds)) => Some(sub_head(
            "settings-subpage-back",
            "System Sounds",
            SettingsMsg::BackSubpage,
            None,
            state,
            ctx,
        )),
        (Page::Wifi, Some(Subpage::WifiJoinOther)) => Some(sub_head(
            "settings-subpage-back",
            "Join Other Network",
            SettingsMsg::BackSubpage,
            None,
            state,
            ctx,
        )),
        (Page::Network, Some(Subpage::NetworkDetails(id))) => {
            let title = state
                .system
                .network
                .links
                .iter()
                .find(|l| &l.id == id)
                .map_or("Connection Details", |l| l.name.as_str());
            Some(sub_head(
                "settings-subpage-back",
                title,
                SettingsMsg::BackSubpage,
                None,
                state,
                ctx,
            ))
        }
        (Page::Network, Some(Subpage::NetworkProxy)) => Some(sub_head(
            "settings-subpage-back",
            "Proxy",
            SettingsMsg::BackSubpage,
            None,
            state,
            ctx,
        )),
        (Page::Network, Some(Subpage::NetworkImportVpn)) => Some(sub_head(
            "settings-subpage-back",
            "Import VPN",
            SettingsMsg::BackSubpage,
            None,
            state,
            ctx,
        )),
        (Page::Network, Some(Subpage::Tailscale)) => Some(sub_head(
            "settings-subpage-back",
            "Tailscale",
            SettingsMsg::BackSubpage,
            None,
            state,
            ctx,
        )),
        (Page::System, Some(Subpage::DateTime)) => Some(sub_head(
            "settings-subpage-back",
            "Date & Time",
            SettingsMsg::BackSubpage,
            None,
            state,
            ctx,
        )),
        (Page::System, Some(Subpage::Region)) => Some(sub_head(
            "settings-subpage-back",
            "Region & Language",
            SettingsMsg::BackSubpage,
            None,
            state,
            ctx,
        )),
        (Page::System, Some(Subpage::Users)) => Some(sub_head(
            "settings-subpage-back",
            "Users",
            SettingsMsg::BackSubpage,
            None,
            state,
            ctx,
        )),
        (Page::System, Some(Subpage::About)) => Some(sub_head(
            "settings-subpage-back",
            "About",
            SettingsMsg::BackSubpage,
            None,
            state,
            ctx,
        )),
        _ => None,
    }
}

/// Optional scroll-key suffix so drill-in sub-pages keep their own scroll state.
pub(super) fn scroll_suffix(settings: &State) -> &'static str {
    match (settings.page, settings.subpage.as_ref()) {
        (Page::Keyboard, Some(Subpage::Shortcuts)) => {
            let inner = shortcuts::scroll_suffix(settings);
            if inner.is_empty() {
                "-shortcuts"
            } else {
                inner
            }
        }
        (Page::Windows, Some(Subpage::WindowRules)) => {
            let inner = windows::scroll_suffix(settings);
            if inner.is_empty() { "-rules" } else { inner }
        }
        (Page::Bar, Some(Subpage::BarItems)) => "-bar-items",
        (Page::Bar, Some(Subpage::QuickSettingsTiles)) => "-qs-tiles",
        (Page::Sound, Some(Subpage::EventSounds)) => "-event-sounds",
        (Page::Wifi, Some(Subpage::WifiJoinOther)) => "-join-other",
        (Page::Network, Some(Subpage::NetworkDetails(_))) => "-net-details",
        (Page::Network, Some(Subpage::NetworkProxy)) => "-net-proxy",
        (Page::Network, Some(Subpage::NetworkImportVpn)) => "-net-import",
        (Page::Network, Some(Subpage::Tailscale)) => "-net-tailscale",
        (Page::System, Some(Subpage::DateTime)) => "-date-time",
        (Page::System, Some(Subpage::Region)) => "-region",
        (Page::System, Some(Subpage::Users)) => "-users",
        (Page::System, Some(Subpage::About)) => "-about",
        _ => "",
    }
}

/// Optional full-window modal overlay owned by the active page (short
/// destructive confirmations).
pub(super) fn modal(
    settings: &State,
    state: &ShellState,
    width: f32,
    height: f32,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    match settings.page {
        Page::Keyboard if settings.subpage == Some(Subpage::Shortcuts) => {
            shortcuts::modal(settings, state, width, height, ctx)
        }
        Page::Windows => windows::modal(settings, state, width, height, ctx),
        _ => None,
    }
}
