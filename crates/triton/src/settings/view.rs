//! The Settings window: `ApplicationWindow` + `SplitView` (docked `Mica`
//! sidebar, auto-collapsing on `Compact`) + `ToolbarView` / `HeaderBar` +
//! `Clamp`-centered preferences pages.

use super::{Page, SettingsMsg, State, page, search, search_key};
use crate::keys::KeyPress;
use crate::metric::settings as m;
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::{SIZE, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{
    Edges, Element, InputEvent, Key, NodeKey, SizeClass, ViewContext, box_, col, icon, row, text,
};
use triton_kit::{
    ApplicationWindow, ButtonSize, ButtonTone, Clamp, IconButton, PreferencesGroup,
    ScrollAreaOptions, ScrollExtent, SearchField, SplitNavItem, SplitSidebarEntry, SplitView,
    StatusPage, WindowShortcuts, application_window, icon_button, list_row, list_row_text,
    preferences_group, scroll_area, search_field, split_view, status_page, with_alert_dialog,
};

pub(crate) fn nav_key(page: Page) -> NodeKey {
    NodeKey::named(&format!("settings-nav-{}", page.name()))
}

pub(crate) fn view(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (width, _height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);
    let narrow = ctx.size_class() == SizeClass::Compact;
    let theme = &state.theme;

    let sidebar_header = box_()
        .w_full()
        .p(Edges::xy(SPACE[2], SPACE[2]))
        .child(search_field(
            theme,
            ctx.interaction,
            &settings.query,
            SearchField {
                key: search_key(),
                placeholder: "Search settings".to_owned(),
                keycap_hint: None,
                on_clear: None,
                on_event: None,
            },
        ));

    let mut entries: Vec<SplitSidebarEntry<ShellMessage>> = Vec::new();
    let mut group = "";
    for page in Page::ALL {
        if page.group() != group {
            group = page.group();
            entries.push(SplitSidebarEntry::Section(group.to_owned()));
        }
        let selected = !narrow && !settings.searching() && settings.page == page;
        entries.push(SplitSidebarEntry::Nav(
            SplitNavItem::new(
                nav_key(page),
                page.title(),
                selected,
                ClickHandler::new(move || ShellMessage::Settings(SettingsMsg::Show(page))),
            )
            .icon(page.icon()),
        ));
    }

    let pane_w = if narrow {
        width
    } else {
        (width - m::SIDEBAR).max(320.0)
    };
    let content = pane_view(settings, narrow, pane_w, state, ctx);

    let split = split_view(
        theme,
        ctx,
        SplitView::new("settings-split", entries, content)
            .sidebar_width(m::SIDEBAR)
            .sidebar_header(sidebar_header)
            .compact_show_content(narrow.then_some(!settings.browsing))
            .on_compact_back(ClickHandler::new(|| {
                ShellMessage::Settings(SettingsMsg::Browse)
            })),
    );

    let body = box_()
        .id(NodeKey::named("settings"))
        .w_full()
        .h_full()
        .on_surface_key(move |event: &InputEvent| {
            let press = KeyPress::from_event(event)?;
            Some(ShellMessage::Settings(SettingsMsg::Key(press, narrow)))
        })
        .child(split);
    let body = match page::modal(settings, state) {
        Some(dialog) => with_alert_dialog(body, true, dialog, theme, ctx),
        None => body,
    };

    application_window(
        theme,
        ctx,
        ApplicationWindow::new("settings-window", body)
            .resize_handles(false)
            .shortcuts(WindowShortcuts {
                fullscreen_f11: false,
                quit_ctrl_q: false,
                close_ctrl_w: false,
            }),
    )
}

fn pane_view(
    settings: &State,
    narrow: bool,
    pane: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let content_w = (pane - 2.0 * m::PAD).clamp(240.0, m::CONTENT);

    let scroll_key_str = if settings.searching() {
        "settings-results".to_owned()
    } else {
        format!(
            "settings-page-{}{}",
            settings.page.name(),
            page::scroll_suffix(settings)
        )
    };
    let scroll_key = NodeKey::named(&scroll_key_str);

    let mut column = col().w_full().gap(m::GAP);
    if narrow {
        column = column.child(
            row().child(icon_button(
                theme,
                ctx.widgets(),
                IconButton::new("settings-back", Icon::ArrowBack)
                    .tone(ButtonTone::Veil)
                    .size(ButtonSize::M)
                    .on_click(ClickHandler::new(|| {
                        ShellMessage::Settings(SettingsMsg::Browse)
                    })),
            )),
        );
    }

    if settings.searching() {
        column = column.child(results(settings, state));
    } else {
        let heading = page::subpage_header(settings, state, ctx).unwrap_or_else(|| {
            text(
                settings.page.title(),
                TypeStyle::HEADLINE_M,
                theme.scheme.on_surface,
            )
            .p(Edges::new(0.0, m::ROW_PAD, 2.0, m::ROW_PAD))
        });
        column = column
            .child(heading)
            .children(page::body(settings, state, content_w, ctx));
    }

    let clamped = Clamp::new(column)
        .max_width(m::CONTENT)
        .padding_x(m::PAD)
        .build()
        .py(m::PAD);

    scroll_area(
        triton_kit::ScrollArea {
            key: scroll_key,
            extent: ScrollExtent::Fill,
            options: ScrollAreaOptions::default(),
        },
        theme,
        ctx.widgets(),
        [clamped],
    )
}

fn results(settings: &State, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let found = search(&settings.query.value);
    if found.is_empty() {
        return status_page(
            theme,
            StatusPage::new("No settings found")
                .icon(Icon::Search)
                .description("Try a different search")
                .compact(true),
        );
    }
    let rows: Vec<Element<ShellMessage>> = found
        .into_iter()
        .map(|hit| {
            let page = hit.page;
            let subpage = hit.subpage.clone();
            list_row(
                triton_kit::ListRow {
                    key: Some(NodeKey::named(&format!("settings-hit-{}", hit.title))),
                    selected: false,
                    on_click: Some(ClickHandler::new(move || {
                        ShellMessage::Settings(SettingsMsg::ShowAt(page, subpage.clone()))
                    })),
                    below: None,
                },
                theme,
                [
                    icon(
                        page.icon(),
                        IconStyle::Outlined,
                        SIZE.icon_m,
                        theme.scheme.on_surface_variant,
                    ),
                    list_row_text(hit.title, Some(page.title()), false, theme),
                ],
            )
        })
        .collect();
    preferences_group(theme, PreferencesGroup::new().rows(rows))
}

/// Whether `press` closes the window.
pub(crate) fn closes(press: &KeyPress) -> bool {
    press.ctrl && matches!(press.key, Key::Char('w' | 'W' | 'q' | 'Q'))
}
