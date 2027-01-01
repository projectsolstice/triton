//! Keyboard shortcuts: what niri will do for each key, read from its config
//! and edited directly in `triton/binds.kdl`.

mod catalog;

pub use catalog::{ActionSpec, NIRI_26_12_ACTIONS, NIRI_ACTIONS, TRITON_ACTIONS};
use std::path::Path;

use kdl::{KdlNode, KdlValue};

use triton_engine::Chord;

use crate::niri::files::{self, Found, literal, node_text, quoted};

/// One line of a `binds` section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    /// The keys, as written: `Mod+Shift+V`.
    pub key: String,
    /// `hotkey-overlay-title`; `Some(None)` hides it from niri's overlay.
    pub title: Option<Option<String>>,
    /// `allow-when-locked=true`.
    pub allow_when_locked: bool,
    /// `repeat=false` / `repeat=true`.
    pub repeat: Option<bool>,
    /// `allow-inhibiting=false` / `allow-inhibiting=true`.
    pub allow_inhibiting: Option<bool>,
    /// `cooldown-ms=150`.
    pub cooldown_ms: Option<u32>,
    /// Any other properties, as written.
    pub extra_options: String,
    /// What is inside the braces.
    pub action: String,
}

impl Bind {
    pub fn new(key: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            title: None,
            allow_when_locked: false,
            repeat: None,
            allow_inhibiting: None,
            cooldown_ms: None,
            extra_options: String::new(),
            action: action.into(),
        }
    }

    /// Run a shell command.
    pub fn command(key: impl Into<String>, name: &str, command: &str) -> Self {
        Self {
            title: (!name.is_empty()).then(|| Some(name.to_owned())),
            ..Self::new(key, format!("spawn-sh {};", quoted(command)))
        }
    }

    pub fn at(&self, key: &str) -> bool {
        key_id(&self.key) == key_id(key)
    }

    /// As it is written inside `binds { }`.
    pub fn line(&self) -> String {
        let mut out = self.key.clone();
        if self.allow_when_locked {
            out.push_str(" allow-when-locked=true");
        }
        if let Some(repeat) = self.repeat {
            out.push_str(&format!(" repeat={repeat}"));
        }
        if let Some(allow) = self.allow_inhibiting {
            out.push_str(&format!(" allow-inhibiting={allow}"));
        }
        if let Some(ms) = self.cooldown_ms {
            out.push_str(&format!(" cooldown-ms={ms}"));
        }
        if !self.extra_options.is_empty() {
            out.push(' ');
            out.push_str(&self.extra_options);
        }
        match &self.title {
            Some(Some(title)) => {
                out.push_str(" hotkey-overlay-title=");
                out.push_str(&quoted(title));
            }
            Some(None) => out.push_str(" hotkey-overlay-title=null"),
            None => {}
        }
        out.push_str(" { ");
        out.push_str(&self.action);
        out.push_str(" }");
        out
    }

    /// Whether this bind uses compound `press {}` / `release {}` blocks or
    /// multiple top-level action nodes (niri 26.12+).
    pub fn is_compound(&self) -> bool {
        let Ok(doc) = crate::niri::parse_kdl(&self.action) else {
            return false;
        };
        let nodes = doc.nodes();
        nodes.len() > 1
            || nodes
                .iter()
                .any(|n| matches!(n.name().value(), "press" | "release") && n.children().is_some())
    }

    /// What it is called: its overlay title, or what it does in words.
    pub fn name(&self) -> String {
        if let Some(Some(title)) = &self.title {
            let plain = strip_markup(title);
            return plain
                .strip_prefix("Triton: ")
                .map_or(plain.clone(), str::to_owned);
        }
        if self.is_compound()
            && let Ok(doc) = crate::niri::parse_kdl(&self.action)
        {
            let parts: Vec<String> = doc
                .nodes()
                .iter()
                .filter_map(|node| {
                    let phase = node.name().value();
                    let first = node.children()?.nodes().first()?;
                    let verb = capitalised(&first.name().value().replace('-', " "));
                    Some(format!("{}: {verb}", capitalised(phase)))
                })
                .collect();
            if !parts.is_empty() {
                return parts.join(" / ");
            }
        }
        let words = self.words();
        match words.split_first() {
            Some((verb, args)) if verb == "spawn-sh" => args.join(" "),
            Some((verb, args)) if verb == "spawn" => match args {
                [triton, msg, rest @ ..] if triton == "triton" && msg == "msg" => {
                    capitalised(&rest.join(" "))
                }
                _ => format!("Run {}", args.join(" ")),
            },
            Some((verb, args)) => {
                let mut name = capitalised(&verb.replace('-', " "));
                for arg in args {
                    name.push(' ');
                    name.push_str(arg);
                }
                name
            }
            None => self.action.clone(),
        }
    }

    /// The first action's name and arguments.
    fn words(&self) -> Vec<String> {
        let Ok(doc) = crate::niri::parse_kdl(&self.action) else {
            return Vec::new();
        };
        let Some(node) = doc.nodes().first() else {
            return Vec::new();
        };
        std::iter::once(node.name().value().to_owned())
            .chain(
                node.entries()
                    .iter()
                    .filter(|e| e.name().is_none())
                    .map(|e| match e.value() {
                        KdlValue::String(text) => text.clone(),
                        value => literal(value),
                    }),
            )
            .collect()
    }

    pub fn category(&self) -> Category {
        let words = self.words();
        let verb = words.first().map_or("", String::as_str);
        let has = |part: &str| verb.contains(part);
        if self.key.contains("XF86") {
            Category::Hardware
        } else if verb.starts_with("spawn") {
            let shell = words
                .get(1)
                .is_some_and(|w| ["triton", "dms"].contains(&w.as_str()));
            if shell {
                Category::Shell
            } else {
                Category::Commands
            }
        } else if has("screenshot") || has("dynamic-cast") {
            Category::Screenshots
        } else if has("workspace") {
            Category::Workspaces
        } else if has("monitor") {
            Category::Monitors
        } else if ["window", "column", "floating", "fullscreen", "maximize"]
            .into_iter()
            .any(has)
        {
            Category::Windows
        } else {
            Category::System
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Shell,
    Commands,
    Windows,
    Workspaces,
    Monitors,
    Screenshots,
    Hardware,
    System,
}

impl Category {
    pub const ALL: [Self; 8] = [
        Self::Shell,
        Self::Commands,
        Self::Windows,
        Self::Workspaces,
        Self::Monitors,
        Self::Screenshots,
        Self::Hardware,
        Self::System,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Shell => "Shell",
            Self::Commands => "Apps and commands",
            Self::Windows => "Windows",
            Self::Workspaces => "Workspaces",
            Self::Monitors => "Monitors",
            Self::Screenshots => "Screenshots",
            Self::Hardware => "Media and hardware keys",
            Self::System => "System",
        }
    }
}

fn capitalised(words: &str) -> String {
    let mut out = words.to_owned();
    if let Some(first) = out.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    out
}

/// Normalize a generic modifier spelling to its canonical lowercase token.
fn canonical_modifier(part: &str) -> Option<&'static str> {
    Some(match part {
        "mod" | "win" | "super" => "super",
        "ctrl" | "control" => "ctrl",
        "alt" => "alt",
        "shift" => "shift",
        "mod5" | "iso_level3_shift" => "iso_level3_shift",
        "mod3" | "iso_level5_shift" => "iso_level5_shift",
        _ => return None,
    })
}

/// If `trigger` is a specific modifier keysym (e.g. `super_l`), return the
/// generic modifier it implies (`super`). In niri 26.12+, `Super+Super_L` and
/// `Super_L` are equivalent spellings of the same bind.
fn implied_modifier(trigger: &str) -> Option<&'static str> {
    Some(match trigger {
        "super_l" | "super_r" => "super",
        "control_l" | "control_r" => "ctrl",
        "alt_l" | "alt_r" => "alt",
        "shift_l" | "shift_r" => "shift",
        "iso_level3_shift" => "iso_level3_shift",
        "iso_level5_shift" => "iso_level5_shift",
        _ => return None,
    })
}

/// Parsed canonical representation of a niri keybind spec, shared by identity
/// (`key_id`) and non-transitive overlap checks (`keys_conflict`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct CanonicalKey {
    mods: Vec<String>,
    /// `None` when the bind is generic-modifier-only (e.g. `Mod`, `Alt+Shift`).
    trigger: Option<String>,
}

impl CanonicalKey {
    fn parse(key: &str) -> Option<Self> {
        let mut parts: Vec<String> = key
            .split('+')
            .map(|part| part.trim().to_ascii_lowercase())
            .filter(|part| !part.is_empty())
            .collect();
        let trigger = parts.pop()?;
        for part in &mut parts {
            if let Some(canon) = canonical_modifier(part) {
                *part = canon.to_owned();
            }
        }
        // Generic-modifier-only binds (e.g. `Alt+Shift` / `Shift+Alt`, or `Mod` / `Super`)
        // are order-independent in niri 26.12+.
        if let Some(trigger_mod) = canonical_modifier(&trigger) {
            parts.push(trigger_mod.to_owned());
            parts.sort_unstable();
            parts.dedup();
            return Some(Self {
                mods: parts,
                trigger: None,
            });
        }
        // `Super+Super_L` and `Super_L` are equivalent in niri 26.12+.
        if let Some(implied) = implied_modifier(&trigger) {
            parts.retain(|p| p != implied);
        }
        parts.sort_unstable();
        parts.dedup();
        Some(Self {
            mods: parts,
            trigger: Some(trigger),
        })
    }

    fn id(&self) -> String {
        match &self.trigger {
            None => self.mods.join("+"),
            Some(trigger) if self.mods.is_empty() => trigger.clone(),
            Some(trigger) => format!("{}+{trigger}", self.mods.join("+")),
        }
    }

    fn effective_modifier_set(&self) -> Option<Vec<String>> {
        let implied = implied_modifier(self.trigger.as_deref()?)?;
        let mut set = self.mods.clone();
        set.push(implied.to_owned());
        set.sort_unstable();
        set.dedup();
        Some(set)
    }
}

/// Keys written differently that niri takes for the same. `Mod` is Super in a
/// real session.
pub fn key_id(key: &str) -> String {
    CanonicalKey::parse(key).map(|k| k.id()).unwrap_or_default()
}

/// Whether two key specs conflict in niri (including non-transitive overlaps
/// introduced in niri 26.12 where a generic modifier like `Alt` or `Ctrl+Alt`
/// conflicts with side-specific keysyms like `Alt_L`, `Alt_R`, or `Alt+Control_L`,
/// while `Alt_L` and `Alt_R` remain distinct).
pub fn keys_conflict(a: &str, b: &str) -> bool {
    let (Some(ka), Some(kb)) = (CanonicalKey::parse(a), CanonicalKey::parse(b)) else {
        return key_id(a) == key_id(b);
    };
    if ka == kb {
        return true;
    }
    match (&ka.trigger, &kb.trigger) {
        // Generic-modifier-only vs side-specific modifier trigger: conflict if
        // the side-specific bind's effective generic modifier set matches.
        (None, Some(_)) => kb
            .effective_modifier_set()
            .is_some_and(|set| set == ka.mods),
        (Some(_), None) => ka
            .effective_modifier_set()
            .is_some_and(|set| set == kb.mods),
        _ => false,
    }
}
/// The keys as keycaps show them.
pub fn key_labels(key: &str) -> Vec<String> {
    key.split('+')
        .map(|part| {
            let part = part.trim();
            match part {
                "Mod" => "Super".to_owned(),
                "grave" | "Grave" => "`".to_owned(),
                "comma" | "Comma" => ",".to_owned(),
                "period" | "Period" => ".".to_owned(),
                "slash" | "Slash" => "/".to_owned(),
                "minus" | "Minus" => "-".to_owned(),
                "equal" | "Equal" => "=".to_owned(),
                "bracketleft" | "BracketLeft" => "[".to_owned(),
                "bracketright" | "BracketRight" => "]".to_owned(),
                other if other.len() == 1 => other.to_uppercase(),
                other => hardware_label(other).map_or_else(
                    || other.strip_prefix("XF86").unwrap_or(other).to_owned(),
                    str::to_owned,
                ),
            }
        })
        .collect()
}

/// What the media and hardware keys say on them, more or less.
fn hardware_label(key: &str) -> Option<&'static str> {
    Some(match key {
        "XF86AudioRaiseVolume" => "Volume up",
        "XF86AudioLowerVolume" => "Volume down",
        "XF86AudioMute" => "Mute",
        "XF86AudioMicMute" => "Mic mute",
        "XF86AudioPlay" => "Play",
        "XF86AudioPause" => "Pause",
        "XF86AudioNext" => "Next",
        "XF86AudioPrev" => "Previous",
        "XF86AudioStop" => "Stop",
        "XF86MonBrightnessUp" => "Brightness up",
        "XF86MonBrightnessDown" => "Brightness down",
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        "Page_Up" => "PgUp",
        "Page_Down" => "PgDn",
        "WheelScrollUp" => "Scroll up",
        "WheelScrollDown" => "Scroll down",
        "WheelScrollLeft" => "Scroll left",
        "WheelScrollRight" => "Scroll right",
        _ => return None,
    })
}

/// A recorded key press as niri writes it; `None` for one that would take a
/// plain key away from typing.
pub fn chord_key(chord: &Chord) -> Option<String> {
    let held = chord.modifiers;
    let name = chord.key.as_str();
    let alone = name.starts_with("XF86")
        || matches!(name, "Print" | "Pause")
        || name
            .strip_prefix('F')
            .is_some_and(|n| n.parse::<u8>().is_ok());
    if !(held.logo || held.ctrl || held.alt || alone) {
        return None;
    }
    let mut parts: Vec<String> = [
        (held.logo, "Mod"),
        (held.ctrl, "Ctrl"),
        (held.alt, "Alt"),
        (held.shift, "Shift"),
    ]
    .into_iter()
    .filter(|&(down, _)| down)
    .map(|(_, name)| name.to_owned())
    .collect();
    parts.push(if name.len() == 1 {
        name.to_uppercase()
    } else {
        name.to_owned()
    });
    Some(parts.join("+"))
}

// ── Reading KDL ──────────────────────────────────────────────────────────────

pub(crate) fn bind_from(node: &KdlNode) -> Bind {
    let mut title = None;
    let mut allow_when_locked = false;
    let mut repeat = None;
    let mut allow_inhibiting = None;
    let mut cooldown_ms = None;
    let mut extra = Vec::new();
    for entry in node.entries() {
        let Some(name) = entry.name() else {
            continue;
        };
        match name.value() {
            "hotkey-overlay-title" => {
                title = Some(entry.value().as_string().map(str::to_owned));
            }
            "allow-when-locked" => {
                allow_when_locked = entry.value().as_bool().unwrap_or(false);
            }
            "repeat" => {
                repeat = entry.value().as_bool();
            }
            "allow-inhibiting" => {
                allow_inhibiting = entry.value().as_bool();
            }
            "cooldown-ms" => {
                cooldown_ms = entry
                    .value()
                    .as_integer()
                    .and_then(|n| u32::try_from(n).ok());
            }
            other => {
                extra.push(format!("{other}={}", literal(entry.value())));
            }
        }
    }
    let action: Vec<String> = node
        .children()
        .map(|c| {
            c.nodes()
                .iter()
                .map(|child| {
                    let mut text = node_text(child);
                    // On a single line (`Mod { release { ... }; }`), KDL requires
                    // a `;` terminator after a child block's `}`.
                    if text.ends_with('}') {
                        text.push(';');
                    }
                    text
                })
                .collect()
        })
        .unwrap_or_default();
    Bind {
        key: node.name().value().to_owned(),
        title,
        allow_when_locked,
        repeat,
        allow_inhibiting,
        cooldown_ms,
        extra_options: extra.join(" "),
        action: action.join(" "),
    }
}

pub(crate) fn section_binds(node: &KdlNode) -> impl Iterator<Item = Bind> {
    node.children()
        .into_iter()
        .flat_map(|c| c.nodes())
        .map(bind_from)
}

/// Parse all `binds { ... }` sections from a KDL document (e.g. `triton/binds.kdl`).
pub fn parse_binds(text: &str) -> Result<Vec<Bind>, kdl::KdlError> {
    let doc = crate::niri::parse_kdl(text)?;
    Ok(doc
        .nodes()
        .iter()
        .filter(|node| node.name().value() == "binds")
        .flat_map(section_binds)
        .collect())
}

fn strip_markup(title: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in title.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Whether niri could read `action` as what goes inside a bind's braces.
pub fn is_one_action(action: &str) -> bool {
    crate::niri::parse_kdl(action).is_ok_and(|doc| doc.nodes().len() == 1)
}

// ── Direct-edit helpers ──────────────────────────────────────────────────────

/// Add or replace a bind in `binds`. If `replace_key` is given, removes that
/// previous key (if different) or updates it in place. Also removes any other
/// conflicting binds (including non-transitive overlaps like `Alt` vs `Alt_L`).
pub fn set_bind(binds: &mut Vec<Bind>, bind: Bind, replace_key: Option<&str>) {
    let new_id = key_id(&bind.key);
    let mut pending = Some(bind);
    let mut inserted_idx = None;
    if let Some(old_key) = replace_key
        && key_id(old_key) == new_id
    {
        if let Some(idx) = binds.iter().position(|b| b.at(old_key)) {
            binds[idx] = pending.take().expect("pending bind");
            inserted_idx = Some(idx);
        }
    } else if let Some(old_key) = replace_key {
        binds.retain(|b| !b.at(old_key));
    }
    if let Some(bind) = pending {
        if let Some(idx) = binds.iter().position(|b| keys_conflict(&b.key, &bind.key)) {
            binds[idx] = bind;
            inserted_idx = Some(idx);
        } else {
            binds.push(bind);
            inserted_idx = Some(binds.len() - 1);
        }
    }
    if let Some(keep) = inserted_idx {
        let kept_key = binds[keep].key.clone();
        let mut idx = 0;
        binds.retain(|b| {
            let current = idx;
            idx += 1;
            current == keep || !keys_conflict(&b.key, &kept_key)
        });
    }
}

/// Remove any bind matching `key` from `binds`.
pub fn remove_bind(binds: &mut Vec<Bind>, key: &str) {
    binds.retain(|b| !b.at(key));
}

// ── The whole picture ────────────────────────────────────────────────────────

/// Where a shortcut comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// Defined in `triton/binds.kdl`.
    Triton,
    /// A file of the user's, which Triton can override but not edit.
    File(String),
}

/// A shortcut as niri will act on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub bind: Bind,
    pub from: Origin,
    /// The user's files bind these keys too, underneath.
    pub beneath: bool,
    /// Their own files bind it after Triton's, so nothing here can change it.
    pub fixed: bool,
}

/// Why Settings treats a shortcut as read-only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadOnlyReason {
    /// Defined in a user file included after `triton/binds.kdl`.
    FixedFile(String),
    /// A compound niri 26.12 `press {}` / `release {}` bind preserved verbatim.
    CompoundAction,
}

impl Entry {
    /// Why Settings must treat this shortcut as read-only, if at all.
    pub fn read_only_reason(&self) -> Option<ReadOnlyReason> {
        if self.fixed {
            let file = match &self.from {
                Origin::File(file) => file.clone(),
                Origin::Triton => "triton/binds.kdl".to_owned(),
            };
            Some(ReadOnlyReason::FixedFile(file))
        } else if self.bind.is_compound() {
            Some(ReadOnlyReason::CompoundAction)
        } else {
            None
        }
    }

    /// Whether Settings must treat this shortcut as read-only (overridden by a
    /// later user file, or a compound niri 26.12 `press {}` / `release {}` bind).
    pub fn is_read_only(&self) -> bool {
        self.read_only_reason().is_some()
    }
}

/// The binds of the user's own files: those niri reads before `triton/binds.kdl`
/// and those it reads after.
#[derive(Debug, Clone, Default)]
pub struct Config {
    before: Vec<(Bind, String)>,
    after: Vec<(Bind, String)>,
    /// Files that could not be read.
    pub unread: Vec<String>,
}

impl Config {
    /// Read `config.kdl` in `dir` and what it includes, as niri would,
    /// skipping `triton/binds.kdl`.
    pub fn read(dir: &Path) -> Self {
        let mut config = Self::default();
        let ours = dir.join("triton").join("binds.kdl");
        let mut past = false;
        let unread = files::walk(dir, &ours, &mut |found| match found {
            Found::Ours => past = true,
            Found::Node(file, node) if node.name().value() == "binds" => {
                let into = if past {
                    &mut config.after
                } else {
                    &mut config.before
                };
                for bind in section_binds(node) {
                    into.retain(|(b, _)| !b.key.eq_ignore_ascii_case(&bind.key));
                    into.push((bind, file.to_owned()));
                }
            }
            Found::Node(..) => {}
        });
        config.unread = unread;
        config
    }

    /// Every shortcut in force, combining external files and `triton_binds`.
    pub fn listing(&self, triton_binds: &[Bind]) -> Vec<Entry> {
        let mut entries: Vec<Entry> = Vec::new();
        let beneath = |bind: &Bind| {
            self.before
                .iter()
                .any(|(b, _)| keys_conflict(&b.key, &bind.key))
        };
        let mut put = |bind: &Bind, from: Origin, fixed: bool| {
            entries.retain(|e| !keys_conflict(&e.bind.key, &bind.key));
            entries.push(Entry {
                bind: bind.clone(),
                from,
                beneath: beneath(bind),
                fixed,
            });
        };
        for (bind, file) in &self.before {
            put(bind, Origin::File(file.clone()), false);
        }
        for bind in triton_binds {
            put(bind, Origin::Triton, false);
        }
        for (bind, file) in &self.after {
            put(bind, Origin::File(file.clone()), true);
        }
        entries
    }
}

/// One UI row grouping all keys bound to the same action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionGroup {
    pub name: String,
    pub action: String,
    pub category: Category,
    pub entries: Vec<Entry>,
}

fn normalize_action(action: &str) -> String {
    action.trim().trim_end_matches(';').trim().to_owned()
}

/// Group entries by normalized action so one UI row can show all keys bound to
/// an action.
pub fn grouped_listing(config: &Config, triton_binds: &[Bind]) -> Vec<ActionGroup> {
    let entries = config.listing(triton_binds);
    let mut groups: Vec<ActionGroup> = Vec::new();
    for entry in entries {
        let norm = normalize_action(&entry.bind.action);
        if let Some(group) = groups.iter_mut().find(|g| g.action == norm) {
            group.entries.push(entry);
        } else {
            groups.push(ActionGroup {
                name: entry.bind.name(),
                action: norm,
                category: entry.bind.category(),
                entries: vec![entry],
            });
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(binds: &str) -> (tempfile::TempDir, Config) {
        let dir = tempfile::tempdir().expect("temp dir");
        let write = |name: &str, text: &str| {
            std::fs::write(dir.path().join(name), text).expect("write");
        };
        write(
            "config.kdl",
            "include \"mine.kdl\"\ninclude optional=true \"triton/binds.kdl\"\n\
             include optional=true \"absent.kdl\"\n",
        );
        std::fs::create_dir(dir.path().join("triton")).expect("dir");
        write("mine.kdl", &format!("binds {{\n{binds}\n}}\n"));
        let config = Config::read(dir.path());
        (dir, config)
    }

    fn find<'a>(entries: &'a [Entry], key: &str) -> Option<&'a Entry> {
        entries.iter().find(|e| e.bind.at(key))
    }

    #[test]
    fn binds_survive_being_written_and_read() {
        let (_dir, config) = config(
            "Mod+T hotkey-overlay-title=\"A \\\"term\\\"\" repeat=false { spawn \"foot\" \"-e\"; }\n\
             Mod+1 { focus-workspace 1; }\n\
             Mod+WheelScrollDown cooldown-ms=150 { focus-workspace-down; }",
        );
        let entries = config.listing(&[]);
        let term = &find(&entries, "Super+t").expect("term").bind;
        assert_eq!(term.name(), "A \"term\"");
        assert_eq!(term.repeat, Some(false));
        assert_eq!(
            term.line(),
            "Mod+T repeat=false hotkey-overlay-title=\"A \\\"term\\\"\" { spawn \"foot\" \"-e\"; }"
        );
        let one = &find(&entries, "Mod+1").expect("one").bind;
        assert_eq!(one.name(), "Focus workspace 1");
        assert_eq!(one.category(), Category::Workspaces);

        let wheel = &find(&entries, "Mod+WheelScrollDown").expect("wheel").bind;
        assert_eq!(wheel.cooldown_ms, Some(150));

        let kdl = format!("binds {{\n    {}\n}}\n", term.line());
        let parsed = parse_binds(&kdl).expect("parses");
        assert_eq!(parsed, vec![term.clone()]);
    }

    #[test]
    fn direct_edit_and_grouped_listing() {
        let mut binds = vec![
            Bind::new("Mod+T", "spawn \"foot\";"),
            Bind::new("Mod+Return", "spawn \"foot\";"),
            Bind::new("Mod+Q", "close-window;"),
        ];
        set_bind(
            &mut binds,
            Bind::new("Mod+X", "close-window;"),
            Some("Mod+Q"),
        );
        assert!(binds.iter().all(|b| !b.at("Mod+Q")));
        assert!(binds.iter().any(|b| b.at("Mod+X")));

        let groups = grouped_listing(&Config::default(), &binds);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].entries.len(), 2);
        assert_eq!(groups[1].entries.len(), 1);
    }

    #[test]
    fn chords_need_a_modifier_unless_the_key_types_nothing() {
        let chord = |key: &str, logo, shift| Chord {
            key: key.to_owned(),
            modifiers: triton_engine::Modifiers {
                logo,
                shift,
                ..Default::default()
            },
        };
        assert_eq!(chord_key(&chord("t", false, true)), None);
        assert_eq!(
            chord_key(&chord("t", true, true)).as_deref(),
            Some("Mod+Shift+T")
        );
        assert_eq!(chord_key(&chord("F5", false, false)).as_deref(), Some("F5"));
        assert_eq!(key_id("Mod+Shift+t"), key_id("Shift+Super+T"));
        assert_eq!(key_id("Super+Super_L"), key_id("Super_L"));
        assert_eq!(key_id("Ctrl+Control_R"), key_id("Control_R"));
        assert_eq!(key_id("Alt+Shift"), key_id("Shift+Alt"));
        assert_eq!(key_id("Mod"), key_id("Super"));
        assert!(keys_conflict("Alt", "Alt_L"));
        assert!(keys_conflict("Alt", "Alt_R"));
        assert!(!keys_conflict("Alt_L", "Alt_R"));
        assert!(keys_conflict("Ctrl+Alt", "Alt+Control_L"));
        assert!(keys_conflict("Ctrl+Alt", "Ctrl+Alt_R"));
        assert!(keys_conflict("Super+Super_L", "Super_L"));
        assert!(keys_conflict("Super", "Super_L"));
        assert!(!keys_conflict("Alt+Tab", "Alt_L"));
    }

    #[test]
    fn compound_press_release_binds_and_pass_through_round_trip() {
        let kdl = "binds {\n\
            Mod {\n\
                release { toggle-overview; }\n\
            }\n\
            Control_R pass-through=true {\n\
                press { spawn \"notify-send\" \"down\"; }\n\
                release { spawn \"notify-send\" \"up\"; }\n\
            }\n\
        }\n";
        let parsed = parse_binds(kdl).expect("parses");
        assert_eq!(parsed.len(), 2);
        assert!(parsed[0].is_compound());
        assert_eq!(parsed[0].name(), "Release: Toggle overview");
        assert!(parsed[1].is_compound());
        assert_eq!(parsed[1].extra_options, "pass-through=true");

        let rendered = crate::niri::binds::render_binds(&parsed);
        let reparsed = parse_binds(&rendered).expect("re-rendered compound binds parse");
        assert_eq!(reparsed, parsed);
    }
}
