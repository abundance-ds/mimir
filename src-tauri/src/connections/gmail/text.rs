use super::{gmail_headers, Value};
use encoding_rs::{Encoding, UTF_8};

pub(super) fn body_text(part: &Value, bytes: &[u8]) -> String {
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
    // Gmail has already decoded the MIME transfer encoding. Only decode the
    // character set here. A Unicode BOM takes priority; absent or unknown labels
    // use UTF-8, and invalid sequences become replacement characters.
    let (text, _, _) = encoding.decode(bytes);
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
