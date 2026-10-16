use super::*;
use crate::connections::{
    downloads::TEST_CACHE,
    verification::{google_environment, google_responses, ENV},
};

fn body(mime: &str, text: &[u8]) -> Value {
    json!({"partId":"0", "mimeType":mime, "filename":"", "body":{"size":text.len(), "data":URL_SAFE_NO_PAD.encode(text)}})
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
            {"mimeType":"multipart/alternative", "parts":[
                body("text/html", b"<p>Second section</p>"),
                body("text/plain", b"Second section")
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
    let thread = json!({"id":"t1", "messages":[{"id":"m1", "payload": {
        "partId":"", "mimeType":"text/plain", "body":{"attachmentId":"body-id","size":5}
    }}]});
    let (root, server) = google_responses(vec![
        (200, serde_json::to_vec(&thread).unwrap()),
        (200, br#"{"size":5,"data":"SGVsbG8"}"#.to_vec()),
    ])
    .await;
    ENV.scope(google_environment(root), async {
        let result = runtime()
            .execute("gmail.read", json!({"thread_id":"t1"}))
            .await
            .unwrap();
        assert_eq!(result["messages"][0]["body"], "Hello");
        assert_eq!(result["messages"][0]["attachments"], json!([]));
    })
    .await;
    let requests = server.await.unwrap();
    assert!(requests[1].starts_with("GET /gmail/v1/users/me/messages/m1/attachments/body-id "));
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
    assert_eq!(decode_part(&json!({"size":0,"data":""}), 0).unwrap(), b"");
    assert_eq!(
        decode_part(&json!({"size":1,"data":"YQ=="}), 1).unwrap(),
        b"a"
    );
    assert!(part_size(&json!({"body":{"size":MAX_ATTACHMENT_BYTES+1}})).is_err());
    assert!(decode_part(&json!({"size":1,"data":"YQ"}), 2).is_err());
}
