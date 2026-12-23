//! The GlobalShortcuts portal prompt: shown when an application asks
//! `org.freedesktop.portal.GlobalShortcuts` to bind new shortcuts or
//! reconfigure existing ones.

use std::collections::HashMap;

use triton_design::icon::Icon;
use triton_engine::ui::ClickHandler;
use triton_engine::{Chord, Element, NodeKey, ViewContext, box_, col};
use triton_kit::{
    Button, ButtonTone, DialogCard, ListFill, ListRow, ShortcutTriggerControls, button,
    dialog_card, list_group, list_row, list_row_text, shortcut_trigger_controls,
};
use triton_services::apps;
use triton_services::{
    Command, GlobalShortcut, GlobalShortcutApp, GlobalShortcutPrompt, GlobalShortcutPromptKind,
};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::metric::launcher;
use crate::niri::shortcuts::{Bind, Config, chord_key, key_id, key_labels};
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// Outcome of interpreting a recorded chord for a global shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GlobalChord {
    Cancel,
    Trigger(String),
    Ignore,
}

/// Shared chord interpretation for both the portal prompt and Settings.
pub(crate) fn interpret_global_chord(chord: &Chord) -> GlobalChord {
    let held = chord.modifiers;
    let plain = !(held.logo || held.ctrl || held.alt || held.shift);
    if plain && matches!(chord.key.as_str(), "Escape" | "BackSpace") {
        return GlobalChord::Cancel;
    }
    let Some(key) = chord_key(chord) else {
        return GlobalChord::Ignore;
    };
    // Global shortcuts persist Super rather than niri's Mod alias.
    GlobalChord::Trigger(key.replace("Mod+", "Super+"))
}

#[derive(Debug, Clone, Default)]
pub struct State {
    /// Active prompt token; `None` once answered or dismissed.
    pub token: Option<u64>,
    /// Per-shortcut trigger edits made in the prompt before submitting.
    edits: HashMap<String, Vec<String>>,
    /// Shortcut ID currently listening for a key press.
    pub recording: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlobalShortcutsMsg {
    Record(String),
    StopRecording,
    Clear(String),
    Reset(String),
    Submit,
    Cancel,
    /// Click beside the card; the prompt stays open.
    Ignore,
}

impl State {
    pub(crate) fn update(
        &mut self,
        msg: GlobalShortcutsMsg,
        prompt: Option<&GlobalShortcutPrompt>,
    ) -> Vec<Effect> {
        match msg {
            GlobalShortcutsMsg::Record(id) => {
                self.recording = Some(id);
                vec![Effect::RecordShortcut(true)]
            }
            GlobalShortcutsMsg::StopRecording => self.stop_recording(),
            GlobalShortcutsMsg::Clear(id) => {
                let mut effects = Vec::new();
                if self.recording.as_deref() == Some(id.as_str()) {
                    effects.extend(self.stop_recording());
                }
                self.edits.insert(id, Vec::new());
                effects
            }
            GlobalShortcutsMsg::Reset(id) => {
                let mut effects = Vec::new();
                if self.recording.as_deref() == Some(id.as_str()) {
                    effects.extend(self.stop_recording());
                }
                if let Some(preferred) = prompt
                    .and_then(|p| p.shortcuts.iter().find(|s| s.id == id))
                    .map(|s| s.preferred.clone())
                {
                    self.edits.insert(id, preferred);
                }
                effects
            }
            GlobalShortcutsMsg::Submit => self.submit(prompt),
            GlobalShortcutsMsg::Cancel => self.cancel(),
            GlobalShortcutsMsg::Ignore => Vec::new(),
        }
    }

    pub(crate) fn chord(&mut self, chord: &Chord) -> Vec<Effect> {
        let Some(id) = self.recording.clone() else {
            return Vec::new();
        };
        match interpret_global_chord(chord) {
            GlobalChord::Cancel => self.stop_recording(),
            GlobalChord::Trigger(trigger) => {
                self.edits.insert(id, vec![trigger]);
                self.stop_recording()
            }
            GlobalChord::Ignore => Vec::new(),
        }
    }

    pub(crate) fn stop_recording(&mut self) -> Vec<Effect> {
        if self.recording.take().is_some() {
            vec![Effect::RecordShortcut(false)]
        } else {
            Vec::new()
        }
    }

    pub(crate) fn back(&mut self) -> Option<Vec<Effect>> {
        if self.recording.is_some() {
            Some(self.stop_recording())
        } else {
            None
        }
    }

    /// Update state when the backing prompt finishes (`None`) or advances to `Some(next)`.
    pub(crate) fn replace_prompt(&mut self, next: Option<u64>) -> Vec<Effect> {
        if next.is_none() {
            self.token = None;
            return self.leave();
        }
        let effects = self.leave();
        *self = Self {
            token: next,
            ..Self::default()
        };
        effects
    }

    fn submit(&mut self, prompt: Option<&GlobalShortcutPrompt>) -> Vec<Effect> {
        let Some(token) = self.token.take() else {
            return Vec::new();
        };
        let mut effects = self.stop_recording();
        let edits: Vec<(String, Vec<String>)> = prompt
            .map(|p| {
                p.shortcuts
                    .iter()
                    .filter_map(|s| {
                        self.edits
                            .get(&s.id)
                            .map(|triggers| (s.id.clone(), triggers.clone()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.edits.clear();
        effects.push(Effect::Service(Command::GlobalShortcutsSubmit {
            token,
            edits,
        }));
        effects.push(Effect::Close);
        effects
    }

    fn cancel(&mut self) -> Vec<Effect> {
        let mut effects = self.leave();
        effects.push(Effect::Close);
        effects
    }

    /// Leaving the prompt any way refuses it.
    pub(crate) fn leave(&mut self) -> Vec<Effect> {
        let mut effects = self.stop_recording();
        self.edits.clear();
        if let Some(token) = self.token.take() {
            effects.push(Effect::Service(Command::GlobalShortcutsCancel(token)));
        }
        effects
    }

    fn triggers_for<'a>(&'a self, shortcut: &'a GlobalShortcut) -> &'a [String] {
        self.edits
            .get(&shortcut.id)
            .map(Vec::as_slice)
            .unwrap_or(&shortcut.triggers)
    }
}

/// Resolve a human-friendly app name from a desktop `app_id`.
pub(crate) fn app_display_name(state: &ShellState, app_id: &str) -> String {
    if let Some(app) = apps::find_by_app_id(&state.apps, app_id) {
        return app.name.clone();
    }
    fallback_app_name(app_id)
}

fn fallback_app_name(app_id: &str) -> String {
    let tail = app_id.rsplit('.').next().unwrap_or(app_id);
    let mut chars = tail.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => app_id.to_owned(),
    }
}

/// Borrowed bindings consulted when checking a global shortcut for conflicts.
pub(crate) struct ConflictScope<'a> {
    pub niri_binds: &'a Config,
    pub triton_binds: &'a [Bind],
    pub saved_apps: &'a [GlobalShortcutApp],
    pub peers: &'a [(&'a str, &'a str, &'a [String])],
}

/// Describe the first conflict across niri binds, other apps' saved global
/// shortcuts, and optional peer shortcuts within the same app or prompt.
pub(crate) fn conflict_label_raw(
    trigger: &str,
    app_id: &str,
    shortcut_id: &str,
    scope: &ConflictScope<'_>,
    app_name: impl Fn(&str) -> String,
) -> Option<String> {
    let target = key_id(trigger);
    if target.is_empty() {
        return None;
    }

    for entry in scope.niri_binds.listing(scope.triton_binds) {
        if key_id(&entry.bind.key) == target {
            return Some(format!("Conflicts with “{}”", entry.bind.name()));
        }
    }

    for app in scope.saved_apps {
        if app.app_id == app_id {
            continue;
        }
        for shortcut in &app.shortcuts {
            if shortcut.triggers.iter().any(|t| key_id(t) == target) {
                let name = app_name(&app.app_id);
                let desc = if shortcut.description.is_empty() {
                    shortcut.id.as_str()
                } else {
                    shortcut.description.as_str()
                };
                return Some(format!("Conflicts with {name}: {desc}"));
            }
        }
    }

    for (peer_id, peer_desc, triggers) in scope.peers {
        if *peer_id == shortcut_id {
            continue;
        }
        if triggers.iter().any(|t| key_id(t) == target) {
            let desc = if peer_desc.is_empty() {
                *peer_id
            } else {
                *peer_desc
            };
            return Some(format!("Conflicts with {desc}"));
        }
    }

    None
}

/// Check every trigger in `triggers` and return the first conflict description.
pub(crate) fn first_conflict(
    triggers: &[String],
    app_id: &str,
    shortcut_id: &str,
    state: &ShellState,
    peers: &[(&str, &str, &[String])],
) -> Option<String> {
    let scope = ConflictScope {
        niri_binds: &state.niri_binds,
        triton_binds: &state.triton_binds,
        saved_apps: &state.system.global_shortcuts.apps,
        peers,
    };
    triggers.iter().find_map(|trigger| {
        conflict_label_raw(trigger, app_id, shortcut_id, &scope, |id| {
            app_display_name(state, id)
        })
    })
}

fn send(msg: GlobalShortcutsMsg) -> ClickHandler<ShellMessage> {
    ClickHandler::new(move || ShellMessage::GlobalShortcuts(msg.clone()))
}

fn shortcut_row(
    view: &State,
    prompt: &GlobalShortcutPrompt,
    shortcut: &GlobalShortcut,
    peers: &[(&str, &str, &[String])],
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let recording = view.recording.as_deref() == Some(shortcut.id.as_str());
    let triggers = view.triggers_for(shortcut);
    let title = if shortcut.description.is_empty() {
        shortcut.id.clone()
    } else {
        shortcut.description.clone()
    };

    let subtitle = if recording {
        Some("Press a shortcut, or Esc to cancel".to_owned())
    } else {
        first_conflict(triggers, &prompt.app_id, &shortcut.id, state, peers)
    };

    let trigger_labels: Vec<Vec<String>> = triggers.iter().map(|t| key_labels(t)).collect();
    let trailing = shortcut_trigger_controls(
        ShortcutTriggerControls {
            key: NodeKey::named(&format!("gs-row-{}", shortcut.id)),
            triggers: trigger_labels,
            recording,
            icon_tone: ButtonTone::Veil,
            on_record: send(GlobalShortcutsMsg::Record(shortcut.id.clone())),
            on_stop: send(GlobalShortcutsMsg::StopRecording),
            on_clear: (!triggers.is_empty())
                .then(|| send(GlobalShortcutsMsg::Clear(shortcut.id.clone()))),
            on_reset: (!shortcut.preferred.is_empty() && triggers != shortcut.preferred.as_slice())
                .then(|| send(GlobalShortcutsMsg::Reset(shortcut.id.clone()))),
        },
        &state.theme,
        ctx,
    );

    let leading = list_row_text(&title, subtitle.as_deref(), false, &state.theme);
    list_row(
        ListRow {
            key: None,
            selected: false,
            on_click: None,
            below: None,
        },
        &state.theme,
        [leading, trailing],
    )
}

fn dialog(
    view: &State,
    prompt: &GlobalShortcutPrompt,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let app_name = app_display_name(state, &prompt.app_id);
    let (title, accept_label) = match prompt.kind {
        GlobalShortcutPromptKind::Bind => ("Global shortcuts", "Allow"),
        GlobalShortcutPromptKind::Configure => ("Configure shortcuts", "Save"),
    };
    let body = format!(
        "{app_name} can use these shortcuts from any window. Change them later in Settings."
    );

    let peers: Vec<(&str, &str, &[String])> = prompt
        .shortcuts
        .iter()
        .map(|s| (s.id.as_str(), s.description.as_str(), view.triggers_for(s)))
        .collect();

    let rows: Vec<Element<ShellMessage>> = prompt
        .shortcuts
        .iter()
        .map(|shortcut| shortcut_row(view, prompt, shortcut, &peers, state, ctx))
        .collect();

    let list = if rows.is_empty() {
        Vec::new()
    } else {
        vec![col().w_full().max_h(300.0).scroll_y().child(list_group(
            ListFill::Veil,
            &state.theme,
            rows,
        ))]
    };

    let cancel = button(
        &state.theme,
        ctx.widgets(),
        Button::new("gs-cancel", "Cancel")
            .tone(ButtonTone::Tonal)
            .on_click(send(GlobalShortcutsMsg::Cancel)),
    );
    let accept = button(
        &state.theme,
        ctx.widgets(),
        Button::new("gs-accept", accept_label)
            .tone(ButtonTone::Filled)
            .on_click(send(GlobalShortcutsMsg::Submit)),
    );

    dialog_card(
        &state.theme,
        DialogCard {
            key: NodeKey::named("global-shortcuts"),
            icon: Some(Icon::Keyboard),
            title: title.to_owned(),
            subtitle: Some(app_name),
            body: Some(body),
            content: list,
            actions: vec![cancel, accept],
            ..DialogCard::default()
        },
    )
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let element = state.system.global_shortcuts.prompt.as_ref().map_or_else(
        || box_().id(NodeKey::named("global-shortcuts-gone")),
        |prompt| dialog(view, prompt, state, ctx),
    );
    Card {
        element,
        hints: Vec::new(),
        placement: Placement::Upper(launcher::TOP),
        backdrop: ShellMessage::GlobalShortcuts(GlobalShortcutsMsg::Ignore),
        on_key: Box::new(|_press: &KeyPress| None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use triton_engine::Modifiers;
    use triton_services::GlobalShortcutApp;

    fn sample_prompt() -> GlobalShortcutPrompt {
        GlobalShortcutPrompt {
            token: 7,
            kind: GlobalShortcutPromptKind::Bind,
            app_id: "com.discordapp.Discord".to_owned(),
            shortcuts: vec![GlobalShortcut {
                id: "mute".to_owned(),
                description: "Toggle Mute".to_owned(),
                triggers: vec!["Ctrl+Shift+M".to_owned()],
                preferred: vec!["Ctrl+Shift+M".to_owned()],
            }],
        }
    }

    #[test]
    fn prompt_record_edit_reset_and_submit() {
        let prompt = sample_prompt();
        let mut state = State {
            token: Some(prompt.token),
            ..State::default()
        };

        let effects = state.update(GlobalShortcutsMsg::Record("mute".to_owned()), Some(&prompt));
        assert_eq!(effects, vec![Effect::RecordShortcut(true)]);
        assert_eq!(state.recording.as_deref(), Some("mute"));

        let chord = Chord {
            key: "m".to_owned(),
            modifiers: Modifiers {
                logo: true,
                ..Modifiers::default()
            },
        };
        let effects = state.chord(&chord);
        assert_eq!(effects, vec![Effect::RecordShortcut(false)]);
        assert!(state.recording.is_none());
        assert_eq!(state.triggers_for(&prompt.shortcuts[0]), &["Super+M"]);

        // Reset restores preferred triggers.
        state.update(GlobalShortcutsMsg::Reset("mute".to_owned()), Some(&prompt));
        assert_eq!(state.triggers_for(&prompt.shortcuts[0]), &["Ctrl+Shift+M"]);

        // Submit sends edits and closes without leaving a dangling cancel token.
        let effects = state.update(GlobalShortcutsMsg::Submit, Some(&prompt));
        assert_eq!(
            effects,
            vec![
                Effect::Service(Command::GlobalShortcutsSubmit {
                    token: 7,
                    edits: vec![("mute".to_owned(), vec!["Ctrl+Shift+M".to_owned()])],
                }),
                Effect::Close,
            ]
        );
        assert!(state.token.is_none());
        assert!(state.leave().is_empty());
    }

    #[test]
    fn conflict_detection_checks_all_triggers_across_niri_and_apps() {
        let mut shell = ShellState::fake_dev();
        shell.system.global_shortcuts.apps.push(GlobalShortcutApp {
            app_id: "com.obsproject.Studio".to_owned(),
            shortcuts: vec![GlobalShortcut {
                id: "rec".to_owned(),
                description: "Start Recording".to_owned(),
                triggers: vec!["Ctrl+Alt+R".to_owned()],
                preferred: Vec::new(),
            }],
        });

        // Secondary trigger conflicts with another app's saved shortcut.
        let hit = first_conflict(
            &["F13".to_owned(), "Ctrl+Alt+r".to_owned()],
            "com.discordapp.Discord",
            "mute",
            &shell,
            &[],
        );
        assert_eq!(
            hit.as_deref(),
            Some("Conflicts with Studio: Start Recording")
        );

        // Does not conflict with itself.
        assert_eq!(
            first_conflict(
                &["Ctrl+Alt+R".to_owned()],
                "com.obsproject.Studio",
                "rec",
                &shell,
                &[],
            ),
            None
        );
    }
}
