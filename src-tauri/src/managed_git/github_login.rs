//! Present GitHub's short-lived device code only to the workbench window.
use serde::Serialize;
use std::{process::Stdio, sync::Mutex};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::oneshot,
};

const DEVICE_URL: &str = "https://github.com/login/device";
const PROMPT_CHANGED: &str = "mimir://github-sign-in-changed";

#[derive(Clone, Serialize)]
pub(crate) struct DevicePrompt {
    id: String,
    code: String,
}

struct Pending {
    prompt: DevicePrompt,
    cancel: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
pub(crate) struct GithubSignIn(Mutex<Option<Pending>>);

#[tauri::command]
pub(crate) fn github_sign_in_prompt(
    window: WebviewWindow,
    state: tauri::State<'_, GithubSignIn>,
) -> Result<Option<DevicePrompt>, String> {
    if window.label() != "main" {
        return Err("Open GitHub sign-in in the workbench.".into());
    }
    Ok(state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map(|p| p.prompt.clone()))
}

#[tauri::command]
pub(crate) fn github_cancel_sign_in(
    window: WebviewWindow,
    state: tauri::State<'_, GithubSignIn>,
    id: String,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Open GitHub sign-in in the workbench.".into());
    }
    let mut pending = state.0.lock().map_err(|e| e.to_string())?;
    if let Some(p) = pending.as_mut().filter(|p| p.prompt.id == id) {
        if let Some(cancel) = p.cancel.take() {
            let _ = cancel.send(());
        }
    }
    Ok(())
}

// The caller holds GITHUB_LOGIN_CHANGE. Clear the code on every exit, including
// cancellation of the calling agent task and expiry of the device flow.
struct PromptSession<'a>(&'a AppHandle);

impl Drop for PromptSession<'_> {
    fn drop(&mut self) {
        let state = self.0.state::<GithubSignIn>();
        let was_visible = state
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .is_some();
        if was_visible {
            let _ = self.0.emit_to("main", PROMPT_CHANGED, ());
        }
    }
}

fn login_command() -> Result<Command, String> {
    let mut command = Command::from(super::github_command()?);
    command.args([
        "auth",
        "login",
        "--hostname",
        "github.com",
        "--git-protocol",
        "https",
        "--web",
        "--clipboard=false",
        "--scopes",
        "repo",
    ]);
    Ok(command)
}

pub(super) async fn sign_in(app: &AppHandle) -> Result<(), String> {
    let _session = PromptSession(app);
    let (cancel, cancelled) = oneshot::channel();
    let login = run_login(
        login_command()?,
        |code| {
            let main = match app.get_webview_window("main") {
                Some(window) => window,
                None => crate::create_main_window(app, true).map_err(|e| e.to_string())?,
            };
            let prompt = DevicePrompt {
                id: uuid::Uuid::new_v4().to_string(),
                code,
            };
            *app.state::<GithubSignIn>()
                .0
                .lock()
                .map_err(|e| e.to_string())? = Some(Pending {
                prompt,
                cancel: Some(cancel),
            });
            let _ = main.unminimize();
            main.show().map_err(|e| e.to_string())?;
            app.emit_to("main", PROMPT_CHANGED, ())
                .map_err(|e| e.to_string())?;
            Ok(())
        },
        |url| tauri_plugin_opener::open_url(url, None::<&str>),
    );
    tokio::select! {
        result = login => result,
        Ok(()) = cancelled => Err("GitHub sign-in cancelled.".into()),
    }
}

async fn run_login<E>(
    mut command: Command,
    present: impl FnOnce(String) -> Result<(), String>,
    open_browser: impl FnOnce(&str) -> Result<(), E>,
) -> Result<(), String> {
    let mut child = command
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .env("NO_COLOR", "1")
        .spawn()
        .map_err(|e| format!("Could not start GitHub sign-in: {e}"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or("Could not read the GitHub sign-in prompt.")?;
    let mut lines = BufReader::new(stderr).lines();
    let mut actions = Some((present, open_browser));
    let mut device_code = None;
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        // Never forward the helper's stderr. It contains the one-time code.
        if let Some((_, code)) = line.split_once("First copy your one-time code: ") {
            let code = code.trim();
            device_code = (!code.is_empty()
                && code.len() <= 32
                && code.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
            .then(|| code.to_owned());
        }
        if let Some(url) = line.strip_prefix("Open this URL to continue in your web browser: ") {
            if url.trim() != DEVICE_URL {
                return Err("GitHub returned an unexpected sign-in address.".into());
            }
            if let Some((show, open)) = actions.take() {
                show(
                    device_code
                        .take()
                        .ok_or("GitHub did not supply a sign-in code.")?,
                )?;
                // The code and the manual link remain available if the opener fails.
                let _ = open(DEVICE_URL);
            }
        }
    }
    if child.wait().await.map_err(|e| e.to_string())?.success() {
        Ok(())
    } else {
        Err("GitHub sign-in did not finish. Check your connection and try again.".into())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Duration;

    fn transcript(lines: &str, status: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            r#"printf '%s\n' "$1" >&2; exit "$2""#,
            "test",
            lines,
            status,
        ]);
        command
    }

    #[tokio::test]
    async fn clipboard_warning_and_browser_failure_leave_the_login_running() {
        let lines = format!("! Failed to copy one-time code to clipboard\n! First copy your one-time code: TEST-CODE\nOpen this URL to continue in your web browser: {DEVICE_URL}");
        let mut displayed = false;
        let mut opened = false;
        run_login(
            transcript(&lines, "0"),
            |code| {
                assert_eq!(code, "TEST-CODE");
                displayed = true;
                Ok(())
            },
            |url| {
                assert_eq!(url, DEVICE_URL);
                opened = true;
                Err::<(), _>("no default browser")
            },
        )
        .await
        .unwrap();
        assert!(displayed && opened);
    }

    #[tokio::test]
    async fn malformed_prompts_never_open_the_browser_or_report_the_code() {
        for (code, url) in [
            ("TEST-CODE", "https://example.org/"),
            ("", DEVICE_URL),
            ("BAD CODE", DEVICE_URL),
        ] {
            let lines = format!("! First copy your one-time code: {code}\nOpen this URL to continue in your web browser: {url}");
            let err = run_login(
                transcript(&lines, "0"),
                |_| panic!("invalid prompt"),
                |_| -> Result<(), ()> { panic!("unexpected opener") },
            )
            .await
            .unwrap_err();
            assert!(!err.contains("TEST-CODE") && !err.contains("BAD CODE"));
        }
        let err = run_login(
            transcript("TEST-CODE", "1"),
            |_| panic!("unexpected prompt"),
            |_| Ok::<_, ()>(()),
        )
        .await
        .unwrap_err();
        assert!(err.contains("sign-in did not finish") && !err.contains("TEST-CODE"));
    }

    #[tokio::test]
    async fn bundled_helper_with_clipboard_enabled_displays_code_and_opens_browser() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // Short socket paths also work on macOS. Isolate gh from real users and GitHub.
        let config = tempfile::tempdir_in("/tmp").unwrap();
        let socket = config.path().join("github.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        std::fs::write(
            config.path().join("config.yml"),
            format!(
                "version: 1\nclipboard: enabled\nhttp_unix_socket: {}\n",
                socket.display()
            ),
        )
        .unwrap();
        let server = async {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut client);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            assert!(line.starts_with("POST /login/device/code "));
            let mut length = 0;
            loop {
                line.clear();
                assert!(reader.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse::<usize>().unwrap();
                }
            }
            reader.read_exact(&mut vec![0; length]).await.unwrap();
            let body = r#"{"device_code":"test","user_code":"TEST-CODE","verification_uri":"https://github.com/login/device","expires_in":60,"interval":5}"#;
            client.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        };
        let mut command = login_command().unwrap();
        assert!(command
            .as_std()
            .get_args()
            .any(|arg| arg == "--clipboard=false"));
        command
            .env_clear()
            .env("PATH", config.path())
            .env("GH_CONFIG_DIR", config.path())
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("HTTPS_PROXY", "http://127.0.0.1:1");
        let (opened, observed) = oneshot::channel();
        let mut displayed = false;
        let login = run_login(
            command,
            |code| {
                displayed = code == "TEST-CODE";
                Ok(())
            },
            |url| opened.send(url == DEVICE_URL),
        );
        let check = async {
            tokio::select! {
                result = login => panic!("helper exited before authorization: {result:?}"),
                result = observed => assert!(result.unwrap()),
            }
        };
        tokio::time::timeout(Duration::from_secs(15), async {
            tokio::join!(server, check);
        })
        .await
        .unwrap();
        assert!(displayed);
    }

    #[tokio::test]
    async fn cancelling_github_login_terminates_the_child() {
        let directory = tempfile::tempdir().unwrap();
        let pid_path = directory.path().join("pid");
        let mut command = tokio::process::Command::new("/bin/sh");
        command
            .args(["-c", "echo $$ > \"$1\"; exec sleep 30", "test-login"])
            .arg(&pid_path);
        let task = tokio::spawn(run_login(
            command,
            |_| panic!("unexpected prompt"),
            |_| Ok::<_, ()>(()),
        ));
        let pid: i32 = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(value) = std::fs::read_to_string(&pid_path) {
                    if let Ok(pid) = value.trim().parse() {
                        break pid;
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Test login did not start");
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        tokio::time::timeout(Duration::from_secs(5), async {
            // kill(pid, 0) checks existence; it sends no signal.
            while unsafe { libc::kill(pid, 0) } == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Cancelled login child is still running");
    }
}
