//! `ConsoleProfile`: one console's own stream settings, over the ones in Settings › Picture,
//! and its own backdrop. None follows Settings. Kept as the SwiftUI app keeps it (`console.profile.<id>`, JSON), so
//! both apps read the same.

use serde::{Deserialize, Serialize};

use crate::mac::settings;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<i64>,
    /// `StreamQuality`'s raw value: auto, light, balanced or sharp.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// A fixed bitrate in Mbps; 0 asks for Automatic even when Settings fixes one.
    #[serde(rename = "bitrateMbps", skip_serializing_if = "Option::is_none")]
    pub bitrate_mbps: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hdr: Option<bool>,
    /// What is behind the console's page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backdrop: Option<super::backdrop::Backdrop>,
}

/// `StreamBitrate`'s range and step, in Mbps.
pub const MIN_MBPS: i64 = 5;
pub const MAX_MBPS: i64 = 50;
pub const STEP_MBPS: i64 = 5;

fn key(id: &str) -> String {
    format!("console.profile.{id}")
}

impl Profile {
    pub fn load(id: &str) -> Profile {
        settings::data(&key(id)).and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }

    /// Kept only while it differs from Settings in something.
    pub fn save(&self, id: &str) {
        match serde_json::to_vec(self) {
            Ok(json) if *self != Profile::default() => settings::set_data(&key(id), &json),
            _ => settings::remove(&key(id)),
        }
    }

    /// The bitrate to ask for in kbps (none: Automatic), given Settings' own choice.
    pub fn bitrate_kbps(&self, manual: bool, mbps: i64) -> Option<u32> {
        let (manual, mbps) = match self.bitrate_mbps {
            Some(own) => (own > 0, own),
            None => (manual, mbps),
        };
        manual.then(|| (mbps.clamp(MIN_MBPS, MAX_MBPS) * 1000) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_as_the_swiftui_app_writes() {
        let p: Profile = serde_json::from_str(r#"{"fps":30,"quality":"sharp","bitrateMbps":0}"#).unwrap();
        assert_eq!((p.fps, p.quality.as_deref(), p.bitrate_mbps, p.hdr), (Some(30), Some("sharp"), Some(0), None));
        // 0 is Automatic over a fixed Settings bitrate; none follows Settings.
        assert_eq!(p.bitrate_kbps(true, 20), None);
        assert_eq!(Profile::default().bitrate_kbps(true, 20), Some(20_000));
        assert_eq!(serde_json::to_string(&Profile { hdr: Some(false), ..Default::default() }).unwrap(), r#"{"hdr":false}"#);
    }
}
