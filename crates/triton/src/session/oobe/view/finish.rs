use super::*;

pub(super) fn finish_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    if app.finish.finishing || app.finish.handing_off {
        let bar_w = (CARD_WIDTH - STAGE_PAD_X * 2.0 - 40.0).max(240.0);
        return card(&app.theme)
            .w_full()
            .py(28.0)
            .gap(16.0)
            .items_center()
            .child(wavy_progress(
                NodeKey::named("oobe-finish-progress"),
                bar_w * 0.65,
                4.0,
                Progress::Indeterminate,
                &app.theme,
                ctx.anim,
            ))
            .child(text(
                if app.finish.handing_off {
                    "Starting your desktop…".to_owned()
                } else {
                    format!("Finalizing {} setup…", app.os_name)
                },
                FontSpec::from_type_style(TypeStyle::BODY_M),
                s.on_surface_variant,
            ));
    }

    if let Some(res) = &app.finish.finish_result {
        let mut rows = Vec::new();
        if let Some(user) = &app.account.created_username {
            rows.push(summary_row(
                &app.theme,
                NodeKey::named("oobe-finish-user"),
                Icon::Person,
                "Account",
                user,
            ));
        }
        let host = app.account.hostname.value.trim();
        if !host.is_empty() {
            rows.push(summary_row(
                &app.theme,
                NodeKey::named("oobe-finish-host"),
                Icon::LaptopMac,
                "Device",
                host,
            ));
        }
        rows.push(summary_row(
            &app.theme,
            NodeKey::named("oobe-finish-tz"),
            Icon::Schedule,
            "Time zone",
            &app.timezone.selected_tz.replace('_', " "),
        ));
        if !res.tpm2_enrolled_devices.is_empty() {
            rows.push(summary_row(
                &app.theme,
                NodeKey::named("oobe-finish-tpm2"),
                Icon::Key,
                "TPM2 unlock",
                "Enabled",
            ));
        }
        if res.secure_boot_enrolled {
            rows.push(summary_row(
                &app.theme,
                NodeKey::named("oobe-finish-sb"),
                Icon::Lock,
                "Secure Boot",
                "Enrolled",
            ));
        }
        let summary = list_group(ListFill::Container, &app.theme, rows);
        if res.needs_secure_boot_reboot() {
            let step_line = |num: &str, copy: &str| {
                row()
                    .w_full()
                    .gap(10.0)
                    .items_center()
                    .child(tag(num, None, PillStatus::Primary, TagSize::S, &app.theme))
                    .child(text(
                        copy.to_owned(),
                        FontSpec::from_type_style(TypeStyle::BODY_S),
                        s.on_surface,
                    ))
            };
            let sb_card = card(&app.theme)
                .w_full()
                .gap(8.0)
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(text(
                            "Next restart: Secure Boot",
                            FontSpec::from_type_style(TypeStyle::TITLE_M).weight(Weight::Semibold),
                            s.on_surface,
                        ))
                        .child(tag(
                            "Password: mercury",
                            Some(Icon::Key),
                            PillStatus::Primary,
                            TagSize::S,
                            &app.theme,
                        )),
                )
                .child(step_line("1", "Enroll MOK → Continue → Yes"))
                .child(step_line("2", "Enter password \"mercury\" and Reboot"))
                .child(step_line("3", "Enable Secure Boot in firmware"));
            return col().w_full().gap(14.0).child(sb_card).child(summary);
        }
        return summary;
    }

    info_banner(
        &app.theme,
        Icon::Warning,
        BannerTone::Warning,
        "Setup did not complete",
        None,
    )
}
