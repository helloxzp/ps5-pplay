//! What is behind a console's page: one of the moving looks, or a picture or film of the person's,
//! each console its own. Kept in the console's profile (`profile`, JSON), and with it in an exported
//! file. A picture is kept in the config folder as it shows: its part cut out, no larger than a
//! screen needs, a JPEG, quick to read whatever it came as. A film is copied there as it is.

use std::path::{Path, PathBuf};

use egui::{Rect, pos2, vec2};
use serde::{Deserialize, Serialize};

use super::profile::Profile;
use super::settings;
use crate::mac::symbols;
use crate::mac::pages::options;
use crate::tr::system;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Backdrop {
    /// `auto`, `liquid`, `blades`, `aurora`, or `picture`, the person's own; empty follows Settings ›
    /// Background.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub look: String,
    /// The picture or film's file in the config folder, kept while a look shows too.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub movie: bool,
    /// What the person calls it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The part of a film shown: left, top, width and height, each 0 to 1 of the whole.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<[f32; 4]>,
    /// What moves over a picture, one of `options::effects`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub effect: String,
    /// When it was chosen, in milliseconds: tells it from the one before in the same file.
    #[serde(skip_serializing_if = "is_zero")]
    pub chosen: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// A picture or film as the person set it up, to keep for the console `id`.
#[derive(Clone, Debug)]
pub struct Choice {
    pub id: String,
    pub path: PathBuf,
    pub movie: bool,
    pub part: Rect,
    pub name: String,
    pub effect: String,
}

/// A picture's longest side as kept, in pixels: past a full screen's nothing is gained.
pub const MOST: f64 = 3200.0;

fn folder() -> PathBuf {
    playstation::config_dir().unwrap_or_default()
}

/// The file for the console `id`'s own; a film keeps its extension, which AVFoundation goes by.
fn file_name(id: &str, path: &Path, movie: bool) -> String {
    let id: String = id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    match path.extension().and_then(|e| e.to_str()) {
        Some(kind) if movie => format!("backdrop-{id}.{}", kind.to_lowercase()),
        _ => format!("backdrop-{id}"),
    }
}

impl Backdrop {
    pub fn load(id: &str) -> Backdrop {
        Profile::load(id).backdrop.unwrap_or_default()
    }

    pub fn save(self, id: &str) {
        let mut profile = Profile::load(id);
        profile.backdrop = (self != Backdrop::default()).then_some(self);
        profile.save(id);
    }

    /// The look to draw: its own, else Settings'.
    pub fn look(&self) -> String {
        if self.look.is_empty() { settings::string(settings::BACKDROP, "auto") } else { self.look.clone() }
    }

    /// The person's own, if there is one.
    pub fn path(&self) -> Option<PathBuf> {
        // A name alone, never a way out of the folder: an imported file may say anything.
        let plain = !self.file.is_empty() && Path::new(&self.file).file_name() == Some(self.file.as_ref());
        plain.then(|| folder().join(&self.file)).filter(|p| p.is_file())
    }

    pub fn part(&self) -> Rect {
        let all = crate::overlay::parts::WHOLE;
        let part = self.part.map_or(all, |[x, y, w, h]| Rect::from_min_size(pos2(x, y), vec2(w, h)).intersect(all));
        if part.width() > 0.01 && part.height() > 0.01 { part } else { all }
    }

    /// The effect's place in `options::effects`: water unless another was chosen. A film moves on
    /// its own, and has none.
    pub fn effect(&self) -> usize {
        if self.movie {
            return 0;
        }
        options::effects().iter().position(|(id, ..)| *id == self.effect).unwrap_or(1)
    }

    pub fn title(&self) -> String {
        if !self.name.is_empty() {
            self.name.clone()
        } else if self.movie {
            system("My Video", "我的视频")
        } else {
            system("My Picture", "我的图片")
        }
    }

    /// Tells this choice of this console's from every other.
    pub fn stamp(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash as _, Hasher as _};
        let mut h = DefaultHasher::new();
        (&self.file, self.chosen).hash(&mut h);
        h.finish().max(1)
    }
}

/// Keeps `choice` and shows it. False if its file can't be copied.
pub fn keep(choice: Choice) -> bool {
    let Choice { id, path, movie, part, name, effect } = choice;
    let mut b = Backdrop::load(&id);
    let file = file_name(&id, &path, movie);
    let (kept, old) = (folder().join(&file), b.path());
    // Whole before it takes the name: a film being played is read from the old file to the end.
    let coming = folder().join("backdrop-new");
    let made = std::fs::create_dir_all(folder()).is_ok()
        && if movie { std::fs::copy(&path, &coming).is_ok() } else { symbols::picture(&path, MOST, part).and_then(|p| symbols::jpeg(&p)).is_some_and(|j| std::fs::write(&coming, j).is_ok()) };
    if !made || std::fs::rename(&coming, &kept).is_err() {
        let _ = std::fs::remove_file(&coming);
        return false;
    }
    if let Some(old) = old.filter(|o| *o != kept) {
        let _ = std::fs::remove_file(old);
    }
    let chosen = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |t| t.as_millis() as u64);
    b = Backdrop { look: "picture".into(), file, movie, name, part: movie.then(|| [part.left(), part.top(), part.width(), part.height()]), effect, chosen };
    b.save(&id);
    true
}

/// The console `id`'s own picture or film, moved to the Trash. False if it can't be.
pub fn delete(id: &str) -> bool {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let b = Backdrop::load(id);
    if let Some(path) = b.path() {
        let Some(path) = path.to_str().map(NSString::from_str) else { return false };
        if NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&NSURL::fileURLWithPath(&path), None).is_err() {
            return false;
        }
    }
    // A look chosen in its place stays.
    Backdrop { look: if b.look == "picture" { String::new() } else { b.look }, ..Backdrop::default() }.save(id);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_kept_in_the_profiles_json() {
        let b = Backdrop { look: "picture".into(), file: "backdrop-AB".into(), name: "Astro".into(), part: Some([0.0, 0.25, 1.0, 0.5]), effect: "snow".into(), chosen: 7, movie: false };
        let json = serde_json::to_string(&Profile { fps: Some(30), backdrop: Some(b.clone()), ..Profile::default() }).unwrap();
        assert_eq!(json, r#"{"fps":30,"backdrop":{"look":"picture","file":"backdrop-AB","name":"Astro","part":[0.0,0.25,1.0,0.5],"effect":"snow","chosen":7}}"#);
        assert_eq!(serde_json::from_str::<Profile>(&json).unwrap().backdrop, Some(b.clone()));
        assert_eq!(serde_json::from_str::<Profile>(r#"{"fps":30}"#).unwrap().backdrop, None);
        assert_eq!((b.effect(), Backdrop { movie: true, ..b.clone() }.effect(), Backdrop::default().effect()), (2, 0, 1));
        assert_ne!(b.stamp(), Backdrop { chosen: 8, ..b }.stamp());
    }

    #[test]
    fn a_file_is_only_ever_one_in_the_folder() {
        for file in ["", "..", "../5c.regist", "/etc/hosts", "a/b"] {
            assert_eq!(Backdrop { file: file.into(), ..Backdrop::default() }.path(), None, "{file}");
        }
        assert_eq!(file_name("manual:10.0.0.2", Path::new("/x/Clip.MP4"), true), "backdrop-manual-10-0-0-2.mp4");
        assert_eq!(file_name("5C96", Path::new("/x/a.heic"), false), "backdrop-5C96");
    }
}
