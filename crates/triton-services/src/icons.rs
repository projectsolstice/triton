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
    let mut current: Option<(Dir, u32)> = None;
    let mut dirs = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            if let Some((mut dir, scale)) = current.take() {
                dir.size = dir.size.saturating_mul(scale);
                dirs.push(dir);
            }
            section = name;
            if section != "Icon Theme" {
                current = Some((
                    Dir {
                        path: section.to_owned(),
                        size: 0,
                        scalable: false,
                    },
                    1u32,
                ));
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
        } else if let Some((dir, scale)) = &mut current {
            match key {
                "Size" => {
                    let size = value.parse().unwrap_or(0);
                    dir.size = dir.size.max(size);
                }
                "Scale" => {
                    let parsed: u32 = value.parse().unwrap_or(1);
                    *scale = parsed.max(1);
                }
                "Type" => dir.scalable = value == "Scalable",
                _ => {}
            }
        }
    }
    if let Some((mut dir, scale)) = current.take() {
        dir.size = dir.size.saturating_mul(scale);
        dirs.push(dir);
    }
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
/// keyed by icon stem (`foo` for `foo.svg`), along with the directory metadata
/// (merged from `index.theme` + any discovered unlisted subdirectories such as
/// Flatpak/Nix/user `hicolor` overlays) and directory stamps for cache freshness.
#[derive(Debug, Default)]
struct ThemeFiles {
    dirs: Vec<Dir>,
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

type FileCache = Mutex<HashMap<PathBuf, (Option<Stamp>, Option<Stamp>, Arc<ThemeFiles>)>>;

/// Infer `(size, scalable)` from a freedesktop icon subdirectory name such as
/// `scalable/apps`, `256x256/apps`, `128x128@2/apps`, or `symbolic/apps`.
fn infer_dir_meta(rel: &str) -> Dir {
    let first = rel.split('/').next().unwrap_or(rel);
    if first.eq_ignore_ascii_case("scalable") || first.eq_ignore_ascii_case("symbolic") {
        return Dir {
            path: rel.to_owned(),
            size: 48,
            scalable: true,
        };
    }
    let (dims, scale) = match first.split_once('@') {
        Some((d, s)) => (
            d,
            s.trim_end_matches('x').parse::<u32>().unwrap_or(1).max(1),
        ),
        None => (first, 1),
    };
    let base = dims
        .split_once('x')
        .and_then(|(w, _)| w.parse::<u32>().ok())
        .or_else(|| dims.parse::<u32>().ok())
        .unwrap_or(48);
    Dir {
        path: rel.to_owned(),
        size: base.saturating_mul(scale),
        scalable: false,
    }
}

/// Discover standard 1-level and 2-level icon subdirectories under `theme_root`
/// that are not already listed in `seen_paths` (handles Flatpak/Nix/user overlays
/// that omit `index.theme` or add sizes like `256x256/apps` not in `/usr`).
fn discover_unlisted_dirs(
    theme_root: &Path,
    seen_paths: &mut HashSet<String>,
    dirs: &mut Vec<Dir>,
) {
    let Ok(top_entries) = std::fs::read_dir(theme_root) else {
        return;
    };
    let mut tops: Vec<(String, PathBuf)> = top_entries
        .flatten()
        .filter_map(|top| {
            let ft = top.file_type().ok()?;
            if !ft.is_dir() && !(ft.is_symlink() && top.path().is_dir()) {
                return None;
            }
            let top_str = top.file_name().to_str()?.to_owned();
            if top_str.starts_with('.') {
                return None;
            }
            Some((top_str, top.path()))
        })
        .collect();
    tops.sort_by(|a, b| a.0.cmp(&b.0));

    for (top_str, top_path) in tops {
        let mut had_subdirs = false;
        if let Ok(sub_entries) = std::fs::read_dir(&top_path) {
            let mut subs: Vec<String> = sub_entries
                .flatten()
                .filter_map(|sub| {
                    let sft = sub.file_type().ok()?;
                    if !sft.is_dir() && !(sft.is_symlink() && sub.path().is_dir()) {
                        return None;
                    }
                    let sub_str = sub.file_name().to_str()?.to_owned();
                    if sub_str.starts_with('.') {
                        return None;
                    }
                    Some(sub_str)
                })
                .collect();
            subs.sort();
            for sub_str in subs {
                had_subdirs = true;
                let rel = format!("{top_str}/{sub_str}");
                if seen_paths.insert(rel.clone()) {
                    dirs.push(infer_dir_meta(&rel));
                }
            }
        }
        if !had_subdirs && seen_paths.insert(top_str.clone()) {
            dirs.push(infer_dir_meta(&top_str));
        }
    }
}

fn scan_theme_files(theme_root: &Path, index: Option<&Index>) -> ThemeFiles {
    let mut by_name: HashMap<String, Vec<(usize, IconFormat)>> = HashMap::new();
    let mut dir_stamps = Vec::new();
    if !theme_root.is_dir() {
        return ThemeFiles {
            dirs: Vec::new(),
            by_name,
            dir_stamps,
        };
    }
    let mut dirs: Vec<Dir> = index.map(|idx| idx.dirs.clone()).unwrap_or_default();
    if index.is_none() {
        let mut seen: HashSet<String> = HashSet::new();
        discover_unlisted_dirs(theme_root, &mut seen, &mut dirs);
    }

    dir_stamps.reserve(dirs.len());
    for (dir_idx, dir) in dirs.iter().enumerate() {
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
        dirs,
        by_name,
        dir_stamps,
    }
}

fn read_theme_files(theme_root: &Path, index: Option<&Index>) -> Arc<ThemeFiles> {
    static FILES: OnceLock<FileCache> = OnceLock::new();
    let idx_stamp = index.map(|i| i.stamp);
    let root_stamp = path_stamp(theme_root);
    let cache = FILES.get_or_init(Mutex::default);
    let cached = cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(theme_root)
        .filter(|(seen_idx, seen_root, _)| *seen_idx == idx_stamp && *seen_root == root_stamp)
        .map(|(_, _, files)| Arc::clone(files));
    if let Some(files) = cached
        && files.is_fresh()
    {
        return files;
    }
    let files = Arc::new(scan_theme_files(theme_root, index));
    cache.lock().unwrap_or_else(PoisonError::into_inner).insert(
        theme_root.to_path_buf(),
        (idx_stamp, root_stamp, Arc::clone(&files)),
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
        let mut data = xdg::data_dirs();
        // Ensure standard Flatpak export dirs are always searched even when
        // the shell daemon started with a minimal XDG_DATA_DIRS.
        if let Some(home) = xdg::home() {
            let user_flatpak = home.join(".local/share/flatpak/exports/share");
            if !data.contains(&user_flatpak) {
                data.push(user_flatpak);
            }
        }
        let sys_flatpak = PathBuf::from("/var/lib/flatpak/exports/share");
        if !data.contains(&sys_flatpak) {
            data.push(sys_flatpak);
        }
        let mut roots: Vec<PathBuf> = xdg::home().map(|h| h.join(".icons")).into_iter().collect();
        for dir in &data {
            let icons = dir.join("icons");
            if !roots.contains(&icons) {
                roots.push(icons);
            }
        }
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

    fn indices(&self, name: &str) -> Vec<Arc<Index>> {
        self.roots
            .iter()
            .filter_map(|root| read_index(&root.join(name).join("index.theme")))
            .collect()
    }

    fn in_theme(&self, theme: &str, icon: &str, size: u32) -> Option<PathBuf> {
        type CandidateKey = ((u8, u32), usize, usize, IconFormat);
        let mut best: Option<(CandidateKey, PathBuf)> = None;
        for (root_idx, root) in self.roots.iter().enumerate() {
            let theme_root = root.join(theme);
            if !theme_root.is_dir() {
                continue;
            }
            let local_index = read_index(&theme_root.join("index.theme"));
            let files = read_theme_files(&theme_root, local_index.as_deref());
            let Some(hits) = files.by_name.get(icon) else {
                continue;
            };
            for &(dir_idx, format) in hits {
                let dir = &files.dirs[dir_idx];
                // Prefer higher-priority roots (user/Flatpak over system) when rank ties.
                let key: CandidateKey = (rank(dir, size), root_idx, dir_idx, format);
                let better = best.as_ref().is_none_or(|(bk, _)| key < *bk);
                if better {
                    let path = theme_root
                        .join(&dir.path)
                        .join(format!("{icon}.{}", format.ext()));
                    best = Some((key, path));
                }
            }
        }
        best.map(|(_, path)| path)
    }

    fn lookup_exact(&self, icon: &str, size: u32) -> Option<PathBuf> {
        let mut queue: Vec<String> = self.names.clone();
        let mut visited = HashSet::new();
        let mut next = 0;
        while let Some(theme) = queue.get(next).cloned() {
            next += 1;
            if !visited.insert(theme.clone()) {
                continue;
            }
            if let Some(path) = self.in_theme(&theme, icon, size) {
                return Some(path);
            }
            // Parents come before the remaining fallbacks (merge inherits across all roots).
            let mut at = next.min(queue.len());
            for index in self.indices(&theme) {
                for parent in &index.inherits {
                    if !parent.is_empty() {
                        queue.insert(at, parent.clone());
                        at += 1;
                    }
                }
            }
        }
        self.flat.iter().find_map(|dir| {
            ["svg", "png"]
                .iter()
                .map(|ext| dir.join(format!("{icon}.{ext}")))
                .find(|path| path.is_file())
        })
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
            .or_else(|| icon.strip_suffix(".xpm"))
            .unwrap_or(icon);
        self.lookup_exact(icon, size).or_else(|| {
            if let Some(stripped) = icon.strip_suffix("-symbolic") {
                self.lookup_exact(stripped, size)
            } else {
                self.lookup_exact(&format!("{icon}-symbolic"), size)
            }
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
