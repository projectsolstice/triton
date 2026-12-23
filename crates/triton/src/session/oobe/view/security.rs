use super::super::AccountMsg;
use super::super::SecurityMsg;
use super::*;
pub(super) fn security_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let mut rows = Vec::new();

    if app.caps.has_luks_root && app.caps.has_tpm2 {
        rows.push(switch_row(
            &app.theme,
            ctx,
            SwitchRow::new(
                NodeKey::named("oobe-sec-tpm2"),
                "Automatic unlock (TPM2)",
                app.security.enroll_tpm2,
                || OobeMsg::Security(SecurityMsg::ToggleTpm2),
            )
            .subtitle("Unlock this drive automatically at startup.")
            .icon(Icon::Key),
        ));
    }

    if app.caps.is_uefi && !app.caps.secure_boot_enabled {
        rows.push(switch_row(
            &app.theme,
            ctx,
            SwitchRow::new(
                NodeKey::named("oobe-sec-sb"),
                "Secure Boot",
                app.security.enroll_secure_boot,
                || OobeMsg::Security(SecurityMsg::ToggleSecureBoot),
            )
            .subtitle("Enrolls Mercury's key on next restart.")
            .icon(Icon::Lock),
        ));
    }

    let mut body = col().w_full().gap(16.0).child(preferences_group(
        &app.theme,
        PreferencesGroup::new().title("Boot security").rows(rows),
    ));

    if app.security.enroll_tpm2 {
        body = body.child(section(
            "LUKS disk passphrase",
            SectionStyle::Group,
            password_field(
                &app.theme,
                ctx.widgets(),
                &app.security.luks_passphrase,
                PasswordField {
                    key: NodeKey::named("oobe-luks-pass"),
                    style: PasswordStyle::Field,
                    status: PasswordStatus::Idle,
                    lead_icon: Some(Icon::Key),
                    caps_lock: CapsHint::Hidden,
                    placeholder: "Current LUKS disk passphrase".to_owned(),
                    revealed: app.account.revealed,
                    on_toggle_reveal: Some(ClickHandler::new(|| {
                        OobeMsg::Account(AccountMsg::ToggleReveal)
                    })),
                    on_event: Some(Box::new(|ev| {
                        KeyPress::from_event(ev)
                            .map(|press| OobeMsg::Security(SecurityMsg::LuksPassKey(press)))
                    })),
                    ..PasswordField::default()
                },
            ),
            &app.theme,
        ));
    }

    body
}
