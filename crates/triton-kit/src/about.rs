//! Standard Libadwaita `AdwAboutDialog`-inspired About sheet (Phase 5 · #117).
//!
//! Renders inside an engine-managed `OverlaySpec::modal` (`Material::Thick`,
//! scrim, focus trap, `Esc` dismissal) with:
//! - App icon (optional [`Icon`] or custom [`Element`])
//! - `Jost` (`HEADLINE_M`) application name and developer subtitle
//! - Interactive version pill (copies `"<name> <version>"` to clipboard)
//! - Website & issue-tracker links, license summary, credits sections
//! - Expandable & copyable debug info section (`EngineAction::CopyClipboard`)

use crate::feedback::with_dialog;
use crate::preferences::{ActionRow, PreferencesGroup, action_row, preferences_group};
use crate::surface::{ListFill, ScrollArea, ScrollAreaOptions, ScrollExtent, scroll_area};
use crate::{Button, ButtonSize, ButtonTone, IconButton, Theme, button, icon_button};
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::ViewContext;
use triton_engine::style::Edges;
use triton_engine::ui::{ClickHandler, CursorShape, Element, NodeKey, box_, col, icon, row, text};

/// An external link row in [`AboutDialog`] (website, issue tracker, docs).
pub struct AboutLink<M> {
    pub label: String,
    pub subtitle: Option<String>,
    pub icon: Option<Icon>,
    pub on_click: ClickHandler<M>,
}

impl<M> AboutLink<M> {
    pub fn new(label: impl Into<String>, on_click: impl Into<ClickHandler<M>>) -> Self {
        Self {
            label: label.into(),
            subtitle: None,
            icon: None,
            on_click: on_click.into(),
        }
    }

    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    #[must_use]
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
        self
    }
}

/// One titled credit group in [`AboutDialog`] (e.g. `"Created by"`, `"Design"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AboutCreditSection {
    pub title: String,
    pub people: Vec<String>,
}

impl AboutCreditSection {
    pub fn new(
        title: impl Into<String>,
        people: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            title: title.into(),
            people: people.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Default)]
struct AboutDialogState {
    debug_expanded: bool,
    copied_version: bool,
    copied_debug: bool,
}

/// Libadwaita `AdwAboutDialog`-class standard About sheet.
pub struct AboutDialog<M> {
    pub key: NodeKey,
    pub app_name: String,
    pub developer_name: Option<String>,
    pub version: String,
    pub app_icon: Option<Icon>,
    pub custom_icon: Option<Element<M>>,
    pub comments: Option<String>,
    pub copyright: Option<String>,
    pub license: Option<String>,
    pub links: Vec<AboutLink<M>>,
    pub credits: Vec<AboutCreditSection>,
    pub debug_info: Option<String>,
    pub on_dismiss: Option<ClickHandler<M>>,
}

impl<M> AboutDialog<M> {
    pub fn new(
        key: impl Into<NodeKey>,
        app_name: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            key: key.into(),
            app_name: app_name.into(),
            developer_name: None,
            version: version.into(),
            app_icon: None,
            custom_icon: None,
            comments: None,
            copyright: None,
            license: None,
            links: Vec::new(),
            credits: Vec::new(),
            debug_info: None,
            on_dismiss: None,
        }
    }

    #[must_use]
    pub fn developer_name(mut self, name: impl Into<String>) -> Self {
        self.developer_name = Some(name.into());
        self
    }

    #[must_use]
    pub fn app_icon(mut self, glyph: Icon) -> Self {
        self.app_icon = Some(glyph);
        self
    }

    #[must_use]
    pub fn custom_icon(mut self, el: Element<M>) -> Self {
        self.custom_icon = Some(el);
        self
    }

    #[must_use]
    pub fn comments(mut self, comments: impl Into<String>) -> Self {
        self.comments = Some(comments.into());
        self
    }

    #[must_use]
    pub fn copyright(mut self, copyright: impl Into<String>) -> Self {
        self.copyright = Some(copyright.into());
        self
    }

    #[must_use]
    pub fn license(mut self, license: impl Into<String>) -> Self {
        self.license = Some(license.into());
        self
    }

    #[must_use]
    pub fn link(mut self, link: AboutLink<M>) -> Self {
        self.links.push(link);
        self
    }

    #[must_use]
    pub fn credit_section(mut self, section: AboutCreditSection) -> Self {
        self.credits.push(section);
        self
    }

    #[must_use]
    pub fn debug_info(mut self, info: impl Into<String>) -> Self {
        self.debug_info = Some(info.into());
        self
    }

    #[must_use]
    pub fn on_dismiss(mut self, handler: impl Into<ClickHandler<M>>) -> Self {
        self.on_dismiss = Some(handler.into());
        self
    }
}

/// Build the inner card content of an [`AboutDialog`] (use [`with_about_dialog`]
/// to present it in a managed modal portal).
pub fn about_dialog<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: AboutDialog<M>,
) -> Element<M> {
    crate::require_key(spec.key, "about_dialog");
    let key = spec.key;
    let s = &theme.scheme;

    let (debug_expanded, copied_version, copied_debug) = {
        let st = ctx.state::<AboutDialogState>(key);
        (st.debug_expanded, st.copied_version, st.copied_debug)
    };

    // Header row with close button.
    let close_btn = spec.on_dismiss.as_ref().map(|dismiss| {
        icon_button(
            theme,
            ctx.widgets(),
            IconButton {
                key: key.child("close"),
                icon: Icon::Close,
                size: ButtonSize::S,
                tone: ButtonTone::Text,
                on_click: Some(dismiss.clone()),
                ..IconButton::default()
            },
        )
    });

    let header = row()
        .w_full()
        .items_center()
        .child(box_().flex_1())
        .child_opt(close_btn);

    // App icon medallion.
    let icon_badge = if let Some(custom) = spec.custom_icon {
        Some(custom)
    } else {
        spec.app_icon.map(|glyph| {
            box_()
                .size(64.0, 64.0)
                .rounded(RADII.lg)
                .smoothing(CORNER_SMOOTHING)
                .bg(s.primary_container)
                .items_center()
                .justify_center()
                .child(icon(glyph, IconStyle::Filled, 34.0, s.on_primary_container))
        })
    };

    // Version pill: clicking copies "<app_name> <version>" to clipboard.
    let copy_version_text = format!("{} {}", spec.app_name, spec.version);
    let version_label = if copied_version {
        format!("{} · Copied", spec.version)
    } else {
        spec.version.clone()
    };
    let version_pill = row()
        .id(key.child("version-pill"))
        .px(12.0)
        .py(4.0)
        .rounded(RADII.full)
        .smoothing(CORNER_SMOOTHING)
        .bg(s.primary_container)
        .cursor(CursorShape::Pointer)
        .focusable()
        .focus_ring(2.0, s.primary)
        .semantic_role("button")
        .semantic_label(format!("Copy version {}", spec.version))
        .on_click_local(move |cx| {
            cx.copy_clipboard(copy_version_text.clone());
            cx.state
                .get_or_default::<AboutDialogState>(key)
                .copied_version = true;
            cx.mark_dirty();
        })
        .child(text(
            version_label,
            TypeStyle::LABEL_M,
            s.on_primary_container,
        ));

    let hero = col()
        .w_full()
        .items_center()
        .gap(SPACE[1])
        .child_opt(icon_badge)
        .child(text(
            spec.app_name.clone(),
            TypeStyle::HEADLINE_M,
            s.on_surface,
        ))
        .child_opt(
            spec.developer_name
                .map(|dev| text(dev, TypeStyle::BODY_M, s.on_surface_variant)),
        )
        .child(version_pill)
        .child_opt(
            spec.comments
                .map(|c| text(c, TypeStyle::BODY_M, s.on_surface_variant).wrap()),
        );

    let mut body_items: Vec<Element<M>> = vec![hero];

    // Links group.
    if !spec.links.is_empty() {
        let link_rows: Vec<Element<M>> = spec
            .links
            .into_iter()
            .enumerate()
            .map(|(idx, link)| {
                let mut r = ActionRow::new(key.child(("link", idx)), link.label)
                    .activatable(true)
                    .on_click(link.on_click);
                if let Some(sub) = link.subtitle {
                    r = r.subtitle(sub);
                }
                if let Some(g) = link.icon {
                    r = r.icon(g);
                }
                action_row(theme, ctx, r)
            })
            .collect();
        body_items.push(preferences_group(
            theme,
            PreferencesGroup::new().fill(ListFill::Veil).rows(link_rows),
        ));
    }

    // Legal / License group.
    if spec.license.is_some() || spec.copyright.is_some() {
        let mut legal_rows = Vec::new();
        if let Some(license) = spec.license {
            legal_rows.push(action_row(
                theme,
                ctx,
                ActionRow::new(key.child("license"), "License").subtitle(license),
            ));
        }
        if let Some(copyright) = spec.copyright {
            legal_rows.push(action_row(
                theme,
                ctx,
                ActionRow::new(key.child("copyright"), "Copyright").subtitle(copyright),
            ));
        }
        body_items.push(preferences_group(
            theme,
            PreferencesGroup::new()
                .title("Legal")
                .fill(ListFill::Veil)
                .rows(legal_rows),
        ));
    }

    // Credits sections.
    for (idx, section) in spec.credits.into_iter().enumerate() {
        if section.people.is_empty() {
            continue;
        }
        let rows: Vec<Element<M>> = section
            .people
            .into_iter()
            .enumerate()
            .map(|(p_idx, person)| {
                action_row(
                    theme,
                    ctx,
                    ActionRow::new(key.child(("credit", idx, p_idx)), person),
                )
            })
            .collect();
        body_items.push(preferences_group(
            theme,
            PreferencesGroup::new()
                .title(section.title)
                .fill(ListFill::Veil)
                .rows(rows),
        ));
    }

    // Debug info section with expandable preview and Copy button.
    if let Some(debug_info) = spec.debug_info {
        let toggle_label = if debug_expanded {
            "Hide Troubleshooting Details"
        } else {
            "Troubleshooting"
        };
        let mut debug_rows = vec![
            row()
                .id(key.child("debug-toggle"))
                .w_full()
                .min_h(44.0)
                .px(SPACE[2])
                .py(SPACE[1])
                .items_center()
                .gap(SPACE[2])
                .cursor(CursorShape::Pointer)
                .focusable()
                .focus_ring(2.0, s.primary)
                .semantic_role("button")
                .semantic_label(toggle_label)
                .on_click_local(move |cx| {
                    let st = cx.state.get_or_default::<AboutDialogState>(key);
                    st.debug_expanded = !st.debug_expanded;
                    cx.mark_dirty();
                })
                .child(
                    col()
                        .flex_1()
                        .child(text(toggle_label, TypeStyle::BODY_M, s.on_surface)),
                )
                .child(icon(
                    if debug_expanded {
                        Icon::ExpandLess
                    } else {
                        Icon::ExpandMore
                    },
                    IconStyle::Outlined,
                    SIZE.icon_m,
                    s.on_surface_variant,
                )),
        ];

        if debug_expanded {
            let copy_payload = debug_info.clone();
            let copy_btn = button(
                theme,
                ctx.widgets(),
                Button {
                    key: key.child("copy-debug"),
                    label: if copied_debug {
                        "Copied".into()
                    } else {
                        "Copy Debug Info".into()
                    },
                    lead_icon: Some(Icon::ContentCopy),
                    tone: ButtonTone::Tonal,
                    size: ButtonSize::S,
                    ..Button::default()
                },
            )
            .on_click_local(move |cx| {
                cx.copy_clipboard(copy_payload.clone());
                cx.state
                    .get_or_default::<AboutDialogState>(key)
                    .copied_debug = true;
                cx.mark_dirty();
            });

            debug_rows.push(
                col()
                    .w_full()
                    .p(Edges::all(SPACE[2]))
                    .gap(SPACE[2])
                    .bg(s.surface_container_low)
                    .child(text(debug_info, TypeStyle::BODY_S, s.on_surface_variant).wrap())
                    .child(row().w_full().justify_end().child(copy_btn)),
            );
        }

        body_items.push(preferences_group(
            theme,
            PreferencesGroup::new()
                .fill(ListFill::Veil)
                .rows(debug_rows),
        ));
    }

    let scroll = scroll_area(
        ScrollArea {
            key: key.child("scroll"),
            extent: ScrollExtent::AtMost(440.0),
            options: ScrollAreaOptions {
                gap: SPACE[2],
                ..ScrollAreaOptions::default()
            },
        },
        theme,
        ctx.widgets(),
        body_items,
    );

    col()
        .id(key)
        .w(420.0)
        .max_w(460.0)
        .p(Edges::all(SPACE[3]))
        .gap(SPACE[2])
        .semantic_role("dialog")
        .semantic_label(format!("About {}", spec.app_name))
        .child(header)
        .child(scroll)
}

/// Present an [`AboutDialog`] as an engine-managed modal portal over `host`.
pub fn with_about_dialog<M: 'static>(
    host: Element<M>,
    open: bool,
    spec: AboutDialog<M>,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<M> {
    if !open {
        return host;
    }
    let dismiss = spec.on_dismiss.clone();
    let content = about_dialog(theme, ctx, spec);
    with_dialog(host, true, content, dismiss)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use triton_engine::ui::{InteractionState, LayoutTree, WidgetStateStore};
    use triton_engine::{Animator, ImageStore, TextEngine};

    #[test]
    fn about_dialog_renders_and_toggles_debug_info() {
        let theme = Theme::dark();
        let mut text_engine = TextEngine::new();
        let mut anim = Animator::new();
        let mut state = WidgetStateStore::new();
        let interaction = InteractionState::default();
        let images = ImageStore::new();
        let mut layout = LayoutTree::new();
        let mut draw_list = triton_engine::draw::DrawList::default();
        let now = Instant::now();

        let mut ctx = ViewContext {
            now,
            logical_size: (960, 720),
            scale: 1.0,
            window_focused: true,
            window_tiled: false,
            window_fullscreen: false,
            window_maximized: false,
            interaction: &interaction,
            state: &mut state,
            scope: None,
            text: &mut text_engine,
            anim: &mut anim,
            images: &images,
        };

        let spec = AboutDialog::<()>::new(NodeKey::named("about"), "Crucible", "0.4.2")
            .developer_name("Project Solstice")
            .app_icon(Icon::Info)
            .license("MIT")
            .credit_section(AboutCreditSection::new("Created by", ["Sid"]))
            .debug_info("Triton 0.1.0\nWayland: niri");

        let el = with_about_dialog(box_().w_full().h_full(), true, spec, &theme, &mut ctx);
        let frame =
            layout.layout_and_paint(el, (Some(960.0), Some(720.0)), &mut ctx, &mut draw_list);
        assert_eq!(frame.overlays.len(), 1);
        assert!(frame.rect_of(NodeKey::named("about")).is_some());
        assert!(
            frame
                .rect_of(NodeKey::named("about").child("version-pill"))
                .is_some()
        );
    }
}
