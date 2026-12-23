use super::super::TimezoneMsg;
use super::*;
pub(super) fn timezone_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;

    let ntp_row = switch_row(
        &app.theme,
        ctx,
        SwitchRow::new(
            NodeKey::named("oobe-tz-ntp-row"),
            "Set time automatically",
            app.timezone.auto_ntp,
            || OobeMsg::Timezone(TimezoneMsg::ToggleNtp),
        )
        .subtitle("Synchronize clock from the network")
        .icon(Icon::Schedule),
    );

    let query = app.timezone.tz_search.value.trim().to_ascii_lowercase();
    let matches: Vec<&String> = if query.is_empty() {
        app.timezone
            .zones
            .iter()
            .filter(|z| **z == app.timezone.selected_tz)
            .chain(
                app.timezone
                    .zones
                    .iter()
                    .filter(|z| **z != app.timezone.selected_tz),
            )
            .take(6)
            .collect()
    } else {
        app.timezone
            .zones
            .iter()
            .filter(|z| {
                z.to_ascii_lowercase().contains(&query)
                    || z.replace('_', " ").to_ascii_lowercase().contains(&query)
            })
            .take(6)
            .collect()
    };

    let rows = matches.iter().enumerate().map(|(idx, zone)| {
        let selected = **zone == app.timezone.selected_tz;
        let z = (*zone).clone();
        let (fg, _) = row_inks(selected, &app.theme);
        let check = if selected {
            icon(Icon::CheckCircle, IconStyle::Filled, SIZE.icon_m, s.primary)
        } else {
            box_().size(SIZE.icon_m, SIZE.icon_m)
        };
        list_row(
            triton_kit::ListRow {
                key: Some(NodeKey::named(&format!("oobe-tz-row-{idx}"))),
                selected,
                on_click: Some(ClickHandler::new(move || {
                    OobeMsg::Timezone(TimezoneMsg::SelectTimezone(z.clone()))
                })),
                below: None,
            },
            &app.theme,
            [
                icon(Icon::Public, IconStyle::Outlined, SIZE.icon_m, fg),
                list_row_text(&zone.replace('_', " "), None, selected, &app.theme),
                check,
            ],
        )
    });

    col()
        .w_full()
        .gap(18.0)
        .child(preferences_group(
            &app.theme,
            PreferencesGroup::new().title("Clock").row(ntp_row),
        ))
        .child(section(
            "Time zone",
            SectionStyle::Group,
            col()
                .w_full()
                .gap(10.0)
                .child(search_field(
                    &app.theme,
                    ctx.interaction,
                    &app.timezone.tz_search,
                    SearchField {
                        key: NodeKey::named("oobe-tz-search"),
                        placeholder: "Search city or region…".to_owned(),
                        on_event: Some(Box::new(|ev| {
                            KeyPress::from_event(ev)
                                .map(|press| OobeMsg::Timezone(TimezoneMsg::TzSearchKey(press)))
                        })),
                        ..SearchField::default()
                    },
                ))
                .child(list_group(ListFill::Container, &app.theme, rows)),
            &app.theme,
        ))
}
