//! Dock data model: pinned + running app grouping, window cycling, and
//! Gaussian bell-curve hover magnification math.

use std::collections::HashMap;

use triton_services::apps;

use crate::pictures::PictureKey;
use crate::state::{ShellState, WindowInfo};

/// One running window belonging to a [`DockEntry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockWindow {
    pub id: u64,
    pub title: String,
    pub is_focused: bool,
    pub is_urgent: bool,
}

/// One application slot in the Dock (pinned, running, or both).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockEntry {
    /// Canonical identifier used for keys, pin actions, and matching.
    pub id: String,
    /// Desktop entry id when matched in `state.apps` (used to launch).
    pub desktop_id: Option<String>,
    /// Human-readable application name shown in the tooltip and menu.
    pub name: String,
    /// Themed icon key, if the matched desktop entry declares one.
    pub icon: Option<PictureKey>,
    /// Whether this entry is pinned in `state.dock_pins`.
    pub pinned: bool,
    /// Index in `state.dock_pins.pinned`, when pinned.
    pub pin_index: Option<usize>,
    /// Open windows for this application, most recently focused first.
    pub windows: Vec<DockWindow>,
    pub is_focused: bool,
    pub is_urgent: bool,
}

impl DockEntry {
    pub fn is_running(&self) -> bool {
        !self.windows.is_empty()
    }

    /// Fallback single-letter badge when no themed icon bitmap is available.
    pub fn initial(&self) -> String {
        self.name
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".to_owned())
    }
}

/// Build the ordered list of dock entries: pinned apps in pin order, followed
/// by unpinned running apps in stable window-creation order.
///
/// Returns `(entries, has_separator)` where `has_separator` is `true` when
/// both pinned and unpinned running entries are present.
pub fn build_entries(state: &ShellState) -> (Vec<DockEntry>, bool) {
    let mut entries: Vec<DockEntry> = Vec::new();
    let mut index_by_key: HashMap<String, usize> = HashMap::new();

    // 1. Pinned apps first, preserving the user's exact order.
    for (pin_idx, pin_id) in state.dock_pins.pinned.iter().enumerate() {
        let app = apps::find_by_app_id(&state.apps, pin_id);
        let canonical = app.map_or_else(|| pin_id.clone(), |a| a.id.clone());
        let key = canonical.to_ascii_lowercase();
        if index_by_key.contains_key(&key) {
            continue;
        }
        let name = app.map_or_else(|| fallback_name(pin_id), |a| a.name.clone());
        let icon = app.and_then(|a| a.icon.clone()).map(PictureKey::Icon);
        let entry_idx = entries.len();
        index_by_key.insert(key, entry_idx);
        index_by_key.insert(pin_id.to_ascii_lowercase(), entry_idx);
        entries.push(DockEntry {
            id: pin_id.clone(),
            desktop_id: app.map(|a| a.id.clone()),
            name,
            icon,
            pinned: true,
            pin_index: Some(pin_idx),
            windows: Vec::new(),
            is_focused: false,
            is_urgent: false,
        });
    }

    let pinned_count = entries.len();

    // 2. Attach running windows to matching pinned apps, or collect unpinned
    //    running apps keyed by their canonical id.
    for win in &state.windows {
        let Some(raw_app_id) = win.app_id.as_deref().filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        let app = apps::find_by_app_id(&state.apps, raw_app_id);
        let canonical = app.map_or_else(|| raw_app_id.to_owned(), |a| a.id.clone());
        let key = canonical.to_ascii_lowercase();

        let slot = if let Some(&idx) = index_by_key
            .get(&key)
            .or_else(|| index_by_key.get(&raw_app_id.to_ascii_lowercase()))
        {
            idx
        } else {
            let idx = entries.len();
            index_by_key.insert(key, idx);
            index_by_key.insert(raw_app_id.to_ascii_lowercase(), idx);
            let name = app.map_or_else(|| fallback_name(raw_app_id), |a| a.name.clone());
            let icon = app.and_then(|a| a.icon.clone()).map(PictureKey::Icon);
            entries.push(DockEntry {
                id: canonical,
                desktop_id: app.map(|a| a.id.clone()),
                name,
                icon,
                pinned: false,
                pin_index: None,
                windows: Vec::new(),
                is_focused: false,
                is_urgent: false,
            });
            idx
        };

        let entry = &mut entries[slot];
        entry.is_focused |= win.is_focused;
        entry.is_urgent |= win.is_urgent;
        entry.windows.push(DockWindow {
            id: win.id,
            title: window_label(win, &entry.name),
            is_focused: win.is_focused,
            is_urgent: win.is_urgent,
        });
    }

    // Keep unpinned apps in deterministic creation order (lowest window id) so
    // focusing different windows never shuffles icons under the pointer.
    if entries.len().saturating_sub(pinned_count) > 1 {
        let mut unpinned: Vec<DockEntry> = entries.drain(pinned_count..).collect();
        unpinned.sort_by_key(|e| e.windows.iter().map(|w| w.id).min().unwrap_or(u64::MAX));
        entries.extend(unpinned);
    }

    let has_separator = pinned_count > 0 && entries.len() > pinned_count;
    (entries, has_separator)
}

fn window_label(win: &WindowInfo, app_name: &str) -> String {
    let trimmed = win.title.trim();
    if trimmed.is_empty() {
        app_name.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn fallback_name(app_id: &str) -> String {
    let tail = app_id.rsplit('.').next().unwrap_or(app_id);
    let mut chars = tail.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => app_id.to_owned(),
    }
}

/// Pick the next window to focus when left-clicking a running dock app.
///
/// - 1 window: focus that window.
/// - 2+ windows, none focused: focus the most recently focused window.
/// - 2+ windows, one focused: cycle to the next window in stable id order.
pub fn next_window_to_focus(windows: &[DockWindow]) -> Option<u64> {
    if windows.is_empty() {
        return None;
    }
    if windows.len() == 1 {
        return Some(windows[0].id);
    }
    let mut by_id: Vec<&DockWindow> = windows.iter().collect();
    by_id.sort_by_key(|w| w.id);
    if let Some(pos) = by_id.iter().position(|w| w.is_focused) {
        return Some(by_id[(pos + 1) % by_id.len()].id);
    }
    // `windows` arrives in MRU order from `state.windows`.
    Some(windows[0].id)
}

/// Smooth raised-cosine bell-curve magnification factor in `0.0..=1.0`.
///
/// Returns `1.0` at `dist == 0.0`, `0.75` at `dist == radius / 3`, `0.25` at
/// `dist == 2 * radius / 3`, and tapers C¹-continuously to `0.0` at
/// `dist >= radius` so both immediate and secondary neighbors rise into a
/// natural macOS-style bell arch.
pub fn magnification_factor(dist: f32, radius: f32) -> f32 {
    if dist >= radius || radius <= 0.0 {
        return 0.0;
    }
    let u = (dist / radius).clamp(0.0, 1.0);
    (0.5 * (1.0 + (std::f32::consts::PI * u).cos())).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bell_curve_peaks_at_zero_and_tapers_to_zero() {
        let r = 150.0;
        let peak = magnification_factor(0.0, r);
        let neighbor = magnification_factor(r / 3.0, r);
        let second = magnification_factor(2.0 * r / 3.0, r);
        let edge = magnification_factor(r, r);
        let past = magnification_factor(r * 1.5, r);

        assert!((peak - 1.0).abs() < 1e-5);
        assert!((neighbor - 0.75).abs() < 1e-4, "neighbor = {neighbor}");
        assert!((second - 0.25).abs() < 1e-4, "second = {second}");
        assert_eq!(edge, 0.0);
        assert_eq!(past, 0.0);
    }

    #[test]
    fn build_entries_groups_pinned_then_separator_then_unpinned() {
        let state = ShellState::fake_dev();
        let (entries, has_sep) = build_entries(&state);
        assert!(has_sep);
        assert_eq!(entries.len(), 5);
        assert!(entries[0..4].iter().all(|e| e.pinned));
        assert!(!entries[4].pinned);
        assert!(entries[4].is_focused);
        assert_eq!(entries[3].id, "org.gnome.Geary");
        assert!(entries[3].is_running());
        assert!(!entries[0].is_running());
    }

    #[test]
    fn cycling_windows_advances_round_robin() {
        let windows = vec![
            DockWindow {
                id: 30,
                title: "B".into(),
                is_focused: true,
                is_urgent: false,
            },
            DockWindow {
                id: 10,
                title: "A".into(),
                is_focused: false,
                is_urgent: false,
            },
            DockWindow {
                id: 20,
                title: "C".into(),
                is_focused: false,
                is_urgent: false,
            },
        ];
        // Sorted by id: [10, 20, 30]. Focused is 30 -> wraps to 10.
        assert_eq!(next_window_to_focus(&windows), Some(10));
    }
}
