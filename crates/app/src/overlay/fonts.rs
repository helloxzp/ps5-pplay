//! The system's own faces for the overlay, as SwiftUI draws the rest of the app: SF Pro for text,
//! SF Mono for figures, PingFang SC for Chinese. Mapped from disk at run time, nothing bundled.
//! PingFang comes in a downloaded font asset whose path changes between systems, so Core Text
//! finds it by name; its collection holds several faces, picked by PostScript name.
//!
//! SF Pro takes any weight on its `wght` axis; PingFang has none, a face per weight. So each
//! family comes in three, one per PingFang face (Regular, Medium, Semibold), and [`format`]
//! picks the one for a weight, as the system pairs them: medium Chinese beside SF's medium,
//! Semibold beside its semibold and bold.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, TextFormat};
use egui::epaint::text::VariationCoords;
use objc2_core_foundation::{CFString, CFURL};
use objc2::rc::Retained;
use objc2_core_text::{CTFont, kCTFontURLAttribute};
use objc2_foundation::{NSData, NSDataReadingOptions, NSString};
use read_fonts::{FileRef, FontRef, TableProvider, types::NameId};

/// SF Pro and SF Mono: fixed paths in every macOS since 11.
const SF_PRO: &str = "/System/Library/Fonts/SFNS.ttf";
const SF_MONO: &str = "/System/Library/Fonts/SFNSMono.ttf";
const SF_ROUNDED: &str = "/System/Library/Fonts/SFNSRounded.ttf";
/// Found through Core Text (see the module docs), lightest first; each with the least weight on
/// SF's axis it goes beside.
const PINGFANG: [(&str, f32); 3] = [("PingFangSC-Regular", 0.0), ("PingFangSC-Medium", 500.0), ("PingFangSC-Semibold", 590.0)];

/// The overlay's family for SF Pro text.
pub(super) const TEXT: &str = "sf";
/// SF Mono, for the performance monitor's figures.
pub(super) const MONO: &str = "sf-mono";
/// SF Pro Rounded (`design: .rounded`), as the family `FontFamily::Name(ROUNDED)`.
pub(super) const ROUNDED: &str = "sf-rounded";

/// SF Pro as egui's proportional family, SF Mono as its monospace one, PingFang after each for
/// what they lack. A face missing on this system is left out, and egui's own family list still
/// draws the rest.
pub(crate) fn definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    let mut add = |name: &str, data: Option<FontData>| {
        let added = data.is_some();
        if let Some(data) = data {
            fonts.font_data.insert(name.into(), Arc::new(data));
        }
        added
    };
    let text = add(TEXT, mapped(Path::new(SF_PRO)).map(FontData::from_static));
    let mono = add(MONO, mapped(Path::new(SF_MONO)).map(FontData::from_static));
    let rounded = add(ROUNDED, mapped(Path::new(SF_ROUNDED)).map(FontData::from_static));
    let cjk: Vec<bool> = PINGFANG.iter().map(|&(face, _)| add(face, pingfang(face))).collect();
    for band in 0..PINGFANG.len() {
        // A face missing on this system: the nearest lighter one.
        let chinese = PINGFANG[..=band].iter().zip(&cjk).rev().find(|(_, found)| **found).map(|((f, _), _)| *f);
        let family = |first: Option<&str>| first.into_iter().chain(chinese).map(String::from).collect::<Vec<_>>();
        fonts.families.insert(family_in(FontFamily::Proportional, band), family(text.then_some(TEXT)));
        fonts.families.insert(family_in(FontFamily::Monospace, band), family(mono.then_some(MONO).or(text.then_some(TEXT))));
        fonts.families.insert(family_in(FontFamily::Name(ROUNDED.into()), band), family(rounded.then_some(ROUNDED).or(text.then_some(TEXT))));
    }
    fonts
}

/// `family` for PingFang's `band` (an index of [`PINGFANG`]): itself for Regular, else a named
/// family of its own.
fn family_in(family: FontFamily, band: usize) -> FontFamily {
    if band == 0 {
        return family;
    }
    let base = match &family {
        FontFamily::Proportional => TEXT,
        FontFamily::Monospace => MONO,
        FontFamily::Name(name) => name,
    };
    FontFamily::Name(format!("{base}+{}", PINGFANG[band].0).into())
}

/// Text in `font` at `weight` on SF's weight axis, its Chinese in the PingFang face for that
/// weight.
pub(crate) fn format(font: FontId, color: Color32, weight: f32) -> TextFormat {
    let band = PINGFANG.iter().rposition(|&(_, from)| weight >= from).unwrap_or(0);
    let font_id = FontId::new(font.size, family_in(font.family, band));
    TextFormat { font_id, color, coords: VariationCoords::new([("wght", weight)]), ..Default::default() }
}

/// The file at `path`, mapped rather than read: the system brings in the pages that are drawn from
/// and takes them back when it needs the room. Read whole, the faces were some 90 MB of the app's
/// own memory, PingFang 56 of them and SF Pro 8 for every window (2026-12-25). Once a file, for the
/// app's life: every egui context's fonts share it.
fn mapped(path: &Path) -> Option<&'static [u8]> {
    static FILES: Mutex<Vec<(PathBuf, &'static [u8])>> = Mutex::new(Vec::new());
    let mut files = FILES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, bytes)) = files.iter().find(|(p, _)| p == path) {
        return Some(bytes);
    }
    let data = NSData::dataWithContentsOfFile_options_error(&NSString::from_str(path.to_str()?), NSDataReadingOptions::MappedAlways).ok()?;
    // SAFETY: the data is never changed, and is leaked, so its bytes stay. The system's fonts are
    // replaced as whole files, which leaves a mapping of the old one as it was.
    let bytes: &'static [u8] = unsafe { (*Retained::into_raw(data)).as_bytes_unchecked() };
    files.push((path.to_owned(), bytes));
    Some(bytes)
}

/// The PingFang face named `face`: one collection for all of them, its index by name.
fn pingfang(face: &str) -> Option<FontData> {
    static COLLECTION: OnceLock<Option<PathBuf>> = OnceLock::new();
    let bytes = mapped(COLLECTION.get_or_init(|| font_path(PINGFANG[0].0)).as_deref()?)?;
    let mut data = FontData::from_static(bytes);
    data.index = face_index(bytes, face)?;
    Some(data)
}

/// Where the face named `postscript` is on disk.
fn font_path(postscript: &str) -> Option<std::path::PathBuf> {
    // SAFETY: a valid name; no transform matrix.
    let font = unsafe { CTFont::with_name(&CFString::from_str(postscript), 12.0, std::ptr::null()) };
    // SAFETY: a CTFont and one of Core Text's attribute keys.
    let url = unsafe { font.attribute(kCTFontURLAttribute) }?;
    url.downcast::<CFURL>().ok()?.to_file_path()
}

/// The index in a collection (or 0 in a single font) of the face whose PostScript name is `name`.
fn face_index(bytes: &[u8], name: &str) -> Option<u32> {
    let named = |font: &FontRef| {
        let table = font.name().ok()?;
        let found = table.name_record().iter().any(|record| {
            record.name_id() == NameId::POSTSCRIPT_NAME
                && record.string(table.string_data()).is_ok_and(|s| s.chars().eq(name.chars()))
        });
        Some(found)
    };
    match FileRef::new(bytes).ok()? {
        FileRef::Font(font) => named(&font)?.then_some(0),
        FileRef::Collection(collection) => {
            (0..collection.len()).find(|&i| collection.get(i).ok().as_ref().and_then(named) == Some(true))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_faces_are_found() {
        let fonts = definitions();
        for name in [TEXT, MONO].into_iter().chain(PINGFANG.map(|(face, _)| face)) {
            assert!(fonts.font_data.contains_key(name), "{name} not found");
        }
        // Different faces of the one collection.
        let [regular, _, semibold] = PINGFANG.map(|(face, _)| fonts.font_data[face].index);
        assert_ne!(regular, semibold);
    }

    #[test]
    fn a_heavier_weight_takes_the_heavier_chinese_face() {
        let fonts = definitions();
        let chinese = |weight: f32| {
            let family = format(FontId::proportional(13.0), Color32::WHITE, weight).font_id.family;
            fonts.families[&family].last().cloned()
        };
        assert_eq!(chinese(400.0).as_deref(), Some("PingFangSC-Regular"));
        assert_eq!(chinese(510.0).as_deref(), Some("PingFangSC-Medium"));
        assert_eq!(chinese(700.0).as_deref(), Some("PingFangSC-Semibold"));
    }
}
