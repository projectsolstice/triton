//! The Shortcuts page: category filter, search, add/edit modal state,
//! key recording, conflict resolution, and Reset All confirmation.

use crate::keys::KeyPress;
#[cfg(test)]
use crate::niri::binds::default_binds;
use crate::niri::binds::default_binds_for;
use crate::niri::shortcuts::{
    Bind, Category, Config, Entry, ReadOnlyReason, TRITON_ACTIONS, chord_key, is_one_action,
    key_id, keys_conflict, remove_bind, set_bind,
};
use crate::niri::version::NiriCapabilities;
use crate::surfaces::panel::global_shortcuts::{
    ConflictScope, GlobalChord, conflict_label_raw, interpret_global_chord,
};
use triton_engine::{Chord, Key};
use triton_kit::TextInputState;
use triton_services::GlobalShortcutApp;

/// Identifies one saved GlobalShortcuts portal binding (`app_id` + `shortcut_id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalShortcutKey {
    pub app_id: String,
    pub shortcut_id: String,
}

/// A newly recorded app global shortcut that conflicts with an existing binding
/// and waits for the user to confirm or cancel before persisting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingGlobalConflict {
    pub key: GlobalShortcutKey,
    pub trigger: String,
    pub conflict: String,
}

/// Which text field of the page or modal a key went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Filter,
    ActionFilter,
    Name,
    Command,
}

/// Which kind of action the Add / Edit Shortcut modal is configuring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActionKind {
    #[default]
    Triton,
    Niri,
    Command,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ShortcutMsg {
    Typed(Field, KeyPress),
    ClearFilter,
    ClearActionFilter,
    /// Filter the main list by category (`None` = All).
    Category(Option<Category>),
    /// Open the Add Shortcut modal.
    Add,
    /// Open the Add Shortcut modal pre-filled for an existing action.
    AddForAction {
        name: String,
        action: String,
    },
    /// Open the Edit Shortcut modal for an existing bind key.
    Edit(String),
    /// Switch the modal's action type (`Triton`, `Niri`, or `Command`).
    Kind(ActionKind),
    /// Pick a catalog action in the modal.
    PickAction {
        label: String,
        action_kdl: String,
    },
    AllowWhenLocked(bool),
    Repeat(Option<bool>),
    Cooldown(Option<u32>),
    /// Expand or collapse the inline action picker on the edit sub-page.
    ToggleActionPicker,
    /// Expand or collapse the "More options" disclosure section.
    ToggleMoreOptions,
    /// Close the Add / Edit sub-page without saving.
    CancelForm,
    /// Save the Add / Edit modal into `triton_binds`.
    Save,
    /// Press new keys directly for an existing shortcut.
    Move(String),
    /// Start recording keys for the open modal form.
    Record,
    StopRecording,
    /// Replace the conflicting shortcut with the new bind.
    Replace,
    Leave,
    Remove(String),
    /// Reset a single bind back to its default.
    Reset(String),
    /// Open the destructive confirmation dialog for Reset All.
    RequestResetAll,
    /// Dismiss the Reset All confirmation dialog.
    CancelResetAll,
    /// Confirm resetting all shortcuts to defaults.
    ConfirmResetAll,
    /// Open or close the App shortcuts (GlobalShortcuts portal) sub-page.
    OpenGlobalApps(bool),
    /// Start recording a trigger for a saved app global shortcut.
    RecordGlobal(GlobalShortcutKey),
    /// Set (clear or reset) triggers for a saved app global shortcut.
    SetGlobalTriggers {
        key: GlobalShortcutKey,
        triggers: Vec<String>,
    },
    /// Commit a conflicting global shortcut trigger after warning the user.
    ConfirmGlobalConflict,
    /// Discard a pending conflicting global shortcut trigger.
    CancelGlobalConflict,
    /// Open the destructive confirmation dialog to remove all shortcuts for an app.
    RequestRemoveGlobalApp(String),
    /// Dismiss the remove-app confirmation dialog.
    CancelRemoveGlobalApp,
    /// Confirm removing all global shortcuts for the chosen app.
    ConfirmRemoveGlobalApp,
}

/// Extract the shell command string from `spawn-sh "..."` if present.
fn extract_spawn_sh(action: &str) -> Option<String> {
    let doc = crate::niri::parse_kdl(action).ok()?;
    let node = doc.nodes().first()?;
    if node.name().value() != "spawn-sh" {
        return None;
    }
    let arg = node.entries().iter().find(|e| e.name().is_none())?;
    arg.value().as_string().map(str::to_owned)
}

fn normalize_action(action: &str) -> &str {
    action.trim().trim_end_matches(';').trim()
}

fn classify_action(action: &str) -> (ActionKind, String) {
    let norm = normalize_action(action);
    let is_triton = TRITON_ACTIONS
        .iter()
        .any(|spec| normalize_action(spec.action_kdl) == norm)
        || norm.starts_with("spawn \"triton\"");
    if is_triton {
        (ActionKind::Triton, norm.to_owned())
    } else if let Some(cmd) = extract_spawn_sh(action) {
        (ActionKind::Command, cmd)
    } else {
        (ActionKind::Niri, norm.to_owned())
    }
}

/// The Add / Edit Shortcut modal state.
#[derive(Debug, Clone, Default)]
pub struct Form {
    /// Existing bind key being edited, or `None` when adding a new shortcut.
    pub editing_key: Option<String>,
    /// Currently recorded key chord (e.g. `"Mod+T"`).
    pub key: Option<String>,
    pub kind: ActionKind,
    pub action_filter: TextInputState,
    pub name: TextInputState,
    /// Selected/custom KDL action (`Triton` / `Niri`) or shell command (`Command`).
    pub command: TextInputState,
    pub allow_when_locked: bool,
    pub repeat: Option<bool>,
    pub cooldown_ms: Option<u32>,
    pub allow_inhibiting: Option<bool>,
    pub extra_options: String,
    /// Last auto-filled label, so picking a different catalog action updates it
    /// unless the user edited the label manually.
    auto_name: Option<String>,
    /// Whether the inline action picker is expanded.
    pub action_open: bool,
    /// Whether the "More options" disclosure section is expanded.
    pub options_open: bool,
}

impl Form {
    /// Start a blank form for adding a brand-new shortcut (action picker open).
    pub fn new_empty() -> Self {
        Self {
            action_open: true,
            ..Self::default()
        }
    }

    /// Build a form pre-populated from an existing [`Bind`].
    pub fn from_bind(bind: &Bind) -> Self {
        let (kind, command) = classify_action(&bind.action);
        let name = match &bind.title {
            Some(Some(title)) => title.clone(),
            _ => String::new(),
        };
        let has_opts =
            bind.allow_when_locked || bind.repeat.is_some() || bind.cooldown_ms.is_some();
        Self {
            editing_key: Some(bind.key.clone()),
            key: Some(bind.key.clone()),
            kind,
            action_filter: TextInputState::default(),
            name: TextInputState::new(name),
            command: TextInputState::new(command),
            allow_when_locked: bind.allow_when_locked,
            repeat: bind.repeat,
            cooldown_ms: bind.cooldown_ms,
            allow_inhibiting: bind.allow_inhibiting,
            extra_options: bind.extra_options.clone(),
            auto_name: None,
            action_open: false,
            options_open: has_opts,
        }
    }

    /// Build a form for adding another keybind to an existing action.
    pub fn for_action(name: &str, action: &str) -> Self {
        let (kind, command) = classify_action(action);
        let label = name.trim();
        Self {
            editing_key: None,
            key: None,
            kind,
            action_filter: TextInputState::default(),
            name: TextInputState::new(label),
            command: TextInputState::new(command),
            allow_when_locked: false,
            repeat: None,
            cooldown_ms: None,
            allow_inhibiting: None,
            extra_options: String::new(),
            auto_name: (!label.is_empty()).then(|| label.to_owned()),
            action_open: false,
            options_open: false,
        }
    }

    /// What this form would bind to `key`.
    fn bind_for_key(&self, key: String) -> Option<Bind> {
        let what = self.command.value.trim();
        let name = self.name.value.trim();
        if what.is_empty() {
            return None;
        }
        if self.kind == ActionKind::Command {
            let mut bind = Bind::command(key, name, what);
            bind.allow_when_locked = self.allow_when_locked;
            bind.repeat = self.repeat;
            bind.allow_inhibiting = self.allow_inhibiting;
            bind.cooldown_ms = self.cooldown_ms;
            bind.extra_options = self.extra_options.clone();
            return Some(bind);
        }
        let action = format!("{};", what.trim_end_matches(';'));
        is_one_action(&action).then(|| Bind {
            title: (!name.is_empty()).then(|| Some(name.to_owned())),
            allow_when_locked: self.allow_when_locked,
            repeat: self.repeat,
            allow_inhibiting: self.allow_inhibiting,
            cooldown_ms: self.cooldown_ms,
            extra_options: self.extra_options.clone(),
            ..Bind::new(key, action)
        })
    }

    /// The complete [`Bind`] ready to save, if both key and valid action are set.
    pub fn build_bind(&self) -> Option<Bind> {
        let key = self
            .key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())?;
        self.bind_for_key(key.to_owned())
    }

    pub fn ready(&self) -> bool {
        self.build_bind().is_some()
    }

    /// Whether `action_kdl` matches the action currently selected in the form.
    pub fn action_matches(&self, action_kdl: &str) -> bool {
        normalize_action(&self.command.value) == normalize_action(action_kdl)
    }

    /// Returns the original key if editing a bind that has a default differing
    /// from the current form values.
    pub fn resettable_default_key(&self, caps: NiriCapabilities) -> Option<String> {
        let orig = self.editing_key.as_ref()?;
        let def = default_binds_for(caps).into_iter().find(|d| d.at(orig))?;
        let current = self.build_bind();
        (current.as_ref() != Some(&def)).then(|| orig.clone())
    }
}

/// What the keys being recorded are for.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Move(Box<Entry>),
    Form,
    GlobalShortcut(GlobalShortcutKey),
}

/// Keys that already do something, and what is waiting for them.
#[derive(Debug, Clone)]
pub struct Taken {
    bind: Option<Bind>,
    was: Option<Box<Entry>>,
    pub keys: String,
    pub by: String,
    /// Why this conflicting bind cannot be replaced from Settings, if read-only.
    pub fixed: Option<ReadOnlyReason>,
}

/// Find the highest-priority conflicting entry for `key` (excluding `ignore_key`).
///
/// Inspects every conflicting entry so an editable bind (e.g. `Alt_L`) cannot
/// obscure a read-only bind (e.g. `Alt_R`) when assigning an overlapping key
/// such as `Alt`.
fn find_conflict<'a>(
    entries: &'a [Entry],
    key: &str,
    ignore_key: Option<&str>,
) -> Option<&'a Entry> {
    let mut first_editable = None;
    for entry in entries {
        if !keys_conflict(&entry.bind.key, key) {
            continue;
        }
        if ignore_key.is_some_and(|old| key_id(old) == key_id(&entry.bind.key)) {
            continue;
        }
        if entry.is_read_only() {
            return Some(entry);
        }
        if first_editable.is_none() {
            first_editable = Some(entry);
        }
    }
    first_editable
}

#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub filter: TextInputState,
    /// Active category filter (`None` = All).
    pub category: Option<Category>,
    /// Whether the App shortcuts (GlobalShortcuts portal) sub-page is open.
    pub global_apps_open: bool,
    pub form: Option<Form>,
    pub recording: Option<Target>,
    pub taken: Option<Taken>,
    pub pending_global_conflict: Option<PendingGlobalConflict>,
    pub confirm_reset_all: bool,
    /// App ID awaiting confirmation to remove all its global shortcuts.
    pub confirm_remove_app: Option<String>,
}

fn field_key(press: &KeyPress, field: &mut TextInputState) {
    if press.key == Key::Escape {
        *field = TextInputState::new("");
    } else {
        let _ = field.apply_key(&press.to_event());
    }
}

impl Draft {
    /// Whether a sub-page (category, app shortcuts, or editor) or confirmation modal is open.
    pub fn in_subpage_or_modal(&self) -> bool {
        self.confirm_reset_all
            || self.confirm_remove_app.is_some()
            || self.form.is_some()
            || self.global_apps_open
            || self.category.is_some()
    }

    /// Step back one level (confirmation -> list, editor -> category/list, subpage -> list).
    pub fn step_back(&mut self) {
        if self.confirm_remove_app.is_some() {
            self.confirm_remove_app = None;
        } else if self.confirm_reset_all {
            self.confirm_reset_all = false;
        } else if self.form.is_some() {
            self.done();
        } else if self.global_apps_open {
            self.recording = None;
            self.pending_global_conflict = None;
            self.global_apps_open = false;
        } else if self.category.is_some() {
            self.category = None;
        }
    }

    /// Close all sub-pages and modals (called when switching Settings pages).
    pub fn leave_subpage(&mut self) {
        self.done();
        self.confirm_reset_all = false;
        self.confirm_remove_app = None;
        self.pending_global_conflict = None;
        self.global_apps_open = false;
        self.category = None;
    }

    /// Whether the currently recorded key conflicts with an immutable external bind.
    pub fn has_fixed_conflict(&self) -> bool {
        self.taken.as_ref().is_some_and(|t| t.fixed.is_some())
    }

    /// Whether the open modal form can be saved right now.
    pub fn can_save(&self) -> bool {
        self.form.as_ref().is_some_and(Form::ready) && !self.has_fixed_conflict()
    }

    /// Take a choice (26.04 compatibility floor defaults).
    pub fn update(
        &mut self,
        msg: ShortcutMsg,
        config: &Config,
        triton_binds: &[Bind],
    ) -> (Option<Vec<Bind>>, Option<triton_services::Command>) {
        self.update_for(msg, config, triton_binds, NiriCapabilities::default())
    }

    /// Take a choice; returns any updated niri binds and/or GlobalShortcuts service command.
    pub fn update_for(
        &mut self,
        msg: ShortcutMsg,
        config: &Config,
        triton_binds: &[Bind],
        caps: NiriCapabilities,
    ) -> (Option<Vec<Bind>>, Option<triton_services::Command>) {
        let entries = config.listing(triton_binds);
        let find = |key: &str| entries.iter().find(|e| key_id(&e.bind.key) == key_id(key));
        let mut next = triton_binds.to_vec();
        let mut service = None;
        match msg {
            ShortcutMsg::Typed(field, press) => {
                let target = match (field, &mut self.form) {
                    (Field::Filter, _) => &mut self.filter,
                    (Field::ActionFilter, Some(form)) => &mut form.action_filter,
                    (Field::Name, Some(form)) => {
                        form.auto_name = None;
                        &mut form.name
                    }
                    (Field::Command, Some(form)) => &mut form.command,
                    _ => return (None, None),
                };
                field_key(&press, target);
            }
            ShortcutMsg::ClearFilter => {
                self.filter.clear();
            }
            ShortcutMsg::ClearActionFilter => {
                if let Some(form) = &mut self.form {
                    form.action_filter.clear();
                }
            }
            ShortcutMsg::Category(cat) => {
                self.category = cat;
            }
            ShortcutMsg::Add => {
                self.form = Some(Form::new_empty());
                self.recording = None;
                self.taken = None;
                self.confirm_reset_all = false;
            }
            ShortcutMsg::AddForAction { name, action } => {
                self.form = Some(Form::for_action(&name, &action));
                self.recording = None;
                self.taken = None;
                self.confirm_reset_all = false;
            }
            ShortcutMsg::Edit(key) => {
                if let Some(entry) = find(&key)
                    && !entry.is_read_only()
                {
                    self.form = Some(Form::from_bind(&entry.bind));
                    self.recording = None;
                    self.taken = None;
                    self.confirm_reset_all = false;
                }
            }
            ShortcutMsg::Kind(kind) => {
                if let Some(form) = &mut self.form
                    && form.kind != kind
                {
                    form.kind = kind;
                    form.action_filter.clear();
                    form.command.clear();
                    if form.auto_name.as_deref() == Some(form.name.value.as_str()) {
                        form.name.clear();
                        form.auto_name = None;
                    }
                }
            }
            ShortcutMsg::PickAction { label, action_kdl } => {
                if let Some(form) = &mut self.form {
                    form.command = TextInputState::new(normalize_action(&action_kdl));
                    let should_fill_name = form.name.value.trim().is_empty()
                        || form.auto_name.as_deref() == Some(form.name.value.as_str());
                    if should_fill_name {
                        form.name = TextInputState::new(&label);
                        form.auto_name = Some(label);
                    }
                    form.action_open = false;
                }
            }
            ShortcutMsg::AllowWhenLocked(allow) => {
                if let Some(form) = &mut self.form {
                    form.allow_when_locked = allow;
                }
            }
            ShortcutMsg::Repeat(repeat) => {
                if let Some(form) = &mut self.form {
                    form.repeat = repeat;
                }
            }
            ShortcutMsg::Cooldown(ms) => {
                if let Some(form) = &mut self.form {
                    form.cooldown_ms = ms;
                }
            }
            ShortcutMsg::ToggleActionPicker => {
                if let Some(form) = &mut self.form {
                    form.action_open = !form.action_open;
                }
            }
            ShortcutMsg::ToggleMoreOptions => {
                if let Some(form) = &mut self.form {
                    form.options_open = !form.options_open;
                }
            }
            ShortcutMsg::CancelForm => {
                self.done();
            }
            ShortcutMsg::Save => {
                let Some(form) = self.form.as_ref() else {
                    return (None, None);
                };
                let Some(bind) = form.build_bind() else {
                    return (None, None);
                };
                let editing = form.editing_key.clone();
                if find_conflict(&entries, &bind.key, editing.as_deref())
                    .is_some_and(Entry::is_read_only)
                {
                    return (None, None);
                }
                set_bind(&mut next, bind, editing.as_deref());
                self.done();
            }
            ShortcutMsg::Move(key) => {
                self.taken = None;
                self.recording = find(&key)
                    .filter(|e| !e.is_read_only())
                    .map(|e| Target::Move(Box::new(e.clone())));
            }
            ShortcutMsg::Record => {
                if self.form.is_some() {
                    self.taken = None;
                    self.recording = Some(Target::Form);
                }
            }
            ShortcutMsg::StopRecording => {
                self.recording = None;
            }
            ShortcutMsg::Replace => {
                let Some(taken) = self.taken.as_ref().filter(|t| t.fixed.is_none()) else {
                    return (None, None);
                };
                if let Some(form) = &self.form {
                    if let Some(bind) = form.build_bind() {
                        let editing = form.editing_key.clone();
                        if find_conflict(&entries, &bind.key, editing.as_deref())
                            .is_some_and(Entry::is_read_only)
                        {
                            return (None, None);
                        }
                        set_bind(&mut next, bind, editing.as_deref());
                        self.done();
                    } else {
                        self.taken = None;
                    }
                } else {
                    let Some(bind) = taken.bind.clone() else {
                        return (None, None);
                    };
                    let was_key = taken.was.as_deref().map(|w| w.bind.key.clone());
                    if find_conflict(&entries, &bind.key, was_key.as_deref())
                        .is_some_and(Entry::is_read_only)
                    {
                        return (None, None);
                    }
                    set_bind(&mut next, bind, was_key.as_deref());
                    self.done();
                }
            }
            ShortcutMsg::Leave => {
                self.taken = None;
            }
            ShortcutMsg::Remove(key) => {
                if find(&key).is_some_and(Entry::is_read_only) {
                    return (None, None);
                }
                remove_bind(&mut next, &key);
                if self
                    .form
                    .as_ref()
                    .and_then(|f| f.editing_key.as_deref())
                    .is_some_and(|k| key_id(k) == key_id(&key))
                {
                    self.done();
                }
            }
            ShortcutMsg::Reset(key) => {
                if find(&key).is_some_and(Entry::is_read_only) {
                    return (None, None);
                }
                if let Some(def) = default_binds_for(caps).into_iter().find(|b| b.at(&key)) {
                    set_bind(&mut next, def, Some(&key));
                } else {
                    remove_bind(&mut next, &key);
                }
                self.done();
            }
            ShortcutMsg::RequestResetAll => {
                self.recording = None;
                self.confirm_reset_all = true;
            }
            ShortcutMsg::CancelResetAll => {
                self.confirm_reset_all = false;
            }
            ShortcutMsg::ConfirmResetAll => {
                next = default_binds_for(caps);
                self.done();
                self.confirm_reset_all = false;
            }
            ShortcutMsg::OpenGlobalApps(open) => {
                self.recording = None;
                self.taken = None;
                self.pending_global_conflict = None;
                self.global_apps_open = open;
            }
            ShortcutMsg::RecordGlobal(key) => {
                self.taken = None;
                self.pending_global_conflict = None;
                self.recording = Some(Target::GlobalShortcut(key));
            }
            ShortcutMsg::SetGlobalTriggers { key, triggers } => {
                if matches!(&self.recording, Some(Target::GlobalShortcut(cur)) if cur == &key) {
                    self.recording = None;
                }
                if self
                    .pending_global_conflict
                    .as_ref()
                    .is_some_and(|p| p.key == key)
                {
                    self.pending_global_conflict = None;
                }
                service = Some(triton_services::Command::GlobalShortcutsSetTriggers {
                    app_id: key.app_id,
                    shortcut_id: key.shortcut_id,
                    triggers,
                });
            }
            ShortcutMsg::ConfirmGlobalConflict => {
                if let Some(pending) = self.pending_global_conflict.take() {
                    service = Some(triton_services::Command::GlobalShortcutsSetTriggers {
                        app_id: pending.key.app_id,
                        shortcut_id: pending.key.shortcut_id,
                        triggers: vec![pending.trigger],
                    });
                }
            }
            ShortcutMsg::CancelGlobalConflict => {
                self.pending_global_conflict = None;
            }
            ShortcutMsg::RequestRemoveGlobalApp(app_id) => {
                self.recording = None;
                self.pending_global_conflict = None;
                self.confirm_remove_app = Some(app_id);
            }
            ShortcutMsg::CancelRemoveGlobalApp => {
                self.confirm_remove_app = None;
            }
            ShortcutMsg::ConfirmRemoveGlobalApp => {
                if let Some(app_id) = self.confirm_remove_app.take() {
                    service = Some(triton_services::Command::GlobalShortcutsRemoveApp(app_id));
                }
            }
        }
        ((next != triton_binds).then_some(next), service)
    }

    fn done(&mut self) {
        self.form = None;
        self.recording = None;
        self.taken = None;
    }

    /// A key pressed while recording.
    pub fn chord(
        &mut self,
        chord: &Chord,
        config: &Config,
        triton_binds: &[Bind],
        saved_global_apps: &[GlobalShortcutApp],
        app_name: impl Fn(&str) -> String,
    ) -> (Option<Vec<Bind>>, Option<triton_services::Command>) {
        if let Some(Target::GlobalShortcut(key)) = self.recording.clone() {
            return match interpret_global_chord(chord) {
                GlobalChord::Cancel => {
                    self.recording = None;
                    (None, None)
                }
                GlobalChord::Ignore => (None, None),
                GlobalChord::Trigger(trigger) => {
                    self.recording = None;
                    let peers: Vec<(&str, &str, &[String])> = saved_global_apps
                        .iter()
                        .find(|a| a.app_id == key.app_id)
                        .map(|a| {
                            a.shortcuts
                                .iter()
                                .map(|s| {
                                    (s.id.as_str(), s.description.as_str(), s.triggers.as_slice())
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let scope = ConflictScope {
                        niri_binds: config,
                        triton_binds,
                        saved_apps: saved_global_apps,
                        peers: &peers,
                    };
                    if let Some(conflict) = conflict_label_raw(
                        &trigger,
                        &key.app_id,
                        &key.shortcut_id,
                        &scope,
                        app_name,
                    ) {
                        self.pending_global_conflict = Some(PendingGlobalConflict {
                            key,
                            trigger,
                            conflict,
                        });
                        (None, None)
                    } else {
                        self.pending_global_conflict = None;
                        (
                            None,
                            Some(triton_services::Command::GlobalShortcutsSetTriggers {
                                app_id: key.app_id,
                                shortcut_id: key.shortcut_id,
                                triggers: vec![trigger],
                            }),
                        )
                    }
                }
            };
        }

        let held = chord.modifiers;
        let plain = !(held.logo || held.ctrl || held.alt || held.shift);
        if plain && matches!(chord.key.as_str(), "Escape" | "BackSpace") {
            self.recording = None;
            return (None, None);
        }
        // Not a usable shortcut: keep listening.
        let Some(key) = chord_key(chord) else {
            return (None, None);
        };
        let Some(target) = self.recording.take() else {
            return (None, None);
        };
        let entries = config.listing(triton_binds);

        match target {
            Target::Form => {
                let Some(form) = self.form.as_mut() else {
                    return (None, None);
                };
                form.key = Some(key.clone());
                let editing = form.editing_key.as_deref();
                if let Some(holder) = find_conflict(&entries, &key, editing) {
                    let fixed = holder.read_only_reason();
                    self.taken = Some(Taken {
                        bind: None,
                        was: None,
                        keys: key,
                        by: holder.bind.name(),
                        fixed,
                    });
                } else {
                    self.taken = None;
                }
                (None, None)
            }
            Target::Move(entry) => {
                let mut bind = entry.bind.clone();
                bind.key = key;
                if let Some(holder) = find_conflict(&entries, &bind.key, Some(&entry.bind.key)) {
                    let fixed = holder.read_only_reason();
                    self.taken = Some(Taken {
                        keys: bind.key.clone(),
                        by: holder.bind.name(),
                        fixed,
                        bind: Some(bind),
                        was: Some(entry),
                    });
                    return (None, None);
                }
                let mut next = triton_binds.to_vec();
                set_bind(&mut next, bind, Some(entry.bind.key.as_str()));
                self.done();
                ((next != triton_binds).then_some(next), None)
            }
            Target::GlobalShortcut(_) => (None, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use triton_engine::Modifiers;

    use super::*;
    use crate::niri::shortcuts::NIRI_ACTIONS;

    fn chord(key: &str) -> Chord {
        Chord {
            key: key.to_owned(),
            modifiers: Modifiers {
                logo: true,
                ..Modifiers::default()
            },
        }
    }

    fn bound(binds: &[Bind], key: &str) -> Option<String> {
        Config::default()
            .listing(binds)
            .iter()
            .find(|e| key_id(&e.bind.key) == key_id(key))
            .map(|e| e.bind.name())
    }

    fn typed(draft: &mut Draft, field: Field, text: &str) {
        for c in text.chars() {
            let press = KeyPress {
                key: Key::Char(c),
                utf8: Some(c.to_string()),
                ctrl: false,
                shift: false,
            };
            let msg = ShortcutMsg::Typed(field, press);
            draft.update(msg, &Config::default(), &[]);
        }
    }

    fn send_chord(
        draft: &mut Draft,
        c: &Chord,
        config: &Config,
        binds: &[Bind],
    ) -> (Option<Vec<Bind>>, Option<triton_services::Command>) {
        draft.chord(c, config, binds, &[], str::to_owned)
    }

    #[test]
    fn add_modal_command_conflict_and_replace() {
        let (config, defaults) = (Config::default(), default_binds());
        let mut draft = Draft::default();
        draft.update(ShortcutMsg::Add, &config, &defaults);
        draft.update(ShortcutMsg::Kind(ActionKind::Command), &config, &defaults);
        typed(&mut draft, Field::Name, "Term");
        typed(&mut draft, Field::Command, "foot");
        draft.update(ShortcutMsg::Record, &config, &defaults);
        assert_eq!(draft.recording, Some(Target::Form));
        assert_eq!(
            send_chord(&mut draft, &chord("x"), &config, &defaults).0,
            None
        );
        assert_eq!(
            draft.taken.as_ref().map(|t| t.by.as_str()),
            Some("Power Menu")
        );
        let next = draft
            .update(ShortcutMsg::Replace, &config, &defaults)
            .0
            .expect("replaced");
        assert_eq!(bound(&next, "Super+X").as_deref(), Some("Term"));
        assert!(draft.form.is_none());
    }

    #[test]
    fn add_modal_triton_and_niri_action_pick_and_save() {
        let (config, defaults) = (Config::default(), default_binds());
        let mut draft = Draft::default();
        draft.update(ShortcutMsg::Add, &config, &defaults);
        let spec = TRITON_ACTIONS[0];
        draft.update(
            ShortcutMsg::PickAction {
                label: spec.label.to_owned(),
                action_kdl: spec.action_kdl.to_owned(),
            },
            &config,
            &defaults,
        );
        assert_eq!(
            draft.form.as_ref().map(|f| f.name.value.as_str()),
            Some(spec.label)
        );
        // Switching to Niri and picking a Niri action updates auto-filled name.
        draft.update(ShortcutMsg::Kind(ActionKind::Niri), &config, &defaults);
        let niri_spec = NIRI_ACTIONS[0];
        draft.update(
            ShortcutMsg::PickAction {
                label: niri_spec.label.to_owned(),
                action_kdl: niri_spec.action_kdl.to_owned(),
            },
            &config,
            &defaults,
        );
        draft.update(ShortcutMsg::AllowWhenLocked(true), &config, &defaults);
        draft.update(ShortcutMsg::Repeat(Some(false)), &config, &defaults);
        draft.update(ShortcutMsg::Cooldown(Some(150)), &config, &defaults);
        draft.update(ShortcutMsg::Record, &config, &defaults);
        assert_eq!(
            send_chord(&mut draft, &chord("p"), &config, &defaults).0,
            None
        );
        assert!(draft.taken.is_none());
        let next = draft
            .update(ShortcutMsg::Save, &config, &defaults)
            .0
            .expect("saved");
        let saved = next.iter().find(|b| b.at("Mod+P")).expect("new bind");
        assert_eq!(saved.action, niri_spec.action_kdl);
        assert!(saved.allow_when_locked);
        assert_eq!(saved.repeat, Some(false));
        assert_eq!(saved.cooldown_ms, Some(150));
        assert!(draft.form.is_none());
    }

    #[test]
    fn edit_modal_updates_existing_bind_in_place() {
        let (config, defaults) = (Config::default(), default_binds());
        let mut draft = Draft::default();
        draft.update(ShortcutMsg::Edit("Mod+X".to_owned()), &config, &defaults);
        let form = draft.form.as_ref().expect("form open");
        assert_eq!(form.editing_key.as_deref(), Some("Mod+X"));
        assert_eq!(form.kind, ActionKind::Triton);

        draft.update(ShortcutMsg::Record, &config, &defaults);
        send_chord(&mut draft, &chord("p"), &config, &defaults);
        let next = draft
            .update(ShortcutMsg::Save, &config, &defaults)
            .0
            .expect("saved");
        assert_eq!(bound(&next, "Mod+P").as_deref(), Some("Power Menu"));
        assert_eq!(bound(&next, "Mod+X"), None);
    }

    #[test]
    fn category_filtering_updates_state() {
        let (config, defaults) = (Config::default(), default_binds());
        let mut draft = Draft::default();
        assert_eq!(draft.category, None);
        draft.update(
            ShortcutMsg::Category(Some(Category::Windows)),
            &config,
            &defaults,
        );
        assert_eq!(draft.category, Some(Category::Windows));
        draft.update(ShortcutMsg::Category(None), &config, &defaults);
        assert_eq!(draft.category, None);
    }

    #[test]
    fn reset_all_requires_confirmation() {
        let config = Config::default();
        let mut custom = default_binds();
        remove_bind(&mut custom, "Mod+X");
        let mut draft = Draft::default();

        // RequestResetAll only opens the confirmation dialog; binds stay untouched.
        assert_eq!(
            draft
                .update(ShortcutMsg::RequestResetAll, &config, &custom)
                .0,
            None
        );
        assert!(draft.confirm_reset_all);

        // Cancelling leaves binds untouched.
        assert_eq!(
            draft
                .update(ShortcutMsg::CancelResetAll, &config, &custom)
                .0,
            None
        );
        assert!(!draft.confirm_reset_all);

        // Request + Confirm restores defaults.
        assert_eq!(
            draft
                .update(ShortcutMsg::RequestResetAll, &config, &custom)
                .0,
            None
        );
        let restored = draft
            .update(ShortcutMsg::ConfirmResetAll, &config, &custom)
            .0
            .expect("restored defaults");
        assert!(!draft.confirm_reset_all);
        assert_eq!(restored, default_binds());
    }

    #[test]
    fn moving_a_shortcut_to_free_keys_applies_at_once() {
        let (config, defaults) = (Config::default(), default_binds());
        let mut draft = Draft::default();
        draft.update(ShortcutMsg::Move("Super+X".to_owned()), &config, &defaults);
        let next = send_chord(&mut draft, &chord("p"), &config, &defaults)
            .0
            .expect("moved");
        assert_eq!(bound(&next, "Super+P").as_deref(), Some("Power Menu"));
        assert_eq!(bound(&next, "Super+X"), None);
        assert!(draft.recording.is_none());
    }

    #[test]
    fn escape_stops_recording_and_invalid_form_cannot_save() {
        let (config, defaults) = (Config::default(), default_binds());
        let mut draft = Draft::default();
        draft.update(ShortcutMsg::Add, &config, &defaults);
        assert!(!draft.can_save(), "no key or action yet");
        assert_eq!(draft.update(ShortcutMsg::Save, &config, &defaults).0, None);
        draft.update(ShortcutMsg::Record, &config, &defaults);
        assert_eq!(draft.recording, Some(Target::Form));
        let escape = Chord {
            key: "Escape".to_owned(),
            modifiers: Modifiers::default(),
        };
        assert_eq!(send_chord(&mut draft, &escape, &config, &defaults).0, None);
        assert!(draft.recording.is_none());
    }

    #[test]
    fn global_shortcuts_record_conflict_clear_and_remove() {
        let (config, defaults) = (Config::default(), default_binds());
        let mut draft = Draft::default();
        draft.update(ShortcutMsg::OpenGlobalApps(true), &config, &defaults);
        assert!(draft.global_apps_open);

        let key = GlobalShortcutKey {
            app_id: "com.discordapp.Discord".to_owned(),
            shortcut_id: "mute".to_owned(),
        };

        // Non-conflicting key applies immediately.
        draft.update(ShortcutMsg::RecordGlobal(key.clone()), &config, &defaults);
        let (_, cmd) = send_chord(&mut draft, &chord("p"), &config, &defaults);
        assert_eq!(
            cmd,
            Some(triton_services::Command::GlobalShortcutsSetTriggers {
                app_id: "com.discordapp.Discord".to_owned(),
                shortcut_id: "mute".to_owned(),
                triggers: vec!["Super+P".to_owned()],
            })
        );
        assert!(draft.recording.is_none());
        assert!(draft.pending_global_conflict.is_none());

        // Conflicting key (Mod+X = Power Menu) warns before committing.
        draft.update(ShortcutMsg::RecordGlobal(key.clone()), &config, &defaults);
        let (_, conflict_cmd) = send_chord(&mut draft, &chord("x"), &config, &defaults);
        assert_eq!(conflict_cmd, None);
        assert!(draft.pending_global_conflict.is_some());

        // Confirming commits the conflicting trigger.
        let (_, confirmed) = draft.update(ShortcutMsg::ConfirmGlobalConflict, &config, &defaults);
        assert_eq!(
            confirmed,
            Some(triton_services::Command::GlobalShortcutsSetTriggers {
                app_id: "com.discordapp.Discord".to_owned(),
                shortcut_id: "mute".to_owned(),
                triggers: vec!["Super+X".to_owned()],
            })
        );
        assert!(draft.pending_global_conflict.is_none());

        let (_, clear_cmd) = draft.update(
            ShortcutMsg::SetGlobalTriggers {
                key,
                triggers: Vec::new(),
            },
            &config,
            &defaults,
        );
        assert_eq!(
            clear_cmd,
            Some(triton_services::Command::GlobalShortcutsSetTriggers {
                app_id: "com.discordapp.Discord".to_owned(),
                shortcut_id: "mute".to_owned(),
                triggers: Vec::new(),
            })
        );

        let (_, req_remove) = draft.update(
            ShortcutMsg::RequestRemoveGlobalApp("com.discordapp.Discord".to_owned()),
            &config,
            &defaults,
        );
        assert_eq!(req_remove, None);
        assert_eq!(
            draft.confirm_remove_app.as_deref(),
            Some("com.discordapp.Discord")
        );

        let (_, confirm_remove) =
            draft.update(ShortcutMsg::ConfirmRemoveGlobalApp, &config, &defaults);
        assert_eq!(
            confirm_remove,
            Some(triton_services::Command::GlobalShortcutsRemoveApp(
                "com.discordapp.Discord".to_owned()
            ))
        );
        assert!(draft.confirm_remove_app.is_none());
    }
}
