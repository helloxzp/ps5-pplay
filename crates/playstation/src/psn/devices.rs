//! The account's consoles as PSN lists them.

use crate::psn::Error;

/// A PS5 linked to the signed-in account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsnConsole {
    /// The console's name as set on the console.
    pub name: String,
    /// Device unique ID, lowercase hex (64 digits on a PS5). Identifies the console to PSN
    /// when asking for a Remote Play session.
    pub duid: String,
    /// Whether Remote Play is turned on in the console's settings.
    pub remote_play: bool,
}

/// Parses the `clients` list. Entries without a hex `duid`, a `device.name` or a
/// `device.enabledFeatures` list are skipped rather than failing the whole list.
pub(crate) fn parse(body: &str) -> Result<Vec<PsnConsole>, Error> {
    let json: serde_json::Value = serde_json::from_str(body).map_err(|_| Error::BadResponse("console list is not JSON"))?;
    let clients = json["clients"].as_array().ok_or(Error::BadResponse("no clients list"))?;
    Ok(clients.iter().filter_map(console).collect())
}

fn console(client: &serde_json::Value) -> Option<PsnConsole> {
    let duid = client["duid"].as_str()?;
    if duid.is_empty() || duid.len() % 2 != 0 || !duid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let device = &client["device"];
    Some(PsnConsole {
        name: device["name"].as_str()?.to_owned(),
        duid: duid.to_ascii_lowercase(),
        remote_play: device["enabledFeatures"].as_array()?.iter().any(|f| f == "remotePlay"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_consoles_and_skips_malformed_entries() {
        let list = parse(include_str!("../../tests/fixtures/clients.json")).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "PS5-Fixture");
        assert_eq!(list[0].duid, "00000007004000a1b2c3d4e5f60718293a4b5c6d7e8f9001122334455667788f");
        assert!(list[0].remote_play);
        assert_eq!(list[1].name, "Bedroom PS5");
        assert!(!list[1].remote_play);
    }

    #[test]
    fn rejects_a_response_without_clients() {
        assert!(matches!(parse("{}"), Err(Error::BadResponse(_))));
        assert!(matches!(parse("<html>"), Err(Error::BadResponse(_))));
        assert_eq!(parse(r#"{"clients":[]}"#).unwrap(), vec![]);
    }

    #[test]
    fn skips_a_duid_that_is_not_hex() {
        let body = r#"{"clients":[{"duid":"zz","device":{"name":"x","enabledFeatures":[]}}]}"#;
        assert_eq!(parse(body).unwrap(), vec![]);
    }
}
