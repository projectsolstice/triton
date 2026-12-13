//! Applications pinned to the Dock, kept in `triton/config.json` under
//! `"dock": { "pinned": [...] }`.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::prefs::read_json;
use crate::util::fs_util;

/// Ordered list of desktop-file / app ids pinned to the Dock.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DockPins {
    pub pinned: Vec<String>,
    file: Option<PathBuf>,
}

fn push_normalized(list: &mut Vec<String>, raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || list.iter().any(|p| p.eq_ignore_ascii_case(trimmed)) {
        return false;
    }
    list.push(trimmed.to_owned());
    true
}

impl DockPins {
    /// Load pinned apps from `config.json`. Missing or malformed fields yield
    /// an empty list.
    pub fn load(file: PathBuf) -> Self {
        let pinned = read_json(&file)
            .ok()
            .flatten()
            .and_then(|root| {
                let arr = root.get("dock")?.as_object()?.get("pinned")?.as_array()?;
                let mut out = Vec::new();
                for id in arr.iter().filter_map(Value::as_str) {
                    push_normalized(&mut out, id);
                }
                Some(out)
            })
            .unwrap_or_default();
        Self {
            pinned,
            file: Some(file),
        }
    }

    /// Build an in-memory pin list (fake dev backend and tests).
    pub fn from_list(ids: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let mut out = Vec::new();
        for id in ids {
            let id = id.into();
            push_normalized(&mut out, &id);
        }
        Self {
            pinned: out,
            file: None,
        }
    }

    pub fn is_pinned(&self, app_id: &str) -> bool {
        let trimmed = app_id.trim();
        self.pinned.iter().any(|p| p.eq_ignore_ascii_case(trimmed))
    }

    pub fn index_of(&self, app_id: &str) -> Option<usize> {
        let trimmed = app_id.trim();
        self.pinned
            .iter()
            .position(|p| p.eq_ignore_ascii_case(trimmed))
    }

    /// Pin `app_id` at the end if not already pinned. Returns `true` if changed.
    pub fn pin(&mut self, app_id: impl AsRef<str>) -> bool {
        push_normalized(&mut self.pinned, app_id.as_ref())
    }

    /// Remove `app_id` from the pin list. Returns `true` if changed.
    pub fn unpin(&mut self, app_id: &str) -> bool {
        let Some(idx) = self.index_of(app_id) else {
            return false;
        };
        self.pinned.remove(idx);
        true
    }

    /// Move the pinned app at `from` to `to`. Returns `true` if changed.
    pub fn move_pin(&mut self, from: usize, to: usize) -> bool {
        if from >= self.pinned.len() || to >= self.pinned.len() || from == to {
            return false;
        }
        let item = self.pinned.remove(from);
        self.pinned.insert(to, item);
        true
    }

    /// The `config.json` path, if backed by a file.
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// Persist pinned apps into `config.json`, preserving all other keys.
    pub fn save(&self) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        save_to(file, &self.pinned)
    }
}

/// Write `pinned` into `file` under `"dock": { "pinned": [...] }`.
pub fn save_to(file: &Path, pinned: &[String]) -> io::Result<()> {
    let text = render_into_config(file, pinned)?;
    fs_util::atomic_write(file, &text, "dock-pins").map_err(|(_, _, err)| err)
}

fn render_into_config(file: &Path, pinned: &[String]) -> io::Result<String> {
    let mut root = read_json(file)?.unwrap_or_default();
    if !root.contains_key("schema_version") {
        root.insert(
            "schema_version".to_owned(),
            Value::from(crate::migrate::CURRENT_VERSION),
        );
    }
    let dock = root
        .entry("dock".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !dock.is_object() {
        *dock = Value::Object(Map::new());
    }
    if let Some(obj) = dock.as_object_mut() {
        obj.insert(
            "pinned".to_owned(),
            Value::Array(pinned.iter().cloned().map(Value::String).collect()),
        );
    }
    let mut text = serde_json::to_string_pretty(&Value::Object(root))
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    text.push('\n');
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_round_trip_and_preserve_other_keys() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("config.json");
        std::fs::write(
            &file,
            r#"{
  "schema_version": 1,
  "dock": {
    "mode": "pinned",
    "magnification": true
  },
  "extra": 42
}
"#,
        )
        .expect("write");

        let mut pins = DockPins::load(file.clone());
        assert!(pins.pin(" firefox "));
        assert!(!pins.pin("Firefox"));
        assert!(pins.pin("com.mitchellh.ghostty"));
        assert!(pins.move_pin(1, 0));
        pins.save().expect("save");

        let reloaded = DockPins::load(file.clone());
        assert_eq!(reloaded.pinned, vec!["com.mitchellh.ghostty", "firefox"]);

        let raw = std::fs::read_to_string(&file).expect("read");
        let parsed: Value = serde_json::from_str(&raw).expect("json");
        assert_eq!(parsed["dock"]["mode"], "pinned");
        assert_eq!(parsed["dock"]["magnification"], true);
        assert_eq!(parsed["extra"], 42);
    }
}
