use super::{gmail_headers, Value};
use encoding_rs::{Encoding, UTF_8};
use std::borrow::Cow;

pub(super) fn body_text(part: &Value, bytes: &[u8]) -> String {
    // Gmail can return UTF-8 while its Content-Type still declares the original
    // charset. Prefer valid UTF-8; only use that charset for unconverted bytes.
    // The MIME transfer encoding has already been removed by Gmail.
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text.strip_prefix('\u{feff}').unwrap_or(text)),
        Err(_) => {
            let headers = gmail_headers(Some(part));
            let encoding = headers
                .get("content-type")
                .map(|header| mailparse::parse_content_type(header))
                .and_then(|content_type| {
                    content_type
                        .params
                        .get("charset")
                        .and_then(|charset| Encoding::for_label(charset.as_bytes()))
                })
                .unwrap_or(UTF_8);
            encoding.decode(bytes).0
        }
    };
    if part["mimeType"]
        .as_str()
        .is_some_and(|mime| mime.eq_ignore_ascii_case("text/html"))
    {
        let document = dom_query::Document::from(text.as_ref());
        document
            .select("head, script, style, template, noscript")
            .remove();
        // The parser resolves entities and repairs malformed markup. Formatting
        // keeps block/line boundaries and preformatted text, without loading URLs.
        document.formatted_text().to_string()
    } else {
        text.into_owned()
    }
}
