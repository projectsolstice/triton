//! Triton's colours for Qt and KDE applications:
//! - A `qt6ct` `QPalette` (`qt6ct/colors/triton.conf`) aligned with Triton's
//!   surface ladder, including unfocused window settling on `inactive_colors`
//! - The colour groups of `kdeglobals` for KDE/Qt Flatpaks and Plasma apps
//!
//! Leaves widget layout, styles, and any user-configured Qt stylesheets intact.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use triton_design::color::{Color, Scheme};

use crate::util::fs_util;

const HEADER: &str = "# Written by triton. Changes here are overwritten.\n";

fn rgb(c: Color) -> [u8; 3] {
    [c.r, c.g, c.b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

#[derive(Clone, Copy)]
enum PaletteState {
    Active,
    Disabled,
    /// Unfocused window settling: dimmer text and neutral tonal highlight.
    Inactive,
}

/// One colour per `QPalette::ColorRole`, in Qt's order; qt6ct ignores a file
/// with any missing.
fn palette(s: &Scheme, state: PaletteState) -> String {
    let (text, highlight, highlighted_text, accent) = match state {
        PaletteState::Active => (
            s.on_surface,
            s.primary_container,
            s.on_primary_container,
            s.primary,
        ),
        PaletteState::Disabled => (s.outline, s.surface_container_high, s.outline, s.outline),
        PaletteState::Inactive => (
            s.on_surface_variant,
            s.surface_container_high,
            s.on_surface,
            s.secondary_container,
        ),
    };
    [
        text,                        // WindowText
        s.surface_container_high,    // Button
        s.surface_container_highest, // Light
        s.surface_container_high,    // Midlight
        s.surface_container_lowest,  // Dark
        s.surface_container_low,     // Mid
        text,                        // Text
        s.primary,                   // BrightText
        text,                        // ButtonText
        s.surface_container_low,     // Base
        s.surface,                   // Window
        Color::BLACK,                // Shadow
        highlight,                   // Highlight
        highlighted_text,            // HighlightedText
        s.primary,                   // Link
        s.tertiary,                  // LinkVisited
        s.surface_container,         // AlternateBase
        Color::BLACK,                // NoRole
        s.surface_container_high,    // ToolTipBase
        s.on_surface,                // ToolTipText
        s.on_surface_variant,        // PlaceholderText
        accent,                      // Accent
    ]
    .map(|c| {
        let [r, g, b] = rgb(c);
        format!("#ff{r:02x}{g:02x}{b:02x}")
    })
    .join(", ")
}

fn qt6ct_colors(s: &Scheme) -> String {
    format!(
        "{HEADER}[ColorScheme]\nactive_colors={}\ndisabled_colors={}\ninactive_colors={}\n",
        palette(s, PaletteState::Active),
        palette(s, PaletteState::Disabled),
        palette(s, PaletteState::Inactive),
    )
}

type Group = (String, Vec<(&'static str, String)>);

fn kde_groups(s: &Scheme) -> Vec<Group> {
    let value = |c: Color| {
        let [r, g, b] = rgb(c);
        format!("{r},{g},{b}")
    };
    // Aligned with Triton's 5-level surface ladder.
    let sets = [
        ("Window", s.surface, s.surface_container, s.on_surface),
        (
            "View",
            s.surface_container_low,
            s.surface_container,
            s.on_surface,
        ),
        (
            "Button",
            s.surface_container_high,
            s.surface_container,
            s.on_surface,
        ),
        ("Header", s.surface, s.surface_container_low, s.on_surface),
        ("Tooltip", s.surface_container_high, s.surface, s.on_surface),
        (
            "Complementary",
            s.surface_container_low,
            s.surface_container,
            s.on_surface,
        ),
        (
            "Selection",
            s.primary_container,
            s.primary_container,
            s.on_primary_container,
        ),
    ];
    let mut groups: Vec<Group> = sets
        .into_iter()
        .map(|(name, background, alternate, text)| {
            let selected = name == "Selection";
            let or_text = |c| value(if selected { text } else { c });
            let keys = vec![
                ("BackgroundNormal", value(background)),
                ("BackgroundAlternate", value(alternate)),
                ("ForegroundNormal", value(text)),
                ("ForegroundInactive", or_text(s.on_surface_variant)),
                ("ForegroundActive", or_text(s.primary)),
                ("ForegroundLink", or_text(s.primary)),
                ("ForegroundVisited", or_text(s.tertiary)),
                ("ForegroundNegative", or_text(s.error)),
                ("ForegroundNeutral", or_text(s.tertiary)),
                ("ForegroundPositive", or_text(s.secondary)),
                ("DecorationFocus", value(s.primary)),
                ("DecorationHover", value(s.primary)),
            ];
            (format!("Colors:{name}"), keys)
        })
        .collect();
    groups.push((
        "WM".to_owned(),
        vec![
            ("activeBackground", value(s.surface)),
            ("activeForeground", value(s.on_surface)),
            ("inactiveBackground", value(s.surface_container_low)),
            ("inactiveForeground", value(s.on_surface_variant)),
        ],
    ));
    groups
}

/// `text` with each group's keys set, and everything else as it was.
fn merge_ini(text: &str, groups: &[Group]) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    for (group, keys) in groups {
        let head = format!("[{group}]");
        let start = lines
            .iter()
            .position(|l| l.trim() == head)
            .unwrap_or_else(|| {
                if lines.last().is_some_and(|l| !l.is_empty()) {
                    lines.push(String::new());
                }
                lines.push(head.clone());
                lines.len() - 1
            });
        for (key, value) in keys {
            let end = lines[start + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with('['))
                .map_or(lines.len(), |at| start + 1 + at);
            let set = format!("{key}={value}");
            let matches: Vec<usize> = (start + 1..end)
                .filter(|&i| {
                    lines[i]
                        .split_once('=')
                        .is_some_and(|(k, _)| k.trim() == *key)
                })
                .collect();
            if let Some(&first) = matches.first() {
                lines[first] = set;
                for &dup in matches[1..].iter().rev() {
                    lines.remove(dup);
                }
            } else {
                // Before the blank line that closes the group.
                let mut at = end;
                while at > start + 1 && lines[at - 1].is_empty() {
                    at -= 1;
                }
                lines.insert(at, set);
            }
        }
    }
    lines.join("\n") + "\n"
}

fn read_or_empty(path: &Path) -> Result<String, (&'static str, PathBuf, std::io::Error)> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(("read", path.to_path_buf(), err)),
    }
}

/// Write the Qt/KDE colours under `config_root`: always updates `kdeglobals`
/// (used by KDE/Qt Flatpaks), and writes the `qt6ct` palette when `qt6ct/` exists.
/// Preserves all other user settings in `qt6ct.conf` (including `[Interface] stylesheets`).
/// Blocking.
pub(crate) fn write(
    config_root: &Path,
    scheme: &Scheme,
) -> Result<(), (&'static str, PathBuf, std::io::Error)> {
    let mut first_err = None;
    let mut updates = vec![(config_root.join("kdeglobals"), kde_groups(scheme))];
    let qt6ct = config_root.join("qt6ct");
    if qt6ct.is_dir() {
        let colors = qt6ct.join("colors").join("triton.conf");
        if let Err(err) = fs_util::atomic_write(&colors, &qt6ct_colors(scheme), "triton.conf") {
            first_err.get_or_insert(err);
        } else {
            let appearance = (
                "Appearance".to_owned(),
                vec![
                    ("color_scheme_path", colors.display().to_string()),
                    ("custom_palette", "true".to_owned()),
                ],
            );
            updates.push((qt6ct.join("qt6ct.conf"), vec![appearance]));
        }
    }
    for (file, groups) in updates {
        let was = match read_or_empty(&file) {
            Ok(was) => was,
            Err(err) => {
                first_err.get_or_insert(err);
                continue;
            }
        };
        let now = merge_ini(&was, &groups);
        if now != was
            && let Err(err) = fs_util::atomic_write(&file, &now, "colors")
        {
            first_err.get_or_insert(err);
        }
    }
    match first_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_preserve_user_settings_and_stylesheets() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("qt6ct")).expect("qt6ct");
        let conf = dir.path().join("qt6ct/qt6ct.conf");
        std::fs::write(
            &conf,
            "[Appearance]\ncolor_scheme_path=/old\nicon_theme=MoreWaita\n\n\
             [Interface]\nstylesheets=/home/user/custom.qss\n\n[Other]\nx=1\n",
        )
        .expect("write");
        write(dir.path(), &Scheme::DARK).expect("sync");
        write(dir.path(), &Scheme::DARK).expect("again");
        let text = std::fs::read_to_string(conf).expect("read");
        assert!(text.contains("icon_theme=MoreWaita\ncustom_palette=true\n"));
        assert!(text.contains("qt6ct/colors/triton.conf"), "{text}");
        assert!(
            text.contains("[Interface]\nstylesheets=/home/user/custom.qss\n"),
            "user stylesheets must be preserved: {text}"
        );
        assert!(text.contains("[Other]\nx=1\n"));
        assert!(!dir.path().join("qt6ct/qss/triton.qss").exists());
        let kde = std::fs::read_to_string(dir.path().join("kdeglobals")).expect("kde");
        assert_eq!(kde.matches("[Colors:View]").count(), 1);
        assert_eq!(
            palette(&Scheme::DARK, PaletteState::Active)
                .split(", ")
                .count(),
            22
        );
        assert_ne!(
            palette(&Scheme::DARK, PaletteState::Active),
            palette(&Scheme::DARK, PaletteState::Inactive),
            "inactive palette should settle unfocused windows"
        );
    }

    #[test]
    fn kdeglobals_is_written_without_qt6ct() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(dir.path(), &Scheme::DARK).expect("sync");
        assert!(!dir.path().join("qt6ct").exists());
        let kde = std::fs::read_to_string(dir.path().join("kdeglobals")).expect("kde");
        assert!(kde.contains("[Colors:Window]"));
        assert!(kde.contains("[Colors:Selection]"));
    }

    #[test]
    fn invalid_utf8_config_is_not_clobbered_and_qt6ct_still_updates() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("qt6ct")).expect("qt6ct");
        let kde = dir.path().join("kdeglobals");
        let bad = vec![0xff, 0xfe, 0x00];
        std::fs::write(&kde, &bad).expect("write invalid utf8");
        let err = write(dir.path(), &Scheme::DARK).expect_err("must fail on unreadable config");
        assert_eq!(err.0, "read");
        assert_eq!(std::fs::read(&kde).expect("read back"), bad);
        assert!(
            dir.path().join("qt6ct/colors/triton.conf").is_file(),
            "qt6ct palette should still update when kdeglobals is unreadable"
        );
        assert!(
            dir.path().join("qt6ct/qt6ct.conf").is_file(),
            "qt6ct.conf should still update when kdeglobals is unreadable"
        );
    }

    #[test]
    fn kde_selection_backgrounds_meet_wcag_aa_contrast() {
        fn parse_rgb(s: &str) -> triton_design::color::Color {
            let mut parts = s.split(',').map(|p| p.trim().parse::<u8>().unwrap());
            triton_design::color::Color::from_rgb8(
                parts.next().unwrap(),
                parts.next().unwrap(),
                parts.next().unwrap(),
            )
        }
        fn luminance(c: triton_design::color::Color) -> f32 {
            let lin = |ch: f32| {
                if ch <= 0.03928 {
                    ch / 12.92
                } else {
                    ((ch + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
        }
        fn contrast(a: triton_design::color::Color, b: triton_design::color::Color) -> f32 {
            let (l1, l2) = (luminance(a), luminance(b));
            (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
        }

        for (label, scheme) in [("dark", &Scheme::DARK), ("light", &Scheme::LIGHT)] {
            let groups = kde_groups(scheme);
            let (_, keys) = groups
                .iter()
                .find(|(name, _)| name == "Colors:Selection")
                .expect("Colors:Selection");
            let get = |k: &str| parse_rgb(&keys.iter().find(|(name, _)| *name == k).expect(k).1);
            let fg = get("ForegroundNormal");
            for bg_key in ["BackgroundNormal", "BackgroundAlternate"] {
                let ratio = contrast(fg, get(bg_key));
                assert!(
                    ratio >= 4.5,
                    "{label} Colors:Selection {bg_key} contrast {ratio:.2}:1 < 4.5:1"
                );
            }
        }
    }

    #[test]
    fn merge_ini_deduplicates_keys_and_handles_indented_sections() {
        let input = "[Appearance]\nfoo=old1\nfoo=old2\n  [Other]\nfoo=keep\n";
        let groups = vec![("Appearance".to_owned(), vec![("foo", "new".to_owned())])];
        let out = merge_ini(input, &groups);
        assert_eq!(out, "[Appearance]\nfoo=new\n  [Other]\nfoo=keep\n");
    }
}
