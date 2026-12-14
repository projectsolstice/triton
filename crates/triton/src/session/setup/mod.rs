//! Shared centered single-column Material 3 Futura chrome for Mercury's
//! standalone setup flows: the Live ISO Installer (`triton installer`) and
//! First-Boot OOBE (`triton oobe`).
//!
//! Inspired by GNOME Initial Setup, macOS Setup Assistant, and Dakota's
//! guided wizard: one focused column, minimal top step pills, expressive
//! `Jost` display headings, generous whitespace, and Triton's wallpaper
//! backdrop + power menu.

use std::path::Path;

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE};
use triton_design::typography::{TypeStyle, Weight};
use triton_engine::ui::ClickHandler;
use triton_engine::{
    Edges, Element, FontSpec, InputEvent, NodeKey, ViewContext, box_, col, icon, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, ListFill, PillStatus, ScrollAreaOptions, ScrollExtent,
    SearchField, TagSize, TextInputState, Theme, button, list_group, list_row, list_row_text,
    panel, scroll_area, search_field, tag,
};

use crate::keys::KeyPress;
use crate::metric::settings as sm;
use crate::session::face;
use crate::theme::backdrop::{self, Backdrop};

/// Focused single-column floating card dimensions (clamped to smaller outputs).
pub const CARD_WIDTH: f32 = 620.0;
pub const CARD_HEIGHT: f32 = 680.0;
/// Content pane inner horizontal padding.
pub const STAGE_PAD_X: f32 = 36.0;
/// Content pane inner vertical padding.
pub const STAGE_PAD_Y: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerTone {
    Info,
    Warning,
    Error,
}

/// Read the OS display name from `/etc/os-release` (`NAME=...`), falling back
/// to `"Mercury"` in `--mock` mode or when absent.
pub fn os_name(mock: bool) -> String {
    if mock {
        return "Mercury".to_owned();
    }
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| parse_os_name(&text))
        .unwrap_or_else(|| "Mercury".to_owned())
}

fn parse_os_name(os_release: &str) -> Option<String> {
    for line in os_release.lines() {
        let trimmed = line.trim();
        if let Some(raw) = trimmed.strip_prefix("NAME=") {
            let unquoted = raw.trim();
            let clean = unquoted
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| {
                    unquoted
                        .strip_prefix('\'')
                        .and_then(|s| s.strip_suffix('\''))
                })
                .unwrap_or(unquoted)
                .trim();
            if !clean.is_empty() {
                return Some(clean.to_owned());
            }
        }
    }
    None
}

/// Prefer the saved accent so the live installer can skip decoding the picture.
pub(crate) fn load_theme() -> Theme {
    let dir = Path::new(backdrop::GREETER_DIR);
    backdrop::kept_theme(dir).unwrap_or_else(|| setup_backdrop(dir).0)
}

pub(crate) fn load_theme_and_backdrop() -> (Theme, Backdrop) {
    setup_backdrop(Path::new(backdrop::GREETER_DIR))
}

/// Before the first login there is no shell cache. The image can still
/// supply the greeter's wallpaper as a symlink to a system background.
fn setup_backdrop(dir: &Path) -> (Theme, Backdrop) {
    let wallpaper = dir.join("wallpaper");
    let path = wallpaper.is_file().then_some(wallpaper.as_path());
    let (theme, backdrop) = backdrop::initial(&[dir], path, false);
    (theme.unwrap_or_default(), backdrop)
}

/// Optional step progress indicator shown in the card's top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepProgress {
    pub current: usize,
    pub total: usize,
}

/// What a setup screen renders inside the shared centered single-column chrome.
pub struct SetupShell<'a, M> {
    pub root_key: &'static str,
    pub mock: bool,
    pub progress: Option<StepProgress>,
    pub hero_icon: Option<Icon>,
    pub centered_header: bool,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub error: Option<&'a str>,
    pub on_key: Box<dyn Fn(KeyPress) -> M>,
    pub on_backdrop_click: Option<ClickHandler<M>>,
    pub power: Option<face::Power<'a, M>>,
    pub body: Option<Element<M>>,
    pub footer_left: Vec<Element<M>>,
    pub footer_right: Vec<Element<M>>,
}

/// Minimal pill/dot step indicator: active step elongated in `primary`,
/// completed dots tinted in `primary`, upcoming dots muted.
fn step_dots<M>(theme: &Theme, progress: StepProgress) -> Element<M> {
    let s = &theme.scheme;
    let dots = (0..progress.total).map(|idx| {
        let (w, color) = if idx == progress.current {
            (22.0, s.primary)
        } else if idx < progress.current {
            (6.0, s.primary.with_alpha(0.55))
        } else {
            (6.0, s.outline_variant.with_alpha(0.45))
        };
        box_().size(w, 6.0).rounded(RADII.full).bg(color)
    });
    row().items_center().gap(6.0).children(dots)
}

/// Build the shared single-column Material 3 Futura setup content: quiet top
/// chrome with step pills, expressive `Jost` heading, scrollable body,
/// and bottom action bar.
fn setup_pane<M: Clone + 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    shell: SetupShell<'_, M>,
    width: f32,
    height: f32,
) -> Element<M> {
    let s = &theme.scheme;
    let root_key = shell.root_key;

    let mut header = col().w_full().gap(6.0);
    if shell.centered_header {
        header = header.items_center();
    }
    if let Some(hero) = shell.hero_icon {
        let badge = box_()
            .size(56.0, 56.0)
            .rounded(RADII.xl)
            .smoothing(CORNER_SMOOTHING)
            .bg(s.primary_container)
            .items_center()
            .justify_center()
            .child(icon(hero, IconStyle::Filled, 28.0, s.on_primary_container));
        header = header.child(box_().p(Edges::new(4.0, 0.0, 6.0, 0.0)).child(badge));
    }
    let title_style = if shell.centered_header {
        TypeStyle::DISPLAY
    } else {
        TypeStyle::HEADLINE_L
    };
    header = header.child(text(
        shell.title.to_owned(),
        FontSpec::from_type_style(title_style).weight(Weight::Semibold),
        s.on_surface,
    ));
    if !shell.subtitle.is_empty() {
        header = header.child(text(
            shell.subtitle.to_owned(),
            FontSpec::from_type_style(TypeStyle::BODY_M),
            s.on_surface_variant,
        ));
    }

    let mut stage = col()
        .size(width, height)
        .bg(s.surface)
        .p(Edges::new(STAGE_PAD_Y, STAGE_PAD_X, 22.0, STAGE_PAD_X))
        .gap(18.0);
    let progress = shell.progress.filter(|step| step.total > 1);
    if shell.mock || progress.is_some() {
        let mut bar = row().w_full().items_center();
        if shell.mock {
            bar = bar.child(tag("Mock", None, PillStatus::Attention, TagSize::S, theme));
        }
        if let Some(step) = progress {
            bar = bar.child(row().flex_1().justify_end().child(step_dots(theme, step)));
        }
        stage = stage.child(bar);
    }
    if shell.body.is_none() && shell.error.is_none() {
        stage = stage.child(col().w_full().flex_1().justify_center().child(header));
    } else {
        let mut stage_items = Vec::new();
        if let Some(err) = shell.error {
            stage_items.push(info_banner(
                theme,
                Icon::Error,
                BannerTone::Error,
                err,
                None,
            ));
        }
        stage_items.extend(shell.body);

        let body_scroll = scroll_area(
            triton_kit::ScrollArea {
                key: NodeKey::named(root_key).child("body-scroll"),
                extent: ScrollExtent::Fill,
                options: ScrollAreaOptions {
                    gap: 16.0,
                    bleed: STAGE_PAD_X,
                    ..ScrollAreaOptions::default()
                },
            },
            theme,
            ctx.widgets(),
            stage_items,
        );

        stage = stage.child(header).child(body_scroll);
    }

    if !shell.footer_left.is_empty() || !shell.footer_right.is_empty() {
        let left = row().items_center().gap(8.0).children(shell.footer_left);
        let right = row().items_center().gap(10.0).children(shell.footer_right);
        let footer = row()
            .w_full()
            .items_center()
            .justify_between()
            .p(Edges::new(12.0, 0.0, 0.0, 0.0))
            .child(left)
            .child(right);
        stage = stage
            .child(
                box_()
                    .w_full()
                    .h(1.0)
                    .bg(s.outline_variant.with_alpha(0.25)),
            )
            .child(footer);
    }

    stage
}

/// Render the centered single-column setup UI filling an xdg-shell window
/// (used by `triton installer` inside the live desktop session).
pub(crate) fn setup_window<M: Clone + 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    mut shell: SetupShell<'_, M>,
) -> Element<M> {
    let s = &theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);
    let root_key = shell.root_key;
    let pane_w = CARD_WIDTH.min(width);
    let on_key = std::mem::replace(&mut shell.on_key, Box::new(|_| unreachable!()));
    let pane = setup_pane(theme, ctx, shell, pane_w, height);

    box_()
        .id(NodeKey::named(root_key))
        .size(width, height)
        .bg(s.surface)
        .items_center()
        .justify_center()
        .on_surface_key(move |event| KeyPress::from_event(event).map(&on_key))
        .child(pane)
}

/// Render the fullscreen dimmed wallpaper backdrop with Triton's centered
/// single-column setup card and optional power menu (used by `triton oobe`).
pub(crate) fn setup_screen<M: Clone + 'static>(
    theme: &Theme,
    backdrop: &Backdrop,
    ctx: &mut ViewContext<'_>,
    mut shell: SetupShell<'_, M>,
) -> Element<M> {
    let s = &theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);
    let root_key = shell.root_key;
    let enter = face::ui_presence(ctx, root_key, true);
    let card_w = CARD_WIDTH.min((width - 64.0).max(460.0));
    let card_h = CARD_HEIGHT.min((height - 64.0).max(460.0));
    let on_key = std::mem::replace(&mut shell.on_key, Box::new(|_| unreachable!()));
    let on_backdrop_click = shell.on_backdrop_click.take();
    let power = shell.power.take();
    let pane = setup_pane(theme, ctx, shell, card_w, card_h);

    let mut root = box_()
        .id(NodeKey::named(root_key))
        .size(width, height)
        .bg(s.surface)
        .on_surface_key(move |event| KeyPress::from_event(event).map(&on_key));
    if let Some(click) = on_backdrop_click {
        root = root.on_click(click);
    }

    let root = backdrop.dimmed(root, 0.20, width, height);

    let sheet = panel(Material::Solid, RADII.sm, theme)
        .size(card_w, card_h)
        .clip()
        .shadow(ShadowToken::FLOATING_LARGE)
        .border(1.0, s.outline_variant.with_alpha(0.38))
        .child(pane);

    let centered = box_()
        .size(width, height)
        .items_center()
        .justify_center()
        .child(face::arrive_depth(sheet, enter, (0.04, 0.88), 14.0, 0.97));

    let root = root.child(centered);
    if let Some(power_spec) = power {
        face::power(root, theme, power_spec, height, enter)
    } else {
        root
    }
}

/// One candidate row inside an expanded [`searchable_picker`].
pub struct PickerMatch<M> {
    pub key: NodeKey,
    pub label: String,
    pub supporting: Option<String>,
    pub selected: bool,
    pub on_click: ClickHandler<M>,
}

pub type SearchKeyHandler<M> = Box<dyn Fn(&InputEvent) -> Option<M>>;

/// Configuration for an expandable searchable dropdown row inside a
/// `list_group(ListFill::Container, ...)`.
pub struct SearchablePicker<'a, M> {
    pub button_key: NodeKey,
    pub search_key: NodeKey,
    pub icon: Icon,
    pub label: &'a str,
    pub current: &'a str,
    pub open: bool,
    pub placeholder: &'a str,
    pub query: &'a TextInputState,
    pub on_toggle: ClickHandler<M>,
    pub on_search_event: SearchKeyHandler<M>,
    pub matches: Vec<PickerMatch<M>>,
}

/// Settings-grammar searchable picker row: displays the current value with a
/// tonal `Change` / `Done` button, and when open expands a `search_field` plus
/// a raised `list_group` of matching choices directly beneath.
pub(crate) fn searchable_picker<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: SearchablePicker<'_, M>,
) -> Element<M> {
    let s = &theme.scheme;
    let toggle = button(
        theme,
        ctx.widgets(),
        Button::new(spec.button_key, if spec.open { "Done" } else { "Change" })
            .tone(ButtonTone::Tonal)
            .size(ButtonSize::S)
            .on_click(spec.on_toggle),
    );

    let line = row()
        .min_h(sm::ROW_HEIGHT)
        .py(sm::HEADING_GAP)
        .gap(sm::ROW_GAP)
        .items_center()
        .child(icon(
            spec.icon,
            IconStyle::Outlined,
            SIZE.icon_m,
            s.on_surface,
        ))
        .child(row().flex_1().min_w(0.0).child(list_row_text(
            spec.label,
            Some(spec.current),
            false,
            theme,
        )))
        .child(toggle);

    let mut el = col().px(sm::ROW_PAD).child(line);

    if spec.open {
        let field = search_field(
            theme,
            ctx.interaction,
            spec.query,
            SearchField {
                key: spec.search_key,
                placeholder: spec.placeholder.to_owned(),
                keycap_hint: None,
                on_clear: None,
                on_event: Some(spec.on_search_event),
            },
        );
        let list_body = if spec.matches.is_empty() {
            text(
                "No matches",
                FontSpec::from_type_style(TypeStyle::BODY_S),
                s.on_surface_variant,
            )
        } else {
            let rows = spec.matches.into_iter().take(6).map(|m| {
                let trailing = m
                    .selected
                    .then(|| icon(Icon::CheckCircle, IconStyle::Filled, SIZE.icon_m, s.primary));
                list_row(
                    triton_kit::ListRow {
                        key: Some(m.key),
                        selected: m.selected,
                        on_click: Some(m.on_click),
                        below: None,
                    },
                    theme,
                    [list_row_text(
                        &m.label,
                        m.supporting.as_deref(),
                        m.selected,
                        theme,
                    )]
                    .into_iter()
                    .chain(trailing),
                )
            });
            list_group(ListFill::Raised, theme, rows)
        };
        let below = col()
            .p(Edges::new(0.0, 0.0, sm::ROW_PAD, 0.0))
            .gap(sm::HEADING_GAP)
            .child(field)
            .child(list_body);
        el = el.child(below);
    }

    el
}

/// Key/value summary row inside a `list_group(ListFill::Container, ...)`.
pub fn summary_row<M: 'static>(
    theme: &Theme,
    key: NodeKey,
    row_icon: Icon,
    label: &str,
    value: &str,
) -> Element<M> {
    let s = &theme.scheme;
    list_row(
        triton_kit::ListRow {
            key: Some(key),
            selected: false,
            on_click: None,
            below: None,
        },
        theme,
        [
            icon(row_icon, IconStyle::Outlined, SIZE.icon_m, s.primary),
            list_row_text(label, None, false, theme),
            text(
                value.to_owned(),
                FontSpec::from_type_style(TypeStyle::BODY_M).weight(Weight::Medium),
                s.on_surface,
            ),
        ],
    )
}

/// Inline callout banner for info, warning, or error states.
pub fn info_banner<M>(
    theme: &Theme,
    banner_icon: Icon,
    tone: BannerTone,
    title: &str,
    detail: Option<&str>,
) -> Element<M> {
    let s = &theme.scheme;
    let (bg, fg) = match tone {
        BannerTone::Info => (s.secondary_container, s.on_secondary_container),
        BannerTone::Warning => (s.tertiary_container, s.on_tertiary_container),
        BannerTone::Error => (s.error_container, s.on_error_container),
    };
    let mut copy = col().gap(2.0).flex_1().min_w(0.0).child(text(
        title.to_owned(),
        FontSpec::from_type_style(TypeStyle::BODY_M).weight(Weight::Medium),
        fg,
    ));
    if let Some(detail) = detail {
        copy = copy.child(text(
            detail.to_owned(),
            FontSpec::from_type_style(TypeStyle::BODY_S),
            fg.with_alpha(0.86),
        ));
    }
    row()
        .w_full()
        .p(Edges::xy(16.0, 13.0))
        .gap(12.0)
        .items_center()
        .rounded(RADII.lg)
        .smoothing(CORNER_SMOOTHING)
        .bg(bg)
        .child(icon(banner_icon, IconStyle::Filled, 20.0, fg))
        .child(copy)
}

/// Monospace highlight box for recovery keys or MokManager passphrases.
pub fn mono_box<M>(theme: &Theme, value: &str) -> Element<M> {
    let s = &theme.scheme;
    box_()
        .w_full()
        .p(Edges::xy(18.0, 16.0))
        .rounded(RADII.lg)
        .smoothing(CORNER_SMOOTHING)
        .bg(s.surface_container_high)
        .border(1.0, s.outline_variant.with_alpha(0.45))
        .items_center()
        .justify_center()
        .child(text(
            value.to_owned(),
            FontSpec::from_type_style(TypeStyle::MONO).weight(Weight::Semibold),
            s.on_surface,
        ))
}

/// One slice of a visual disk partition bar (Calamares / Anaconda style).
#[derive(Debug, Clone)]
pub struct PartitionSlice {
    pub label: String,
    pub bytes: u64,
    pub tone: SliceTone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliceTone {
    Primary,
    Secondary,
    Tertiary,
    Neutral,
}

/// Visual horizontal partition bar with a compact legend underneath.
pub fn partition_bar<M>(theme: &Theme, slices: &[PartitionSlice], total_bytes: u64) -> Element<M> {
    let s = &theme.scheme;
    let color_for = |tone: SliceTone| match tone {
        SliceTone::Primary => s.primary,
        SliceTone::Secondary => s.secondary,
        SliceTone::Tertiary => s.tertiary,
        SliceTone::Neutral => s.surface_container_highest,
    };

    let denom = total_bytes.max(1) as f32;
    let slice_gap = if slices.len() > 1 { 2.0 } else { 0.0 };
    let bar_slices: Vec<Element<M>> = if slices.is_empty() {
        vec![
            box_()
                .flex_grow(1.0)
                .h_full()
                .bg(s.surface_container_highest),
        ]
    } else {
        slices
            .iter()
            .map(|slice| {
                let weight = ((slice.bytes as f32) / denom).max(0.05);
                box_().flex_grow(weight).h_full().bg(color_for(slice.tone))
            })
            .collect()
    };

    let bar = row()
        .w_full()
        .h(12.0)
        .gap(slice_gap)
        .rounded(RADII.full)
        .clip()
        .bg(s.surface_container_high)
        .children(bar_slices);

    let legend: Element<M> = if slices.is_empty() {
        text(
            "Empty / unpartitioned drive",
            FontSpec::from_type_style(TypeStyle::BODY_S),
            s.on_surface_variant,
        )
    } else {
        let mut legend_rows = col().w_full().gap(4.0);
        for chunk in slices.iter().take(6).collect::<Vec<_>>().chunks(3) {
            let items = chunk.iter().map(|slice| {
                row()
                    .items_center()
                    .gap(6.0)
                    .child(
                        box_()
                            .size(8.0, 8.0)
                            .rounded(RADII.full)
                            .bg(color_for(slice.tone)),
                    )
                    .child(text(
                        format!("{} ({})", slice.label, format_bytes(slice.bytes)),
                        FontSpec::from_type_style(TypeStyle::BODY_S),
                        s.on_surface_variant,
                    ))
            });
            legend_rows =
                legend_rows.child(row().w_full().gap(16.0).items_center().children(items));
        }
        legend_rows
    };

    col().w_full().gap(8.0).child(bar).child(legend)
}

/// Evaluate password strength on a 0..=4 scale for the live strength bar.
pub fn password_strength(password: &str) -> (u8, &'static str) {
    if password.is_empty() {
        return (0, "");
    }
    let mut score: u8 = 0;
    if password.len() >= 6 {
        score += 1;
    }
    if password.len() >= 10 {
        score += 1;
    }
    let has_upper = password.chars().any(char::is_uppercase);
    let has_lower = password.chars().any(char::is_lowercase);
    let has_digit = password.chars().any(|c| c.is_ascii_digit());
    let has_symbol = password.chars().any(|c| !c.is_alphanumeric());
    if (has_upper && has_lower) || (has_digit && (has_upper || has_lower)) {
        score += 1;
    }
    if has_symbol || password.len() >= 14 {
        score += 1;
    }
    let score = score.max(1);
    let label = match score {
        1 => "Weak",
        2 => "Fair",
        3 => "Good",
        _ => "Strong",
    };
    (score, label)
}

/// Compact 4-segment Material 3 passphrase strength indicator.
pub fn strength_meter<M>(theme: &Theme, password: &str) -> Element<M> {
    let s = &theme.scheme;
    let (score, label) = password_strength(password);
    let active_color = match score {
        0 => s.surface_container_highest,
        1 => s.error,
        2 => s.tertiary,
        _ => s.primary,
    };
    let bars = (1..=4).map(|idx| {
        let fill = if idx <= score {
            active_color
        } else {
            s.surface_container_highest
        };
        box_().flex_grow(1.0).h(4.0).rounded(RADII.full).bg(fill)
    });
    row()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(row().flex_1().gap(6.0).children(bars))
        .child(box_().w(48.0).items_end().child(text(
            label.to_owned(),
            FontSpec::from_type_style(TypeStyle::LABEL_S).weight(Weight::Medium),
            if score == 0 {
                s.on_surface_variant
            } else {
                active_color
            },
        )))
}

/// Format byte sizes cleanly for disk selection cards (decimal SI units,
/// matching drive vendor labels).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1_000.0;
    const MB: f64 = 1_000_000.0;
    const GB: f64 = 1_000_000_000.0;
    const TB: f64 = 1_000_000_000_000.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.1} TB", b / TB)
    } else if b >= GB {
        let gb = b / GB;
        if gb >= 100.0 {
            format!("{gb:.0} GB")
        } else {
            format!("{gb:.1} GB")
        }
    } else if b >= MB {
        format!("{:.0} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_boot_uses_the_seeded_wallpaper_without_a_shell_cache() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(setup_backdrop(dir.path()).1, Backdrop::None));
        let picture = dir.path().join("background.png");
        ::image::RgbaImage::from_pixel(32, 16, ::image::Rgba([220, 90, 30, 255]))
            .save(&picture)
            .unwrap();
        std::os::unix::fs::symlink(&picture, dir.path().join("wallpaper")).unwrap();
        let (theme, backdrop) = setup_backdrop(dir.path());
        assert!(matches!(backdrop, Backdrop::Pending(_)));
        assert_eq!(
            theme.scheme.primary,
            backdrop::decode(&picture).unwrap().1.scheme.primary
        );
    }

    #[test]
    fn formats_disk_sizes_cleanly() {
        assert_eq!(format_bytes(512_000_000_000), "512 GB");
        assert_eq!(format_bytes(1_000_000_000_000), "1.0 TB");
        assert_eq!(format_bytes(64_000_000_000), "64.0 GB");
        assert_eq!(format_bytes(500_000_000), "500 MB");
    }

    #[test]
    fn parses_os_release_name() {
        assert_eq!(
            parse_os_name("NAME=\"Mercury Linux\"\nID=mercury\n"),
            Some("Mercury Linux".to_owned())
        );
        assert_eq!(parse_os_name("NAME=Mercury\n"), Some("Mercury".to_owned()));
        assert_eq!(parse_os_name("ID=fedora\n"), None);
    }
}
