//! Opt-in institutional access. Only the external browser sees SSO, MFA and
//! cookies. Never read a browser database, drive a login form, attach a debug
//! port, or give the public HTTP client credentials. Each fixed publisher host
//! has a separate profile and a private PDF inbox, not the user's Downloads.
use crate::persistence::{
    create_private_file, ensure_private_subdirectory, prepare_private_file_path,
    write_private_json_atomic,
};
use mimir_papers::{publisher_routes, LibraryError, PublisherRoutes};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

const MAX_PDF: u64 = 48 * 1024 * 1024;
const WINDOW: Duration = Duration::from_secs(4 * 3600);
pub(super) fn publisher(doi: &str) -> Result<PublisherRoutes, String> {
    publisher_routes(doi)
        .ok_or_else(|| "Institutional access requires a DOI from a supported publisher.".into())
}

struct Session {
    route: PublisherRoutes,
    profile: PathBuf,
    inbox: PathBuf,
    approval: PathBuf,
    _lock: File,
}

impl Session {
    fn open(root: &Path, route: PublisherRoutes, setup: bool) -> Result<Self, LibraryError> {
        let base = Path::new("paper-browser").join(route.host);
        let private = |name: &str| {
            prepare_private_file_path(root, base.join(name)).map_err(|_| LibraryError::Unavailable)
        };
        let lock_path = private("access.lock")?;
        create_private_file(&lock_path).map_err(|_| LibraryError::Unavailable)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .open(lock_path)
            .map_err(|_| LibraryError::Unavailable)?;
        fs2::FileExt::try_lock_exclusive(&lock).map_err(|_| LibraryError::Busy)?;
        let approval = private("opened.json")?;
        if !setup
            && !fs::metadata(&approval)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age < WINDOW)
        {
            return Err(LibraryError::SignInRequired);
        }
        let dir = |leaf: &str| {
            ensure_private_subdirectory(root, base.join(leaf))
                .map_err(|_| LibraryError::Unavailable)
        };
        let profile = dir("profile")?;
        let inbox = dir("inbox")?;
        if setup {
            // Seed only an unused profile. Browser-owned preferences and
            // authentication data must never be read or overwritten later.
            // Chrome setting 4 is SESSION_ONLY. Incognito does not honor the
            // profile's private PDF download destination on macOS.
            let default = dir("profile/Default")?;
            let prefs = default.join("Preferences");
            if matches!(fs::symlink_metadata(&prefs), Err(e) if e.kind()==std::io::ErrorKind::NotFound)
            {
                write_private_json_atomic(
                    &prefs,
                    &json!({
                        "download":{"default_directory":inbox,"prompt_for_download":false},
                        "plugins":{"always_open_pdf_externally":true},
                        "credentials_enable_service":false,
                        "profile":{
                            "password_manager_enabled":false,
                            "default_content_setting_values":{"cookies":4}
                        }
                    }),
                )
                .map_err(|_| LibraryError::Unavailable)?;
            }
        }
        Ok(Self {
            route,
            profile,
            inbox,
            approval,
            _lock: lock,
        })
    }

    fn approve(&self) -> Result<(), LibraryError> {
        // This records a user request, not the status of the login.
        write_private_json_atomic(
            &self.approval,
            &json!({
                "publisher":self.route.host, "doi":self.route.doi,
                "openedAt":chrono::Utc::now().to_rfc3339()
            }),
        )
        .map_err(|_| LibraryError::Unavailable)
    }

    /// For publishers with session-dependent URLs the user downloads the
    /// paper between calls. Accept one new file, for this DOI, once. Older
    /// files, ambiguous selections and signed download URLs are not inputs.
    fn manual_pdf(&self) -> Result<Vec<u8>, LibraryError> {
        let meta = fs::metadata(&self.approval).map_err(|_| LibraryError::SignInRequired)?;
        let opened = meta.modified().map_err(|_| LibraryError::SignInRequired)?;
        if meta.len() > 4096
            || fs::read(&self.approval)
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .is_none_or(|a| a["doi"] != self.route.doi || a["publisher"] != self.route.host)
        {
            return Err(LibraryError::SignInRequired);
        }
        let paths = pdf_paths(&self.inbox).map_err(|_| LibraryError::InvalidDownload)?;
        let mut fresh = paths.iter().filter(|p| {
            fs::symlink_metadata(p)
                .and_then(|m| m.created())
                .is_ok_and(|t| t > opened)
        });
        let path = fresh.next().ok_or(LibraryError::NoDownload)?;
        if fresh.next().is_some() {
            return Err(LibraryError::InvalidDownload);
        }
        let bytes = read_pdf(path).map_err(|_| LibraryError::InvalidDownload)?;
        fs::remove_file(&self.approval).map_err(|_| LibraryError::Unavailable)?;
        Ok(bytes)
    }

    fn command(&self, login: bool) -> Result<tokio::process::Command, LibraryError> {
        if !cfg!(target_os = "macos") {
            return Err(LibraryError::Unavailable);
        }
        let mut command = tokio::process::Command::new(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        );
        // Never propagate Mimir's environment or project-specific secrets.
        command.env_clear();
        for name in ["HOME", "USER", "LOGNAME", "LANG", "TMPDIR"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        command
            .arg(format!("--user-data-dir={}", self.profile.display()))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-sync",
                "--disable-background-networking",
                "--new-window",
            ])
            .arg(if login {
                &self.route.article
            } else {
                self.route
                    .pdf
                    .as_deref()
                    .ok_or(LibraryError::InvalidDownload)?
            })
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Ok(command)
    }

    fn launch(&self, login: bool) -> Result<(), LibraryError> {
        let mut child = self
            .command(login)?
            .spawn()
            .map_err(|_| LibraryError::Unavailable)?;
        tokio::spawn(async move {
            let _ = child.wait().await;
        });
        Ok(())
    }
}

pub(super) async fn sign_in(root: &Path, doi: &str) -> Result<Value, String> {
    let route = publisher(doi)?;
    let root = root.to_path_buf();
    let session = tokio::task::spawn_blocking(move || Session::open(&root, route, true))
        .await
        .map_err(|_| LibraryError::Unavailable.message())?
        .map_err(LibraryError::message)?;
    session.launch(true).map_err(LibraryError::message)?;
    session.approve().map_err(LibraryError::message)?;
    let manual = session.route.pdf.is_none();
    let instructions = if manual {
        "Sign in in the separate Chrome window. Find the requested DOI and download only its PDF to the default folder. Then request the same DOI with access: institutional, pdf: always and refresh: true. Never send credentials to the agent."
    } else {
        "Sign in through your institution in the separate Chrome window. Keep it open. Then request the paper with access: institutional, pdf: always and refresh: true. Never send credentials to the agent."
    };
    Ok(
        json!({"status":"sign_in_required", "publisher":session.route.host, "manualDownload":manual,"instructions":instructions}),
    )
}

pub(super) async fn download(root: &Path, route: PublisherRoutes) -> Result<Vec<u8>, LibraryError> {
    let root = root.to_path_buf();
    if route.pdf.is_none() {
        return tokio::task::spawn_blocking(move || {
            Session::open(&root, route, false)?.manual_pdf()
        })
        .await
        .map_err(|_| LibraryError::Unavailable)?;
    }
    let (session, before) = tokio::task::spawn_blocking(move || {
        let session = Session::open(&root, route, false)?;
        let before = pdf_paths(&session.inbox).map_err(|_| LibraryError::Unavailable)?;
        Ok::<_, LibraryError>((session, before))
    })
    .await
    .map_err(|_| LibraryError::Unavailable)??;
    session.launch(false)?;
    wait_for_pdf(&session.inbox, before).await
}

async fn wait_for_pdf(inbox: &Path, before: HashSet<PathBuf>) -> Result<Vec<u8>, LibraryError> {
    // Chrome renames .crdownload only when complete. Never import an old PDF,
    // an ambiguous download, or a filename supplied in a tool argument.
    let mut timer = tokio::time::interval(Duration::from_millis(350));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(14);
    loop {
        if timer.tick().await >= deadline {
            return Err(LibraryError::NoDownload);
        }
        let mut fresh = pdf_paths(inbox).map_err(|_| LibraryError::Unavailable)?;
        fresh.retain(|p| !before.contains(p));
        if fresh.len() > 1 {
            return Err(LibraryError::InvalidDownload);
        }
        if let Some(path) = fresh.into_iter().next() {
            return tokio::task::spawn_blocking(move || read_pdf(&path))
                .await
                .map_err(|_| LibraryError::Unavailable)?
                .map_err(|_| LibraryError::InvalidDownload);
        }
    }
}

fn pdf_paths(inbox: &Path) -> Result<HashSet<PathBuf>, String> {
    let mut found = HashSet::new();
    for (n, item) in fs::read_dir(inbox).map_err(|e| e.to_string())?.enumerate() {
        if n >= 512 {
            return Err("The private publisher inbox is full. Review the local downloads.".into());
        }
        let item = item.map_err(|e| e.to_string())?;
        if item.file_type().is_ok_and(|t| t.is_file())
            && item
                .path()
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        {
            found.insert(item.path());
        }
    }
    Ok(found)
}

fn read_pdf(path: &Path) -> Result<Vec<u8>, String> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|_| "Cannot open the downloaded PDF.")?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_PDF {
        return Err("Expected a regular PDF no larger than 48 MiB.".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_PDF + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read publisher download.")?;
    if !bytes.starts_with(b"%PDF-") || bytes.len() as u64 != meta.len() {
        return Err("Incomplete or invalid publisher PDF.".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn manual_download_is_one_time_and_bound_to_the_approved_doi() {
        let temp = tempfile::tempdir().unwrap();
        let route = || publisher("10.1016/article").unwrap();
        let session = Session::open(temp.path(), route(), true).unwrap();
        assert!(session.command(false).is_err());
        let inbox = session.inbox.clone();
        fs::write(inbox.join("old.pdf"), b"%PDF-old").unwrap();
        std::thread::sleep(Duration::from_millis(5));
        session.approve().unwrap();
        drop(session);
        assert_eq!(
            download(temp.path(), route()).await,
            Err(LibraryError::NoDownload)
        );
        std::thread::sleep(Duration::from_millis(5));
        fs::write(inbox.join("signed-url-secret.pdf"), b"%PDF-valid").unwrap();
        let other = publisher("10.1016/different").unwrap();
        assert_eq!(
            download(temp.path(), other).await,
            Err(LibraryError::SignInRequired)
        );
        assert_eq!(download(temp.path(), route()).await.unwrap(), b"%PDF-valid");
        assert_eq!(
            download(temp.path(), route()).await,
            Err(LibraryError::SignInRequired)
        );
    }

    #[test]
    fn sign_in_window_is_short_lived_and_scoped_to_one_publisher() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let nature = || publisher("10.1038/nature12373").unwrap();
        assert!(Session::open(root, nature(), false).is_err());
        let session = Session::open(root, nature(), true).unwrap();
        write_private_json_atomic(&session.approval, &json!({})).unwrap();
        assert!(Session::open(root, nature(), false).is_err());
        drop(session);
        let session = Session::open(root, nature(), false).unwrap();
        assert!(Session::open(root, publisher("10.1111/different").unwrap(), false).is_err());
        File::options()
            .write(true)
            .open(&session.approval)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - WINDOW)
            .unwrap();
        drop(session);
        assert!(Session::open(root, nature(), false).is_err());
    }

    // Headless Chrome does not forward the second invocation to the
    // existing macOS profile. Use the actual browser and a temporary server.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    #[ignore = "opens a separate Chrome profile against a loopback test site"]
    async fn chrome_handoff_uses_one_temporary_session() {
        use axum::{
            http::{HeaderMap, StatusCode},
            response::{Html, IntoResponse},
            routing::get,
            Router,
        };
        const BYTES: &[u8] = include_bytes!("../../crates/mimir-papers/tests/fixtures/paper.pdf");
        let (sender, mut receiver) = tokio::sync::mpsc::channel::<()>(1);
        let app=Router::new().route("/login",get(move ||async move {
            let _=sender.try_send(());
            ([("set-cookie","access=fixture; HttpOnly; SameSite=Lax")],Html("<title>Mimir test</title>Local test. This window closes automatically."))
        })).route("/paper.pdf",get(|headers:HeaderMap|async move{
            if headers.get("cookie").and_then(|v|v.to_str().ok())!=Some("access=fixture"){
                return StatusCode::FORBIDDEN.into_response();
            }
            ([("content-type","application/pdf"),("content-disposition","inline; filename=sample.pdf")],BYTES).into_response()
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let root = tempfile::tempdir().unwrap();
        let session = Session::open(
            root.path(),
            PublisherRoutes {
                host: "fixture.example",
                article: format!("{base}/login"),
                doi: "10.1234/fixture".into(),
                pdf: Some(format!("{base}/paper.pdf")),
            },
            true,
        )
        .unwrap();
        let mut chrome = session
            .command(true)
            .unwrap()
            .arg("--start-minimized")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        let before = pdf_paths(&session.inbox).unwrap();
        session.launch(false).unwrap();
        let received = wait_for_pdf(&session.inbox, before).await;
        let _ = chrome.kill().await;
        server.abort();
        assert_eq!(received.unwrap(), BYTES);
    }

    #[tokio::test]
    async fn only_completed_bytes_cross_the_session_boundary() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let session = Session::open(root, publisher("10.1038/nature12373").unwrap(), true).unwrap();
        let inbox = &session.inbox;
        fs::write(session.profile.join("Default/Cookies"), "secret-cookie").unwrap();
        fs::write(inbox.join("old.pdf"), b"%PDF-old").unwrap();
        let before = pdf_paths(inbox).unwrap();
        fs::write(inbox.join("secret-token.pdf"), b"%PDF-new").unwrap();
        assert_eq!(
            wait_for_pdf(inbox, before.clone()).await.unwrap(),
            b"%PDF-new"
        );
        fs::write(inbox.join("ambiguous.pdf"), b"%PDF-another").unwrap();
        assert_eq!(
            wait_for_pdf(inbox, before).await,
            Err(LibraryError::InvalidDownload)
        );
        let before = pdf_paths(inbox).unwrap();
        fs::write(inbox.join("unsafe.pdf"), b"session=secret-cookie").unwrap();
        assert_eq!(
            wait_for_pdf(inbox, before).await,
            Err(LibraryError::InvalidDownload)
        );
    }

    #[cfg(unix)]
    #[test]
    fn ignores_partial_downloads_and_refuses_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        let partial = temp.path().join("file.pdf.crdownload");
        fs::write(&partial, b"%PDF-partial").unwrap();
        let link = temp.path().join("not-a-file.pdf");
        std::os::unix::fs::symlink(&partial, &link).unwrap();
        assert!(pdf_paths(temp.path()).unwrap().is_empty());
        assert!(read_pdf(&link).is_err());
    }
}
