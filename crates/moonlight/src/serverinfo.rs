//! `/serverinfo`: who the host is and what it can do.

use crate::xml::tag;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInfo {
    pub hostname: String,
    /// The host's own id (a UUID on Sunshine).
    pub unique_id: String,
    /// GameStream version, `7.1.431.-1` on Sunshine. Pairing needs 7 or later.
    pub app_version: String,
    /// The port of the HTTPS side (47984 unless changed on the host).
    pub https_port: u16,
    /// Whether this client is paired (asked over HTTPS, where the host knows who asks).
    pub paired: bool,
    /// The app running now, 0 for none.
    pub current_game: u32,
    /// `ServerCodecModeSupport`: H.264, HEVC, AV1 and their HDR forms, as bits.
    pub codec_support: u32,
    pub mac: Option<String>,
}

impl ServerInfo {
    /// `None` when the answer is not a host's serverinfo.
    pub fn parse(body: &str) -> Option<ServerInfo> {
        if crate::xml::status(body) != Some(200) {
            return None;
        }
        let num = |name: &str| tag(body, name).and_then(|v| v.parse::<u64>().ok());
        Some(ServerInfo {
            hostname: tag(body, "hostname")?,
            unique_id: tag(body, "uniqueid")?,
            app_version: tag(body, "appversion")?,
            https_port: num("HttpsPort").and_then(|p| u16::try_from(p).ok()).unwrap_or(crate::HTTPS_PORT),
            paired: num("PairStatus") == Some(1),
            current_game: num("currentgame").unwrap_or(0) as u32,
            codec_support: num("ServerCodecModeSupport").unwrap_or(0) as u32,
            mac: tag(body, "mac").filter(|m| !m.is_empty() && m != "00:00:00:00:00:00"),
        })
    }

    /// The first number of [`ServerInfo::app_version`].
    pub fn generation(&self) -> u32 {
        self.app_version.split('.').next().and_then(|g| g.parse().ok()).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Sunshine answers on its HTTP port (abridged).
    const SUNSHINE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<root status_code="200"><hostname>Den-PC</hostname><appversion>7.1.431.-1</appversion><GfeVersion>3.23.0.74</GfeVersion><uniqueid>2C6B1E5A-7D3F-4F7A-9C1B-0E2D3F4A5B6C</uniqueid><HttpsPort>47984</HttpsPort><ExternalPort>47989</ExternalPort><MaxLumaPixelsHEVC>1869449984</MaxLumaPixelsHEVC><mac>00:00:00:00:00:00</mac><LocalIP>192.168.1.20</LocalIP><ServerCodecModeSupport>3843</ServerCodecModeSupport><PairStatus>0</PairStatus><currentgame>0</currentgame><state>SUNSHINE_SERVER_FREE</state></root>"#;

    #[test]
    fn it_reads_a_sunshine_serverinfo() {
        let s = ServerInfo::parse(SUNSHINE).unwrap();
        assert_eq!(s.hostname, "Den-PC");
        assert_eq!(s.generation(), 7);
        assert_eq!(s.https_port, 47984);
        assert!(!s.paired);
        assert_eq!(s.codec_support, 3843);
        assert_eq!(s.mac, None, "Sunshine hides it");
        assert_eq!(ServerInfo::parse(r#"<root status_code="401"></root>"#), None);
    }
}
