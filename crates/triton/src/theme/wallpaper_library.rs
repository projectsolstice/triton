//! The wallpapers there are to choose from, and the one that was chosen.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tracing::warn;

use crate::pictures::PictureKey;
use crate::util::fs_util;

const EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
/// Enough for a large collection without keeping an unbounded list.
const MAX_LISTED: usize = 500;
/// Where the stand-in wallpapers pretend to be.
const SAMPLE_DIR: &str = "/triton-samples";
const SAMPLES: [&str; 7] = ["Orbit", "Nebula", "Dune", "Ice", "Dusk", "Planet", "Paper"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wallpaper {
    pub path: PathBuf,
    pub name: String,
    pub artist: Option<String>,
}

impl Wallpaper {
    pub(crate) fn thumbnail(&self) -> PictureKey {
        match self
            .path
            .strip_prefix(SAMPLE_DIR)
            .ok()
            .and_then(|name| SAMPLES.iter().position(|s| name.starts_with(s)))
        {
            Some(sample) => PictureKey::Sample(sample),
            None => PictureKey::Thumbnail(self.path.clone()),
        }
    }
}

/// One folder as the picker shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Folder {
    pub path: PathBuf,
    /// The folders inside it, by name.
    pub folders: Vec<PathBuf>,
    /// The pictures directly in it, by name.
    pub images: Vec<Wallpaper>,
    pub shortcuts: Vec<(&'static str, PathBuf)>,
}

/// What the fake backend offers instead of reading the host.
pub(crate) fn samples() -> Folder {
    Folder {
        path: PathBuf::from(SAMPLE_DIR),
        folders: Vec::new(),
        shortcuts: Vec::new(),
        images: SAMPLES
            .iter()
            .map(|name| Wallpaper {
                path: Path::new(SAMPLE_DIR).join(name),
                name: (*name).to_owned(),
                artist: None,
            })
            .collect(),
    }
}

/// What is set: one wallpaper for every output, and any that differ.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Choice {
    pub per_output: BTreeMap<String, PathBuf>,
    pub default_path: Option<PathBuf>,
}

impl Choice {
    pub(crate) fn on(&self, output: Option<&str>) -> Option<&PathBuf> {
        output
            .and_then(|o| self.per_output.get(o))
            .or(self.default_path.as_ref())
    }
}

/// A system collection may label its files. The directory itself decides
/// which pictures exist, even if the credits are missing or malformed.
#[derive(serde::Deserialize)]
struct Credit {
    title: String,
    artist: Option<String>,
}

pub(crate) fn browse(
    folder: Option<&Path>,
    in_use: Option<&Path>,
    pictures: &Path,
    system: &Path,
) -> Folder {
    let path = folder
        .map(Path::to_owned)
        .unwrap_or_else(|| start_dir(in_use, pictures));
    let mut listed = list(&path);
    if system.is_dir() {
        listed.shortcuts.push(("System", system.to_owned()));
    }
    listed.shortcuts.push(("Pictures", pictures.to_owned()));
    if path.starts_with(system) && !listed.images.is_empty() {
        let credits = std::fs::read(path.join("credits.json"))
            .ok()
            .and_then(|data| serde_json::from_slice::<BTreeMap<String, Credit>>(&data).ok())
            .unwrap_or_default();
        for picture in &mut listed.images {
            if let Some(credit) = picture
                .path
                .file_name()
                .and_then(|f| f.to_str())
                .and_then(|f| credits.get(f))
            {
                picture.name.clone_from(&credit.title);
                picture.artist.clone_from(&credit.artist);
            }
        }
    }
    listed
}

/// Read what is directly in `dir`, hidden entries aside. Blocking.
pub(crate) fn list(dir: &Path) -> Folder {
    let mut listed = Folder {
        path: dir.to_path_buf(),
        ..Folder::default()
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return listed;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| !e.file_name().as_encoded_bytes().starts_with(b"."))
        .map(|e| e.path())
        .collect();
    paths.sort_by_cached_key(|path| path.as_os_str().to_ascii_lowercase());
    for path in paths {
        if listed.folders.len() + listed.images.len() >= MAX_LISTED {
            break;
        }
        if path.is_dir() {
            listed.folders.push(path);
            continue;
        }
        let image = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| EXTENSIONS.iter().any(|known| e.eq_ignore_ascii_case(known)));
        if let (true, Some(name)) = (image, path.file_stem().and_then(|s| s.to_str())) {
            listed.images.push(Wallpaper {
                name: name.to_owned(),
                artist: None,
                path,
            });
        }
    }
    listed
}

/// Where the picker opens: beside the wallpaper in use, else the Wallpapers
/// folder among the pictures, else the pictures.
pub(crate) fn start_dir(in_use: Option<&Path>, pictures: &Path) -> PathBuf {
    if let Some(folder) = in_use.filter(|p| p.is_file()).and_then(Path::parent) {
        return folder.to_path_buf();
    }
    let wallpapers = pictures.join("Wallpapers");
    if wallpapers.is_dir() {
        wallpapers
    } else {
        pictures.to_path_buf()
    }
}

/// `Pictures` as the user has it configured, else `~/Pictures`.
pub(crate) fn pictures_dir(home: &Path, config_home: &Path) -> PathBuf {
    user_dir(home, config_home, "PICTURES", "Pictures")
}

/// One of the user's folders (`XDG_<name>_DIR`) as configured, else
/// `~/<fallback>`.
pub(crate) fn user_dir(home: &Path, config_home: &Path, name: &str, fallback: &str) -> PathBuf {
    let key = format!("XDG_{name}_DIR=");
    std::fs::read_to_string(config_home.join("user-dirs.dirs"))
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                let value = line.trim().strip_prefix(key.as_str())?;
                let value = value.trim_matches('"');
                let path = match value.strip_prefix("$HOME/") {
                    Some(rest) => home.join(rest),
                    None => PathBuf::from(value),
                };
                // Set to the home folder itself means "none".
                (path.is_absolute() && path != home).then_some(path)
            })
        })
        .unwrap_or_else(|| home.join(fallback))
}

/// The wallpaper chosen last time, if it is still there.
pub(crate) fn load_choice(file: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(file).ok()?;
    let path = PathBuf::from(text.trim_end_matches('\n'));
    path.is_file().then_some(path)
}

/// System default wallpaper fallback when the user has not chosen one yet:
/// checks `/etc/triton/default-wallpaper`, `/usr/share/triton/default-wallpaper`,
/// then the first image under `/usr/share/backgrounds`.
pub(crate) fn load_default_wallpaper() -> Option<PathBuf> {
    load_default_wallpaper_from(
        &[
            Path::new("/etc/triton/default-wallpaper"),
            Path::new("/usr/share/triton/default-wallpaper"),
        ],
        Path::new("/usr/share/backgrounds"),
    )
}

fn load_default_wallpaper_from(pointer_files: &[&Path], system_dir: &Path) -> Option<PathBuf> {
    for file in pointer_files {
        if let Some(path) = load_choice(file) {
            return Some(path);
        }
    }
    let root = list(system_dir);
    if let Some(first) = root.images.first() {
        return Some(first.path.clone());
    }
    for sub in root.folders {
        if let Some(first) = list(&sub).images.first() {
            return Some(first.path.clone());
        }
    }
    None
}

/// Remember the choice. Blocking. `false` when it could not be written.
pub(crate) fn save_choice(file: &Path, wallpaper: &Path) -> bool {
    let Some(text) = wallpaper.to_str() else {
        warn!(path = %wallpaper.display(), "wallpaper path is not UTF-8; not remembered");
        return false;
    };
    let text = format!("{text}\n");
    if let Err((op, path, err)) = fs_util::atomic_write(file, &text, "wallpaper") {
        warn!(%err, op, path = %path.display(), "cannot remember the wallpaper");
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_and_personal_folders_stay_reachable_and_credits_are_optional() {
        let tmp = tempfile::tempdir().unwrap();
        let system = tmp.path().join("backgrounds");
        let collection = system.join("orbit");
        let pictures = tmp.path().join("Photos");
        std::fs::create_dir_all(&collection).unwrap();
        std::fs::create_dir(&pictures).unwrap();
        let personal = pictures.join("home.png");
        std::fs::write(&personal, b"x").unwrap();
        let opened = browse(None, Some(&personal), &pictures, &system);
        assert_eq!(opened.path, pictures);
        assert_eq!(opened.shortcuts[0], ("System", system.clone()));
        assert_eq!(
            browse(Some(&system), None, &pictures, &system).folders,
            std::slice::from_ref(&collection)
        );
        std::fs::write(collection.join("moon.jpg"), b"x").unwrap();
        std::fs::write(collection.join("stars.webp"), b"x").unwrap();
        let credits = collection.join("credits.json");
        std::fs::write(
            &credits,
            br#"{"moon.jpg":{"title":"Moonrise","artist":"Sky"},"gone.png":{"title":"Gone"}}"#,
        )
        .unwrap();
        let scan = || browse(Some(&collection), None, &pictures, &system);
        let listed = scan();
        assert_eq!(listed.shortcuts[1], ("Pictures", pictures.clone()));
        assert_eq!(listed.images.len(), 2);
        assert_eq!(listed.images[0].name, "Moonrise");
        assert_eq!(listed.images[0].artist.as_deref(), Some("Sky"));
        assert_eq!(listed.images[1].name, "stars");
        std::fs::write(credits, b"invalid").unwrap();
        assert_eq!(scan().images[0].name, "moon");
    }

    #[test]
    fn opens_beside_the_wallpaper_in_use_and_remembers_a_choice() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("home");
        let config = home.join(".config");
        for folder in ["home/Bilder/Wallpapers/trip", "home/.config"] {
            std::fs::create_dir_all(dir.path().join(folder)).expect("folder");
        }
        std::fs::write(
            config.join("user-dirs.dirs"),
            "XDG_PICTURES_DIR=\"$HOME/Bilder\"\n",
        )
        .expect("dirs");
        for file in ["b.JPG", "A.png", ".hidden.png", "notes.txt", "trip/c.png"] {
            std::fs::write(home.join("Bilder/Wallpapers").join(file), b"x").expect("file");
        }
        let pictures = pictures_dir(&home, &config);
        let first = start_dir(None, &pictures);
        assert_eq!(first, pictures.join("Wallpapers"));
        let listed = list(&first);
        let names: Vec<&str> = listed.images.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["A", "b"]);
        assert_eq!(listed.folders, [first.join("trip")]);
        let inside = first.join("trip/c.png");
        assert_eq!(start_dir(Some(&inside), &pictures), first.join("trip"));

        let state = dir.path().join("state/wallpaper");
        assert!(save_choice(&state, &inside));
        assert_eq!(load_choice(&state), Some(inside.clone()));
        std::fs::remove_file(&inside).expect("remove");
        assert_eq!(load_choice(&state), None);
    }

    #[test]
    fn default_wallpaper_prefers_pointer_file_then_system_backgrounds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let backgrounds = dir.path().join("backgrounds");
        let sub = backgrounds.join("mercury");
        std::fs::create_dir_all(&sub).expect("sub");
        let alpha = sub.join("alpha.jpg");
        let beta = sub.join("beta.jpg");
        std::fs::write(&alpha, b"x").expect("alpha");
        std::fs::write(&beta, b"x").expect("beta");

        let etc_ptr = dir.path().join("etc-default");
        let usr_ptr = dir.path().join("usr-default");
        assert_eq!(
            load_default_wallpaper_from(&[&etc_ptr, &usr_ptr], &backgrounds),
            Some(alpha.clone())
        );

        std::fs::write(&usr_ptr, format!("{}\n", beta.display())).expect("usr_ptr");
        assert_eq!(
            load_default_wallpaper_from(&[&etc_ptr, &usr_ptr], &backgrounds),
            Some(beta)
        );

        std::fs::write(&etc_ptr, format!("{}\n", alpha.display())).expect("etc_ptr");
        assert_eq!(
            load_default_wallpaper_from(&[&etc_ptr, &usr_ptr], &backgrounds),
            Some(alpha)
        );
    }
}
