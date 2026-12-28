//! Native AT-SPI accessibility bridge (Phase 5 · #120).
//!
//! Translates each surface's [`BuiltFrame`] semantic UI tree (`nodes`, `role`,
//! `label`, `checked`, `expanded`, `flags`, live keyboard focus) into an
//! AT-SPI2-compatible accessibility tree ([`A11yTree`]) and exposes all
//! windows and their semantic child nodes to Linux assistive technologies
//! (Orca, screen readers, desktop automation) over the AT-SPI accessibility
//! D-Bus (`org.a11y.Bus` / `org.a11y.atspi.*`).
//!
//! ## Zero-overhead idle guarantee
//! When no assistive technology is active (`org.a11y.Status.IsEnabled == false`
//! and `ScreenReaderEnabled == false`), [`A11yBridge::is_active()`] returns
//! `false` via a single relaxed atomic load: `LayoutTree::record_nodes` stays
//! `false`, no semantic nodes are allocated, no snapshots are diffed, and zero
//! D-Bus traffic occurs (preserving Triton's 0fps idle budget).

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use crate::style::Rect;
use crate::ui::{BuiltFrame, NodeInfo, NodeKey, NodeKind};

/// Standard AT-SPI2 role identifiers (matching `AtspiRole` enum values).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum A11yRole {
    Unknown = 0,
    CheckBox = 7,
    ComboBox = 11,
    Dialog = 16,
    Frame = 23,
    Label = 29,
    List = 31,
    ListItem = 32,
    Menu = 33,
    MenuItem = 35,
    PageTab = 37,
    Panel = 39,
    PasswordText = 40,
    PushButton = 43,
    ScrollPane = 49,
    Slider = 52,
    SpinButton = 53,
    Text = 62,
    ToggleButton = 63,
    ToolTip = 65,
    Application = 75,
    Heading = 83,
    Switch = 128,
}

impl A11yRole {
    /// Human-readable AT-SPI role name (matches `GetRoleName`).
    pub const fn name(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::CheckBox => "check box",
            Self::ComboBox => "combo box",
            Self::Dialog => "dialog",
            Self::Frame => "frame",
            Self::Label => "label",
            Self::List => "list",
            Self::ListItem => "list item",
            Self::Menu => "menu",
            Self::MenuItem => "menu item",
            Self::PageTab => "page tab",
            Self::Panel => "panel",
            Self::PasswordText => "password text",
            Self::PushButton => "push button",
            Self::ScrollPane => "scroll pane",
            Self::Slider => "slider",
            Self::SpinButton => "spin button",
            Self::Text => "text",
            Self::ToggleButton => "toggle button",
            Self::ToolTip => "tool tip",
            Self::Application => "application",
            Self::Heading => "heading",
            Self::Switch => "switch",
        }
    }

    /// Map a Triton `NodeInfo` semantic role string / kind / flags to [`A11yRole`].
    pub fn from_node(node: &NodeInfo) -> Self {
        if let Some(role) = node.role {
            match role {
                "button" | "icon-button" => return Self::PushButton,
                "switch" => return Self::Switch,
                "checkbox" | "check-row" => return Self::CheckBox,
                "toggle" | "toggle-tile" => return Self::ToggleButton,
                "combobox" | "combo-row" => return Self::ComboBox,
                "spinbutton" | "spin-row" => return Self::SpinButton,
                "slider" => return Self::Slider,
                "dialog" | "alert-dialog" => return Self::Dialog,
                "menu" | "popover-menu" => return Self::Menu,
                "menuitem" | "menu-item" => return Self::MenuItem,
                "tab" => return Self::PageTab,
                "tooltip" => return Self::ToolTip,
                "heading" => return Self::Heading,
                "textbox" | "text-input" | "text-area" | "search" => return Self::Text,
                "password" => return Self::PasswordText,
                "list" => return Self::List,
                "listitem" | "row" => return Self::ListItem,
                _ => {}
            }
        }
        if node.checked.is_some() {
            return Self::ToggleButton;
        }
        match &node.kind {
            NodeKind::Text(_) => Self::Label,
            _ if node.flags.scrollable || node.flags.scrollable_x => Self::ScrollPane,
            _ if node.flags.focusable => Self::PushButton,
            _ => Self::Panel,
        }
    }
}

/// AT-SPI2 state flags packed into a 2-word `(low, high)` bitset matching
/// `org.a11y.atspi.Accessible.GetState` (`au`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct A11yStates {
    pub low: u32,
    pub high: u32,
}

impl A11yStates {
    // Standard AtspiStateType bit indices.
    pub const ACTIVE: u32 = 1;
    pub const CHECKED: u32 = 4;
    pub const ENABLED: u32 = 8;
    pub const EXPANDABLE: u32 = 9;
    pub const EXPANDED: u32 = 10;
    pub const FOCUSABLE: u32 = 11;
    pub const FOCUSED: u32 = 12;
    pub const SENSITIVE: u32 = 24;
    pub const SHOWING: u32 = 25;
    pub const VISIBLE: u32 = 29;
    pub const CHECKABLE: u32 = 38;

    pub fn set(&mut self, bit: u32) {
        if bit < 32 {
            self.low |= 1u32 << bit;
        } else if bit < 64 {
            self.high |= 1u32 << (bit - 32);
        }
    }

    pub fn contains(&self, bit: u32) -> bool {
        if bit < 32 {
            (self.low & (1u32 << bit)) != 0
        } else if bit < 64 {
            (self.high & (1u32 << (bit - 32))) != 0
        } else {
            false
        }
    }

    pub fn as_words(&self) -> [u32; 2] {
        [self.low, self.high]
    }
}

/// Stable identifier for one node in an [`A11yTree`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct A11yNodeId(pub u64);

impl A11yNodeId {
    pub const ROOT: Self = Self(0);

    pub fn object_path(self) -> String {
        if self == Self::ROOT {
            "/org/a11y/atspi/accessible/root".to_string()
        } else {
            format!("/org/a11y/atspi/accessible/n{:x}", self.0)
        }
    }
}

/// One accessible node in an [`A11yTree`].
#[derive(Debug, Clone, PartialEq)]
pub struct A11yNode {
    pub id: A11yNodeId,
    pub key: Option<NodeKey>,
    pub parent: Option<A11yNodeId>,
    pub children: Vec<A11yNodeId>,
    pub role: A11yRole,
    pub name: String,
    pub bounds: Rect,
    pub states: A11yStates,
    pub checked: Option<bool>,
    pub expanded: Option<bool>,
}

/// Semantic accessibility tree snapshot built from one or more [`BuiltFrame`]s.
///
/// The root node (`A11yNodeId::ROOT`) has role `Application` when hosting
/// multiple surfaces, or `Frame` for a single-surface snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct A11yTree {
    pub app_name: String,
    pub focused: Option<A11yNodeId>,
    pub nodes: HashMap<A11yNodeId, A11yNode>,
}

impl Default for A11yTree {
    fn default() -> Self {
        Self::empty("Triton")
    }
}

impl A11yTree {
    /// Construct an empty accessibility tree containing only the root node.
    pub fn empty(app_name: impl Into<String>) -> Self {
        Self::empty_with_role(app_name, A11yRole::Frame)
    }

    fn empty_with_role(app_name: impl Into<String>, role: A11yRole) -> Self {
        let app_name = app_name.into();
        let mut root_states = A11yStates::default();
        root_states.set(A11yStates::ACTIVE);
        root_states.set(A11yStates::ENABLED);
        root_states.set(A11yStates::SENSITIVE);
        root_states.set(A11yStates::SHOWING);
        root_states.set(A11yStates::VISIBLE);

        let mut nodes = HashMap::new();
        nodes.insert(
            A11yNodeId::ROOT,
            A11yNode {
                id: A11yNodeId::ROOT,
                key: None,
                parent: None,
                children: Vec::new(),
                role,
                name: app_name.clone(),
                bounds: Rect::new(0.0, 0.0, 0.0, 0.0),
                states: root_states,
                checked: None,
                expanded: None,
            },
        );
        Self {
            app_name,
            focused: None,
            nodes,
        }
    }

    /// Build an [`A11yTree`] from a laid-out [`BuiltFrame`] and live focus key.
    pub fn from_frame<M>(
        window_title: impl Into<String>,
        frame: &BuiltFrame<M>,
        focused_key: Option<NodeKey>,
    ) -> Self {
        let mut tree = Self::empty(window_title);
        if let Some(root) = tree.nodes.get_mut(&A11yNodeId::ROOT) {
            root.bounds = Rect::new(0.0, 0.0, frame.content_size.0, frame.content_size.1);
        }
        tree.append_frame_under(A11yNodeId::ROOT, 0, frame, focused_key);
        tree
    }

    /// Combine per-surface [`A11yTree`] snapshots under a single `Application`
    /// root so multi-window apps expose every live window concurrently.
    pub fn compose(app_name: impl Into<String>, surfaces: &BTreeMap<u64, A11yTree>) -> Self {
        let mut combined = Self::empty_with_role(app_name, A11yRole::Application);
        for (&surface_key, sub) in surfaces {
            // Mix `surface_key` into node IDs so different windows never collide.
            let remap = |id: A11yNodeId| -> A11yNodeId {
                let raw = id.0.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                    ^ surface_key.wrapping_mul(0xBF58_476D_1CE4_E5B9);
                A11yNodeId(if raw == 0 { u64::MAX } else { raw })
            };
            let frame_root = remap(A11yNodeId::ROOT);
            if let Some(app_root) = combined.nodes.get_mut(&A11yNodeId::ROOT) {
                app_root.children.push(frame_root);
            }
            if let Some(f) = sub.focused {
                combined.focused = Some(remap(f));
            }
            for (&orig_id, node) in &sub.nodes {
                let new_id = remap(orig_id);
                let new_parent = match node.parent {
                    None => Some(A11yNodeId::ROOT),
                    Some(p) => Some(remap(p)),
                };
                let new_children = node.children.iter().copied().map(remap).collect();
                combined.nodes.insert(
                    new_id,
                    A11yNode {
                        id: new_id,
                        key: node.key,
                        parent: new_parent,
                        children: new_children,
                        role: node.role,
                        name: node.name.clone(),
                        bounds: node.bounds,
                        states: node.states,
                        checked: node.checked,
                        expanded: node.expanded,
                    },
                );
            }
        }
        combined
    }

    fn append_frame_under<M>(
        &mut self,
        root_id: A11yNodeId,
        id_salt: u64,
        frame: &BuiltFrame<M>,
        focused_key: Option<NodeKey>,
    ) {
        let mut key_to_id: HashMap<NodeKey, A11yNodeId> = HashMap::new();
        let mut anon_seq: u64 = 1;

        for info in &frame.nodes {
            if info.opacity <= 0.01 {
                continue;
            }
            let text_content = match &info.kind {
                NodeKind::Text(s) if !s.trim().is_empty() => Some(s.as_str()),
                _ => None,
            };
            let is_semantic = info.role.is_some()
                || info.label.is_some()
                || info.checked.is_some()
                || info.expanded.is_some()
                || info.flags.focusable
                || text_content.is_some();
            if !is_semantic {
                continue;
            }

            let id = match info.key {
                Some(k) => {
                    let raw = k.0 ^ id_salt;
                    A11yNodeId(if raw == 0 { u64::MAX } else { raw })
                }
                None => {
                    let next = (0x8000_0000_0000_0000u64 | anon_seq) ^ id_salt;
                    anon_seq = anon_seq.wrapping_add(1);
                    A11yNodeId(if next == 0 { u64::MAX - 1 } else { next })
                }
            };
            if self.nodes.contains_key(&id) {
                continue;
            }

            let parent_id = info
                .path
                .iter()
                .rev()
                .skip_while(|&&k| Some(k) == info.key)
                .find_map(|k| key_to_id.get(k).copied())
                .unwrap_or(root_id);

            let role = A11yRole::from_node(info);
            let name = info
                .label
                .clone()
                .or_else(|| text_content.map(str::to_owned))
                .unwrap_or_default();

            let mut states = A11yStates::default();
            states.set(A11yStates::ENABLED);
            states.set(A11yStates::SENSITIVE);
            states.set(A11yStates::VISIBLE);
            states.set(A11yStates::SHOWING);
            if info.flags.focusable {
                states.set(A11yStates::FOCUSABLE);
            }
            if info.key.is_some() && info.key == focused_key {
                states.set(A11yStates::FOCUSED);
                self.focused = Some(id);
            }
            if let Some(checked) = info.checked {
                states.set(A11yStates::CHECKABLE);
                if checked {
                    states.set(A11yStates::CHECKED);
                }
            }
            if let Some(expanded) = info.expanded {
                states.set(A11yStates::EXPANDABLE);
                if expanded {
                    states.set(A11yStates::EXPANDED);
                }
            }

            if let Some(k) = info.key {
                key_to_id.insert(k, id);
            }
            if let Some(parent) = self.nodes.get_mut(&parent_id) {
                parent.children.push(id);
            }
            self.nodes.insert(
                id,
                A11yNode {
                    id,
                    key: info.key,
                    parent: Some(parent_id),
                    children: Vec::new(),
                    role,
                    name,
                    bounds: info.rect,
                    states,
                    checked: info.checked,
                    expanded: info.expanded,
                },
            );
        }

        // Attach descendant text labels to focusable/control parents that have
        // an empty name (e.g. a button wrapping a `text("Save")` child).
        let empty_named: Vec<(A11yNodeId, Vec<A11yNodeId>)> = self
            .nodes
            .values()
            .filter(|n| n.id != root_id && n.name.is_empty() && !n.children.is_empty())
            .map(|n| (n.id, n.children.clone()))
            .collect();
        for (id, children) in empty_named {
            let derived: String = children
                .iter()
                .filter_map(|cid| self.nodes.get(cid))
                .filter(|c| !c.name.is_empty())
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            if !derived.is_empty()
                && let Some(node) = self.nodes.get_mut(&id)
            {
                node.name = derived;
            }
        }
    }

    /// Compute the delta between `prev` and `self` so the AT-SPI bridge emits
    /// only genuine focus, state, or structure changes.
    pub fn diff(&self, prev: &Self) -> A11yTreeDiff {
        let focus_changed = (self.focused != prev.focused).then_some(self.focused);
        let prev_focused = if focus_changed.is_some() {
            prev.focused
        } else {
            None
        };
        let mut checked_changed = Vec::new();
        let mut expanded_changed = Vec::new();
        let mut name_changed = Vec::new();
        for (id, node) in &self.nodes {
            if let Some(old) = prev.nodes.get(id) {
                if old.checked != node.checked
                    && let Some(val) = node.checked
                {
                    checked_changed.push((*id, val));
                }
                if old.expanded != node.expanded
                    && let Some(val) = node.expanded
                {
                    expanded_changed.push((*id, val));
                }
                if old.name != node.name {
                    name_changed.push((*id, node.name.clone()));
                }
            }
        }
        let mut children_changed = Vec::new();
        for (parent_id, new_node) in &self.nodes {
            if let Some(old_node) = prev.nodes.get(parent_id)
                && old_node.children != new_node.children
            {
                for (index, &child) in old_node.children.iter().enumerate() {
                    if new_node.children.get(index) != Some(&child) {
                        children_changed.push(A11yChildChange {
                            parent: *parent_id,
                            kind: A11yChildChangeKind::Removed,
                            index,
                            child,
                        });
                    }
                }
                for (index, &child) in new_node.children.iter().enumerate() {
                    if old_node.children.get(index) != Some(&child) {
                        children_changed.push(A11yChildChange {
                            parent: *parent_id,
                            kind: A11yChildChangeKind::Added,
                            index,
                            child,
                        });
                    }
                }
            }
        }
        let added: Vec<A11yNodeId> = self
            .nodes
            .keys()
            .copied()
            .filter(|k| !prev.nodes.contains_key(k))
            .collect();
        let removed: Vec<A11yNodeId> = prev
            .nodes
            .keys()
            .copied()
            .filter(|k| !self.nodes.contains_key(k))
            .collect();
        let structure_changed =
            !added.is_empty() || !removed.is_empty() || !children_changed.is_empty();
        A11yTreeDiff {
            focus_changed,
            prev_focused,
            checked_changed,
            expanded_changed,
            name_changed,
            added,
            removed,
            children_changed,
            structure_changed,
        }
    }
}

/// Whether a child was added to or removed from a parent's child list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum A11yChildChangeKind {
    Added,
    Removed,
}

/// Per-parent structural child mutation used to emit AT-SPI `ChildrenChanged`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct A11yChildChange {
    pub parent: A11yNodeId,
    pub kind: A11yChildChangeKind,
    pub index: usize,
    pub child: A11yNodeId,
}

/// Minimal semantic diff between two consecutive [`A11yTree`] snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct A11yTreeDiff {
    /// `Some(new_focused)` when keyboard focus moved.
    pub focus_changed: Option<Option<A11yNodeId>>,
    /// The previously focused node when `focus_changed` is `Some`.
    pub prev_focused: Option<A11yNodeId>,
    /// Nodes whose `checked` boolean toggled.
    pub checked_changed: Vec<(A11yNodeId, bool)>,
    /// Nodes whose `expanded` boolean toggled.
    pub expanded_changed: Vec<(A11yNodeId, bool)>,
    /// Nodes whose accessible name changed.
    pub name_changed: Vec<(A11yNodeId, String)>,
    /// Newly mounted semantic node IDs.
    pub added: Vec<A11yNodeId>,
    /// Unmounted semantic node IDs.
    pub removed: Vec<A11yNodeId>,
    /// Per-parent child additions, removals, reparentings, and reorders.
    pub children_changed: Vec<A11yChildChange>,
    /// Whether nodes were added, removed, reparented, or reordered.
    pub structure_changed: bool,
}

impl A11yTreeDiff {
    pub fn is_empty(&self) -> bool {
        self.focus_changed.is_none()
            && self.checked_changed.is_empty()
            && self.expanded_changed.is_empty()
            && self.name_changed.is_empty()
            && !self.structure_changed
    }
}

/// Runtime AT-SPI accessibility bridge owned by the Wayland platform host.
///
/// Tracks each live surface independently so multiple windows coexist under the
/// `Application` root without overwriting each other. When no assistive
/// technology is running, [`Self::is_active()`] is `false` and
/// [`Self::publish_surface()`] is a zero-cost no-op.
pub struct A11yBridge {
    app_name: String,
    active: Arc<AtomicBool>,
    tree: Arc<RwLock<A11yTree>>,
    surfaces: BTreeMap<u64, A11yTree>,
    last_published: Option<A11yTree>,
    #[cfg(feature = "portal")]
    diff_tx: Option<tokio::sync::mpsc::UnboundedSender<A11yTreeDiff>>,
}

impl std::fmt::Debug for A11yBridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("A11yBridge")
            .field("active", &self.is_active())
            .field("surfaces", &self.surfaces.len())
            .finish_non_exhaustive()
    }
}

impl A11yBridge {
    /// Create a bridge that lazily probes `org.a11y.Status` on a background
    /// thread (when the `portal` feature is enabled) without blocking startup.
    pub fn new(app_name: impl Into<String>) -> Self {
        let app_name = app_name.into();
        let active = Arc::new(AtomicBool::new(false));
        let tree = Arc::new(RwLock::new(A11yTree::empty_with_role(
            app_name.clone(),
            A11yRole::Application,
        )));

        #[cfg(feature = "portal")]
        let diff_tx = {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            spawn_atspi_watcher(Arc::clone(&active), Arc::clone(&tree), app_name.clone(), rx);
            Some(tx)
        };

        Self {
            app_name,
            active,
            tree,
            surfaces: BTreeMap::new(),
            last_published: None,
            #[cfg(feature = "portal")]
            diff_tx,
        }
    }

    /// Create an inactive, offline bridge (for unit tests / headless mode).
    pub fn inert(app_name: impl Into<String>) -> Self {
        let app_name = app_name.into();
        Self {
            app_name: app_name.clone(),
            active: Arc::new(AtomicBool::new(false)),
            tree: Arc::new(RwLock::new(A11yTree::empty_with_role(
                app_name,
                A11yRole::Application,
            ))),
            surfaces: BTreeMap::new(),
            last_published: None,
            #[cfg(feature = "portal")]
            diff_tx: None,
        }
    }

    /// Whether an assistive technology is currently active and observing this app.
    #[inline]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    /// Update the application name exposed on the AT-SPI root node when `name`
    /// is non-empty.
    pub fn set_app_name(&mut self, name: impl Into<String>) {
        let name = name.into();
        if name.is_empty() {
            return;
        }
        self.app_name = name.clone();
        if let Ok(mut guard) = self.tree.write() {
            guard.app_name = name.clone();
            if let Some(root) = guard.nodes.get_mut(&A11yNodeId::ROOT) {
                root.name = name;
            }
        }
    }

    /// Force-enable or disable the bridge (primarily for tests).
    pub fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Release);
    }

    /// Read a clone of the most recently published composed [`A11yTree`].
    pub fn snapshot(&self) -> A11yTree {
        self.tree
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    /// Remove a destroyed surface from the composed accessibility tree.
    pub fn remove_surface(&mut self, surface_key: u64) -> Option<A11yTreeDiff> {
        if self.surfaces.remove(&surface_key).is_none() || !self.is_active() {
            return None;
        }
        self.recompose_and_emit()
    }

    /// Publish a single surface's semantic tree (convenience wrapper over
    /// [`Self::publish_surface`] using surface key `0`).
    pub fn publish<M>(
        &mut self,
        window_title: &str,
        frame: &BuiltFrame<M>,
        focused_key: Option<NodeKey>,
    ) -> Option<A11yTreeDiff> {
        self.publish_surface(0, window_title, frame, focused_key)
    }

    /// Publish surface `surface_key`'s semantic tree if AT-SPI is active,
    /// composing all live surfaces under the `Application` root and forwarding
    /// any non-empty [`A11yTreeDiff`] to the AT-SPI D-Bus task.
    pub fn publish_surface<M>(
        &mut self,
        surface_key: u64,
        window_title: &str,
        frame: &BuiltFrame<M>,
        focused_key: Option<NodeKey>,
    ) -> Option<A11yTreeDiff> {
        if !self.is_active() {
            return None;
        }
        let sub = A11yTree::from_frame(window_title, frame, focused_key);
        self.surfaces.insert(surface_key, sub);
        self.recompose_and_emit()
    }

    fn recompose_and_emit(&mut self) -> Option<A11yTreeDiff> {
        let next = A11yTree::compose(self.app_name.clone(), &self.surfaces);
        let diff = match &self.last_published {
            Some(prev) => next.diff(prev),
            None => A11yTreeDiff {
                focus_changed: Some(next.focused),
                prev_focused: None,
                added: next.nodes.keys().copied().collect(),
                structure_changed: true,
                ..A11yTreeDiff::default()
            },
        };
        if diff.is_empty() {
            return None;
        }
        if let Ok(mut guard) = self.tree.write() {
            *guard = next.clone();
        }
        self.last_published = Some(next);
        #[cfg(feature = "portal")]
        if let Some(tx) = &self.diff_tx {
            let _ = tx.send(diff.clone());
        }
        Some(diff)
    }
}

#[cfg(feature = "portal")]
fn spawn_atspi_watcher(
    active: Arc<AtomicBool>,
    tree: Arc<RwLock<A11yTree>>,
    app_name: String,
    diff_rx: tokio::sync::mpsc::UnboundedReceiver<A11yTreeDiff>,
) {
    let _ = std::thread::Builder::new()
        .name("triton-atspi".into())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(run_atspi_session(active, tree, app_name, diff_rx));
        });
}

#[cfg(feature = "portal")]
async fn run_atspi_session(
    active: Arc<AtomicBool>,
    tree: Arc<RwLock<A11yTree>>,
    app_name: String,
    mut diff_rx: tokio::sync::mpsc::UnboundedReceiver<A11yTreeDiff>,
) {
    use futures_util::StreamExt as _;
    use zbus::fdo::PropertiesProxy;

    let Ok(session) = zbus::Connection::session().await else {
        return;
    };

    let status_proxy = PropertiesProxy::builder(&session)
        .destination("org.a11y.Bus")
        .path("/org/a11y/bus")
        .build()
        .await
        .ok();

    let mut enabled = check_atspi_enabled(status_proxy.as_ref()).await;
    active.store(enabled, Ordering::Release);

    let mut a11y_conn: Option<zbus::Connection> = None;
    if enabled {
        a11y_conn = connect_and_embed_atspi(&session, Arc::clone(&tree), &app_name).await;
    }

    let Some(proxy) = status_proxy else {
        return;
    };
    let Ok(mut stream) = proxy.receive_properties_changed().await else {
        return;
    };

    loop {
        tokio::select! {
            maybe_signal = stream.next() => {
                let Some(signal) = maybe_signal else { break };
                let Ok(args) = signal.args() else { continue };
                if args.interface_name().as_str() != "org.a11y.Status" {
                    continue;
                }
                let next_enabled = check_atspi_enabled(Some(&proxy)).await;
                if next_enabled != enabled {
                    enabled = next_enabled;
                    active.store(enabled, Ordering::Release);
                    if enabled && a11y_conn.is_none() {
                        a11y_conn = connect_and_embed_atspi(&session, Arc::clone(&tree), &app_name).await;
                    } else if !enabled {
                        a11y_conn = None;
                    }
                }
            }
            maybe_diff = diff_rx.recv() => {
                let Some(diff) = maybe_diff else { break };
                if let Some(conn) = &a11y_conn {
                    sync_and_emit_atspi(conn, &tree, &diff).await;
                }
            }
        }
    }
}

#[cfg(feature = "portal")]
async fn check_atspi_enabled(proxy: Option<&zbus::fdo::PropertiesProxy<'_>>) -> bool {
    let Some(p) = proxy else {
        return false;
    };
    let Ok(iface) = zbus::names::InterfaceName::try_from("org.a11y.Status") else {
        return false;
    };
    let is_enabled = p
        .get(iface.clone(), "IsEnabled")
        .await
        .ok()
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false);
    let sr_enabled = p
        .get(iface, "ScreenReaderEnabled")
        .await
        .ok()
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false);
    is_enabled || sr_enabled
}

#[cfg(feature = "portal")]
async fn connect_and_embed_atspi(
    session: &zbus::Connection,
    tree: Arc<RwLock<A11yTree>>,
    app_name: &str,
) -> Option<zbus::Connection> {
    let addr: String = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.a11y.Bus"),
            "GetAddress",
            &(),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    if addr.is_empty() {
        return None;
    }
    let conn = zbus::connection::Builder::address(addr.as_str())
        .build()
        .await
        .ok()?;

    let bus_name = conn
        .unique_name()
        .map(|n| n.as_str().to_owned())
        .unwrap_or_default();

    let desktop_parent: Arc<RwLock<Option<(String, zbus::OwnedObjectPath)>>> =
        Arc::new(RwLock::new(None));

    let root_obj = AtspiNodeObject {
        id: A11yNodeId::ROOT,
        app_name: app_name.to_owned(),
        bus_name: bus_name.clone(),
        tree: Arc::clone(&tree),
        desktop_parent: Arc::clone(&desktop_parent),
    };
    let _ = conn
        .object_server()
        .at("/org/a11y/atspi/accessible/root", root_obj)
        .await;
    let _ = conn
        .object_server()
        .at(
            "/org/a11y/atspi/accessible/root",
            AtspiApplicationObject {
                app_name: app_name.to_owned(),
            },
        )
        .await;
    let _ = conn
        .object_server()
        .at(
            "/org/a11y/atspi/accessible/root",
            AtspiComponentObject {
                id: A11yNodeId::ROOT,
                tree: Arc::clone(&tree),
            },
        )
        .await;

    // Register any nodes already present in the tree (e.g. after AT-SPI re-enable).
    let existing_ids: Vec<A11yNodeId> = tree
        .read()
        .map(|t| {
            t.nodes
                .keys()
                .copied()
                .filter(|&id| id != A11yNodeId::ROOT)
                .collect()
        })
        .unwrap_or_default();
    for id in existing_ids {
        let path = id.object_path();
        let _ = conn
            .object_server()
            .at(
                path.as_str(),
                AtspiNodeObject {
                    id,
                    app_name: app_name.to_owned(),
                    bus_name: bus_name.clone(),
                    tree: Arc::clone(&tree),
                    desktop_parent: Arc::clone(&desktop_parent),
                },
            )
            .await;
        let _ = conn
            .object_server()
            .at(
                path.as_str(),
                AtspiComponentObject {
                    id,
                    tree: Arc::clone(&tree),
                },
            )
            .await;
    }

    // Register this application with the AT-SPI registry using the required
    // `(so)` structured object reference signature, retaining the returned
    // desktop parent so `ROOT.Parent` points back to the registry.
    if let Ok(root_path) = zbus::ObjectPath::try_from("/org/a11y/atspi/accessible/root") {
        match conn
            .call_method(
                Some("org.a11y.atspi.Registry"),
                "/org/a11y/atspi/accessible/root",
                Some("org.a11y.atspi.Socket"),
                "Embed",
                &((bus_name.as_str(), root_path),),
            )
            .await
        {
            Ok(reply) => {
                if let Ok(parent_ref) = reply
                    .body()
                    .deserialize::<(String, zbus::OwnedObjectPath)>()
                    && let Ok(mut guard) = desktop_parent.write()
                {
                    *guard = Some(parent_ref);
                }
            }
            Err(err) => {
                tracing::warn!(%err, "AT-SPI Socket.Embed registration failed");
            }
        }
    }
    Some(conn)
}

#[cfg(feature = "portal")]
async fn sync_and_emit_atspi(
    conn: &zbus::Connection,
    tree: &Arc<RwLock<A11yTree>>,
    diff: &A11yTreeDiff,
) {
    let bus_name = conn
        .unique_name()
        .map(|n| n.as_str().to_owned())
        .unwrap_or_default();
    let app_name = tree
        .read()
        .map(|t| t.app_name.clone())
        .unwrap_or_else(|_| "Triton".into());

    // Register newly mounted child objects so screen readers can traverse them.
    let empty_parent: Arc<RwLock<Option<(String, zbus::OwnedObjectPath)>>> =
        Arc::new(RwLock::new(None));
    for &id in &diff.added {
        if id == A11yNodeId::ROOT {
            continue;
        }
        let path = id.object_path();
        let _ = conn
            .object_server()
            .at(
                path.as_str(),
                AtspiNodeObject {
                    id,
                    app_name: app_name.clone(),
                    bus_name: bus_name.clone(),
                    tree: Arc::clone(tree),
                    desktop_parent: Arc::clone(&empty_parent),
                },
            )
            .await;
        let _ = conn
            .object_server()
            .at(
                path.as_str(),
                AtspiComponentObject {
                    id,
                    tree: Arc::clone(tree),
                },
            )
            .await;
    }

    // Unregister removed child objects.
    for &id in &diff.removed {
        if id == A11yNodeId::ROOT {
            continue;
        }
        let path = id.object_path();
        let _ = conn
            .object_server()
            .remove::<AtspiNodeObject, _>(path.as_str())
            .await;
        let _ = conn
            .object_server()
            .remove::<AtspiComponentObject, _>(path.as_str())
            .await;
    }

    // Emit AT-SPI Event.Object signals for focus, checked, expanded, and structure changes.
    if let Some(new_focused) = diff.focus_changed {
        if let Some(prev_id) = diff.prev_focused {
            emit_state_changed(conn, &bus_name, prev_id, "focused", false).await;
        }
        if let Some(focused_id) = new_focused {
            emit_state_changed(conn, &bus_name, focused_id, "focused", true).await;
        }
    }
    for &(id, val) in &diff.checked_changed {
        emit_state_changed(conn, &bus_name, id, "checked", val).await;
    }
    for &(id, val) in &diff.expanded_changed {
        emit_state_changed(conn, &bus_name, id, "expanded", val).await;
    }
    for (id, new_name) in &diff.name_changed {
        emit_property_changed(conn, *id, "accessible-name", new_name).await;
    }
    if diff.structure_changed {
        emit_children_changed(conn, &bus_name, diff).await;
    }
}

#[cfg(feature = "portal")]
async fn emit_property_changed(conn: &zbus::Connection, id: A11yNodeId, prop: &str, value: &str) {
    let path = id.object_path();
    let Ok(obj_path) = zbus::ObjectPath::try_from(path.as_str()) else {
        return;
    };
    let props: HashMap<&str, zbus::Variant<'_>> = HashMap::new();
    let _ = conn
        .emit_signal(
            None::<&str>,
            obj_path,
            "org.a11y.atspi.Event.Object",
            "PropertyChange",
            &(prop, 0i32, 0i32, zbus::Variant::from(value), props),
        )
        .await;
}

#[cfg(feature = "portal")]
async fn emit_children_changed(conn: &zbus::Connection, bus_name: &str, diff: &A11yTreeDiff) {
    let props: HashMap<&str, zbus::Variant<'_>> = HashMap::new();
    for change in &diff.children_changed {
        let parent_path_str = change.parent.object_path();
        let child_path_str = change.child.object_path();
        let Ok(parent_path) = zbus::ObjectPath::try_from(parent_path_str.as_str()) else {
            continue;
        };
        let Ok(child_path) = zbus::ObjectPath::try_from(child_path_str.as_str()) else {
            continue;
        };
        let kind = match change.kind {
            A11yChildChangeKind::Added => "add",
            A11yChildChangeKind::Removed => "remove",
        };
        let index = i32::try_from(change.index).unwrap_or(-1);
        let child_ref = zbus::Variant::from((bus_name, child_path));
        let _ = conn
            .emit_signal(
                None::<&str>,
                &parent_path,
                "org.a11y.atspi.Event.Object",
                "ChildrenChanged",
                &(kind, index, 0i32, child_ref, &props),
            )
            .await;
    }
}

#[cfg(feature = "portal")]
async fn emit_state_changed(
    conn: &zbus::Connection,
    bus_name: &str,
    id: A11yNodeId,
    state: &str,
    enabled: bool,
) {
    let path = id.object_path();
    let Ok(obj_path) = zbus::ObjectPath::try_from(path.as_str()) else {
        return;
    };
    let detail1: i32 = i32::from(enabled);
    let detail2: i32 = 0;
    let any = zbus::Variant::I32(0);
    let props: HashMap<&str, zbus::Variant<'_>> = HashMap::new();
    let _ = conn
        .emit_signal(
            None::<&str>,
            obj_path,
            "org.a11y.atspi.Event.Object",
            "StateChanged",
            &(state, detail1, detail2, any, props),
        )
        .await;
    let _ = bus_name;
}

#[cfg(feature = "portal")]
struct AtspiNodeObject {
    id: A11yNodeId,
    app_name: String,
    bus_name: String,
    tree: Arc<RwLock<A11yTree>>,
    desktop_parent: Arc<RwLock<Option<(String, zbus::OwnedObjectPath)>>>,
}

#[cfg(feature = "portal")]
struct AtspiApplicationObject {
    app_name: String,
}

#[cfg(feature = "portal")]
#[zbus::interface(name = "org.a11y.atspi.Application")]
impl AtspiApplicationObject {
    #[zbus(property)]
    fn toolkit_name(&self) -> String {
        "triton".to_owned()
    }

    #[zbus(property)]
    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_owned()
    }

    #[zbus(property)]
    fn atspi_version(&self) -> String {
        "2.1".to_owned()
    }

    #[zbus(property)]
    fn id(&self) -> i32 {
        let _ = &self.app_name;
        i32::try_from(std::process::id()).unwrap_or(0)
    }
}

#[cfg(feature = "portal")]
#[zbus::interface(name = "org.a11y.atspi.Accessible")]
impl AtspiNodeObject {
    #[zbus(property)]
    fn name(&self) -> String {
        self.tree
            .read()
            .ok()
            .and_then(|t| t.nodes.get(&self.id).map(|n| n.name.clone()))
            .unwrap_or_else(|| self.app_name.clone())
    }

    #[zbus(property)]
    fn description(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn child_count(&self) -> i32 {
        self.tree
            .read()
            .ok()
            .and_then(|t| t.nodes.get(&self.id).map(|n| n.children.len()))
            .and_then(|len| i32::try_from(len).ok())
            .unwrap_or(0)
    }

    #[zbus(property)]
    fn parent(&self) -> (String, zbus::OwnedObjectPath) {
        if self.id == A11yNodeId::ROOT
            && let Ok(guard) = self.desktop_parent.read()
            && let Some(parent_ref) = guard.as_ref()
        {
            return parent_ref.clone();
        }
        let parent_path = self
            .tree
            .read()
            .ok()
            .and_then(|t| t.nodes.get(&self.id).and_then(|n| n.parent))
            .map(A11yNodeId::object_path)
            .unwrap_or_else(|| "/org/a11y/atspi/null".to_string());
        let owned = zbus::OwnedObjectPath::try_from(parent_path)
            .unwrap_or_else(|_| zbus::OwnedObjectPath::default());
        (self.bus_name.clone(), owned)
    }

    #[zbus(property)]
    fn locale(&self) -> String {
        String::new()
    }

    fn get_interfaces(&self) -> Vec<String> {
        let mut ifaces = vec![
            "org.a11y.atspi.Accessible".to_owned(),
            "org.a11y.atspi.Component".to_owned(),
        ];
        if self.id == A11yNodeId::ROOT {
            ifaces.push("org.a11y.atspi.Application".to_owned());
        }
        ifaces
    }

    fn get_application(&self) -> (String, zbus::OwnedObjectPath) {
        let owned = zbus::OwnedObjectPath::try_from("/org/a11y/atspi/accessible/root")
            .unwrap_or_else(|_| zbus::OwnedObjectPath::default());
        (self.bus_name.clone(), owned)
    }

    fn get_attributes(&self) -> HashMap<String, String> {
        HashMap::new()
    }

    fn get_localized_role_name(&self) -> String {
        self.get_role_name()
    }

    fn get_child_at_index(&self, index: i32) -> (String, zbus::OwnedObjectPath) {
        let path = usize::try_from(index)
            .ok()
            .and_then(|idx| {
                self.tree.read().ok().and_then(|t| {
                    t.nodes
                        .get(&self.id)
                        .and_then(|n| n.children.get(idx).copied())
                })
            })
            .map(A11yNodeId::object_path)
            .unwrap_or_else(|| "/org/a11y/atspi/null".to_string());
        let owned = zbus::OwnedObjectPath::try_from(path)
            .unwrap_or_else(|_| zbus::OwnedObjectPath::default());
        (self.bus_name.clone(), owned)
    }

    fn get_children(&self) -> Vec<(String, zbus::OwnedObjectPath)> {
        self.tree
            .read()
            .ok()
            .and_then(|t| t.nodes.get(&self.id).map(|n| n.children.clone()))
            .unwrap_or_default()
            .into_iter()
            .filter_map(|cid| {
                zbus::OwnedObjectPath::try_from(cid.object_path())
                    .ok()
                    .map(|p| (self.bus_name.clone(), p))
            })
            .collect()
    }

    fn get_index_in_parent(&self) -> i32 {
        let Ok(t) = self.tree.read() else {
            return -1;
        };
        let Some(parent_id) = t.nodes.get(&self.id).and_then(|n| n.parent) else {
            return -1;
        };
        t.nodes
            .get(&parent_id)
            .and_then(|p| p.children.iter().position(|&c| c == self.id))
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1)
    }

    fn get_role(&self) -> u32 {
        self.tree
            .read()
            .ok()
            .and_then(|t| t.nodes.get(&self.id).map(|n| n.role as u32))
            .unwrap_or(A11yRole::Unknown as u32)
    }

    fn get_role_name(&self) -> String {
        self.tree
            .read()
            .ok()
            .and_then(|t| t.nodes.get(&self.id).map(|n| n.role.name().to_string()))
            .unwrap_or_else(|| A11yRole::Unknown.name().to_string())
    }

    fn get_state(&self) -> Vec<u32> {
        self.tree
            .read()
            .ok()
            .and_then(|t| t.nodes.get(&self.id).map(|n| n.states.as_words().to_vec()))
            .unwrap_or_else(|| vec![0, 0])
    }
}

#[cfg(feature = "portal")]
struct AtspiComponentObject {
    id: A11yNodeId,
    tree: Arc<RwLock<A11yTree>>,
}

#[cfg(feature = "portal")]
#[zbus::interface(name = "org.a11y.atspi.Component")]
impl AtspiComponentObject {
    fn get_extents(&self, _coord_type: u32) -> (i32, i32, i32, i32) {
        self.tree
            .read()
            .ok()
            .and_then(|t| t.nodes.get(&self.id).map(|n| n.bounds))
            .map(|r| {
                (
                    r.x.round() as i32,
                    r.y.round() as i32,
                    r.w.round().max(0.0) as i32,
                    r.h.round().max(0.0) as i32,
                )
            })
            .unwrap_or((0, 0, 0, 0))
    }

    fn contains(&self, x: i32, y: i32, _coord_type: u32) -> bool {
        self.tree
            .read()
            .ok()
            .and_then(|t| t.nodes.get(&self.id).map(|n| n.bounds))
            .is_some_and(|r| r.contains(x as f32, y as f32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{InteractionState, LayoutTree, WidgetStateStore, col, row, text};
    use crate::{Animator, ImageStore, TextEngine, ViewContext};
    use std::time::Instant;
    use triton_design::color::Color;
    use triton_design::typography::TypeStyle;

    #[test]
    fn a11y_tree_extracts_roles_labels_focus_expanded_and_multi_window_trees() {
        let mut text_engine = TextEngine::new();
        let mut anim = Animator::new();
        let mut state = WidgetStateStore::new();
        let mut interaction = InteractionState::default();
        let images = ImageStore::new();
        let mut layout = LayoutTree::new();
        let mut draw_list = crate::draw::DrawList::default();
        let now = Instant::now();

        let btn_key = NodeKey::named("save-btn");
        let switch_key = NodeKey::named("wifi-switch");
        let exp_key = NodeKey::named("details-expander");
        interaction.focused = Some(btn_key);

        let build = |checked: bool,
                     expanded: bool,
                     interaction: &InteractionState,
                     state: &mut WidgetStateStore,
                     text_engine: &mut TextEngine,
                     anim: &mut Animator,
                     layout: &mut LayoutTree,
                     draw_list: &mut crate::draw::DrawList| {
            let mut ctx = ViewContext {
                now,
                logical_size: (640, 480),
                scale: 1.0,
                window_focused: true,
                window_tiled: false,
                window_fullscreen: false,
                window_maximized: false,
                interaction,
                state,
                scope: None,
                text: text_engine,
                anim,
                images: &images,
            };
            let el = col::<()>()
                .w(640.0)
                .h(480.0)
                .child(
                    row()
                        .id(btn_key)
                        .focusable()
                        .semantic_role("button")
                        .child(text("Save", TypeStyle::LABEL_L, Color::WHITE)),
                )
                .child(
                    row()
                        .id(switch_key)
                        .focusable()
                        .semantic_role("switch")
                        .semantic_label("Wi-Fi")
                        .semantic_checked(checked),
                )
                .child(
                    row()
                        .id(exp_key)
                        .focusable()
                        .semantic_role("button")
                        .semantic_label("Troubleshooting")
                        .semantic_expanded(expanded),
                );
            layout.layout_and_paint(el, (Some(640.0), Some(480.0)), &mut ctx, draw_list)
        };

        let frame1 = build(
            false,
            false,
            &interaction,
            &mut state,
            &mut text_engine,
            &mut anim,
            &mut layout,
            &mut draw_list,
        );

        let mut bridge = A11yBridge::inert("Settings");
        assert!(
            bridge
                .publish_surface(1, "Main", &frame1, interaction.focused)
                .is_none()
        );

        bridge.set_active(true);
        let diff1 = bridge
            .publish_surface(1, "Main", &frame1, interaction.focused)
            .expect("first active publish emits diff");
        assert!(diff1.structure_changed);

        // Publish a second window and verify both coexist under the Application root.
        let diff_w2 = bridge
            .publish_surface(2, "Inspector", &frame1, None)
            .expect("second window adds new frame under root");
        assert!(diff_w2.structure_changed);

        let snap = bridge.snapshot();
        let app_root = snap.nodes.get(&A11yNodeId::ROOT).expect("root present");
        assert_eq!(app_root.role, A11yRole::Application);
        assert_eq!(app_root.children.len(), 2);

        let exp_node = snap
            .nodes
            .values()
            .find(|n| n.key == Some(exp_key))
            .expect("expander node present");
        assert!(exp_node.states.contains(A11yStates::EXPANDABLE));
        assert!(!exp_node.states.contains(A11yStates::EXPANDED));

        // Toggle switch + expand disclosure + move focus.
        interaction.focused = Some(switch_key);
        let frame2 = build(
            true,
            true,
            &interaction,
            &mut state,
            &mut text_engine,
            &mut anim,
            &mut layout,
            &mut draw_list,
        );
        let diff2 = bridge
            .publish_surface(1, "Main", &frame2, interaction.focused)
            .expect("changed frame emits diff");
        assert!(diff2.focus_changed.is_some());
        assert!(diff2.prev_focused.is_some());
        assert_eq!(diff2.checked_changed.len(), 1);
        assert!(diff2.checked_changed[0].1);
        assert_eq!(diff2.expanded_changed.len(), 1);
        assert!(diff2.expanded_changed[0].1);

        // Verify per-parent ChildrenChanged tracking for nested add, remove, and reorder.
        let mut prev_tree = A11yTree::default();
        let p1 = A11yNodeId(10);
        let p2 = A11yNodeId(20);
        let c1 = A11yNodeId(101);
        let c2 = A11yNodeId(102);
        let c3 = A11yNodeId(103);
        let mk = |id, parent, children: Vec<A11yNodeId>| A11yNode {
            id,
            key: None,
            parent,
            children,
            role: A11yRole::Panel,
            name: String::new(),
            bounds: Rect::new(0.0, 0.0, 10.0, 10.0),
            states: A11yStates::default(),
            checked: None,
            expanded: None,
        };
        prev_tree
            .nodes
            .insert(p1, mk(p1, Some(A11yNodeId::ROOT), vec![c1, c2]));
        prev_tree
            .nodes
            .insert(p2, mk(p2, Some(A11yNodeId::ROOT), vec![]));
        prev_tree.nodes.insert(c1, mk(c1, Some(p1), vec![]));
        prev_tree.nodes.insert(c2, mk(c2, Some(p1), vec![]));

        // Move c2 from p1 to p2, add c3 to p1, and reorder p1.
        let mut next_tree = A11yTree::default();
        next_tree
            .nodes
            .insert(p1, mk(p1, Some(A11yNodeId::ROOT), vec![c3, c1]));
        next_tree
            .nodes
            .insert(p2, mk(p2, Some(A11yNodeId::ROOT), vec![c2]));
        next_tree.nodes.insert(c1, mk(c1, Some(p1), vec![]));
        next_tree.nodes.insert(c2, mk(c2, Some(p2), vec![]));
        next_tree.nodes.insert(c3, mk(c3, Some(p1), vec![]));

        let diff3 = next_tree.diff(&prev_tree);
        assert!(diff3.structure_changed);
        assert!(diff3.children_changed.contains(&A11yChildChange {
            parent: p1,
            kind: A11yChildChangeKind::Removed,
            index: 1,
            child: c2,
        }));
        assert!(diff3.children_changed.contains(&A11yChildChange {
            parent: p2,
            kind: A11yChildChangeKind::Added,
            index: 0,
            child: c2,
        }));
        assert!(diff3.children_changed.contains(&A11yChildChange {
            parent: p1,
            kind: A11yChildChangeKind::Added,
            index: 0,
            child: c3,
        }));
    }
}
