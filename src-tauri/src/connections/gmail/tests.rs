use super::*;
use crate::connections::{
    downloads::TEST_CACHE,
    verification::{google_environment, google_responses, ENV},
};

fn body(mime: &str, text: &[u8]) -> Value {
    json!({"partId":"0", "mimeType":mime, "filename":"", "body":{"size":text.len(), "data":URL_SAFE_NO_PAD.encode(text)}})
}

fn encoded_body(mime: &str, content_type: &str, bytes: &[u8]) -> Value {
    let mut part = body(mime, bytes);
    part["headers"] = json!([{"name":"cOnTeNt-TyPe", "value":content_type}]);
    part
}

fn converted_body(mime: &str, content_type: &str, text: &str, original_size: usize) -> Value {
    let mut part = encoded_body(mime, content_type, text.as_bytes());
    part["body"]["size"] = json!(original_size);
    part
}

#[test]
fn converted_mail_keeps_utf8_despite_original_charset_and_size() {
    for (charset, text, original_size) in [
        ("iso-8859-1", "Grüße", 5),
        ("windows-1252", "“10 €”", 6),
        ("shift_jis", "日本", 4),
        ("unknown", "café", 4),
    ] {
        let part = converted_body(
            "text/plain",
            &format!("text/plain; charset={charset}"),
            text,
            original_size,
        );
        let bytes = decode_part(&part["body"], original_size as u64, PartUse::MessageText).unwrap();
        assert_eq!(text::body_text(&part, &bytes), text, "{charset}");
        assert!(decode_part(&part["body"], original_size as u64, PartUse::Attachment).is_err());
    }
}

#[test]
fn mail_text_fallback_decodes_legacy_charsets_and_quoted_mime_parameters() {
    for (header, bytes, expected) in [
        (
            "text/plain; charset=iso-8859-1",
            &b"Gr\xfc\xdfe"[..],
            "Grüße",
        ),
        (
            "Text/Plain;\r\n\tCHARSET = \"Windows-1252\"; format=flowed",
            &b"\x93Price: 10 \x80\x94"[..],
            "“Price: 10 €”",
        ),
        (
            "text/plain; charset=Shift_JIS",
            &b"\x93\xfa\x96\x7b"[..],
            "日本",
        ),
        (
            "text/plain; name=\"note; charset=utf-8\"; charset=iso-8859-1",
            &b"caf\xe9"[..],
            "café",
        ),
    ] {
        let part = encoded_body("text/plain", header, bytes);
        assert_eq!(text::body_text(&part, bytes), expected, "{header}");
    }
}

#[test]
fn mail_text_has_a_stable_fallback_and_honors_unicode_boms() {
    let bytes = "Grüße".as_bytes();
    for header in ["text/plain", "text/plain; charset=unknown", "invalid"] {
        let part = encoded_body("text/plain", header, bytes);
        assert_eq!(text::body_text(&part, bytes), "Grüße", "{header}");
    }
    assert_eq!(text::body_text(&body("text/plain", bytes), bytes), "Grüße");
    let invalid = b"Hello \xff";
    assert_eq!(
        text::body_text(&body("text/plain", invalid), invalid),
        "Hello �"
    );
    let bom = b"\xff\xfeh\0i\0";
    let part = encoded_body("text/plain", "text/plain; charset=iso-8859-1", bom);
    assert_eq!(text::body_text(&part, bom), "hi");
    let invalid = b"\x82";
    let part = encoded_body("text/plain", "text/plain; charset=shift_jis", invalid);
    assert_eq!(text::body_text(&part, invalid), "�");
}

#[test]
fn plain_mail_keeps_literal_markup_entities_and_whitespace() {
    let bytes = b"  <p>literal &amp; text</p>\r\n\t=E9\r\n";
    let mut part = body("text/plain", bytes);
    // Gmail's body data is already transfer-decoded, even when this header remains.
    part["headers"] = json!([{"name":"Content-Transfer-Encoding", "value":"quoted-printable"}]);
    assert_eq!(
        text::body_text(&part, bytes),
        String::from_utf8_lossy(bytes)
    );
}

#[test]
fn html_mail_removes_non_content_and_decodes_entities_without_word_gaps() {
    let bytes = br#"<!doctype html><html><head><title>Noise</title>
        <style>.noise { color: red }</style></head><body>
        <p title="a > b">Gr&uuml;&szlig;e&nbsp;&amp; caf&#233; &#x1F600;</p>
        <script>if (a < b) { noise(); }</script><style>.more { color: blue }</style>
        <template>template noise</template><noscript>fallback noise</noscript>
        <!-- comment noise --><p>Hel<b>lo</b> <a href="https://example.invalid">world</a>!</p>
        </body></html>"#;
    let part = body("text/html", bytes);
    assert_eq!(
        text::body_text(&part, bytes),
        "Grüße & café 😀\n\nHello world!"
    );
}

#[test]
fn html_mail_keeps_lines_lists_tables_and_preformatted_text() {
    let bytes = b"<p>First<br>Second</p><ul><li>One</li><li>Two</li></ul><table><tr><td>A</td><td>B</td></tr><tr><td>C</td><td>D</td></tr></table><pre>  code\n    indent</pre>";
    let text = text::body_text(&body("text/html", bytes), bytes);
    assert_eq!(
        text.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        [
            "First",
            "Second",
            "One",
            "Two",
            "A B",
            "C D",
            "  code",
            "    indent"
        ]
    );
}

#[test]
fn html_mail_repairs_unclosed_tags_and_keeps_literal_angle_brackets() {
    let bytes = b"<p>1 < 2 &amp; 3 > 2<p title='a > b'>Next <b>word";
    assert_eq!(
        text::body_text(&body("text/html", bytes), bytes),
        "1 < 2 & 3 > 2\n\nNext word"
    );
}

#[tokio::test]
async fn read_preserves_converted_text_with_original_charset_and_size() {
    let message = json!({"id":"m1", "payload":{
        "mimeType":"multipart/mixed", "headers":[{"name":"Content-Type", "value":"multipart/mixed; charset=utf-8"}],
        "parts":[
            converted_body("text/plain", "text/plain; charset=iso-8859-1", "Grüße", 5),
            converted_body("TEXT/HTML", "text/html; charset=windows-1252", "<style>noise</style><p>10 € &amp; tax</p>", b"<style>noise</style><p>10 \x80 &amp; tax</p>".len())
        ]
    }});
    let (root, server) = google_responses(vec![(200, serde_json::to_vec(&message).unwrap())]).await;
    ENV.scope(google_environment(root), async {
        let result = runtime()
            .execute("gmail.read", json!({"message_id":"m1"}))
            .await
            .unwrap();
        assert_eq!(result["message"]["body"], "Grüße\n10 € & tax");
        assert_eq!(result["message"]["attachments"], json!([]));
    })
    .await;
    assert_eq!(server.await.unwrap().len(), 1);
}

fn message() -> Value {
    json!({"id":"m1", "threadId":"t1", "labelIds":["INBOX", "UNREAD"], "payload": {
        "mimeType":"multipart/mixed", "parts":[
            {"partId":"1", "mimeType":"text/plain", "filename":"notes.txt", "body":{"size":5,"data":"bm90ZXM="}},
            {"mimeType":"multipart/related", "parts":[
                {"mimeType":"multipart/alternative", "parts":[body("text/html", b"<p>Hello</p>"), body("text/plain", b"Hello")]},
                {"partId":"2.1", "mimeType":"image/png", "filename":"", "headers":[{"name":"Content-ID","value":"<logo>"}], "body":{"size":3,"attachmentId":"a1"}}
            ]}
        ]
    }})
}

fn runtime() -> ConnectionRuntime {
    ConnectionRuntime {
        http: Client::builder()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap(),
        slack_account: DEFAULT_ACCOUNT.into(),
    }
}

#[tokio::test]
async fn mixed_mail_keeps_all_text_sections_and_one_body_per_alternative() {
    let message = json!({"id":"m1", "payload":{
        "mimeType":"multipart/mixed", "parts":[
            body("text/plain", b"First section"),
            {"mimeType":"Multipart/Alternative", "parts":[
                body("TEXT/PLAIN", b"Second section"),
                body("text/html", b"<p>Second section</p>"),
            ]},
            {"partId":"file", "mimeType":"text/plain", "filename":"notes.txt", "body":{"size":5,"data":"bm90ZXM"}},
            body("text/plain", b"Last section")
        ]
    }});
    let (root, server) = google_responses(vec![(200, serde_json::to_vec(&message).unwrap())]).await;
    ENV.scope(google_environment(root), async {
        let result = runtime()
            .execute("gmail.read", json!({"message_id":"m1"}))
            .await
            .unwrap();
        assert_eq!(
            result["message"]["body"],
            "First section\nSecond section\nLast section"
        );
        assert_eq!(
            result["message"]["attachments"].as_array().unwrap().len(),
            1
        );
    })
    .await;
    server.await.unwrap();
}

#[tokio::test]
async fn read_keeps_body_separate_from_attachments_and_preserves_compact_labels() {
    let (root, server) =
        google_responses(vec![(200, serde_json::to_vec(&message()).unwrap())]).await;
    ENV.scope(google_environment(root), async {
        let result = runtime()
            .execute("gmail.read", json!({"message_id":"m1"}))
            .await
            .unwrap();
        assert_eq!(result["message"]["body"], "Hello");
        assert_eq!(result["message"]["labelIds"], json!(["INBOX", "UNREAD"]));
        let attachments = result["message"]["attachments"].as_array().unwrap();
        assert_eq!(attachments.len(), 2);
        assert_eq!(attachments[0]["filename"], "notes.txt");
        assert_eq!(attachments[1]["partId"], "2.1");
        assert_eq!(attachments[1]["inline"], true);
        assert_eq!(attachments[1]["contentId"], "<logo>");
        assert!(attachments.iter().all(|part| part.get("data").is_none()));
        assert_eq!(result["account"], "work@example.com");
    })
    .await;
    let requests = server.await.unwrap();
    assert!(requests[0].starts_with("GET /gmail/v1/users/me/messages/m1?format=full "));
}

#[tokio::test]
async fn thread_read_fetches_external_body_without_downloading_attachments() {
    let thread = json!({"id":"t1", "messages":[
        {"id":"plain", "payload":body("text/plain", b"First")},
        {"id":"m1", "payload": {
        "partId":"", "mimeType":"text/plain", "body":{"attachmentId":"body-id","size":5},
        "headers":[{"name":"Content-Type", "value":"text/plain; charset=iso-8859-1"}]
    }}, {"id":"last", "payload":body("text/plain", b"Last")} ]});
    let (root, server) = google_responses(vec![
        (200, serde_json::to_vec(&thread).unwrap()),
        (
            200,
            serde_json::to_vec(&json!({"size":7,"data":URL_SAFE_NO_PAD.encode("Grüße")})).unwrap(),
        ),
    ])
    .await;
    ENV.scope(google_environment(root), async {
        let result = runtime()
            .execute("gmail.read", json!({"thread_id":"t1"}))
            .await
            .unwrap();
        assert_eq!(result["messages"][0]["body"], "First");
        assert_eq!(result["messages"][1]["body"], "Grüße");
        assert_eq!(result["messages"][1]["attachments"], json!([]));
        assert_eq!(result["messages"][2]["body"], "Last");
    })
    .await;
    let requests = server.await.unwrap();
    assert!(requests[1].starts_with("GET /gmail/v1/users/me/messages/m1/attachments/body-id "));
}

#[tokio::test]
async fn download_preserves_legacy_html_attachment_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let bytes = b"<style>keep this</style><p>caf\xe9 &amp; tea</p>";
    let mut part = encoded_body("text/html", "text/html; charset=iso-8859-1", bytes);
    part["filename"] = json!("original.html");
    let message = json!({"id":"m1", "payload":part});
    let (root, server) = google_responses(vec![(200, serde_json::to_vec(&message).unwrap())]).await;
    TEST_CACHE
        .scope(
            directory.path().to_path_buf(),
            ENV.scope(google_environment(root), async {
                let result = runtime()
                    .execute("gmail.download", json!({"message_id":"m1", "part_id":"0"}))
                    .await
                    .unwrap();
                let path = result["attachment"]["localPath"].as_str().unwrap();
                assert_eq!(std::fs::read(path).unwrap(), bytes);
            }),
        )
        .await;
    assert_eq!(server.await.unwrap().len(), 1);
}

#[tokio::test]
async fn download_fetches_binary_and_reuses_only_verified_cache_for_the_selected_account() {
    let directory = tempfile::tempdir().unwrap();
    let message = serde_json::to_vec(&message()).unwrap();
    let attachment = json!({"size":3,"data":URL_SAFE_NO_PAD.encode([0, 255, 127])});
    let attachment = serde_json::to_vec(&attachment).unwrap();
    let (root, server) = google_responses(vec![
        (200, message.clone()),
        (200, attachment.clone()),
        (200, message.clone()),
        (200, message),
        (200, attachment),
    ])
    .await;
    TEST_CACHE
        .scope(
            directory.path().to_path_buf(),
            ENV.scope(google_environment(root), async {
                let runtime = runtime();
                let input =
                    json!({"message_id":"m1", "part_id":"2.1", "account":"personal@example.com"});
                let result = runtime
                    .execute("gmail.download", input.clone())
                    .await
                    .unwrap();
                let path = result["attachment"]["localPath"].as_str().unwrap();
                assert_eq!(std::fs::read(path).unwrap(), [0, 255, 127]);
                assert_eq!(result["account"], "personal@example.com");
                let cached = runtime
                    .execute("gmail.download", input.clone())
                    .await
                    .unwrap();
                assert_eq!(cached, result);
                std::fs::write(path, [9, 9, 9]).unwrap();
                assert_eq!(
                    runtime.execute("gmail.download", input).await.unwrap(),
                    result
                );
                assert_eq!(std::fs::read(path).unwrap(), [0, 255, 127]);
            }),
        )
        .await;
    let requests = server.await.unwrap();
    assert_eq!(requests.len(), 5);
    assert!(requests.iter().all(|request| request
        .to_lowercase()
        .contains("authorization: bearer personal-token")));
}

#[tokio::test]
async fn embedded_root_attachment_can_be_downloaded_without_an_attachment_id() {
    let directory = tempfile::tempdir().unwrap();
    let message = json!({"id":"m1", "payload":{"partId":"", "mimeType":"application/pdf", "filename":"../../invoice.pdf", "body":{"size":3,"data":"AAEC"}}});
    let (root, server) = google_responses(vec![(200, serde_json::to_vec(&message).unwrap())]).await;
    TEST_CACHE
        .scope(
            directory.path().to_path_buf(),
            ENV.scope(google_environment(root), async {
                let result = runtime()
                    .execute("gmail.download", json!({"message_id":"m1","part_id":""}))
                    .await
                    .unwrap();
                let path =
                    std::path::Path::new(result["attachment"]["localPath"].as_str().unwrap());
                assert!(path.starts_with(directory.path()));
                assert_eq!(std::fs::read(path).unwrap(), [0, 1, 2]);
                assert_eq!(result["attachment"]["size"], 3);
            }),
        )
        .await;
    assert_eq!(server.await.unwrap().len(), 1);
}

#[tokio::test]
async fn bad_parts_and_failed_downloads_do_not_create_files() {
    for (part_id, responses) in [
        (
            "missing",
            vec![(200, serde_json::to_vec(&message()).unwrap())],
        ),
        (
            "2.1",
            vec![
                (200, serde_json::to_vec(&message()).unwrap()),
                (403, br#"{"error":{"message":"Access denied"}}"#.to_vec()),
            ],
        ),
        (
            "2.1",
            vec![
                (200, serde_json::to_vec(&message()).unwrap()),
                (200, br#"{"size":3,"data":"!"}"#.to_vec()),
            ],
        ),
        (
            "2.1",
            vec![
                (200, serde_json::to_vec(&message()).unwrap()),
                (200, br#"{"size":2,"data":"AAA"}"#.to_vec()),
            ],
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let (root, server) = google_responses(responses).await;
        TEST_CACHE
            .scope(
                directory.path().to_path_buf(),
                ENV.scope(google_environment(root), async {
                    assert!(runtime()
                        .execute(
                            "gmail.download",
                            json!({"message_id":"m1","part_id":part_id})
                        )
                        .await
                        .is_err());
                }),
            )
            .await;
        server.await.unwrap();
        assert!(!contains_file(directory.path()));
    }
}

fn contains_file(path: &std::path::Path) -> bool {
    std::fs::read_dir(path).unwrap().any(|entry| {
        let entry = entry.unwrap();
        entry.file_type().unwrap().is_file() || contains_file(&entry.path())
    })
}

#[test]
fn decoding_checks_sizes_and_accepts_empty_and_padded_data() {
    assert_eq!(
        decode_part(&json!({"size":0,"data":""}), 0, PartUse::Attachment).unwrap(),
        b""
    );
    assert_eq!(
        decode_part(&json!({"size":1,"data":"YQ=="}), 1, PartUse::Attachment).unwrap(),
        b"a"
    );
    assert!(part_size(&json!({"body":{"size":MAX_ATTACHMENT_BYTES+1}})).is_err());
    assert!(decode_part(&json!({"size":1,"data":"YQ"}), 2, PartUse::Attachment).is_err());
}

#[test]
fn text_size_tolerance_does_not_accept_bad_base64_or_oversized_bytes() {
    assert!(decode_part(&json!({"size":1,"data":"!"}), 1, PartUse::MessageText).is_err());
    assert!(decode_part(
        &json!({"size":1,"data":"YQ"}),
        MAX_ATTACHMENT_BYTES as u64 + 1,
        PartUse::MessageText
    )
    .is_err());
    let data = URL_SAFE_NO_PAD.encode(vec![b'a'; MAX_ATTACHMENT_BYTES + 1]);
    let error = decode_part(&json!({"size":1,"data":data}), 1, PartUse::MessageText).unwrap_err();
    assert!(error.contains("50 MiB"));
}

#[tokio::test]
async fn text_read_errors_identify_message_and_part() {
    let message = json!({"id":"bad-message", "payload":{
        "partId":"0.1", "mimeType":"text/plain", "body":{"size":1,"data":"!"}
    }});
    let error = runtime()
        .gmail_message(&json!({}), &message)
        .await
        .unwrap_err();
    assert!(error.contains("message bad-message, text part \"0.1\""));
    assert!(error.contains("invalid base64url"));
    assert!(!error.contains("attachment"));
}
