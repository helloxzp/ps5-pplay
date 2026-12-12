//! The system's own faces for the overlay, as SwiftUI draws the rest of the app: SF Pro for text,
//! SF Mono for figures, PingFang SC for Chinese. Read from disk at run time, nothing bundled.
//! PingFang comes in a downloaded font asset whose path changes between systems, so Core Text
//! finds it by name; its collection holds several faces, picked by PostScript name.

use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};
use objc2_core_foundation::{CFString, CFURL};
use objc2_core_text::{CTFont, kCTFontURLAttribute};
use read_fonts::{FileRef, FontRef, TableProvider, types::NameId};

/// SF Pro and SF Mono: fixed paths in every macOS since 11.
const SF_PRO: &str = "/System/Library/Fonts/SFNS.ttf";
const SF_MONO: &str = "/System/Library/Fonts/SFNSMono.ttf";
const SF_ROUNDED: &str = "/System/Library/Fonts/SFNSRounded.ttf";
/// Found through Core Text (see the module docs).
const PINGFANG: &str = "PingFangSC-Regular";

/// The overlay's family for SF Pro text.
pub(super) const TEXT: &str = "sf";
/// SF Mono, for the performance monitor's figures.
pub(super) const MONO: &str = "sf-mono";
/// SF Pro Rounded (`design: .rounded`), as the family `FontFamily::Name(ROUNDED)`.
pub(super) const ROUNDED: &str = "sf-rounded";

/// SF Pro as egui's proportional family, SF Mono as its monospace one, PingFang after each for
/// what they lack. A face missing on this system is left out, and egui's own family list still
/// draws the rest.
pub(super) fn definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    let mut add = |name: &str, data: Option<FontData>| {
        let added = data.is_some();
        if let Some(data) = data {
            fonts.font_data.insert(name.into(), Arc::new(data));
        }
        added
    };
    let text = add(TEXT, std::fs::read(SF_PRO).ok().map(FontData::from_owned));
    let mono = add(MONO, std::fs::read(SF_MONO).ok().map(FontData::from_owned));
    let rounded = add(ROUNDED, std::fs::read(SF_ROUNDED).ok().map(FontData::from_owned));
    let cjk = add("pingfang", pingfang());
    let family = |first: Option<&str>| {
        first.into_iter().chain(cjk.then_some("pingfang")).map(String::from).collect::<Vec<_>>()
    };
    fonts.families.insert(FontFamily::Proportional, family(text.then_some(TEXT)));
    fonts.families.insert(FontFamily::Monospace, family(mono.then_some(MONO).or(text.then_some(TEXT))));
    fonts.families.insert(FontFamily::Name(ROUNDED.into()), family(rounded.then_some(ROUNDED).or(text.then_some(TEXT))));
    fonts
}

/// PingFang SC Regular: its file through Core Text, its face in the collection by name.
fn pingfang() -> Option<FontData> {
    let path = font_path(PINGFANG)?;
    let bytes = std::fs::read(path).ok()?;
    let index = face_index(&bytes, PINGFANG)?;
    let mut data = FontData::from_owned(bytes);
    data.index = index;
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
        for name in [TEXT, MONO, "pingfang"] {
            assert!(fonts.font_data.contains_key(name), "{name} not found");
        }
        assert_ne!(fonts.font_data["pingfang"].index, u32::MAX);
    }
}
