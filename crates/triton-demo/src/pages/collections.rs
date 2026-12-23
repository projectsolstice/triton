//! Collections & Data page: `CardGrid` with concentric radii and progressive
//! disclosure quick-action pills, sortable dense telemetry table (`table_header`
//! and `table_row`), `virtual_list` (10,000 items), `chart_card`, and
//! `console_view` (the one legitimate surface for `JetBrains Mono`).

use crate::data::{sample_cards, sample_table_rows};
use crate::pages::grounded_card;
use crate::{DemoMsg, DemoState, TableCol};
use triton_design::icon::Icon;
use triton_design::shape::{RADII, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::ViewContext;
use triton_engine::style::{Edges, FontSpec};
use triton_engine::ui::{Element, NodeKey, VirtualList, col, row, text, virtual_list};
use triton_kit::{
    ButtonSize, ButtonTone, CardGrid, CollectionCard, ConsoleLine, ConsoleView, IconButton,
    PreferencesPage, ScrollExtent, SortDir, TableColumn, TableDensity, TableRow, Theme, card_grid,
    chart_card, console_view, icon_button, preferences_page, table_header, table_row,
};

const TELEMETRY_CPU: [f32; 20] = [
    0.18, 0.22, 0.20, 0.34, 0.42, 0.38, 0.46, 0.52, 0.49, 0.61, 0.58, 0.54, 0.48, 0.51, 0.45, 0.40,
    0.44, 0.39, 0.36, 0.41,
];
const TELEMETRY_MEM: [f32; 20] = [
    0.44, 0.45, 0.45, 0.46, 0.48, 0.49, 0.50, 0.52, 0.52, 0.54, 0.55, 0.55, 0.56, 0.56, 0.57, 0.58,
    0.58, 0.59, 0.58, 0.59,
];

pub fn view(state: &DemoState, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<DemoMsg> {
    let s = &theme.scheme;
    let d = state.density;
    let mode = state.data_mode;

    // 1. CardGrid with concentric 16px -> 10px radii & hover-revealed Glass quick-action pills.
    let icons = [
        Icon::DesktopWindows,
        Icon::Code,
        Icon::RocketLaunch,
        Icon::DeveloperBoard,
        Icon::Palette,
        Icon::VpnKey,
    ];
    let cards: Vec<CollectionCard<DemoMsg>> = sample_cards(mode)
        .into_iter()
        .enumerate()
        .map(|(i, sample)| {
            let key = NodeKey::named(&format!("demo-card-{}", sample.id));
            let title_owned = sample.title.to_owned();
            let selected = state.selected_card.as_deref() == Some(sample.id);
            let card_id = sample.id.to_owned();

            let play_btn = icon_button(
                theme,
                ctx.widgets(),
                IconButton::new(
                    key.child("run"),
                    if sample.running {
                        Icon::Pause
                    } else {
                        Icon::PlayArrow
                    },
                )
                .tone(ButtonTone::Veil)
                .size(ButtonSize::S)
                .on_click(move || DemoMsg::toast(format!("Toggled {title_owned}"))),
            );
            let inspect_btn = icon_button(
                theme,
                ctx.widgets(),
                IconButton::new(key.child("open"), Icon::OpenInNew)
                    .tone(ButtonTone::Veil)
                    .size(ButtonSize::S)
                    .on_click(|| DemoMsg::ToggleInspector),
            );

            let badge = row()
                .px(8.0)
                .h(20.0)
                .items_center()
                .rounded(RADII.full)
                .bg(if sample.running {
                    s.primary_container
                } else {
                    s.surface_container_high
                })
                .child(text(
                    sample.status,
                    TypeStyle::CAPTION,
                    if sample.running {
                        s.on_primary_container
                    } else {
                        s.on_surface_variant
                    },
                ));

            let mut card = CollectionCard::new(key, sample.title)
                .meta(sample.meta)
                .badge(badge)
                .preview_icon(icons[i % icons.len()])
                .preview_height(96.0)
                .hover_action(play_btn)
                .hover_action(inspect_btn)
                .selected(selected)
                .on_click(move || DemoMsg::SelectCard(card_id.clone()));

            if let Some(sub) = sample.subtitle {
                card = card.subtitle(sub);
            }
            card
        })
        .collect();

    let card_section = col()
        .w_full()
        .gap(SPACE[1])
        .child(
            col()
                .w_full()
                .px(d.pad_x())
                .gap(2.0)
                .child(text("CardGrid & Progressive Disclosure", TypeStyle::LABEL_L, s.on_surface))
                .child(
                    text(
                        "Quiet at rest with 16px/10px concentric frames and 1px inset hairlines; hover or focus a card to reveal its frosted Glass quick actions.",
                        TypeStyle::BODY_S,
                        s.on_surface_variant,
                    )
                    .text_wrap(),
                ),
        )
        .child(card_grid(theme, ctx, CardGrid::new("demo-card-grid", cards)));

    // 2. Live telemetry chart + sortable compact density table.
    let mut rows_data = sample_table_rows(mode);
    match state.table_sort_col {
        TableCol::Name => rows_data.sort_by(|a, b| a.name.cmp(b.name)),
        TableCol::Cpu => rows_data.sort_by(|a, b| a.cpu.total_cmp(&b.cpu)),
        TableCol::Memory => rows_data.sort_by_key(|a| a.mem_mb),
        TableCol::Pid => rows_data.sort_by_key(|a| a.pid),
    }
    if state.table_sort_desc {
        rows_data.reverse();
    }
    let dir = if state.table_sort_desc {
        SortDir::Descending
    } else {
        SortDir::Ascending
    };

    let tbl_header = table_header(
        theme,
        TableDensity::Compact,
        vec![
            TableColumn {
                label: "Process".to_owned(),
                width: None,
                sorted: (state.table_sort_col == TableCol::Name).then_some(dir),
                total: None,
                on_click: Some((|| DemoMsg::SortTable(TableCol::Name)).into()),
            },
            TableColumn {
                label: "CPU".to_owned(),
                width: Some(72.0),
                sorted: (state.table_sort_col == TableCol::Cpu).then_some(dir),
                total: None,
                on_click: Some((|| DemoMsg::SortTable(TableCol::Cpu)).into()),
            },
            TableColumn {
                label: "Memory".to_owned(),
                width: Some(88.0),
                sorted: (state.table_sort_col == TableCol::Memory).then_some(dir),
                total: None,
                on_click: Some((|| DemoMsg::SortTable(TableCol::Memory)).into()),
            },
            TableColumn {
                label: "PID".to_owned(),
                width: Some(76.0),
                sorted: (state.table_sort_col == TableCol::Pid).then_some(dir),
                total: None,
                on_click: Some((|| DemoMsg::SortTable(TableCol::Pid)).into()),
            },
        ],
    );

    let tbl_rows: Vec<Element<DemoMsg>> = rows_data
        .iter()
        .map(|item| {
            let pid = item.pid;
            let selected = state.selected_pid == Some(pid);
            let ink = if selected {
                s.on_secondary_container
            } else {
                s.on_surface
            };
            let muted = if selected {
                s.on_secondary_container
            } else {
                s.on_surface_variant
            };
            let tab = FontSpec::from(TypeStyle::BODY_M).tabular();
            table_row(
                TableRow {
                    key: NodeKey::named(&format!("demo-tbl-{pid}")),
                    density: TableDensity::Compact,
                    selected,
                },
                theme,
                Some((move || DemoMsg::SelectPid(pid)).into()),
                vec![
                    (text(item.name, TypeStyle::BODY_M, ink).truncate(), None),
                    (text(format!("{:.1}%", item.cpu), tab, ink), Some(72.0)),
                    (text(format!("{} MB", item.mem_mb), tab, muted), Some(88.0)),
                    (text(pid.to_string(), tab, muted), Some(76.0)),
                ],
            )
        })
        .collect();

    let telemetry_card = grounded_card(theme)
        .p(Edges::xy(14.0, 12.0))
        .gap(SPACE[2])
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(text(
                    "Dense Telemetry & Area Chart",
                    TypeStyle::LABEL_L,
                    s.on_surface,
                ))
                .child(text(
                    "41.0% CPU · 59.0% RAM",
                    FontSpec::from(TypeStyle::LABEL_M).tabular(),
                    s.primary,
                )),
        )
        .child(chart_card(
            &[&TELEMETRY_MEM, &TELEMETRY_CPU],
            &[s.tertiary, s.primary],
            20,
            64.0,
            RADII.xs,
        ))
        .child(col().w_full().gap(2.0).child(tbl_header).children(tbl_rows));

    // 3. Virtualized 10,000-row list (Phase 1 `virtual_list`).
    let vlist = virtual_list(
        ctx,
        VirtualList::new("demo-virtual-list", 10_000, 34.0)
            .gap(2.0)
            .viewport_height(150.0),
        |idx| {
            let label = format!("Artifact snapshot #{:05}", idx + 1);
            let meta = format!("{:.1} MB", ((idx * 37) % 840 + 12) as f32 / 10.0);
            row()
                .w_full()
                .h(34.0)
                .px(12.0)
                .items_center()
                .justify_between()
                .rounded(RADII.xs)
                .bg(s.surface_container_low)
                .child(text(label, TypeStyle::BODY_M, s.on_surface).truncate())
                .child(text(
                    meta,
                    FontSpec::from(TypeStyle::BODY_S).tabular(),
                    s.on_surface_variant,
                ))
        },
    );

    let virtual_card = grounded_card(theme)
        .p(Edges::xy(14.0, 12.0))
        .gap(SPACE[1])
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(text(
                    "Virtualized List (10,000 rows)",
                    TypeStyle::LABEL_L,
                    s.on_surface,
                ))
                .child(text(
                    "O(visible) layout",
                    FontSpec::from(TypeStyle::BODY_S).tabular(),
                    s.on_surface_variant,
                )),
        )
        .child(vlist);

    // 4. Console view — the ONLY legitimate home of JetBrains Mono.
    let console_lines = [
        ConsoleLine::muted("[09:41:02.104] triton-engine: initialized Wayland EGL 1.5 surface"),
        ConsoleLine::normal("  load_palette: scheme=CobaltDusk variant=Dark contrast_aa=pass"),
        ConsoleLine::normal("  audit: bounds=ok hit_targets=ok text_overlap=0 idle_fps=0"),
        ConsoleLine::warning("  warn: fractional scale 1.75x active — snapping 1:1 textures"),
        ConsoleLine::error("  demo: sample error severity line (JetBrains Mono only in consoles)"),
    ];
    let console_card = col()
        .w_full()
        .gap(SPACE[1])
        .child(
            col()
                .w_full()
                .px(d.pad_x())
                .gap(2.0)
                .child(text("ConsoleView (Monospace Boundary)", TypeStyle::LABEL_L, s.on_surface))
                .child(
                    text(
                        "JetBrains Mono is strictly reserved for logs, code, and serial consoles — never UI chrome.",
                        TypeStyle::BODY_S,
                        s.on_surface_variant,
                    )
                    .text_wrap(),
                ),
        )
        .child(console_view(
            ConsoleView {
                key: NodeKey::named("demo-console-view"),
                lines: &console_lines,
                extent: ScrollExtent::Fixed(132.0),
                line_numbers: true,
                empty_text: None,
                max_lines: 100,
            },
            theme,
            ctx.widgets(),
        ));

    preferences_page(
        theme,
        ctx,
        PreferencesPage::new("demo-scroll-collections")
            .density(d)
            .max_width(860.0)
            .group(card_section)
            .group(telemetry_card)
            .group(virtual_card)
            .group(console_card),
    )
}
