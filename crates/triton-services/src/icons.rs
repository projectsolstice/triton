//! Freedesktop icon theme lookup.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use crate::xdg;

/// Themes tried after the configured one and everything it inherits.
const FALLBACKS: &[&str] = &["hicolor", "Adwaita", "AdwaitaLegacy", "breeze"];

/// One `Directories=` entry of a theme.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Dir {
    path: String,
    /// Largest pixel size the directory's icons are meant for.
    size: u32,
    scalable: bool,
}

#[derive(Debug, Default)]
struct Index {
    inherits: Vec<String>,
    dirs: Vec<Dir>,
    stamp: Stamp,
}

fn parse_index(text: &str) -> Index {
    let mut index = Index::default();
    let mut section = "";
    let mut listed: HashSet<&str> = HashSet::new();
    let mut current: Option<Dir> = None;
    let mut dirs = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            dirs.extend(current.take());
            section = name;
            if section != "Icon Theme" {
                current = Some(Dir {
                    path: section.to_owned(),
                    size: 0,
                    scalable: false,
                });
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if section == "Icon Theme" {
            match key {
                "Inherits" => {
                    index.inherits = value.split(',').map(str::to_owned).collect();
                }
                "Directories" | "ScaledDirectories" => {
                    listed.extend(value.split(',').filter(|d| !d.is_empty()));
                }
                _ => {}
            }
        } else if let Some(dir) = &mut current {
            match key {
                "Size" => {
                    let size = value.parse().unwrap_or(0);
                    dir.size = dir.size.max(size);
                }
                "Scale" => {
                    let scale: u32 = value.parse().unwrap_or(1);
                    dir.size = dir.size.saturating_mul(scale.max(1));
                }
                "Type" => dir.scalable = value == "Scalable",
                _ => {}
            }
        }
    }
    dirs.extend(current.take());
    index.dirs = dirs
        .into_iter()
        .filter(|d| listed.contains(d.path.as_str()))
        .collect();
    index
}

/// What a file looked like when it was read: any edit or replacement
/// changes it.
type Stamp = (Option<SystemTime>, u64, u64);
/// Parsed `index.theme` files by path.
type Parsed = Mutex<HashMap<PathBuf, (Stamp, Arc<Index>)>>;

fn path_stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok(), meta.len(), meta.ino()))
}

/// `index.theme` at `path`, parsed once for as long as the file stays the
/// same: themes are large, and every icon looks through several.
fn read_index(path: &Path) -> Option<Arc<Index>> {
    static PARSED: OnceLock<Parsed> = OnceLock::new();
    let stamp = path_stamp(path)?;
    let parsed = PARSED.get_or_init(Mutex::default);
    if let Some((seen, index)) = parsed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(path)
        && *seen == stamp
    {
        return Some(Arc::clone(index));
    }
    let mut parsed_index = parse_index(&std::fs::read_to_string(path).ok()?);
    parsed_index.stamp = stamp;
    let index = Arc::new(parsed_index);
    parsed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(path.to_path_buf(), (stamp, Arc::clone(&index)));
    Some(index)
}

/// Icon file format, ordered by preference (vector before bitmap).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum IconFormat {
    Svg,
    Png,
}

impl IconFormat {
    const fn ext(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Png => "png",
        }
    }
}

/// Every `.svg` / `.png` icon present under one `(root, theme)` directory tree,
/// keyed by icon stem (`foo` for `foo.svg`), along with the directory stamps
/// needed to detect added or removed icons inside any subdirectory.
#[derive(Debug, Default)]
struct ThemeFiles {
    by_name: HashMap<String, Vec<(usize, IconFormat)>>,
    dir_stamps: Vec<(PathBuf, Option<Stamp>)>,
}

impl ThemeFiles {
    fn is_fresh(&self) -> bool {
        self.dir_stamps
            .iter()
            .all(|(path, seen)| path_stamp(path) == *seen)
    }
}

type FileCache = Mutex<HashMap<PathBuf, (Stamp, Option<Stamp>, Arc<ThemeFiles>)>>;

fn scan_theme_files(theme_root: &Path, index: &Index) -> ThemeFiles {
    let mut by_name: HashMap<String, Vec<(usize, IconFormat)>> = HashMap::new();
    let mut dir_stamps = Vec::new();
    if !theme_root.is_dir() {
        return ThemeFiles {
            by_name,
            dir_stamps,
        };
    }
    dir_stamps.reserve(index.dirs.len());
    for (dir_idx, dir) in index.dirs.iter().enumerate() {
        let dir_path = theme_root.join(&dir.path);
        let stamp = path_stamp(&dir_path);
        let Ok(entries) = std::fs::read_dir(&dir_path) else {
            dir_stamps.push((dir_path, stamp));
            continue;
        };
        dir_stamps.push((dir_path, stamp));
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let (stem, format) = if let Some(stem) = name.strip_suffix(".svg") {
                (stem, IconFormat::Svg)
            } else if let Some(stem) = name.strip_suffix(".png") {
                (stem, IconFormat::Png)
            } else {
                continue;
            };
            // `read_dir` yields files and symlinks alike; follow symlinks only
            // when needed (`file_type` is free on Linux/d_type for regular files).
            let is_file = match entry.file_type() {
                Ok(ft) if ft.is_file() => true,
                Ok(ft) if ft.is_symlink() => entry.path().is_file(),
                _ => false,
            };
            if is_file {
                by_name
                    .entry(stem.to_owned())
                    .or_default()
                    .push((dir_idx, format));
            }
        }
    }
    ThemeFiles {
        by_name,
        dir_stamps,
    }
}

fn read_theme_files(theme_root: &Path, index: &Index) -> Arc<ThemeFiles> {
    static FILES: OnceLock<FileCache> = OnceLock::new();
    let root_stamp = path_stamp(theme_root);
    let cache = FILES.get_or_init(Mutex::default);
    let cached = cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(theme_root)
        .filter(|(idx_stamp, seen_root, _)| *idx_stamp == index.stamp && *seen_root == root_stamp)
        .map(|(_, _, files)| Arc::clone(files));
    if let Some(files) = cached
        && files.is_fresh()
    {
        return files;
    }
    let files = Arc::new(scan_theme_files(theme_root, index));
    cache.lock().unwrap_or_else(PoisonError::into_inner).insert(
        theme_root.to_path_buf(),
        (index.stamp, root_stamp, Arc::clone(&files)),
    );
    files
}

/// Prefer vectors, then the smallest bitmap that is large enough, then the
/// largest one there is.
fn rank(dir: &Dir, size: u32) -> (u8, u32) {
    if dir.scalable {
        (0, u32::MAX - dir.size)
    } else if dir.size >= size {
        (1, dir.size)
    } else {
        (2, u32::MAX - dir.size)
    }
}

/// Where to look for icons.
#[derive(Debug, Clone, Default)]
pub struct Theme {
    /// Directories that contain themes (`.../icons`).
    pub roots: Vec<PathBuf>,
    /// Theme names to try, most preferred first.
    pub names: Vec<String>,
    /// Flat directories tried last (`/usr/share/pixmaps`).
    pub flat: Vec<PathBuf>,
}

impl Theme {
    /// The running user's icon theme.
    pub fn current() -> Self {
        let data = xdg::data_dirs();
        let mut roots: Vec<PathBuf> = xdg::home().map(|h| h.join(".icons")).into_iter().collect();
        roots.extend(data.iter().map(|d| d.join("icons")));
        let flat = data.iter().map(|d| d.join("pixmaps")).collect();
        let configured = xdg::config_home()
            .and_then(|c| std::fs::read_to_string(c.join("gtk-3.0/settings.ini")).ok())
            .and_then(|text| {
                text.lines().find_map(|l| {
                    let (key, value) = l.split_once('=')?;
                    (key.trim() == "gtk-icon-theme-name").then(|| value.trim().to_owned())
                })
            });
        Self {
            roots,
            names: configured
                .into_iter()
                .chain(FALLBACKS.iter().map(|s| (*s).to_owned()))
                .collect(),
            flat,
        }
    }

    fn index(&self, name: &str) -> Option<Arc<Index>> {
        self.roots
            .iter()
            .find_map(|root| read_index(&root.join(name).join("index.theme")))
    }

    fn in_theme(&self, theme: &str, index: &Index, icon: &str, size: u32) -> Option<PathBuf> {
        let mut best = None;
        for (root_idx, root) in self.roots.iter().enumerate() {
            let theme_root = root.join(theme);
            let files = read_theme_files(&theme_root, index);
            let Some(hits) = files.by_name.get(icon) else {
                continue;
            };
            for &(dir_idx, format) in hits {
                let candidate = (rank(&index.dirs[dir_idx], size), dir_idx, root_idx, format);
                if best.is_none_or(|b| candidate < b) {
                    best = Some(candidate);
                }
            }
        }
        let (_, dir_idx, root_idx, format) = best?;
        Some(
            self.roots[root_idx]
                .join(theme)
                .join(&index.dirs[dir_idx].path)
                .join(format!("{icon}.{}", format.ext())),
        )
    }

    /// The file for `icon` (a theme name or an absolute path) best suited to
    /// `size` physical pixels. Blocking.
    pub fn lookup(&self, icon: &str, size: u32) -> Option<PathBuf> {
        if icon.starts_with('/') {
            return Path::new(icon).is_file().then(|| PathBuf::from(icon));
        }
        // Names never reach outside the theme directories.
        if icon.is_empty() || icon.contains('/') {
            return None;
        }
        // Some entries wrongly carry an extension.
        let icon = icon
            .strip_suffix(".png")
            .or_else(|| icon.strip_suffix(".svg"))
            .unwrap_or(icon);
        let mut queue: Vec<String> = self.names.clone();
        let mut visited = HashSet::new();
        let mut next = 0;
        while let Some(theme) = queue.get(next).cloned() {
            next += 1;
            if !visited.insert(theme.clone()) {
                continue;
            }
            let Some(index) = self.index(&theme) else {
                continue;
            };
            if let Some(path) = self.in_theme(&theme, &index, icon, size) {
                return Some(path);
            }
            // Parents come before the remaining fallbacks.
            let at = next.min(queue.len());
            for (offset, parent) in index.inherits.iter().enumerate() {
                queue.insert(at + offset, parent.clone());
            }
        }
        self.flat.iter().find_map(|dir| {
            ["svg", "png"]
                .iter()
                .map(|ext| dir.join(format!("{icon}.{ext}")))
                .find(|path| path.is_file())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    fn theme(root: &Path, name: &str, inherits: &str, dirs: &[(&str, u32, &str)]) {
        let base = root.join(name);
        std::fs::create_dir_all(&base).expect("dir");
        let list: Vec<&str> = dirs.iter().map(|d| d.0).collect();
        let mut index = format!(
            "[Icon Theme]\nInherits={inherits}\nDirectories={}\n",
            list.join(",")
        );
        for (path, size, kind) in dirs {
            writeln!(index, "[{path}]\nSize={size}\nType={kind}").expect("string");
        }
        std::fs::write(base.join("index.theme"), index).expect("index");
    }

    fn file(root: &Path, relative: &str) -> PathBuf {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(&path, b"x").expect("file");
        path
    }

    #[test]
    fn prefers_configured_theme_then_parents_then_size() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        theme(root, "mine", "parent", &[("32x32/apps", 32, "Fixed")]);
        theme(
            root,
            "parent",
            "",
            &[("64x64/apps", 64, "Fixed"), ("16x16/apps", 16, "Fixed")],
        );
        theme(root, "hicolor", "", &[("scalable/apps", 48, "Scalable")]);
        let mine = file(root, "mine/32x32/apps/own.png");
        let large = file(root, "parent/64x64/apps/inherited.png");
        file(root, "parent/16x16/apps/inherited.png");
        let vector = file(root, "hicolor/scalable/apps/generic.svg");
        let flat = file(root, "pixmaps/loose.png");
        let lookup = Theme {
            roots: vec![root.to_path_buf()],
            names: vec!["mine".to_owned(), "hicolor".to_owned()],
            flat: vec![root.join("pixmaps")],
        };
        assert_eq!(lookup.lookup("own", 48), Some(mine));
        assert_eq!(lookup.lookup("inherited", 48), Some(large));
        assert_eq!(lookup.lookup("generic", 48), Some(vector));
        assert_eq!(lookup.lookup("loose.png", 48), Some(flat.clone()));
        assert_eq!(lookup.lookup("missing", 48), None);
        assert_eq!(lookup.lookup("../loose", 48), None);
        let absolute = flat.to_string_lossy().into_owned();
        assert_eq!(lookup.lookup(&absolute, 48), Some(flat));
    }

    #[test]
    fn an_edited_index_is_read_again() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        theme(root, "mine", "", &[("32x32/apps", 32, "Fixed")]);
        let small = file(root, "mine/32x32/apps/app.png");
        let large = file(root, "mine/128x128/apps/app.png");
        let lookup = Theme {
            roots: vec![root.to_path_buf()],
            names: vec!["mine".to_owned()],
            flat: Vec::new(),
        };
        assert_eq!(lookup.lookup("app", 128), Some(small.clone()));
        assert_eq!(lookup.lookup("app", 128), Some(small));
        theme(
            root,
            "mine",
            "",
            &[("32x32/apps", 32, "Fixed"), ("128x128/apps", 128, "Fixed")],
        );
        assert_eq!(lookup.lookup("app", 128), Some(large));
    }

    #[test]
    fn added_and_removed_icons_in_subdirs_invalidate_the_cache() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        theme(root, "mine", "", &[("48x48/apps", 48, "Fixed")]);
        let existing = file(root, "mine/48x48/apps/existing.png");
        let lookup = Theme {
            roots: vec![root.to_path_buf()],
            names: vec!["mine".to_owned()],
            flat: Vec::new(),
        };
        assert_eq!(lookup.lookup("existing", 48), Some(existing.clone()));
        assert_eq!(lookup.lookup("fresh", 48), None);

        // Add a new icon inside the already-cached subdirectory.
        let fresh = file(root, "mine/48x48/apps/fresh.svg");
        assert_eq!(lookup.lookup("fresh", 48), Some(fresh));

        // Remove the existing icon and confirm it is no longer returned.
        std::fs::remove_file(&existing).expect("remove");
        assert_eq!(lookup.lookup("existing", 48), None);
    }
}
