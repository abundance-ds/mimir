use std::{
    collections::BTreeMap,
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

const DEFAULT_MIMIR_MCP_URL: &str = "http://127.0.0.1:17532/mcp";
const MIMIR_SERVER_ID: &str = "mimir_workbench";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CliPathStatus {
    /// "installed_symlink" | "installed_path" | "not_installed" | "conflict"
    pub status: String,
    pub target_path: String,
    pub active_path: Option<String>,
    pub install_path: Option<String>,
    pub detail: Option<String>,
    pub manual_export: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExternalClientStatus {
    pub id: String,
    pub title: String,
    pub installed: bool,
    /// "connected" | "not_connected" | "conflict"
    pub status: String,
    pub config_path: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExternalIntegrationsStatus {
    pub cli: CliPathStatus,
    pub clients: Vec<ExternalClientStatus>,
    pub mcp_url: String,
    pub proxy_command: String,
    pub proxy_args: Vec<String>,
    pub generic_config_json: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CodexMimirTransport {
    None,
    Stdio,
    Http,
}

fn home_dir() -> Result<PathBuf, String> {
    dirs::home_dir().ok_or_else(|| "Could not resolve the home directory.".to_string())
}

pub(crate) fn mimir_executable_path(home: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        home.join(".mimir").join("bin").join("mimir.cmd")
    }
    #[cfg(not(windows))]
    {
        home.join(".mimir").join("bin").join("mimir")
    }
}

fn mimir_binary_name() -> &'static str {
    #[cfg(windows)]
    {
        "mimir.cmd"
    }
    #[cfg(not(windows))]
    {
        "mimir"
    }
}

fn paths_match(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn command_matches_mimir(command: Option<&str>, expected: &Path) -> bool {
    let Some(command) = command.map(str::trim).filter(|value| !value.is_empty()) else {
        return false;
    };
    paths_match(Path::new(command), expected)
}

fn is_mcp_proxy_args_json(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_array)
        .is_some_and(|args| args.len() == 1 && args[0].as_str() == Some("mcp-proxy"))
}

fn is_mcp_proxy_args_toml(value: Option<&toml::Value>) -> bool {
    value
        .and_then(toml::Value::as_array)
        .is_some_and(|args| args.len() == 1 && args[0].as_str() == Some("mcp-proxy"))
}

fn resolved_symlink_target(link: &Path) -> Option<PathBuf> {
    let target = fs::read_link(link).ok()?;
    let joined = if target.is_absolute() {
        target
    } else {
        link.parent()?.join(target)
    };
    Some(fs::canonicalize(&joined).unwrap_or(joined))
}

#[cfg(unix)]
fn is_executable_entry(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|metadata| metadata.is_file() && (metadata.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable_entry(path: &Path) -> bool {
    path.is_file()
}

fn is_directory_writable(directory: &Path) -> bool {
    if !directory.is_dir() {
        return false;
    }
    let probe = directory.join(format!(
        ".mimir-write-check-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn can_install_in_directory(directory: &Path, home: &Path) -> bool {
    if directory.is_dir() {
        return is_directory_writable(directory);
    }
    // Allow creating ~/.local/bin if it is already listed on the user's PATH.
    if directory == home.join(".local").join("bin") {
        if let Some(parent) = directory.parent() {
            if parent.is_dir() {
                return is_directory_writable(parent);
            }
            if let Some(grandparent) = parent.parent() {
                return grandparent == home && is_directory_writable(grandparent);
            }
        }
    }
    false
}

fn choose_writable_path_dir(home: &Path, login_path: Option<&OsStr>) -> Option<PathBuf> {
    let entries: Vec<PathBuf> = login_path
        .map(|value| {
            env::split_paths(value)
                .filter(|dir| !dir.as_os_str().is_empty())
                .collect()
        })
        .unwrap_or_default();
    let mimir_bin = home.join(".mimir").join("bin");
    let preferred = [
        home.join(".local").join("bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    for candidate in preferred {
        if entries.iter().any(|entry| entry == &candidate)
            && !paths_match(&candidate, &mimir_bin)
            && can_install_in_directory(&candidate, home)
        {
            return Some(candidate);
        }
    }
    entries.into_iter().find(|entry| {
        entry.starts_with(home)
            && !paths_match(entry, &mimir_bin)
            && can_install_in_directory(entry, home)
    })
}

pub(crate) fn inspect_cli_path(home: &Path, login_path: Option<&OsStr>) -> CliPathStatus {
    let target = mimir_executable_path(home);
    let target_dir = target.parent().unwrap_or(home);
    let bin_name = mimir_binary_name();
    let manual_export = r#"export PATH="$HOME/.mimir/bin:$PATH""#.to_string();

    if let Some(path_value) = login_path {
        for directory in env::split_paths(path_value) {
            if directory.as_os_str().is_empty() {
                continue;
            }
            if paths_match(&directory, target_dir) {
                return CliPathStatus {
                    status: "installed_path".into(),
                    target_path: target.to_string_lossy().into_owned(),
                    active_path: Some(target.to_string_lossy().into_owned()),
                    install_path: None,
                    detail: None,
                    manual_export,
                };
            }
            let candidate = directory.join(bin_name);
            let Ok(meta) = fs::symlink_metadata(&candidate) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                if let Some(resolved) = resolved_symlink_target(&candidate) {
                    if paths_match(&resolved, &target) {
                        return CliPathStatus {
                            status: "installed_symlink".into(),
                            target_path: target.to_string_lossy().into_owned(),
                            active_path: Some(candidate.to_string_lossy().into_owned()),
                            install_path: None,
                            detail: None,
                            manual_export,
                        };
                    }
                }
                if is_executable_entry(&candidate) {
                    return CliPathStatus {
                        status: "conflict".into(),
                        target_path: target.to_string_lossy().into_owned(),
                        active_path: Some(candidate.to_string_lossy().into_owned()),
                        install_path: None,
                        detail: Some(format!(
                            "Another 'mimir' executable comes first on PATH at {}.",
                            candidate.display()
                        )),
                        manual_export,
                    };
                }
                continue;
            }
            if is_executable_entry(&candidate) {
                return CliPathStatus {
                    status: "conflict".into(),
                    target_path: target.to_string_lossy().into_owned(),
                    active_path: Some(candidate.to_string_lossy().into_owned()),
                    install_path: None,
                    detail: Some(format!(
                        "Another 'mimir' executable comes first on PATH at {}.",
                        candidate.display()
                    )),
                    manual_export,
                };
            }
        }
    }

    let install_path = choose_writable_path_dir(home, login_path).map(|dir| dir.join(bin_name));
    let detail = if install_path.is_none() {
        Some("No writable directory was found on your shell PATH. Add ~/.mimir/bin to PATH manually.".into())
    } else {
        None
    };

    CliPathStatus {
        status: "not_installed".into(),
        target_path: target.to_string_lossy().into_owned(),
        active_path: None,
        install_path: install_path.map(|path| path.to_string_lossy().into_owned()),
        detail,
        manual_export,
    }
}

#[cfg(unix)]
pub(crate) fn install_cli_symlink_at(
    home: &Path,
    login_path: Option<&OsStr>,
) -> Result<CliPathStatus, String> {
    use std::os::unix::fs::symlink;

    let current = inspect_cli_path(home, login_path);
    match current.status.as_str() {
        "installed_symlink" | "installed_path" => return Ok(current),
        "conflict" => {
            return Err(current.detail.unwrap_or_else(|| {
                "Another 'mimir' executable already exists on PATH.".to_string()
            }))
        }
        _ => {}
    }

    let target = mimir_executable_path(home);
    if !target.is_file() {
        return Err(format!(
            "Mimir CLI executable is missing at {}.",
            target.display()
        ));
    }

    let Some(install_path) = current.install_path.as_deref().map(PathBuf::from) else {
        return Err(current
            .detail
            .unwrap_or_else(|| "No writable directory was found on your shell PATH.".to_string()));
    };

    if let Some(parent) = install_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    if fs::symlink_metadata(&install_path).is_ok() {
        return Err(format!(
            "Refusing to overwrite existing file at {}.",
            install_path.display()
        ));
    }
    symlink(&target, &install_path).map_err(|error| {
        format!(
            "Could not create symlink at {}: {error}",
            install_path.display()
        )
    })?;
    Ok(inspect_cli_path(home, login_path))
}

#[cfg(not(unix))]
pub(crate) fn install_cli_symlink_at(
    _home: &Path,
    _login_path: Option<&OsStr>,
) -> Result<CliPathStatus, String> {
    Err("Automatic PATH symlink installation is only supported on macOS and Linux.".into())
}

pub(crate) fn uninstall_cli_symlink_at(
    home: &Path,
    login_path: Option<&OsStr>,
) -> Result<CliPathStatus, String> {
    let current = inspect_cli_path(home, login_path);
    if current.status == "not_installed" {
        return Ok(current);
    }
    if current.status != "installed_symlink" {
        return Err(
            "Mimir can only uninstall a symlink that it owns. Remove manual PATH entries from your shell profile."
                .into(),
        );
    }
    let Some(active) = current.active_path.as_deref().map(PathBuf::from) else {
        return Err("Could not determine the Mimir CLI symlink path.".into());
    };
    let meta = fs::symlink_metadata(&active)
        .map_err(|error| format!("Could not inspect {}: {error}", active.display()))?;
    if !meta.file_type().is_symlink() {
        return Err(format!(
            "Refusing to remove non-symlink at {}.",
            active.display()
        ));
    }
    let target = mimir_executable_path(home);
    let resolved = resolved_symlink_target(&active)
        .ok_or_else(|| format!("Could not resolve symlink target at {}.", active.display()))?;
    if !paths_match(&resolved, &target) {
        return Err(format!(
            "Refusing to remove unrelated symlink at {}.",
            active.display()
        ));
    }
    fs::remove_file(&active)
        .map_err(|error| format!("Could not remove {}: {error}", active.display()))?;
    Ok(inspect_cli_path(home, login_path))
}

// ── Per-client inspection & management ───────────────────────────

fn codex_config_path(home: &Path, env_map: &BTreeMap<String, String>) -> PathBuf {
    let codex_home = env_map
        .get("CODEX_HOME")
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    codex_home.join("config.toml")
}

fn claude_config_path(home: &Path, env_map: &BTreeMap<String, String>) -> PathBuf {
    let config_dir = env_map
        .get("CLAUDE_CONFIG_DIR")
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from);
    match config_dir {
        Some(dir) => dir.join(".claude.json"),
        None => home.join(".claude.json"),
    }
}

fn gemini_config_path(home: &Path, env_map: &BTreeMap<String, String>) -> PathBuf {
    let config_home = env_map
        .get("GEMINI_CLI_HOME")
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .map(|value| value.join(".gemini"))
        .unwrap_or_else(|| home.join(".gemini"));
    config_home.join("settings.json")
}

fn antigravity_config_path(home: &Path) -> PathBuf {
    home.join(".gemini").join("config").join("mcp_config.json")
}

pub(crate) fn codex_global_mimir_transport(
    home: &Path,
    env_map: &BTreeMap<String, String>,
) -> Result<CodexMimirTransport, String> {
    let path = codex_config_path(home, env_map);
    let raw = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(CodexMimirTransport::None);
        }
        Err(_) => return Ok(CodexMimirTransport::None),
    };
    let parsed: toml::Value = match toml::from_str(&raw) {
        Ok(value) => value,
        Err(_) => return Ok(CodexMimirTransport::None),
    };
    let Some(entry) = parsed
        .get("mcp_servers")
        .and_then(toml::Value::as_table)
        .and_then(|servers| servers.get(MIMIR_SERVER_ID))
        .and_then(toml::Value::as_table)
    else {
        return Ok(CodexMimirTransport::None);
    };
    if entry.get("enabled").and_then(toml::Value::as_bool) == Some(false) {
        return Err(format!(
            "Codex disables '{MIMIR_SERVER_ID}' in {}.",
            path.display()
        ));
    }
    let expected = mimir_executable_path(home);
    if command_matches_mimir(
        entry.get("command").and_then(toml::Value::as_str),
        &expected,
    ) && is_mcp_proxy_args_toml(entry.get("args"))
        && entry.get("url").is_none()
    {
        return Ok(CodexMimirTransport::Stdio);
    }
    if let Some(url) = entry.get("url").and_then(toml::Value::as_str) {
        if entry.get("command").is_none()
            && (url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:"))
            && url.contains("/mcp")
        {
            return Ok(CodexMimirTransport::Http);
        }
    }
    Err(format!(
        "Codex already has an unrelated '{MIMIR_SERVER_ID}' MCP server in {}.",
        path.display()
    ))
}

pub(crate) fn claude_has_global_mimir_stdio(
    home: &Path,
    env_map: &BTreeMap<String, String>,
) -> Result<bool, String> {
    let status = inspect_claude_status(home, env_map, true);
    match status.status.as_str() {
        "connected" => Ok(true),
        "not_connected" => Ok(false),
        _ => Err(status.detail.unwrap_or_else(|| {
            format!(
                "Claude already has an unrelated '{MIMIR_SERVER_ID}' MCP server in {}.",
                status.config_path
            )
        })),
    }
}

fn inspect_codex_status(
    home: &Path,
    env_map: &BTreeMap<String, String>,
    installed: bool,
) -> ExternalClientStatus {
    let path = codex_config_path(home, env_map);
    let config_path = path.to_string_lossy().into_owned();
    let expected = mimir_executable_path(home);

    let (status, detail) = match fs::read_to_string(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ("not_connected", None),
        Err(error) => (
            "conflict",
            Some(format!("Could not read {}: {error}", path.display())),
        ),
        Ok(raw) if raw.trim().is_empty() => ("not_connected", None),
        Ok(raw) => match toml::from_str::<toml::Value>(&raw) {
            Err(error) => (
                "conflict",
                Some(format!(
                    "Codex configuration is invalid at {}: {error}",
                    path.display()
                )),
            ),
            Ok(parsed) => {
                let entry = parsed
                    .get("mcp_servers")
                    .and_then(toml::Value::as_table)
                    .and_then(|servers| servers.get(MIMIR_SERVER_ID));
                match entry {
                    None => ("not_connected", None),
                    Some(value) => match value.as_table() {
                        None => (
                            "conflict",
                            Some(format!(
                                "Codex already has an unrelated '{MIMIR_SERVER_ID}' entry in {}.",
                                path.display()
                            )),
                        ),
                        Some(table) => {
                            let matches = command_matches_mimir(
                                table.get("command").and_then(toml::Value::as_str),
                                &expected,
                            ) && is_mcp_proxy_args_toml(table.get("args"))
                                && table.get("url").is_none();
                            if !matches {
                                (
                                    "conflict",
                                    Some(format!(
                                        "Codex already has an unrelated '{MIMIR_SERVER_ID}' MCP server in {}.",
                                        path.display()
                                    )),
                                )
                            } else if table.get("enabled").and_then(toml::Value::as_bool)
                                == Some(false)
                            {
                                (
                                    "conflict",
                                    Some(format!(
                                        "Codex disables '{MIMIR_SERVER_ID}' in {}.",
                                        path.display()
                                    )),
                                )
                            } else {
                                ("connected", None)
                            }
                        }
                    },
                }
            }
        },
    };

    ExternalClientStatus {
        id: "codex".into(),
        title: "Codex".into(),
        installed,
        status: status.into(),
        config_path,
        detail,
    }
}

fn inspect_claude_status(
    home: &Path,
    env_map: &BTreeMap<String, String>,
    installed: bool,
) -> ExternalClientStatus {
    let path = claude_config_path(home, env_map);
    let config_path = path.to_string_lossy().into_owned();
    let expected = mimir_executable_path(home);

    let (status, detail) = match fs::read(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ("not_connected", None),
        Err(error) => (
            "conflict",
            Some(format!("Could not read {}: {error}", path.display())),
        ),
        Ok(bytes)
            if bytes
                .iter()
                .all(|&byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n')) =>
        {
            ("not_connected", None)
        }
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Err(error) => (
                "conflict",
                Some(format!(
                    "Claude configuration is invalid at {}: {error}",
                    path.display()
                )),
            ),
            Ok(parsed) => {
                let entry = parsed
                    .get("mcpServers")
                    .and_then(Value::as_object)
                    .and_then(|servers| servers.get(MIMIR_SERVER_ID));
                match entry {
                    None => ("not_connected", None),
                    Some(existing) => {
                        let server_type = existing.get("type").and_then(Value::as_str);
                        let is_stdio = matches!(server_type, None | Some("stdio"));
                        let matches = is_stdio
                            && command_matches_mimir(
                                existing.get("command").and_then(Value::as_str),
                                &expected,
                            )
                            && is_mcp_proxy_args_json(existing.get("args"))
                            && existing.get("url").is_none();
                        if matches {
                            ("connected", None)
                        } else {
                            (
                                "conflict",
                                Some(format!(
                                    "Claude already has an unrelated '{MIMIR_SERVER_ID}' MCP server in {}.",
                                    path.display()
                                )),
                            )
                        }
                    }
                }
            }
        },
    };

    ExternalClientStatus {
        id: "claude".into(),
        title: "Claude".into(),
        installed,
        status: status.into(),
        config_path,
        detail,
    }
}

fn inspect_gemini_status(
    home: &Path,
    env_map: &BTreeMap<String, String>,
    installed: bool,
) -> ExternalClientStatus {
    let path = gemini_config_path(home, env_map);
    let config_path = path.to_string_lossy().into_owned();
    let expected = mimir_executable_path(home);

    let (status, detail) = match fs::read(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ("not_connected", None),
        Err(error) => (
            "conflict",
            Some(format!("Could not read {}: {error}", path.display())),
        ),
        Ok(bytes)
            if bytes
                .iter()
                .all(|&byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n')) =>
        {
            ("not_connected", None)
        }
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Err(error) => (
                "conflict",
                Some(format!(
                    "Gemini settings are invalid at {}: {error}",
                    path.display()
                )),
            ),
            Ok(parsed) => {
                let excluded = parsed
                    .get("mcp")
                    .and_then(Value::as_object)
                    .and_then(|mcp| mcp.get("excluded"))
                    .and_then(Value::as_array)
                    .is_some_and(|items| {
                        items
                            .iter()
                            .any(|item| item.as_str() == Some(MIMIR_SERVER_ID))
                    });
                let entry = parsed
                    .get("mcpServers")
                    .and_then(Value::as_object)
                    .and_then(|servers| servers.get(MIMIR_SERVER_ID));
                if excluded {
                    (
                        "conflict",
                        Some(format!(
                            "Gemini excludes '{MIMIR_SERVER_ID}' in {}.",
                            path.display()
                        )),
                    )
                } else {
                    match entry {
                        None => ("not_connected", None),
                        Some(existing) => {
                            let matches = command_matches_mimir(
                                existing.get("command").and_then(Value::as_str),
                                &expected,
                            ) && is_mcp_proxy_args_json(existing.get("args"));
                            if matches {
                                ("connected", None)
                            } else {
                                (
                                    "conflict",
                                    Some(format!(
                                        "Gemini already has an unrelated '{MIMIR_SERVER_ID}' MCP server in {}.",
                                        path.display()
                                    )),
                                )
                            }
                        }
                    }
                }
            }
        },
    };

    ExternalClientStatus {
        id: "gemini".into(),
        title: "Gemini".into(),
        installed,
        status: status.into(),
        config_path,
        detail,
    }
}

fn inspect_antigravity_status(home: &Path, installed: bool) -> ExternalClientStatus {
    let path = antigravity_config_path(home);
    let config_path = path.to_string_lossy().into_owned();
    let expected = mimir_executable_path(home);

    let (status, detail) = match fs::read(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ("not_connected", None),
        Err(error) => (
            "conflict",
            Some(format!("Could not read {}: {error}", path.display())),
        ),
        Ok(bytes)
            if bytes
                .iter()
                .all(|&byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n')) =>
        {
            ("not_connected", None)
        }
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Err(error) => (
                "conflict",
                Some(format!(
                    "Antigravity configuration is invalid at {}: {error}",
                    path.display()
                )),
            ),
            Ok(parsed) => {
                let entry = parsed
                    .get("mcpServers")
                    .and_then(Value::as_object)
                    .and_then(|servers| servers.get(MIMIR_SERVER_ID));
                match entry {
                    None => ("not_connected", None),
                    Some(existing) => {
                        let matches = command_matches_mimir(
                            existing.get("command").and_then(Value::as_str),
                            &expected,
                        ) && is_mcp_proxy_args_json(existing.get("args"));
                        if !matches {
                            (
                                "conflict",
                                Some(format!(
                                    "Antigravity already has an unrelated '{MIMIR_SERVER_ID}' MCP server in {}.",
                                    path.display()
                                )),
                            )
                        } else if existing.get("disabled").and_then(Value::as_bool) == Some(true) {
                            (
                                "conflict",
                                Some(format!(
                                    "Antigravity disables '{MIMIR_SERVER_ID}' in {}.",
                                    path.display()
                                )),
                            )
                        } else {
                            ("connected", None)
                        }
                    }
                }
            }
        },
    };

    ExternalClientStatus {
        id: "antigravity".into(),
        title: "Antigravity".into(),
        installed,
        status: status.into(),
        config_path,
        detail,
    }
}

fn generic_mcp_config_json(proxy_command: &str) -> String {
    serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {
            (MIMIR_SERVER_ID): {
                "command": proxy_command,
                "args": ["mcp-proxy"]
            }
        }
    }))
    .unwrap_or_default()
}

pub(crate) fn collect_status_at(
    home: &Path,
    login_path: Option<&OsStr>,
    env_map: &BTreeMap<String, String>,
    installed_map: &BTreeMap<String, bool>,
) -> ExternalIntegrationsStatus {
    let proxy_command = mimir_executable_path(home).to_string_lossy().into_owned();
    let cli = inspect_cli_path(home, login_path);
    let clients = vec![
        inspect_codex_status(home, env_map, *installed_map.get("codex").unwrap_or(&false)),
        inspect_claude_status(
            home,
            env_map,
            *installed_map.get("claude").unwrap_or(&false),
        ),
        inspect_gemini_status(
            home,
            env_map,
            *installed_map.get("gemini").unwrap_or(&false),
        ),
        inspect_antigravity_status(home, *installed_map.get("antigravity").unwrap_or(&false)),
    ];
    let generic_config_json = generic_mcp_config_json(&proxy_command);
    ExternalIntegrationsStatus {
        cli,
        clients,
        mcp_url: DEFAULT_MIMIR_MCP_URL.into(),
        proxy_command,
        proxy_args: vec!["mcp-proxy".into()],
        generic_config_json,
    }
}

fn run_cli_command(
    binary: &str,
    args: &[&str],
    home: &Path,
    login_path: Option<&OsStr>,
    env_map: &BTreeMap<String, String>,
) -> Result<(), String> {
    let mut command = Command::new(binary);
    command.args(args);
    command.env("HOME", home);
    if let Some(path) = login_path {
        command.env("PATH", path);
    }
    for (key, value) in env_map {
        command.env(key, value);
    }
    let output = command
        .output()
        .map_err(|error| format!("Could not run {binary}: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("exited with status {}", output.status)
        };
        return Err(format!("{binary} {} failed: {detail}", args.join(" ")));
    }
    Ok(())
}

pub(crate) fn connect_client_at(
    client_id: &str,
    home: &Path,
    login_path: Option<&OsStr>,
    env_map: &BTreeMap<String, String>,
    binary_paths: &BTreeMap<String, String>,
) -> Result<(), String> {
    let mimir_cmd = mimir_executable_path(home).to_string_lossy().into_owned();
    match client_id {
        "codex" => {
            let current = inspect_codex_status(home, env_map, binary_paths.contains_key("codex"));
            if current.status == "connected" {
                return Ok(());
            }
            if current.status == "conflict" {
                return Err(current.detail.unwrap_or_else(|| {
                    "Codex already has a conflicting mimir_workbench entry.".into()
                }));
            }
            let binary = binary_paths
                .get("codex")
                .ok_or_else(|| "Codex CLI is not installed.".to_string())?;
            run_cli_command(
                binary,
                &["mcp", "add", MIMIR_SERVER_ID, "--", &mimir_cmd, "mcp-proxy"],
                home,
                login_path,
                env_map,
            )?;
            let updated = inspect_codex_status(home, env_map, true);
            if updated.status != "connected" {
                return Err(updated.detail.unwrap_or_else(|| {
                    format!(
                        "Codex did not record '{MIMIR_SERVER_ID}' in {}.",
                        updated.config_path
                    )
                }));
            }
            Ok(())
        }
        "claude" => {
            let current = inspect_claude_status(home, env_map, binary_paths.contains_key("claude"));
            if current.status == "connected" {
                return Ok(());
            }
            if current.status == "conflict" {
                return Err(current.detail.unwrap_or_else(|| {
                    "Claude already has a conflicting mimir_workbench entry.".into()
                }));
            }
            let binary = binary_paths
                .get("claude")
                .ok_or_else(|| "Claude CLI is not installed.".to_string())?;
            run_cli_command(
                binary,
                &[
                    "mcp",
                    "add",
                    "--scope",
                    "user",
                    MIMIR_SERVER_ID,
                    "--",
                    &mimir_cmd,
                    "mcp-proxy",
                ],
                home,
                login_path,
                env_map,
            )?;
            let updated = inspect_claude_status(home, env_map, true);
            if updated.status != "connected" {
                return Err(updated.detail.unwrap_or_else(|| {
                    format!(
                        "Claude did not record '{MIMIR_SERVER_ID}' in {}.",
                        updated.config_path
                    )
                }));
            }
            Ok(())
        }
        "gemini" => crate::launchers::ensure_gemini_mcp_config(home, env_map),
        "antigravity" => crate::launchers::ensure_antigravity_mcp_config(home),
        other => Err(format!("Unsupported external client '{other}'.")),
    }
}

pub(crate) fn disconnect_client_at(
    client_id: &str,
    home: &Path,
    login_path: Option<&OsStr>,
    env_map: &BTreeMap<String, String>,
    binary_paths: &BTreeMap<String, String>,
) -> Result<(), String> {
    match client_id {
        "codex" => {
            let current = inspect_codex_status(home, env_map, binary_paths.contains_key("codex"));
            if current.status == "not_connected" {
                return Ok(());
            }
            if current.status == "conflict" {
                return Err(current.detail.unwrap_or_else(|| {
                    "Refusing to remove an unrelated mimir_workbench entry from Codex.".into()
                }));
            }
            let binary = binary_paths
                .get("codex")
                .ok_or_else(|| "Codex CLI is not installed.".to_string())?;
            run_cli_command(
                binary,
                &["mcp", "remove", MIMIR_SERVER_ID],
                home,
                login_path,
                env_map,
            )?;
            let updated = inspect_codex_status(home, env_map, true);
            if updated.status != "not_connected" {
                return Err(updated.detail.unwrap_or_else(|| {
                    format!(
                        "Codex did not remove '{MIMIR_SERVER_ID}' from {}.",
                        updated.config_path
                    )
                }));
            }
            Ok(())
        }
        "claude" => {
            let current = inspect_claude_status(home, env_map, binary_paths.contains_key("claude"));
            if current.status == "not_connected" {
                return Ok(());
            }
            if current.status == "conflict" {
                return Err(current.detail.unwrap_or_else(|| {
                    "Refusing to remove an unrelated mimir_workbench entry from Claude.".into()
                }));
            }
            let binary = binary_paths
                .get("claude")
                .ok_or_else(|| "Claude CLI is not installed.".to_string())?;
            run_cli_command(
                binary,
                &["mcp", "remove", "--scope", "user", MIMIR_SERVER_ID],
                home,
                login_path,
                env_map,
            )?;
            let updated = inspect_claude_status(home, env_map, true);
            if updated.status != "not_connected" {
                return Err(updated.detail.unwrap_or_else(|| {
                    format!(
                        "Claude did not remove '{MIMIR_SERVER_ID}' from {}.",
                        updated.config_path
                    )
                }));
            }
            Ok(())
        }
        "gemini" => disconnect_gemini_at(home, env_map),
        "antigravity" => disconnect_antigravity_at(home),
        other => Err(format!("Unsupported external client '{other}'.")),
    }
}

fn disconnect_gemini_at(home: &Path, env_map: &BTreeMap<String, String>) -> Result<(), String> {
    let current = inspect_gemini_status(home, env_map, true);
    if current.status == "not_connected" {
        return Ok(());
    }
    if current.status == "conflict" {
        return Err(current.detail.unwrap_or_else(|| {
            "Refusing to remove an unrelated mimir_workbench entry from Gemini.".into()
        }));
    }
    let path = gemini_config_path(home, env_map);
    let bytes = fs::read(&path).map_err(|error| {
        format!(
            "Could not read Gemini settings at {}: {error}",
            path.display()
        )
    })?;
    let mut settings: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Gemini settings are invalid at {}: {error}", path.display()))?;
    if let Some(servers) = settings
        .get_mut("mcpServers")
        .and_then(Value::as_object_mut)
    {
        servers.remove(MIMIR_SERVER_ID);
    }
    if let Some(allowed) = settings
        .get_mut("mcp")
        .and_then(Value::as_object_mut)
        .and_then(|mcp| mcp.get_mut("allowed"))
        .and_then(Value::as_array_mut)
    {
        allowed.retain(|item| item.as_str() != Some(MIMIR_SERVER_ID));
    }
    write_json_atomic(&path, &settings).map_err(|error| {
        format!(
            "Could not update Gemini settings at {}: {error}",
            path.display()
        )
    })
}

fn disconnect_antigravity_at(home: &Path) -> Result<(), String> {
    let current = inspect_antigravity_status(home, true);
    if current.status == "not_connected" {
        return Ok(());
    }
    if current.status == "conflict" {
        return Err(current.detail.unwrap_or_else(|| {
            "Refusing to remove an unrelated mimir_workbench entry from Antigravity.".into()
        }));
    }
    let path = antigravity_config_path(home);
    let bytes =
        fs::read(&path).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let mut config: Value = serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "Antigravity configuration is invalid at {}: {error}",
            path.display()
        )
    })?;
    if let Some(servers) = config.get_mut("mcpServers").and_then(Value::as_object_mut) {
        servers.remove(MIMIR_SERVER_ID);
    }
    write_json_atomic(&path, &config)
        .map_err(|error| format!("Could not update {}: {error}", path.display()))
}

fn write_json_atomic(path: &Path, value: &Value) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    crate::persistence::write_bytes_atomic(path, &bytes).map_err(|error| error.to_string())
}

fn process_client_env() -> BTreeMap<String, String> {
    let mut env_map = BTreeMap::new();
    for key in ["CODEX_HOME", "CLAUDE_CONFIG_DIR", "GEMINI_CLI_HOME"] {
        if let Ok(value) = env::var(key) {
            if !value.trim().is_empty() {
                env_map.insert(key.into(), value);
            }
        }
    }
    env_map
}

fn collect_live_status() -> Result<ExternalIntegrationsStatus, String> {
    let home = home_dir()?;
    let login_path = crate::launchers::login_shell_path_for_integrations();
    let detected = crate::launchers::detect_agents();
    let installed_map: BTreeMap<String, bool> = detected
        .into_iter()
        .map(|agent| (agent.definition.id, agent.installed))
        .collect();
    let env_map = process_client_env();
    Ok(collect_status_at(
        &home,
        login_path.as_deref(),
        &env_map,
        &installed_map,
    ))
}

fn detected_binary_paths() -> BTreeMap<String, String> {
    crate::launchers::detect_agents()
        .into_iter()
        .filter_map(|agent| agent.binary_path.map(|path| (agent.definition.id, path)))
        .collect()
}

// ── Tauri commands ───────────────────────────────────────────────

#[tauri::command]
pub async fn external_integrations_status() -> Result<ExternalIntegrationsStatus, String> {
    tauri::async_runtime::spawn_blocking(collect_live_status)
        .await
        .map_err(|error| format!("Could not inspect external integrations: {error}"))?
}

#[tauri::command]
pub async fn external_cli_install() -> Result<ExternalIntegrationsStatus, String> {
    tauri::async_runtime::spawn_blocking(|| {
        crate::mimir_cli::install()?;
        let home = home_dir()?;
        let login_path = crate::launchers::login_shell_path_for_integrations();
        install_cli_symlink_at(&home, login_path.as_deref())?;
        collect_live_status()
    })
    .await
    .map_err(|error| format!("Could not install Mimir CLI on PATH: {error}"))?
}

#[tauri::command]
pub async fn external_cli_uninstall() -> Result<ExternalIntegrationsStatus, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let home = home_dir()?;
        let login_path = crate::launchers::login_shell_path_for_integrations();
        uninstall_cli_symlink_at(&home, login_path.as_deref())?;
        collect_live_status()
    })
    .await
    .map_err(|error| format!("Could not uninstall Mimir CLI from PATH: {error}"))?
}

#[tauri::command]
pub async fn external_client_connect(
    client_id: String,
) -> Result<ExternalIntegrationsStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::mimir_cli::install()?;
        let home = home_dir()?;
        let login_path = crate::launchers::login_shell_path_for_integrations();
        let env_map = process_client_env();
        let binaries = detected_binary_paths();
        connect_client_at(
            &client_id,
            &home,
            login_path.as_deref(),
            &env_map,
            &binaries,
        )?;
        collect_live_status()
    })
    .await
    .map_err(|error| format!("Could not connect external client: {error}"))?
}

#[tauri::command]
pub async fn external_client_disconnect(
    client_id: String,
) -> Result<ExternalIntegrationsStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let home = home_dir()?;
        let login_path = crate::launchers::login_shell_path_for_integrations();
        let env_map = process_client_env();
        let binaries = detected_binary_paths();
        disconnect_client_at(
            &client_id,
            &home,
            login_path.as_deref(),
            &env_map,
            &binaries,
        )?;
        collect_live_status()
    })
    .await
    .map_err(|error| format!("Could not disconnect external client: {error}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn write_executable(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, body).unwrap();
        let mut permissions = fs::metadata(path).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn cli_path_install_uninstall_and_conflict_checks() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let local_bin = home.join(".local/bin");
        fs::create_dir_all(&local_bin).unwrap();
        crate::mimir_cli::install_executable_at(&home.join(".mimir/bin")).unwrap();

        let path_env = env::join_paths([&local_bin]).unwrap();
        let initial = inspect_cli_path(&home, Some(path_env.as_os_str()));
        assert_eq!(initial.status, "not_installed");
        assert_eq!(
            initial.install_path.as_deref(),
            Some(local_bin.join("mimir").to_string_lossy().as_ref())
        );

        let installed = install_cli_symlink_at(&home, Some(path_env.as_os_str())).unwrap();
        assert_eq!(installed.status, "installed_symlink");
        assert!(local_bin
            .join("mimir")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink());

        // Idempotent reinstall succeeds.
        let again = install_cli_symlink_at(&home, Some(path_env.as_os_str())).unwrap();
        assert_eq!(again.status, "installed_symlink");

        let removed = uninstall_cli_symlink_at(&home, Some(path_env.as_os_str())).unwrap();
        assert_eq!(removed.status, "not_installed");
        assert!(fs::symlink_metadata(local_bin.join("mimir")).is_err());

        // An unrelated mimir binary on PATH reports conflict and blocks install/uninstall.
        write_executable(&local_bin.join("mimir"), "#!/bin/sh\necho other\n");
        let conflict = inspect_cli_path(&home, Some(path_env.as_os_str()));
        assert_eq!(conflict.status, "conflict");
        assert!(install_cli_symlink_at(&home, Some(path_env.as_os_str())).is_err());
        assert!(uninstall_cli_symlink_at(&home, Some(path_env.as_os_str())).is_err());
        assert_eq!(
            fs::read_to_string(local_bin.join("mimir")).unwrap(),
            "#!/bin/sh\necho other\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn cli_path_detects_mimir_bin_directly_on_path() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let mimir_bin = home.join(".mimir/bin");
        crate::mimir_cli::install_executable_at(&mimir_bin).unwrap();
        let path_env = env::join_paths([&mimir_bin]).unwrap();

        let status = inspect_cli_path(&home, Some(path_env.as_os_str()));
        assert_eq!(status.status, "installed_path");
        assert!(uninstall_cli_symlink_at(&home, Some(path_env.as_os_str())).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn codex_and_claude_connect_disconnect_use_official_clis_and_guard_conflicts() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let bin_dir = root.path().join("fake-bin");
        fs::create_dir_all(&home).unwrap();
        crate::mimir_cli::install_executable_at(&home.join(".mimir/bin")).unwrap();

        let codex_bin = bin_dir.join("codex");
        write_executable(
            &codex_bin,
            r#"#!/bin/sh
set -eu
CFG="${CODEX_HOME:-$HOME/.codex}/config.toml"
mkdir -p "$(dirname "$CFG")"
if [ "$1" = "mcp" ] && [ "$2" = "add" ]; then
  cat > "$CFG" <<EOF
[mcp_servers.$3]
command = "$5"
args = ["$6"]
EOF
elif [ "$1" = "mcp" ] && [ "$2" = "remove" ]; then
  printf "" > "$CFG"
else
  exit 1
fi
"#,
        );

        let claude_bin = bin_dir.join("claude");
        write_executable(
            &claude_bin,
            r#"#!/bin/sh
set -eu
CFG="${CLAUDE_CONFIG_DIR:-$HOME}/.claude.json"
if [ -n "${CLAUDE_CONFIG_DIR:-}" ]; then
  mkdir -p "$CLAUDE_CONFIG_DIR"
fi
if [ "$1" = "mcp" ] && [ "$2" = "add" ]; then
  # mcp add --scope user mimir_workbench -- <cmd> <arg>
  cat > "$CFG" <<EOF
{"mcpServers":{"$5":{"type":"stdio","command":"$7","args":["$8"],"env":{}}}}
EOF
elif [ "$1" = "mcp" ] && [ "$2" = "remove" ]; then
  printf '{"mcpServers":{}}\n' > "$CFG"
else
  exit 1
fi
"#,
        );

        let env_map = BTreeMap::from([
            (
                "CODEX_HOME".to_string(),
                home.join(".codex").to_string_lossy().into_owned(),
            ),
            (
                "CLAUDE_CONFIG_DIR".to_string(),
                home.join(".claude-cfg").to_string_lossy().into_owned(),
            ),
        ]);
        let binaries = BTreeMap::from([
            (
                "codex".to_string(),
                codex_bin.to_string_lossy().into_owned(),
            ),
            (
                "claude".to_string(),
                claude_bin.to_string_lossy().into_owned(),
            ),
        ]);

        // Codex round-trip
        assert_eq!(
            inspect_codex_status(&home, &env_map, true).status,
            "not_connected"
        );
        assert_eq!(
            codex_global_mimir_transport(&home, &env_map).unwrap(),
            CodexMimirTransport::None
        );
        connect_client_at("codex", &home, None, &env_map, &binaries).unwrap();
        assert_eq!(
            inspect_codex_status(&home, &env_map, true).status,
            "connected"
        );
        assert_eq!(
            codex_global_mimir_transport(&home, &env_map).unwrap(),
            CodexMimirTransport::Stdio
        );
        disconnect_client_at("codex", &home, None, &env_map, &binaries).unwrap();
        assert_eq!(
            inspect_codex_status(&home, &env_map, true).status,
            "not_connected"
        );

        // Codex conflict refuses connect and disconnect
        fs::write(
            home.join(".codex/config.toml"),
            "[mcp_servers.mimir_workbench]\nurl = \"https://other.example/mcp\"\n",
        )
        .unwrap();
        assert_eq!(
            inspect_codex_status(&home, &env_map, true).status,
            "conflict"
        );
        assert!(codex_global_mimir_transport(&home, &env_map).is_err());
        assert!(connect_client_at("codex", &home, None, &env_map, &binaries).is_err());
        assert!(disconnect_client_at("codex", &home, None, &env_map, &binaries).is_err());

        // Claude round-trip
        assert_eq!(
            inspect_claude_status(&home, &env_map, true).status,
            "not_connected"
        );
        assert!(!claude_has_global_mimir_stdio(&home, &env_map).unwrap());
        connect_client_at("claude", &home, None, &env_map, &binaries).unwrap();
        assert_eq!(
            inspect_claude_status(&home, &env_map, true).status,
            "connected"
        );
        assert!(claude_has_global_mimir_stdio(&home, &env_map).unwrap());
        disconnect_client_at("claude", &home, None, &env_map, &binaries).unwrap();
        assert_eq!(
            inspect_claude_status(&home, &env_map, true).status,
            "not_connected"
        );
        assert!(!claude_has_global_mimir_stdio(&home, &env_map).unwrap());

        // Claude conflict refuses connect and disconnect
        fs::write(
            home.join(".claude-cfg/.claude.json"),
            r#"{"mcpServers":{"mimir_workbench":{"type":"http","url":"https://other.example/mcp"}}}"#,
        )
        .unwrap();
        assert_eq!(
            inspect_claude_status(&home, &env_map, true).status,
            "conflict"
        );
        assert!(claude_has_global_mimir_stdio(&home, &env_map).is_err());
        assert!(connect_client_at("claude", &home, None, &env_map, &binaries).is_err());
        assert!(disconnect_client_at("claude", &home, None, &env_map, &binaries).is_err());
    }

    #[test]
    fn gemini_and_antigravity_connect_disconnect_preserve_unrelated_entries() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        fs::create_dir_all(home.join(".gemini/config")).unwrap();
        fs::write(
            home.join(".gemini/settings.json"),
            r#"{"theme":"dark","mcpServers":{"other":{"command":"other"}},"mcp":{"allowed":["other"]}}"#,
        )
        .unwrap();
        fs::write(
            home.join(".gemini/config/mcp_config.json"),
            r#"{"mcpServers":{"other":{"command":"other"}}}"#,
        )
        .unwrap();

        let env_map = BTreeMap::from([(
            "GEMINI_CLI_HOME".to_string(),
            home.to_string_lossy().into_owned(),
        )]);
        let binaries = BTreeMap::new();

        // Gemini connect & disconnect
        connect_client_at("gemini", &home, None, &env_map, &binaries).unwrap();
        assert_eq!(
            inspect_gemini_status(&home, &env_map, true).status,
            "connected"
        );
        disconnect_client_at("gemini", &home, None, &env_map, &binaries).unwrap();
        assert_eq!(
            inspect_gemini_status(&home, &env_map, true).status,
            "not_connected"
        );
        let gemini_after: Value =
            serde_json::from_str(&fs::read_to_string(home.join(".gemini/settings.json")).unwrap())
                .unwrap();
        assert_eq!(gemini_after["theme"], "dark");
        assert!(gemini_after["mcpServers"]["other"].is_object());
        assert!(gemini_after["mcpServers"].get(MIMIR_SERVER_ID).is_none());
        assert_eq!(gemini_after["mcp"]["allowed"], serde_json::json!(["other"]));

        // Antigravity connect & disconnect
        connect_client_at("antigravity", &home, None, &env_map, &binaries).unwrap();
        assert_eq!(inspect_antigravity_status(&home, true).status, "connected");
        disconnect_client_at("antigravity", &home, None, &env_map, &binaries).unwrap();
        assert_eq!(
            inspect_antigravity_status(&home, true).status,
            "not_connected"
        );
        let agy_after: Value = serde_json::from_str(
            &fs::read_to_string(home.join(".gemini/config/mcp_config.json")).unwrap(),
        )
        .unwrap();
        assert!(agy_after["mcpServers"]["other"].is_object());
        assert!(agy_after["mcpServers"].get(MIMIR_SERVER_ID).is_none());
    }
}
