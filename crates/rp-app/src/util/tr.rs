//! The app's words in the person's language, from the SwiftUI app's own string catalog, so the
//! Rust screens say exactly what the SwiftUI ones did: `tr("Resume")` is `String(localized:)`.
//! A key is the English; a string the catalog lacks stays English.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::LazyLock;

static CATALOG: &str = include_str!("../../../../apps/apple/Sources/Localizable.xcstrings");

static TABLE: LazyLock<HashMap<String, String>> = LazyLock::new(|| table(CATALOG, &preferred()));

/// The app's name. The catalog, shared with the SwiftUI app, still says "PPlayer".
pub const APP_NAME: &str = "PPLAY";

/// `key` in the person's language.
pub fn tr(key: &str) -> String {
    let s = TABLE.get(key).map_or(key, String::as_str);
    s.replace("PPlayer", APP_NAME)
}

/// `key` with its `%@`, `%lld` (and `%1$@`) filled from `args`: `String(localized: "\(x) fps")`
/// is `trf("%lld fps", &[&x])`.
pub fn trf(key: &str, args: &[&dyn Display]) -> String {
    fill(&tr(key), args)
}

/// AppKit's own menu words, which SwiftUI took from the system and the catalog doesn't hold:
/// `zh` where the catalog speaks the person's language (Simplified Chinese, its one), else `en`.
pub fn system(en: &str, zh: &str) -> String {
    if TABLE.is_empty() { en } else { zh }.to_owned()
}

/// The catalog's strings for the first of `languages` it has ("zh-Hans-CN" takes "zh-Hans").
fn table(catalog: &str, languages: &[String]) -> HashMap<String, String> {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(catalog) else { return HashMap::new() };
    let Some(strings) = json["strings"].as_object() else { return HashMap::new() };
    let mut known: Vec<&str> = strings
        .values()
        .filter_map(|v| v["localizations"].as_object())
        .flat_map(|l| l.keys().map(String::as_str))
        .collect();
    known.sort_unstable();
    known.dedup();
    let source = json["sourceLanguage"].as_str().unwrap_or("en");
    let Some(lang) = languages.iter().find_map(|want| {
        if want.starts_with(source) {
            return Some(None);
        }
        known.iter().find(|k| want.starts_with(**k)).map(|k| Some(k.to_string()))
    }) else {
        return HashMap::new();
    };
    let Some(lang) = lang else { return HashMap::new() };
    strings
        .iter()
        .filter_map(|(key, v)| {
            let value = v["localizations"][&lang]["stringUnit"]["value"].as_str()?;
            Some((key.clone(), value.to_owned()))
        })
        .collect()
}

/// Fills printf-style `%@`, `%lld`, `%d`, `%f` and their `%n$` forms, in order or by position.
fn fill(format: &str, args: &[&dyn Display]) -> String {
    let mut out = String::new();
    let mut chars = format.chars().peekable();
    let mut next = 0;
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'%') {
            chars.next();
            out.push('%');
            continue;
        }
        let mut spec = String::new();
        while let Some(&c) = chars.peek() {
            spec.push(c);
            chars.next();
            if c.is_ascii_alphabetic() && c != 'l' || c == '@' {
                break;
            }
        }
        let index = match spec.split_once('$') {
            Some((n, _)) => n.parse::<usize>().map_or(next, |n| n.saturating_sub(1)),
            None => {
                next += 1;
                next - 1
            }
        };
        match args.get(index) {
            Some(arg) => out.push_str(&arg.to_string()),
            None => out.push_str(&format!("%{spec}")),
        }
    }
    out
}

/// The person's languages, most wanted first. `RP_LANG` overrides, for tests and screenshots.
fn preferred() -> Vec<String> {
    if let Ok(lang) = std::env::var("RP_LANG") {
        return vec![lang];
    }
    #[cfg(target_vendor = "apple")]
    {
        objc2_foundation::NSLocale::preferredLanguages().iter().map(|l| l.to_string()).collect()
    }
    #[cfg(not(target_vendor = "apple"))]
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_speaks_chinese_and_english_falls_through() {
        let zh = table(CATALOG, &["zh-Hans-CN".into()]);
        assert_eq!(zh.get("Stop and Turn Off %@").map(String::as_str), Some("停止并关闭 %@"));
        assert!(table(CATALOG, &["en-US".into(), "zh-Hans".into()]).is_empty());
        assert_eq!(fill("停止并关闭 %@", &[&"PS5"]), "停止并关闭 PS5");
        assert_eq!(fill("%lld fps · %lld made smoother", &[&60, &30]), "60 fps · 30 made smoother");
        assert_eq!(fill("%2$@ then %1$@, 100%%", &[&"a", &"b"]), "b then a, 100%");
    }
}
