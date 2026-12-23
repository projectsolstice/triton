//! What the Users, Date & Time, Region and About pages share: the draft of
//! what is being typed, and the rows to type it in.

pub(crate) mod draft;

use crate::keys::KeyPress;
use crate::metric::settings as m;
use crate::settings::SystemField as Field;
use crate::settings::blocks::{Elements, Setting, chevron, group, send, small};
use crate::settings::{OpenList, SettingsMsg, State, Subpage, SystemMsg};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_design::icon::Icon;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, InputEvent, NodeKey, ViewContext, col, text};
use triton_kit::{
    ButtonTone, ListFill, TextInput, list_group, list_row, list_row_text, text_input,
};
use triton_services::Command;

pub(super) type Message = Element<ShellMessage>;

/// A long list shows this many matches.
const MATCHES: usize = 6;

pub(super) fn system(msg: SystemMsg) -> SettingsMsg {
    SettingsMsg::System(msg)
}

pub(super) fn service(command: Command) -> SettingsMsg {
    SettingsMsg::Service(command)
}

pub(super) fn typed(field: Field, event: &InputEvent) -> Option<ShellMessage> {
    let press = KeyPress::from_event(event)?;
    Some(ShellMessage::Settings(system(SystemMsg::Typed(
        field, press,
    ))))
}

pub(super) fn line(
    field: Field,
    value: &triton_kit::TextInputState,
    hint: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    text_input(
        &state.theme,
        ctx.interaction,
        value,
        TextInput::new(format!("settings-{field:?}"), hint)
            .on_event(move |event: &InputEvent| typed(field, event)),
    )
}

pub(super) fn note(words: &str, bad: bool, state: &ShellState) -> Message {
    let scheme = &state.theme.scheme;
    let ink = if bad {
        scheme.error
    } else {
        scheme.on_surface_variant
    };
    text(words.to_owned(), TypeStyle::BODY_S, ink)
}

pub(super) fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

/// The System hub page (GNOME 46/47 `cc-system-panel`): Date & Time,
/// Region & Language, Users, and About as clean drill-in navigation rows.
pub(super) fn hub_body(state: &ShellState) -> Elements {
    let time_sub = state.system.time.as_ref().map(|t| {
        let clock = if state.prefs.twelve_hour {
            "12h"
        } else {
            "24h"
        };
        format!("{} · {clock}", t.zone.replace('_', " "))
    });
    let lang_sub = (!state.catalog.locales.language.is_empty())
        .then(|| state.catalog.locales.name(&state.catalog.locales.language));
    let user_sub = state.system.account.as_ref().map(|a| {
        if a.name.is_empty() {
            a.user.clone()
        } else {
            a.name.clone()
        }
    });
    let about_sub = state.system.host.as_ref().map(|h| h.name.clone());

    let nav = |key: &str, glyph: Icon, title: &str, sub: Option<String>, target: Subpage| {
        let mut row = Setting::new(title)
            .glyph(glyph)
            .control(chevron(state))
            .on_click(NodeKey::named(key), SettingsMsg::OpenSubpage(target));
        if let Some(sub) = sub {
            row = row.subtitle(sub);
        }
        row.build(state)
    };

    vec![group(
        "",
        [
            nav(
                "settings-system-datetime",
                Icon::Schedule,
                "Date & Time",
                time_sub,
                Subpage::DateTime,
            ),
            nav(
                "settings-system-region",
                Icon::Language,
                "Region & Language",
                lang_sub,
                Subpage::Region,
            ),
            nav(
                "settings-system-users",
                Icon::Person,
                "Users",
                user_sub,
                Subpage::Users,
            ),
            nav(
                "settings-system-about",
                Icon::Info,
                "About",
                about_sub,
                Subpage::About,
            ),
        ],
        state,
    )]
}

// ── Date & Time, Region ──────────────────────────────────────────────────────

/// A row holding one of a long list, which opens to be searched.
pub(super) fn searched<'a>(
    field: Field,
    title: &str,
    held: String,
    all: impl Iterator<Item = (&'a str, String)>,
    with: impl Fn(&str) -> SettingsMsg,
    (settings, state): (&State, &ShellState),
    ctx: &mut ViewContext<'_>,
) -> Message {
    let open = settings.list == Some(OpenList::System(field));
    let label = if open { "Cancel" } else { "Change" };
    let mut setting = Setting::new(title).subtitle(held).control(small(
        &format!("settings-list-{field:?}"),
        label,
        ButtonTone::Tonal,
        system(SystemMsg::List(field)),
        state,
        ctx,
    ));
    if open {
        let filter = &settings.system.filter;
        let wanted = filter.value.to_lowercase().replace(' ', "_");
        let spoken = filter.value.to_lowercase();
        let theme = &state.theme;
        let rows: Elements = all
            .filter(|(code, name)| {
                code.to_lowercase().contains(&wanted) || name.to_lowercase().contains(&spoken)
            })
            .take(MATCHES)
            .map(|(code, name)| {
                list_row(
                    triton_kit::ListRow {
                        key: Some(NodeKey::named(&format!("settings-found-{code}"))),
                        selected: false,
                        on_click: Some(ClickHandler::new(send(with(code)))),
                        below: None,
                    },
                    theme,
                    [list_row_text(&name, None, false, theme)],
                )
            })
            .collect();
        let below = col()
            .gap(m::HEADING_GAP)
            .child(line(field, filter, "Search", state, ctx))
            .child(list_group(ListFill::Raised, theme, rows));
        setting = setting.below(below);
    }
    setting.build(state)
}
