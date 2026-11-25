use super::*;

pub(crate) struct OauthLoopback {
    pub(crate) listener: tokio::net::TcpListener,
    pub(crate) redirect_uri: String,
    pub(crate) state: String,
    pub(crate) verifier: String,
    pub(crate) challenge: String,
}

impl OauthLoopback {
    pub(crate) async fn new() -> Result<Self, String> {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|error| format!("Mimir could not start the sign-in callback: {error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| error.to_string())?
            .port();
        let verifier = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Ok(Self {
            listener,
            redirect_uri: format!("http://127.0.0.1:{port}/callback"),
            state: uuid::Uuid::new_v4().simple().to_string(),
            verifier,
            challenge,
        })
    }

    pub(crate) async fn receive_code(&self) -> Result<String, String> {
        self.receive_code_with_timeout(Duration::from_secs(180))
            .await
    }

    async fn receive_code_with_timeout(&self, timeout: Duration) -> Result<String, String> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err("Sign-in timed out. Try Connect again.".to_string());
            }
            let (mut stream, _) = tokio::time::timeout(remaining, self.listener.accept())
                .await
                .map_err(|_| "Sign-in timed out. Try Connect again.".to_string())?
                .map_err(|error| {
                    format!("Mimir could not receive the sign-in callback: {error}")
                })?;
            let read_remaining = deadline
                .saturating_duration_since(tokio::time::Instant::now())
                .min(Duration::from_secs(5));
            let mut request = vec![0u8; 8192];
            let length =
                match tokio::time::timeout(read_remaining, stream.read(&mut request)).await {
                    Ok(Ok(0)) => {
                        // Browser speculative preconnect closed without sending a request.
                        continue;
                    }
                    Ok(Ok(length)) => length,
                    Ok(Err(_)) | Err(_) => {
                        // Ignore stalled or reset auxiliary connections and keep listening.
                        continue;
                    }
                };
            let request = String::from_utf8_lossy(&request[..length]);
            let Some(target) = request
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
            else {
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                continue;
            };
            let Ok(callback) = url::Url::parse(&format!("http://127.0.0.1{target}")) else {
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                continue;
            };
            if callback.path() != "/callback" {
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                continue;
            }
            let values = callback
                .query_pairs()
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect::<std::collections::HashMap<_, _>>();
            let success = values.get("state") == Some(&self.state) && values.contains_key("code");
            let body = if success {
                "<!doctype html><meta charset=\"utf-8\"><title>Mimir connected</title><p>Sign-in response received. Return to Mimir to check completion.</p>"
            } else {
                "<!doctype html><meta charset=\"utf-8\"><title>Mimir sign-in stopped</title><p>Mimir could not complete sign-in. Return to Mimir and try again.</p>"
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes()).await;
            if values.get("state") != Some(&self.state) {
                return Err("Sign-in returned an invalid security state. Try again.".into());
            }
            if let Some(error) = values.get("error") {
                return Err(format!("Sign-in was not completed: {error}"));
            }
            return values
                .get("code")
                .cloned()
                .ok_or_else(|| "Sign-in returned no authorization code.".to_string());
        }
    }
}

#[cfg(any(target_os = "windows", test))]
fn escape_windows_cmd_url(url: &str) -> String {
    let mut escaped = String::with_capacity(url.len());
    for character in url.chars() {
        if matches!(character, '^' | '&' | '|' | '<' | '>') {
            escaped.push('^');
        }
        escaped.push(character);
    }
    escaped
}

pub(crate) fn open_system_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg(url);
        command
    };
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(url);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "start", ""]);
        command.arg(escape_windows_cmd_url(url));
        command
    };
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Mimir could not open the sign-in page: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn callback(query: &str, valid_state: bool) -> (Result<String, String>, String) {
        let oauth = OauthLoopback::new().await.unwrap();
        let address = oauth.listener.local_addr().unwrap();
        let state = if valid_state {
            oauth.state.clone()
        } else {
            "wrong-state".into()
        };
        let request =
            format!("GET /callback?state={state}&{query} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        let client = async {
            let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
            socket.write_all(request.as_bytes()).await.unwrap();
            let mut response = vec![0; 4096];
            let count = socket.read(&mut response).await.unwrap();
            String::from_utf8(response[..count].to_vec()).unwrap()
        };
        tokio::join!(oauth.receive_code(), client)
    }

    #[tokio::test]
    async fn callback_accepts_matching_state_and_does_not_echo_code() {
        let (result, page) = callback("code=test-code", true).await;
        assert_eq!(result.unwrap(), "test-code");
        assert!(!page.contains("test-code"));
        assert!(page.contains("check completion"));
    }

    #[tokio::test]
    async fn callback_rejects_wrong_state_denial_and_missing_code() {
        assert!(callback("code=test-code", false)
            .await
            .0
            .unwrap_err()
            .contains("security state"));
        assert!(callback("error=access_denied", true)
            .await
            .0
            .unwrap_err()
            .contains("access_denied"));
        assert!(callback("other=value", true)
            .await
            .0
            .unwrap_err()
            .contains("no authorization code"));
    }

    #[tokio::test]
    async fn callback_times_out_without_browser_input() {
        let oauth = OauthLoopback::new().await.unwrap();
        assert!(oauth
            .receive_code_with_timeout(Duration::from_millis(20))
            .await
            .unwrap_err()
            .contains("timed out"));
    }

    #[tokio::test]
    async fn cancellation_closes_callback_listener() {
        let oauth = OauthLoopback::new().await.unwrap();
        let address = oauth.listener.local_addr().unwrap();
        let (started, ready) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            started.send(()).unwrap();
            oauth.receive_code().await
        });
        ready.await.unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(tokio::net::TcpStream::connect(address).await.is_err());
    }

    #[tokio::test]
    async fn callback_ignores_preconnect_and_favicon_before_real_callback() {
        let oauth = OauthLoopback::new().await.unwrap();
        let address = oauth.listener.local_addr().unwrap();
        let state = oauth.state.clone();

        let client = async {
            // 1. Empty preconnect closed immediately (EOF).
            let preconnect = tokio::net::TcpStream::connect(address).await.unwrap();
            drop(preconnect);

            // 2. Browser requests /favicon.ico first.
            let mut fav = tokio::net::TcpStream::connect(address).await.unwrap();
            fav.write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                .await
                .unwrap();
            let mut fav_resp = vec![0; 1024];
            let count = fav.read(&mut fav_resp).await.unwrap();
            let fav_text = String::from_utf8(fav_resp[..count].to_vec()).unwrap();
            assert!(fav_text.starts_with("HTTP/1.1 404"));

            // 3. Real OAuth callback arrives.
            let mut cb = tokio::net::TcpStream::connect(address).await.unwrap();
            let req = format!(
                "GET /callback?state={state}&code=real-code HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
            );
            cb.write_all(req.as_bytes()).await.unwrap();
            let mut cb_resp = vec![0; 4096];
            let count = cb.read(&mut cb_resp).await.unwrap();
            String::from_utf8(cb_resp[..count].to_vec()).unwrap()
        };

        let (result, page) = tokio::join!(oauth.receive_code_with_timeout(Duration::from_secs(5)), client);
        assert_eq!(result.unwrap(), "real-code");
        assert!(page.contains("200 OK"));
    }

    #[test]
    fn windows_cmd_url_escaping_escapes_shell_metacharacters() {
        assert_eq!(
            escape_windows_cmd_url("https://example.com/auth?a=1&b=2&c=x|y^z"),
            "https://example.com/auth?a=1^&b=2^&c=x^|y^^z"
        );
    }
}
