//! The Notifications page.

use crate::notice_apps::NoticeApp;
use crate::settings::SettingsMsg;
use crate::settings::blocks::{Elements, Setting, choice, group, send, switch_row};
use crate::shell::Privacy;
use crate::state::ShellState;
use triton_design::icon::Icon;
use triton_engine::ViewContext;
use triton_kit::SwitchRow;
use triton_services::Urgency;

pub(super) fn body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let dnd = state.inbox.dnd;
    let quiet = triton_kit::switch_row(
        &state.theme,
        ctx,
        SwitchRow::new(
            "settings-dnd",
            "Do not disturb",
            dnd,
            send(SettingsMsg::DoNotDisturb(!dnd)),
        )
        .icon(Icon::NotificationsOff)
        .subtitle("Only show urgent notifications"),
    );
    let lock = state.prefs.lock_notifications;
    let on_lock = triton_kit::switch_row(
        &state.theme,
        ctx,
        SwitchRow::new(
            "settings-lock-notifications",
            "Lock screen notifications",
            lock,
            send(SettingsMsg::Privacy(Privacy::LockNotifications(!lock))),
        )
        .icon(Icon::Lock)
        .subtitle("Show which apps have notifications"),
    );
    let mut page = vec![group("", [quiet, on_lock], state)];

    // Applications appear here once they have sent something.
    for app in &state.notice_apps.apps {
        let mut line = |what: &str, subtitle: Option<&str>, on: bool, msg| {
            switch_row(
                &format!("settings-notice-{what}-{}", app.name),
                what,
                subtitle,
                on,
                msg,
                state,
                ctx,
            )
        };
        let with = |change: fn(&mut NoticeApp)| {
            let mut next = app.clone();
            change(&mut next);
            SettingsMsg::NoticeApp(next)
        };
        let mut rows = vec![line(
            "Notifications",
            None,
            app.enabled,
            with(|a| a.enabled = !a.enabled),
        )];
        if app.enabled {
            rows.push(line(
                "Banners",
                None,
                app.banners,
                with(|a| a.banners = !a.banners),
            ));
            rows.push(line(
                "Keep in the list",
                Some("Off, each goes once its banner has"),
                app.history,
                with(|a| a.history = !a.history),
            ));
            let urgencies = [
                ("As sent", None),
                ("Low", Some(Urgency::Low)),
                ("Normal", Some(Urgency::Normal)),
                ("Urgent", Some(Urgency::Critical)),
            ]
            .map(|(label, urgency)| {
                let mut next = app.clone();
                next.urgency = urgency;
                let msg = SettingsMsg::NoticeApp(next);
                (label.to_owned(), app.urgency == urgency, msg)
            });
            rows.push(
                Setting::new("Urgency")
                    .subtitle("Urgent ones come through do not disturb and stay up")
                    .below(choice(
                        &format!("settings-notice-urgency-{}", app.name),
                        urgencies,
                        state,
                    ))
                    .build(state),
            );
        }
        page.push(group(&app.name, rows, state));
    }
    page
}
