use super::*;
use crate::connections::verification::{google_environment, google_responses, ENV};

fn metadata(mime: &str, version: &str) -> Value {
    json!({"id":"f1", "name":"report", "mimeType":mime, "version":version,
        "size":"3", "capabilities":{"canDownload":true}})
}

#[test]
fn concurrent_downloads_can_create_the_same_cache_directory() {
    for _ in 0..20 {
        let directory = tempfile::tempdir().unwrap();
        let barrier = std::sync::Barrier::new(16);
        let results = std::thread::scope(|scope| {
            let workers = (0..16)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        DownloadTarget::at_root(
                            directory.path().to_path_buf(),
                            "gmail",
                            "work@example.com",
                            &json!(["m1", "1"]),
                            "file.pdf",
                            "application/pdf",
                        )
                    })
                })
                .collect::<Vec<_>>();
            workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect::<Vec<_>>()
        });
        for result in results {
            assert!(
                result.is_ok(),
                "Concurrent cache creation failed: {:?}",
                result.err()
            );
        }
    }
}

#[test]
fn cache_separates_accounts_parts_and_revisions_and_repairs_corrupt_files() {
    let directory = tempfile::tempdir().unwrap();
    let target = |account: &str, identity: Value| {
        DownloadTarget::at_root(
            directory.path().to_path_buf(),
            "gmail",
            account,
            &identity,
            "same.txt",
            "text/plain",
        )
        .unwrap()
    };
    let first = target("work@example.com", json!(["m1", "1"]));
    let second = target("work@example.com", json!(["m1", "2"]));
    let personal = target("personal@example.com", json!(["m1", "1"]));
    assert_ne!(first.path, second.path);
    assert_ne!(first.path, personal.path);
    first.save(b"abc").unwrap();
    assert!(first.cached(Some(3), None).unwrap().is_some());
    assert!(first.cached(Some(4), None).unwrap().is_none());
    assert!(first.cached(Some(3), Some("wrong")).unwrap().is_none());
    std::fs::write(&first.path, b"bad").unwrap();
    assert!(first.cached(Some(3), None).unwrap().is_none());
    first.save(b"abc").unwrap();
    std::fs::write(&first.receipt_path, b"invalid json").unwrap();
    assert!(first.cached(None, None).unwrap().is_none());
    let version = |v| {
        DownloadTarget::at_root(
            directory.path().to_path_buf(),
            "drive",
            "work@example.com",
            &json!(["f1", v]),
            "file.pdf",
            "application/pdf",
        )
        .unwrap()
    };
    assert_ne!(version(1).path, version(2).path);
}

#[cfg(unix)]
#[test]
fn cache_uses_private_files_and_refuses_symlinks() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let directory = tempfile::tempdir().unwrap();
    let make = || {
        DownloadTarget::at_root(
            directory.path().to_path_buf(),
            "gmail",
            "a",
            &json!([1]),
            "file.txt",
            "text/plain",
        )
    };
    let target = make().unwrap();
    target.save(b"private").unwrap();
    assert_eq!(
        std::fs::metadata(&target.path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(target.path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    std::fs::remove_file(&target.path).unwrap();
    let outside = directory.path().join("outside");
    std::fs::write(&outside, b"preserve").unwrap();
    symlink(&outside, &target.path).unwrap();
    assert!(make().is_err());
    assert_eq!(std::fs::read(outside).unwrap(), b"preserve");
}

#[test]
fn filenames_and_export_formats_are_bounded_and_explicit() {
    assert_eq!(
        download_filename("../../evil\\file.pdf"),
        "_.._evil_file.pdf"
    );
    assert_eq!(download_filename(".."), "attachment");
    assert!(!download_filename(".receipt.json").starts_with('.'));
    assert!(download_filename(&"é".repeat(200)).len() <= 180);
    assert!(download_filename(&format!("{}.pdf", "é".repeat(200))).ends_with(".pdf"));
    for (mime, extension) in [
        ("document", "docx"),
        ("spreadsheet", "xlsx"),
        ("presentation", "pptx"),
        ("drawing", "pdf"),
    ] {
        assert_eq!(
            drive_export(&format!("application/vnd.google-apps.{mime}"), None)
                .unwrap()
                .unwrap()
                .0,
            extension
        );
    }
    assert_eq!(drive_export("application/pdf", None).unwrap(), None);
    assert!(drive_export("application/pdf", Some("pdf")).is_err());
    assert!(drive_export("application/vnd.google-apps.document", Some("csv")).is_err());
}

#[tokio::test]
async fn drive_binary_download_checks_size_checksum_version_and_cache() {
    let directory = tempfile::tempdir().unwrap();
    let mut metadata = metadata("application/pdf", "1");
    metadata["sha256Checksum"] = json!(format!("{:x}", Sha256::digest(b"pdf")));
    let metadata = serde_json::to_vec(&metadata).unwrap();
    let (root, server) = google_responses(vec![
        (200, metadata.clone()),
        (200, b"pdf".to_vec()),
        (200, metadata.clone()),
        (200, metadata),
    ])
    .await;
    TEST_CACHE
        .scope(
            directory.path().to_path_buf(),
            ENV.scope(google_environment(root), async {
                let runtime = ConnectionManager::new(ToolRegistry::default())
                    .unwrap()
                    .runtime;
                let result = runtime
                    .execute("drive.download", json!({"file_id":"f1"}))
                    .await
                    .unwrap();
                assert_eq!(
                    std::fs::read(result["file"]["localPath"].as_str().unwrap()).unwrap(),
                    b"pdf"
                );
                assert_eq!(result["file"]["mimeType"], "application/pdf");
                assert_eq!(
                    runtime
                        .execute("drive.download", json!({"file_id":"f1"}))
                        .await
                        .unwrap(),
                    result
                );
            }),
        )
        .await;
    let requests = server.await.unwrap();
    assert!(requests[1].starts_with("GET /drive/v3/files/f1?alt=media&supportsAllDrives=true "));
    assert_eq!(requests.len(), 4);
}

#[tokio::test]
async fn drive_exports_google_documents_in_the_requested_format() {
    let directory = tempfile::tempdir().unwrap();
    let metadata =
        serde_json::to_vec(&metadata("application/vnd.google-apps.document", "1")).unwrap();
    let (root, server) = google_responses(vec![
        (200, metadata.clone()),
        (200, b"exported PDF".to_vec()),
        (200, metadata),
    ])
    .await;
    TEST_CACHE
        .scope(
            directory.path().to_path_buf(),
            ENV.scope(google_environment(root), async {
                let runtime = ConnectionManager::new(ToolRegistry::default())
                    .unwrap()
                    .runtime;
                let result = runtime
                    .execute(
                        "drive.download",
                        json!({"file_id":"f1","export_format":"pdf"}),
                    )
                    .await
                    .unwrap();
                assert_eq!(result["file"]["filename"], "report.pdf");
                assert_eq!(result["file"]["mimeType"], "application/pdf");
                assert_eq!(result["file"]["size"], 12);
            }),
        )
        .await;
    let requests = server.await.unwrap();
    assert!(requests[1].starts_with("GET /drive/v3/files/f1/export?mimeType=application%2Fpdf "));
}

#[tokio::test]
async fn drive_rejects_unsupported_downloads_before_fetching_content() {
    for metadata in [
        metadata("application/vnd.google-apps.folder", "1"),
        metadata("application/vnd.google-apps.shortcut", "1"),
        metadata("application/vnd.google-apps.form", "1"),
        json!({"mimeType":"application/pdf","capabilities":{"canDownload":false}}),
        json!({"id":"f1","name":"huge","mimeType":"application/pdf","size":(MAX_DRIVE_BYTES+1).to_string(),"capabilities":{"canDownload":true}}),
    ] {
        let (root, server) =
            google_responses(vec![(200, serde_json::to_vec(&metadata).unwrap())]).await;
        ENV.scope(google_environment(root), async {
            let runtime = ConnectionManager::new(ToolRegistry::default())
                .unwrap()
                .runtime;
            assert!(runtime
                .execute("drive.download", json!({"file_id":"f1"}))
                .await
                .is_err());
        })
        .await;
        assert_eq!(server.await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn drive_rejects_changed_files_and_bad_checksums() {
    for wrong_checksum in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let mut initial = metadata("application/pdf", "1");
        if wrong_checksum {
            initial["sha256Checksum"] = json!("wrong");
        }
        let mut responses = vec![
            (200, serde_json::to_vec(&initial).unwrap()),
            (200, b"pdf".to_vec()),
        ];
        if !wrong_checksum {
            responses.push((
                200,
                serde_json::to_vec(&metadata("application/pdf", "2")).unwrap(),
            ));
        }
        let (root, server) = google_responses(responses).await;
        TEST_CACHE
            .scope(
                directory.path().to_path_buf(),
                ENV.scope(google_environment(root), async {
                    let runtime = ConnectionManager::new(ToolRegistry::default())
                        .unwrap()
                        .runtime;
                    assert!(runtime
                        .execute("drive.download", json!({"file_id":"f1"}))
                        .await
                        .is_err());
                }),
            )
            .await;
        server.await.unwrap();
        let target = DownloadTarget::at_root(
            directory.path().to_path_buf(),
            "drive",
            "work@example.com",
            &json!(["f1", "1", "application/pdf"]),
            "report",
            "application/pdf",
        )
        .unwrap();
        assert!(!target.path.exists());
    }
}

#[tokio::test]
async fn bounded_download_rejects_declared_and_streamed_overflow_and_truncated_content() {
    for response in [
        "HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n1234",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n1234\r\n0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n12",
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            read_request_headers(&mut socket).await;
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        let response = Client::new().get(url).send().await.unwrap();
        assert!(bounded_bytes(response, 3).await.is_err());
        server.await.unwrap();
    }
}

#[tokio::test]
async fn cancelled_download_leaves_no_partial_file() {
    let directory = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let metadata = serde_json::to_vec(&metadata("application/pdf", "1")).unwrap();
        let (mut socket, _) = listener.accept().await.unwrap();
        read_request_headers(&mut socket).await;
        socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    metadata.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        socket.write_all(&metadata).await.unwrap();
        drop(socket);
        let (mut socket, _) = listener.accept().await.unwrap();
        read_request_headers(&mut socket).await;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\np")
            .await
            .unwrap();
        started_tx.send(()).unwrap();
        let _ = release_rx.await;
    });
    TEST_CACHE.scope(directory.path().to_path_buf(), ENV.scope(google_environment(root), async {
        let runtime = ConnectionManager::new(ToolRegistry::default()).unwrap().runtime;
        let mut call = Box::pin(runtime.execute("drive.download", json!({"file_id":"f1"})));
        tokio::select! {
            result = &mut call => panic!("Download completed before cancellation: {result:?}"),
            started = started_rx => started.unwrap(),
        }
        drop(call);
        let target = DownloadTarget::at_root(directory.path().to_path_buf(), "drive", "work@example.com", &json!(["f1", "1", "application/pdf"]), "report", "application/pdf").unwrap();
        assert!(!target.path.exists());
        assert!(!target.receipt_path.exists());
        assert_eq!(std::fs::read_dir(target.path.parent().unwrap()).unwrap().count(), 0);
    })).await;
    release_tx.send(()).unwrap();
    server.await.unwrap();
}

async fn read_request_headers(socket: &mut tokio::net::TcpStream) {
    let mut request = Vec::new();
    loop {
        let mut buffer = [0; 2048];
        let count = socket.read(&mut buffer).await.unwrap();
        assert!(count > 0);
        request.extend_from_slice(&buffer[..count]);
        if request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
            return;
        }
    }
}
