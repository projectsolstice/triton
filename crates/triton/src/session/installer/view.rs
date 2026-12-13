//! Centered single-column Material 3 Futura view for `triton installer`.
//!
//! Flow: Welcome -> Target drive -> Encryption -> Review & install ->
//! Installing (live progress + expandable log) -> Recovery key (if encrypted)
//! -> Done.

use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE};
use triton_design::typography::{TypeStyle, Weight};
use triton_engine::ui::ClickHandler;
use triton_engine::{Edges, Element, FontSpec, NodeKey, ViewContext, box_, col, icon, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, CapsHint, IconButton, ListFill, PasswordField, PasswordStatus,
    PasswordStyle, PillStatus, Progress, SectionStyle, TagSize, button, card, icon_button,
    list_group, list_row, list_row_text, password_field, row_inks, section, section_header, switch,
    tag, wavy_progress,
};

use super::{InstallerApp, InstallerMsg, Step, confirm_key, passphrase_key};
use crate::keys::KeyPress;
use crate::session::setup::{
    self, BannerTone, CARD_WIDTH, PartitionSlice, STAGE_PAD_X, SetupShell, SliceTone, StepProgress,
    format_bytes, info_banner, mono_box, partition_bar, strength_meter, summary_row,
};

type Part = Element<InstallerMsg>;

pub(super) fn screen(app: &InstallerApp, ctx: &mut ViewContext<'_>) -> Part {
    let os = &app.os_name;
    let total_steps = if app.encrypt { 6 } else { 5 };
    let progress = match &app.step {
        Step::Welcome => None,
        Step::Disk => Some(StepProgress {
            current: 0,
            total: total_steps,
        }),
        Step::Encryption => Some(StepProgress {
            current: 1,
            total: total_steps,
        }),
        Step::Confirm => Some(StepProgress {
            current: 2,
            total: total_steps,
        }),
        Step::Progress => Some(StepProgress {
            current: 3,
            total: total_steps,
        }),
        Step::RecoveryKey { .. } => Some(StepProgress {
            current: 4,
            total: total_steps,
        }),
        Step::Complete { .. } => Some(StepProgress {
            current: total_steps - 1,
            total: total_steps,
        }),
    };

    let (hero_icon, centered_header, title, subtitle) = match &app.step {
        Step::Welcome => (
            Some(Icon::RocketLaunch),
            true,
            format!("Install {os}"),
            "Try the live desktop or install to this computer.",
        ),
        Step::Disk => (
            None,
            false,
            "Choose a drive".to_owned(),
            "Everything on the selected drive will be erased.",
        ),
        Step::Encryption => (None, false, "Disk encryption".to_owned(), ""),
        Step::Confirm => (None, false, "Ready to install".to_owned(), ""),
        Step::Progress => (
            None,
            false,
            format!("Installing {os}"),
            "Do not turn off this device.",
        ),
        Step::RecoveryKey { .. } => (
            Some(Icon::Key),
            false,
            "Save your recovery key".to_owned(),
            "Shown once. Unlocks your drive if you forget your passphrase.",
        ),
        Step::Complete { .. } => (
            Some(Icon::CheckCircle),
            true,
            format!("{os} is installed"),
            "Remove installation media and restart.",
        ),
    };

    let body = match &app.step {
        Step::Welcome => welcome_step(app),
        Step::Disk => disk_step(app, ctx),
        Step::Encryption => encryption_step(app, ctx),
        Step::Confirm => confirm_step(app),
        Step::Progress => progress_step(app, ctx),
        Step::RecoveryKey { recovery_key, .. } => recovery_key_step(app, ctx, recovery_key),
        Step::Complete {
            disk,
            encrypted,
            wifi_profiles_copied,
        } => complete_step(app, disk, *encrypted, *wifi_profiles_copied),
    };

    let (footer_left, footer_right) = footer_buttons(app, ctx);

    setup::setup_window(
        &app.theme,
        ctx,
        SetupShell {
            root_key: "triton-installer",
            os_name: os,
            brand_tag: "Installer",
            mock: app.mock,
            progress,
            hero_icon,
            centered_header,
            title: &title,
            subtitle,
            error: app.error.as_deref(),
            on_key: Box::new(InstallerMsg::Key),
            on_backdrop_click: None,
            power: None,
            body,
            footer_left,
            footer_right,
        },
    )
}

fn welcome_step(_app: &InstallerApp) -> Part {
    box_().w_full().h(1.0)
}

fn disk_step(app: &InstallerApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let stage_w = CARD_WIDTH - STAGE_PAD_X * 2.0;

    let disks_body = if app.loading_disks {
        card(&app.theme)
            .w_full()
            .py(28.0)
            .gap(12.0)
            .items_center()
            .child(wavy_progress(
                NodeKey::named("installer-disks-loading"),
                (stage_w * 0.55).max(180.0),
                4.0,
                Progress::Indeterminate,
                &app.theme,
                ctx.anim,
            ))
            .child(text(
                "Scanning drives…",
                FontSpec::from_type_style(TypeStyle::BODY_M),
                s.on_surface_variant,
            ))
    } else if app.disks.is_empty() {
        info_banner(
            &app.theme,
            Icon::Warning,
            BannerTone::Warning,
            "No eligible installation drives found",
            Some("Connect a drive and click Rescan."),
        )
    } else {
        let rows = app.disks.iter().enumerate().map(|(idx, disk)| {
            let selected = app.selected_disk == Some(idx);
            let name = if disk.model.trim().is_empty() {
                disk.name.clone()
            } else {
                disk.model.clone()
            };
            let media = if disk.rotational { "HDD" } else { "SSD" };
            let transport = disk.transport.trim().to_uppercase();
            let parts = match disk.partitions.len() {
                0 => "Empty".to_owned(),
                1 => "1 partition".to_owned(),
                n => format!("{n} partitions"),
            };
            let detail = format!("{} · {}", disk.path, parts);
            let (fg, _) = row_inks(selected, &app.theme);
            let mut row_items: Vec<Part> = vec![
                icon(
                    Icon::HardDrive,
                    if selected {
                        IconStyle::Filled
                    } else {
                        IconStyle::Outlined
                    },
                    SIZE.icon_m,
                    fg,
                ),
                list_row_text(&name, Some(&detail), selected, &app.theme),
            ];
            if disk.removable {
                row_items.push(tag(
                    "USB",
                    None,
                    PillStatus::Attention,
                    TagSize::S,
                    &app.theme,
                ));
            }
            if !transport.is_empty() {
                row_items.push(tag(
                    &transport,
                    None,
                    if selected {
                        PillStatus::Primary
                    } else {
                        PillStatus::Neutral
                    },
                    TagSize::S,
                    &app.theme,
                ));
            }
            row_items.push(tag(
                media,
                None,
                PillStatus::Neutral,
                TagSize::S,
                &app.theme,
            ));
            row_items.push(text(
                format_bytes(disk.size_bytes),
                FontSpec::from_type_style(TypeStyle::TITLE_M).weight(Weight::Semibold),
                fg,
            ));
            row_items.push(if selected {
                icon(Icon::CheckCircle, IconStyle::Filled, SIZE.icon_m, s.primary)
            } else {
                box_().size(SIZE.icon_m, SIZE.icon_m)
            });
            list_row(
                triton_kit::ListRow {
                    key: Some(NodeKey::named(&format!("installer-disk-row-{idx}"))),
                    selected,
                    on_click: Some(ClickHandler::new(move || InstallerMsg::SelectDisk(idx))),
                    below: None,
                },
                &app.theme,
                row_items,
            )
        });
        list_group(ListFill::Container, &app.theme, rows)
    };

    let drives_header = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(section_header(
            "Available drives",
            SectionStyle::Group,
            &app.theme,
        ))
        .child({
            use triton_kit::MotionExt as _;
            icon_button(
                &app.theme,
                ctx.widgets(),
                IconButton::new("installer-refresh-disks", Icon::Sync)
                    .tone(ButtonTone::Neutral)
                    .size(ButtonSize::S)
                    .disabled(app.loading_disks)
                    .on_click(|| InstallerMsg::RefreshDisks),
            )
            .cycle_rotate("installer-disks-phase", app.loading_disks, ctx.anim)
        });

    let mut content = col().w_full().gap(18.0).child(
        col()
            .w_full()
            .gap(triton_kit::metric::section::GAP)
            .child(drives_header)
            .child(disks_body),
    );

    if let Some(disk) = app.selected() {
        let slices = existing_slices(disk);
        content = content.child(section(
            "Currently on this drive",
            SectionStyle::Group,
            card(&app.theme)
                .w_full()
                .child(partition_bar(&app.theme, &slices, disk.size_bytes)),
            &app.theme,
        ));
    }

    content
}

fn existing_slices(disk: &triton_services::mercury::DiskInfo) -> Vec<PartitionSlice> {
    let tones = [
        SliceTone::Secondary,
        SliceTone::Tertiary,
        SliceTone::Primary,
        SliceTone::Neutral,
    ];
    disk.partitions
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let label = match (p.label.as_deref(), p.fstype.as_deref()) {
                (Some(lbl), Some(fs)) if !lbl.is_empty() => format!("{lbl} ({fs})"),
                (_, Some(fs)) if !fs.is_empty() => fs.to_owned(),
                _ => p.path.rsplit('/').next().unwrap_or(&p.path).to_owned(),
            };
            PartitionSlice {
                label,
                bytes: p.size_bytes,
                tone: tones[i % tones.len()],
            }
        })
        .collect()
}

/// Real `mercury-install` 2-partition GPT layout: 2048 MiB FAT32 ESP + Btrfs root.
fn planned_slices(total_bytes: u64, encrypt: bool) -> Vec<PartitionSlice> {
    let efi: u64 = 2048 * 1024 * 1024;
    let root = total_bytes.saturating_sub(efi);
    vec![
        PartitionSlice {
            label: "EFI".to_owned(),
            bytes: efi,
            tone: SliceTone::Tertiary,
        },
        PartitionSlice {
            label: if encrypt {
                "Root (LUKS2 + Btrfs)"
            } else {
                "Root (Btrfs)"
            }
            .to_owned(),
            bytes: root,
            tone: SliceTone::Primary,
        },
    ]
}

fn encryption_step(app: &InstallerApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let mut body = col().w_full().gap(18.0);

    let toggle_row = list_row(
        triton_kit::ListRow {
            key: Some(NodeKey::named("installer-encrypt-row")),
            selected: false,
            on_click: Some(ClickHandler::new(|| InstallerMsg::ToggleEncrypt)),
            below: None,
        },
        &app.theme,
        [
            icon(
                Icon::Lock,
                if app.encrypt {
                    IconStyle::Filled
                } else {
                    IconStyle::Outlined
                },
                SIZE.icon_m,
                if app.encrypt {
                    s.primary
                } else {
                    s.on_surface_variant
                },
            ),
            list_row_text(
                "Encrypt this disk",
                Some("Ask for a passphrase at startup."),
                false,
                &app.theme,
            ),
            switch(
                triton_kit::Switch {
                    key: NodeKey::named("installer-encrypt-switch"),
                    checked: app.encrypt,
                    disabled: false,
                },
                &app.theme,
                ctx.widgets(),
                || InstallerMsg::ToggleEncrypt,
            ),
        ],
    );
    body = body.child(list_group(ListFill::Container, &app.theme, [toggle_row]));

    if app.encrypt {
        let issue = app.passphrase_issue();
        let status = if issue.is_some() && !app.confirm.value.is_empty() {
            PasswordStatus::Wrong
        } else {
            PasswordStatus::Idle
        };
        let mut fields = col()
            .w_full()
            .gap(10.0)
            .child(password_field(
                &app.theme,
                ctx.widgets(),
                &app.passphrase,
                PasswordField {
                    key: passphrase_key(),
                    style: PasswordStyle::Field,
                    status: PasswordStatus::Idle,
                    lead_icon: Some(Icon::Key),
                    caps_lock: CapsHint::Hidden,
                    placeholder: "Encryption passphrase".to_owned(),
                    revealed: app.revealed,
                    on_toggle_reveal: Some(ClickHandler::new(|| InstallerMsg::ToggleReveal)),
                    on_event: Some(Box::new(|ev| {
                        KeyPress::from_event(ev).map(InstallerMsg::PassphraseKey)
                    })),
                    ..PasswordField::default()
                },
            ))
            .child(password_field(
                &app.theme,
                ctx.widgets(),
                &app.confirm,
                PasswordField {
                    key: confirm_key(),
                    style: PasswordStyle::Field,
                    status,
                    lead_icon: Some(Icon::Key),
                    caps_lock: CapsHint::Hidden,
                    placeholder: "Confirm passphrase".to_owned(),
                    revealed: app.revealed,
                    on_toggle_reveal: Some(ClickHandler::new(|| InstallerMsg::ToggleReveal)),
                    on_event: Some(Box::new(|ev| {
                        KeyPress::from_event(ev).map(InstallerMsg::ConfirmKey)
                    })),
                    ..PasswordField::default()
                },
            ));
        if !app.passphrase.value.is_empty() {
            fields = fields.child(strength_meter(&app.theme, &app.passphrase.value));
        }
        if let Some(msg) = issue
            && (!app.passphrase.value.is_empty() || !app.confirm.value.is_empty())
        {
            fields = fields.child(text(
                msg.to_owned(),
                FontSpec::from_type_style(TypeStyle::BODY_S),
                s.error,
            ));
        }
        body = body.child(section(
            "Passphrase",
            SectionStyle::Group,
            fields,
            &app.theme,
        ));
    }

    body
}

fn confirm_step(app: &InstallerApp) -> Part {
    let Some(disk) = app.selected() else {
        return info_banner(
            &app.theme,
            Icon::Warning,
            BannerTone::Warning,
            "No drive selected",
            None,
        );
    };
    let model = if disk.model.trim().is_empty() {
        disk.name.as_str()
    } else {
        disk.model.as_str()
    };
    let drive_value = format!("{model} ({})", format_bytes(disk.size_bytes));
    let enc_value = if app.encrypt { "LUKS2" } else { "Off" };
    let planned = planned_slices(disk.size_bytes, app.encrypt);

    let summary = list_group(
        ListFill::Container,
        &app.theme,
        [
            summary_row(
                &app.theme,
                NodeKey::named("installer-confirm-drive"),
                Icon::HardDrive,
                "Drive",
                &drive_value,
            ),
            summary_row(
                &app.theme,
                NodeKey::named("installer-confirm-enc"),
                Icon::Lock,
                "Encryption",
                enc_value,
            ),
        ],
    );

    col()
        .w_full()
        .gap(16.0)
        .child(summary)
        .child(section(
            "Layout",
            SectionStyle::Group,
            card(&app.theme)
                .w_full()
                .child(partition_bar(&app.theme, &planned, disk.size_bytes)),
            &app.theme,
        ))
        .child(info_banner(
            &app.theme,
            Icon::Warning,
            BannerTone::Error,
            &format!("All data on {} will be erased", disk.path),
            None,
        ))
}

fn progress_step(app: &InstallerApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let bar_w = (CARD_WIDTH - STAGE_PAD_X * 2.0 - 40.0).max(240.0);
    let progress = if app.percent == 0 && app.installing {
        Progress::Indeterminate
    } else {
        Progress::Determinate(f32::from(app.percent) / 100.0)
    };

    let mut ordered_stages: Vec<(&str, &str)> = vec![
        ("validate", "Check target drive"),
        ("partition", "Partition drive"),
    ];
    if app.encrypt {
        ordered_stages.push(("encrypt", "Set up LUKS2 encryption"));
    }
    ordered_stages.extend([
        ("format", "Format EFI and Btrfs"),
        ("mount", "Mount filesystems"),
        ("install", "Write system image"),
        ("configure", "Apply system settings"),
        ("finalize", "Sync and unmount"),
    ]);

    let active_idx = ordered_stages.iter().position(|(id, _)| *id == app.stage);
    let active_label = active_idx
        .and_then(|idx| ordered_stages.get(idx))
        .map(|(_, label)| (*label).to_owned())
        .unwrap_or_else(|| "Installing".to_owned());

    let top_card = card(&app.theme)
        .w_full()
        .gap(14.0)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(tag(
                    &active_label,
                    Some(Icon::Download),
                    PillStatus::Primary,
                    TagSize::M,
                    &app.theme,
                ))
                .child(text(
                    format!("{}%", app.percent),
                    FontSpec::from_type_style(TypeStyle::HEADLINE_L)
                        .weight(Weight::Semibold)
                        .tabular(),
                    s.primary,
                )),
        )
        .child(wavy_progress(
            NodeKey::named("installer-progress-bar"),
            bar_w,
            5.0,
            progress,
            &app.theme,
            ctx.anim,
        ))
        .child(text(
            app.status_message.clone(),
            FontSpec::from_type_style(TypeStyle::BODY_M),
            s.on_surface_variant,
        ));

    let stage_rows = ordered_stages.iter().enumerate().map(|(idx, (id, label))| {
        let done = active_idx.is_some_and(|a| idx < a) || (!app.installing && app.percent >= 100);
        let active = app.installing && active_idx == Some(idx);
        let (glyph, style, color, weight) = if done {
            (
                Icon::CheckCircle,
                IconStyle::Filled,
                s.primary,
                Weight::Normal,
            )
        } else if active {
            (
                Icon::ProgressActivity,
                IconStyle::Outlined,
                s.primary,
                Weight::Semibold,
            )
        } else {
            (
                Icon::FiberManualRecord,
                IconStyle::Filled,
                s.on_surface_variant.with_alpha(0.45),
                Weight::Normal,
            )
        };
        let glyph_size = if done || active { 18.0 } else { 8.0 };
        let label_ink = if done || active {
            s.on_surface
        } else {
            s.on_surface_variant
        };
        list_row(
            triton_kit::ListRow {
                key: Some(NodeKey::named(&format!("installer-stage-{id}"))),
                selected: active,
                on_click: None,
                below: None,
            },
            &app.theme,
            [
                box_()
                    .size(20.0, 20.0)
                    .items_center()
                    .justify_center()
                    .child(icon(glyph, style, glyph_size, color)),
                text(
                    (*label).to_owned(),
                    FontSpec::from_type_style(TypeStyle::BODY_M).weight(weight),
                    label_ink,
                ),
            ],
        )
    });

    let mut content = col().w_full().gap(16.0).child(top_card).child(list_group(
        ListFill::Container,
        &app.theme,
        stage_rows,
    ));

    let log_toggle = row().w_full().justify_end().child(button(
        &app.theme,
        ctx.widgets(),
        Button::new(
            "installer-toggle-logs",
            if app.show_logs {
                "Hide details"
            } else {
                "Show details"
            },
        )
        .tone(ButtonTone::Text)
        .size(ButtonSize::S)
        .on_click(|| InstallerMsg::ToggleLogs),
    ));
    content = content.child(log_toggle);

    if app.show_logs {
        let log_lines: Vec<Part> = if app.logs.is_empty() {
            vec![text(
                "Waiting for installer output…",
                FontSpec::from_type_style(TypeStyle::MONO),
                s.on_surface_variant,
            )]
        } else {
            app.logs
                .iter()
                .rev()
                .take(14)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .map(|line| {
                    text(
                        line.clone(),
                        FontSpec::from_type_style(TypeStyle::MONO),
                        s.on_surface_variant,
                    )
                })
                .collect()
        };
        content = content.child(
            col()
                .w_full()
                .p(Edges::all(14.0))
                .gap(4.0)
                .rounded(RADII.lg)
                .smoothing(CORNER_SMOOTHING)
                .bg(s.surface_container_low)
                .children(log_lines),
        );
    }

    content
}

fn recovery_key_step(app: &InstallerApp, ctx: &mut ViewContext<'_>, recovery_key: &str) -> Part {
    let copy_label = if app.copied_key { "Copied" } else { "Copy key" };

    col()
        .w_full()
        .gap(16.0)
        .child(mono_box(&app.theme, recovery_key))
        .child(
            row().w_full().justify_center().child(button(
                &app.theme,
                ctx.widgets(),
                Button::new("installer-copy-key", copy_label)
                    .lead_icon(if app.copied_key {
                        Icon::CheckCircle
                    } else {
                        Icon::Key
                    })
                    .tone(ButtonTone::Tonal)
                    .size(ButtonSize::M)
                    .on_click(|| InstallerMsg::CopyRecoveryKey),
            )),
        )
}

fn complete_step(
    app: &InstallerApp,
    disk: &str,
    encrypted: bool,
    wifi_profiles_copied: usize,
) -> Part {
    let mut rows = vec![
        summary_row(
            &app.theme,
            NodeKey::named("installer-summary-disk"),
            Icon::HardDrive,
            "Drive",
            disk,
        ),
        summary_row(
            &app.theme,
            NodeKey::named("installer-summary-enc"),
            Icon::Lock,
            "Encryption",
            if encrypted { "LUKS2" } else { "Off" },
        ),
    ];
    if wifi_profiles_copied > 0 {
        let label = if wifi_profiles_copied == 1 {
            "1 Wi-Fi saved".to_owned()
        } else {
            format!("{wifi_profiles_copied} Wi-Fi saved")
        };
        rows.push(summary_row(
            &app.theme,
            NodeKey::named("installer-summary-wifi"),
            Icon::Wifi,
            "Network",
            &label,
        ));
    }

    list_group(ListFill::Container, &app.theme, rows)
}

fn footer_buttons(app: &InstallerApp, ctx: &mut ViewContext<'_>) -> (Vec<Part>, Vec<Part>) {
    match &app.step {
        Step::Welcome => (
            vec![button(
                &app.theme,
                ctx.widgets(),
                Button::new("installer-try", format!("Try {}", app.os_name))
                    .tone(ButtonTone::Text)
                    .size(ButtonSize::M)
                    .on_click(|| InstallerMsg::Close),
            )],
            vec![button(
                &app.theme,
                ctx.widgets(),
                Button::new("installer-start-flow", "Get started")
                    .trail_icon(Icon::ArrowForward)
                    .tone(ButtonTone::Filled)
                    .size(ButtonSize::L)
                    .on_click(|| InstallerMsg::Next),
            )],
        ),
        Step::Disk => (
            vec![button(
                &app.theme,
                ctx.widgets(),
                Button::new("installer-back", "Back")
                    .lead_icon(Icon::ArrowBack)
                    .tone(ButtonTone::Text)
                    .size(ButtonSize::M)
                    .on_click(|| InstallerMsg::Back),
            )],
            vec![button(
                &app.theme,
                ctx.widgets(),
                Button::new("installer-next", "Continue")
                    .trail_icon(Icon::ArrowForward)
                    .tone(ButtonTone::Filled)
                    .size(ButtonSize::L)
                    .disabled(!app.can_continue_disk())
                    .on_click(|| InstallerMsg::Next),
            )],
        ),
        Step::Encryption => (
            vec![button(
                &app.theme,
                ctx.widgets(),
                Button::new("installer-back", "Back")
                    .lead_icon(Icon::ArrowBack)
                    .tone(ButtonTone::Text)
                    .size(ButtonSize::M)
                    .on_click(|| InstallerMsg::Back),
            )],
            vec![button(
                &app.theme,
                ctx.widgets(),
                Button::new("installer-next", "Continue")
                    .trail_icon(Icon::ArrowForward)
                    .tone(ButtonTone::Filled)
                    .size(ButtonSize::L)
                    .disabled(!app.can_continue_encryption())
                    .on_click(|| InstallerMsg::Next),
            )],
        ),
        Step::Confirm => (
            vec![button(
                &app.theme,
                ctx.widgets(),
                Button::new("installer-back", "Back")
                    .lead_icon(Icon::ArrowBack)
                    .tone(ButtonTone::Text)
                    .size(ButtonSize::M)
                    .on_click(|| InstallerMsg::Back),
            )],
            vec![button(
                &app.theme,
                ctx.widgets(),
                Button::new("installer-start", "Erase & Install")
                    .lead_icon(Icon::Download)
                    .tone(ButtonTone::Destructive)
                    .size(ButtonSize::L)
                    .disabled(!app.can_start_install())
                    .on_click(|| InstallerMsg::StartInstall),
            )],
        ),
        Step::Progress => {
            let left = if app.installing {
                Vec::new()
            } else {
                vec![button(
                    &app.theme,
                    ctx.widgets(),
                    Button::new("installer-retry-back", "Back")
                        .lead_icon(Icon::ArrowBack)
                        .tone(ButtonTone::Tonal)
                        .size(ButtonSize::M)
                        .on_click(|| InstallerMsg::Back),
                )]
            };
            (left, Vec::new())
        }
        Step::RecoveryKey { .. } => (
            Vec::new(),
            vec![button(
                &app.theme,
                ctx.widgets(),
                Button::new("installer-ack-key", "I've saved my recovery key")
                    .trail_icon(Icon::ArrowForward)
                    .tone(ButtonTone::Filled)
                    .size(ButtonSize::L)
                    .on_click(|| InstallerMsg::AcknowledgeRecoveryKey),
            )],
        ),
        Step::Complete { .. } => (
            vec![button(
                &app.theme,
                ctx.widgets(),
                Button::new("installer-keep-trying", "Keep trying")
                    .tone(ButtonTone::Text)
                    .size(ButtonSize::M)
                    .on_click(|| InstallerMsg::Close),
            )],
            vec![button(
                &app.theme,
                ctx.widgets(),
                Button::new(
                    "installer-restart",
                    if app.mock { "Done" } else { "Restart" },
                )
                .lead_icon(Icon::RestartAlt)
                .tone(ButtonTone::Filled)
                .size(ButtonSize::L)
                .on_click(|| InstallerMsg::Restart),
            )],
        ),
    }
}
