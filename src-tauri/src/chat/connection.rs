use super::*;

fn next_reconnect_delay_secs(attempt: u32) -> u64 {
    match attempt {
        1 => 1,
        2 => 2,
        3 => 5,
        4 => 10,
        _ => 30,
    }
}

pub(super) async fn supervise_connection(
    inner: Arc<ChatInner>,
    generation: u64,
    config: ChatConfig,
    password: String,
    mut receiver: mpsc::UnboundedReceiver<ChatOutbound>,
) {
    let runtime = ChatRuntime {
        inner: inner.clone(),
    };
    let mut attempt = 0_u32;
    loop {
        if inner.generation.load(Ordering::Acquire) != generation {
            return;
        }
        let state = if attempt == 0 {
            ChatConnectionState::Connecting
        } else {
            ChatConnectionState::Reconnecting
        };
        runtime.update_status(ChatStatus::new(&config, state));
        match run_session(&runtime, generation, &config, &password, &mut receiver).await {
            SessionOutcome::Shutdown => return,
            SessionOutcome::FatalError(error) => {
                let mut status = ChatStatus::new(&config, ChatConnectionState::Error);
                status.diagnostic = Some(error);
                runtime.update_status(status);
                return;
            }
            SessionOutcome::Disconnected { was_connected } => {
                if was_connected {
                    attempt = 0;
                }
            }
            SessionOutcome::TransientError {
                message,
                was_connected,
            } => {
                if was_connected {
                    attempt = 0;
                }
                let mut status = ChatStatus::new(&config, ChatConnectionState::Reconnecting);
                status.diagnostic = Some(message);
                runtime.update_status(status);
            }
        }
        if inner.generation.load(Ordering::Acquire) != generation {
            return;
        }
        attempt = attempt.saturating_add(1);
        let delay = next_reconnect_delay_secs(attempt);
        tokio::time::sleep(Duration::from_secs(delay)).await;
    }
}

enum SessionOutcome {
    Shutdown,
    Disconnected {
        was_connected: bool,
    },
    TransientError {
        message: String,
        was_connected: bool,
    },
    FatalError(String),
}

async fn run_session(
    runtime: &ChatRuntime,
    generation: u64,
    config: &ChatConfig,
    password: &str,
    receiver: &mut mpsc::UnboundedReceiver<ChatOutbound>,
) -> SessionOutcome {
    let mut request = match config.endpoint.as_str().into_client_request() {
        Ok(request) => request,
        Err(error) => {
            return SessionOutcome::TransientError {
                message: format!("Invalid chat endpoint: {error}"),
                was_connected: false,
            };
        }
    };
    let origin = match websocket_origin(&config.endpoint) {
        Ok(origin) => origin,
        Err(message) => {
            return SessionOutcome::TransientError {
                message,
                was_connected: false,
            };
        }
    };
    let origin_header = match HeaderValue::from_str(&origin) {
        Ok(header) => header,
        Err(error) => {
            return SessionOutcome::TransientError {
                message: error.to_string(),
                was_connected: false,
            };
        }
    };
    request.headers_mut().insert("Origin", origin_header);
    let (mut socket, _) = match connect_async(request).await {
        Ok(connected) => connected,
        Err(error) => {
            return SessionOutcome::TransientError {
                message: format!("Could not connect to chat: {error}"),
                was_connected: false,
            };
        }
    };
    for initial_line in [
        "CAP LS 302".to_string(),
        format!("NICK {}", config.account),
        format!("USER {} 0 * :{}", config.account, config.display_name),
    ] {
        if let Err(message) = send_line(&mut socket, &initial_line).await {
            return SessionOutcome::TransientError {
                message,
                was_connected: false,
            };
        }
    }
    let mut session = SessionState::default();
    let mut was_connected = false;

    loop {
        if runtime.inner.generation.load(Ordering::Acquire) != generation {
            let _ = socket.close(None).await;
            return SessionOutcome::Shutdown;
        }
        tokio::select! {
            outbound = receiver.recv() => {
                match outbound {
                    Some(ChatOutbound::Lines(lines)) => {
                        for line in lines {
                            if let Err(message) = send_line(&mut socket, &line).await {
                                return SessionOutcome::TransientError { message, was_connected };
                            }
                        }
                    }
                    Some(ChatOutbound::Shutdown) | None => {
                        let _ = send_line(&mut socket, "QUIT :Mimir disconnected").await;
                        let _ = socket.close(None).await;
                        return SessionOutcome::Shutdown;
                    }
                }
            }
            incoming = socket.next() => {
                match incoming {
                    Some(Ok(WebSocketMessage::Text(text))) => {
                        for line in text.lines() {
                            let outgoing = match handle_irc_line(
                                runtime,
                                config,
                                password,
                                &mut session,
                                line.trim_end_matches('\r'),
                            ) {
                                Ok(outgoing) => outgoing,
                                Err(HandleLineError::FatalAuth(message)) => {
                                    let _ = socket.close(None).await;
                                    return SessionOutcome::FatalError(message);
                                }
                                Err(HandleLineError::Transient(message)) => {
                                    return SessionOutcome::TransientError {
                                        message,
                                        was_connected,
                                    };
                                }
                            };
                            if runtime.status().state == ChatConnectionState::Connected {
                                was_connected = true;
                            }
                            for line in outgoing {
                                if let Err(message) = send_line(&mut socket, &line).await {
                                    return SessionOutcome::TransientError {
                                        message,
                                        was_connected,
                                    };
                                }
                            }
                        }
                    }
                    Some(Ok(WebSocketMessage::Ping(payload))) => {
                        if let Err(error) = socket.send(WebSocketMessage::Pong(payload)).await {
                            return SessionOutcome::TransientError {
                                message: error.to_string(),
                                was_connected,
                            };
                        }
                    }
                    Some(Ok(WebSocketMessage::Close(_))) | None => {
                        return SessionOutcome::Disconnected { was_connected };
                    }
                    Some(Ok(_)) => {}
                    Some(Err(error)) => {
                        return SessionOutcome::TransientError {
                            message: format!("Chat connection closed: {error}"),
                            was_connected,
                        };
                    }
                }
            }
        }
    }
}

pub(super) async fn send_line<S>(socket: &mut S, line: &str) -> Result<(), String>
where
    S: futures_util::Sink<WebSocketMessage> + Unpin,
    S::Error: std::fmt::Display,
{
    socket
        .send(WebSocketMessage::Text(format!("{line}\r\n").into()))
        .await
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod connection_tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tokio::net::{TcpListener, TcpStream};
    use tokio_tungstenite::{accept_async, WebSocketStream};

    async fn accept_registration(stream: TcpStream) -> WebSocketStream<TcpStream> {
        let mut ws = accept_async(stream).await.unwrap();
        // Closing the peer with unread registration frames can reset the TCP
        // connection before the client receives the IRC response.
        for command in ["CAP LS 302", "NICK ", "USER "] {
            let frame = ws.next().await.unwrap().unwrap();
            assert!(frame.into_text().unwrap().starts_with(command));
        }
        ws
    }

    fn test_inner(endpoint: String) -> (tempfile::TempDir, Arc<ChatInner>, ChatConfig) {
        let dir = tempfile::tempdir().unwrap();
        let config = ChatConfig {
            endpoint,
            ..ChatConfig::default()
        };
        let inner = Arc::new(ChatInner {
            config_path: dir.path().join("chat.json"),
            credential_path: dir.path().join("chat.credential"),
            database: ChatDatabase::open(dir.path().join("chat.sqlite3")).unwrap(),
            status: RwLock::new(ChatStatus::new(&config, ChatConnectionState::Disconnected)),
            app: Mutex::new(None),
            outbound: Mutex::new(None),
            generation: AtomicU64::new(1),
            active_target: RwLock::new(None),
        });
        (dir, inner, config)
    }

    #[tokio::test]
    async fn sasl_failure_stops_supervisor_in_error_state_without_reconnecting() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let connections = Arc::new(AtomicUsize::new(0));
        let server_connections = Arc::clone(&connections);
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                server_connections.fetch_add(1, Ordering::SeqCst);
                let mut ws = accept_registration(stream).await;
                let _ = ws
                    .send(WebSocketMessage::Text(
                        ":server 904 waqr :SASL authentication failed\r\n".into(),
                    ))
                    .await;
                let _ = ws.close(None).await;
            }
        });

        let (_dir, inner, config) = test_inner(format!("ws://127.0.0.1:{}/webirc", addr.port()));
        let (_tx, rx) = mpsc::unbounded_channel();
        tokio::time::timeout(
            Duration::from_secs(3),
            supervise_connection(Arc::clone(&inner), 1, config, "wrong".into(), rx),
        )
        .await
        .expect("supervisor should terminate on fatal SASL auth error");

        server.abort();
        assert_eq!(connections.load(Ordering::SeqCst), 1);
        let status = read_lock(&inner.status).clone();
        assert_eq!(status.state, ChatConnectionState::Error);
        assert_eq!(
            status.diagnostic.as_deref(),
            Some("Chat authentication failed.")
        );
    }

    #[tokio::test]
    async fn healthy_connected_session_resets_reconnect_backoff() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let connections = Arc::new(AtomicUsize::new(0));
        let server_connections = Arc::clone(&connections);
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let count = server_connections.fetch_add(1, Ordering::SeqCst) + 1;
                let mut ws = accept_registration(stream).await;
                if count == 1 {
                    // Fail immediately before welcome (attempt 1 -> 1s backoff).
                    let _ = ws.close(None).await;
                } else if count == 2 {
                    // Become healthy via RPL_WELCOME, then drop: attempt must reset to 0 -> 1s backoff.
                    let _ = ws
                        .send(WebSocketMessage::Text(
                            ":server 001 waqr :Welcome\r\n".into(),
                        ))
                        .await;
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    let _ = ws.close(None).await;
                } else {
                    // Third connection arrives promptly after reset 1s backoff; stop supervisor.
                    let _ = ws
                        .send(WebSocketMessage::Text(
                            ":server 904 waqr :SASL authentication failed\r\n".into(),
                        ))
                        .await;
                    break;
                }
            }
        });

        let (_dir, inner, config) = test_inner(format!("ws://127.0.0.1:{}/webirc", addr.port()));
        let (_tx, rx) = mpsc::unbounded_channel();
        let started = tokio::time::Instant::now();
        tokio::time::timeout(
            Duration::from_secs(5),
            supervise_connection(Arc::clone(&inner), 1, config, "pass".into(), rx),
        )
        .await
        .expect("supervisor should finish after 3rd connection");
        let elapsed = started.elapsed();

        server.abort();
        assert_eq!(connections.load(Ordering::SeqCst), 3);
        // Attempt 1 (1s) + reset attempt 1 (1s) ≈ 2s (without reset it would be 1s + 2s = 3s).
        assert!(
            elapsed < Duration::from_millis(2_800),
            "expected backoff reset (~2s), took {elapsed:?}"
        );
    }
}
