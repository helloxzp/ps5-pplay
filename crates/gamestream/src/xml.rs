//! The hosts answer in small, flat XML: `<root status_code="200"><paired>1</paired>…</root>`.
//! The few values read are numbers, hex and names, so a tag lookup is all it takes.

/// The text of the first `<name>…</name>`, entities decoded. `None` when the tag is missing.
pub(crate) fn tag(body: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let start = body.find(&open)? + open.len();
    let end = start + body[start..].find(&format!("</{name}>"))?;
    Some(unescape(body[start..end].trim()))
}

/// The root's `status_code`: 200 is fine; anything else is the host refusing.
pub(crate) fn status(body: &str) -> Option<u32> {
    let at = body.find("status_code=\"")? + "status_code=\"".len();
    body[at..].split('"').next()?.parse().ok()
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_tags_and_the_status() {
        let b = r#"<?xml version="1.0"?><root status_code="200"><hostname>Den &amp; PC</hostname><paired>1</paired></root>"#;
        assert_eq!(tag(b, "hostname").as_deref(), Some("Den & PC"));
        assert_eq!(tag(b, "paired").as_deref(), Some("1"));
        assert_eq!(tag(b, "missing"), None);
        assert_eq!(status(b), Some(200));
        assert_eq!(status("<root/>"), None);
    }
}
