use crate::persistence::{load_json_optional_quarantining, write_json_atomic, QuarantinedLoad};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, OnceLock},
};
use uuid::Uuid;

const CONFIG_VERSION: u32 = 1;
const DEFAULT_MIMIR_MCP_URL: &str = "http://127.0.0.1:17532/mcp";
const MIMIR_SERVER_ID: &str = "mimir_workbench";
static DETECTED_AGENTS: OnceLock<AgentDetectionCache> = OnceLock::new();
static PI_MODEL_CATALOG: OnceLock<Mutex<Option<PiModelCatalog>>> = OnceLock::new();
#[cfg(not(windows))]
type LoginShellPathKey = (PathBuf, Option<OsString>);
#[cfg(not(windows))]
type LoginShellPathCache = Mutex<HashMap<LoginShellPathKey, OsString>>;
#[cfg(not(windows))]
static LOGIN_SHELL_PATH_CACHE: OnceLock<LoginShellPathCache> = OnceLock::new();

#[derive(Default)]
struct AgentDetectionCache {
    detected: Mutex<Option<Vec<DetectedAgent>>>,
}

impl AgentDetectionCache {
    fn cached_or_detect_with(
        &self,
        detect: impl FnOnce() -> Vec<DetectedAgent>,
    ) -> Vec<DetectedAgent> {
        let mut cached = self
            .detected
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(detected) = cached.as_ref() {
            return detected.clone();
        }
        let detected = detect();
        *cached = Some(detected.clone());
        detected
    }

    fn refresh_with(&self, detect: impl FnOnce() -> Vec<DetectedAgent>) -> Vec<DetectedAgent> {
        let detected = detect();
        *self
            .detected
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(detected.clone());
        detected
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDefinition {
    pub id: String,
    pub title: String,
    pub binary: String,
    pub resume_strategy: ResumeStrategy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResumeStrategy {
    Antigravity,
    Claude,
    Codex,
    Gemini,
    Pi,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedAgent {
    #[serde(flatten)]
    pub definition: AgentDefinition,
    pub installed: bool,
    pub binary_path: Option<String>,
    pub version: Option<String>,
    pub diagnostic: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PiModelEntry {
    pub provider: String,
    pub model: String,
    pub context: String,
    pub max_out: String,
    pub thinking: bool,
    pub images: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PiModelCatalog {
    pub models: Vec<PiModelEntry>,
    pub diagnostic: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LauncherKind {
    Agent,
    Terminal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", content = "path", rename_all = "kebab-case")]
pub enum WorkingDirectory {
    Workspace,
    Home,
    Custom(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherPreset {
    pub id: String,
    pub title: String,
    pub kind: LauncherKind,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub cwd: WorkingDirectory,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherConfig {
    pub version: u32,
    pub presets: Vec<LauncherPreset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherConfigResponse {
    pub path: String,
    pub presets: Vec<LauncherPreset>,
    pub diagnostic: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedLaunch {
    pub preset_id: String,
    pub title: String,
    pub kind: LauncherKind,
    pub agent_id: Option<String>,
    pub resume_strategy: ResumeStrategy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cli_session_id: Option<String>,
    pub command: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreparedSkills {
    #[serde(default)]
    claude_root: Option<String>,
    #[serde(default)]
    project_skill_files: Vec<String>,
}

#[derive(Default, Deserialize)]
struct CodexNotifyConfig {
    notify: Option<Vec<String>>,
}

pub fn agent_catalog() -> Vec<AgentDefinition> {
    vec![
        AgentDefinition {
            id: "codex".into(),
            title: "Codex".into(),
            binary: "codex".into(),
            resume_strategy: ResumeStrategy::Codex,
        },
        AgentDefinition {
            id: "claude".into(),
            title: "Claude".into(),
            binary: "claude".into(),
            resume_strategy: ResumeStrategy::Claude,
        },
        AgentDefinition {
            id: "pi".into(),
            title: "Pi".into(),
            binary: "pi".into(),
            resume_strategy: ResumeStrategy::Pi,
        },
        AgentDefinition {
            id: "antigravity".into(),
            title: "Antigravity".into(),
            binary: "agy".into(),
            // --conversation resumes an exact ID captured by Mimir's per-session
            // statusLine wrapper; never guess the latest conversation.
            resume_strategy: ResumeStrategy::Antigravity,
        },
        AgentDefinition {
            id: "gemini".into(),
            title: "Gemini".into(),
            binary: "gemini".into(),
            resume_strategy: ResumeStrategy::Gemini,
        },
    ]
}

pub fn default_config() -> LauncherConfig {
    LauncherConfig {
        version: CONFIG_VERSION,
        presets: vec![
            agent_preset("codex", "Codex", "codex"),
            agent_preset("claude", "Claude", "claude"),
            agent_preset("pi", "Pi", "pi"),
            agent_preset("antigravity", "Antigravity", "antigravity"),
            agent_preset("gemini", "Gemini", "gemini"),
            LauncherPreset {
                id: "terminal".into(),
                title: "Terminal".into(),
                kind: LauncherKind::Terminal,
                enabled: true,
                agent_id: None,
                binary: None,
                args: Vec::new(),
                env: BTreeMap::new(),
                cwd: WorkingDirectory::Workspace,
            },
        ],
    }
}

fn agent_preset(id: &str, title: &str, agent_id: &str) -> LauncherPreset {
    LauncherPreset {
        id: id.into(),
        title: title.into(),
        kind: LauncherKind::Agent,
        enabled: true,
        agent_id: Some(agent_id.into()),
        binary: None,
        args: Vec::new(),
        env: BTreeMap::new(),
        cwd: WorkingDirectory::Workspace,
    }
}

pub fn launcher_config_path() -> Result<PathBuf, String> {
    dirs::home_dir()
        .map(|home| home.join(".mimir").join("launchers.json"))
        .ok_or_else(|| "Could not resolve the home directory for launcher configuration.".into())
}

pub fn load_config(path: &Path) -> Result<LauncherConfigResponse, String> {
    let (config, diagnostic) = match load_json_optional_quarantining::<LauncherConfig>(path)
        .map_err(|error| error.to_string())?
    {
        QuarantinedLoad::Loaded(config) => (config, None),
        QuarantinedLoad::Missing => {
            let config = default_config();
            write_json_atomic(path, &config).map_err(|error| error.to_string())?;
            (config, None)
        }
        QuarantinedLoad::Quarantined {
            path: quarantined_path,
            reason,
        } => {
            let config = default_config();
            write_json_atomic(path, &config).map_err(|error| error.to_string())?;
            (
                config,
                Some(format!(
                    "Invalid launcher configuration was moved to {}: {}",
                    quarantined_path.display(),
                    reason
                )),
            )
        }
    };
    validate_config(&config)?;
    Ok(LauncherConfigResponse {
        path: path.to_string_lossy().into_owned(),
        presets: config.presets,
        diagnostic,
    })
}

pub fn save_config(path: &Path, presets: Vec<LauncherPreset>) -> Result<(), String> {
    let config = LauncherConfig {
        version: CONFIG_VERSION,
        presets,
    };
    validate_config(&config)?;
    write_json_atomic(path, &config).map_err(|error| error.to_string())
}

pub fn validate_config(config: &LauncherConfig) -> Result<(), String> {
    if config.version != CONFIG_VERSION {
        return Err(format!(
            "Unsupported launcher configuration version {} (expected {}).",
            config.version, CONFIG_VERSION
        ));
    }
    let catalog_ids = agent_catalog()
        .into_iter()
        .map(|agent| agent.id)
        .collect::<HashSet<_>>();
    let mut ids = HashSet::new();
    for (index, preset) in config.presets.iter().enumerate() {
        let at = format!("presets[{index}]");
        validate_id(&preset.id).map_err(|error| format!("{at}.id: {error}"))?;
        if !ids.insert(preset.id.as_str()) {
            return Err(format!("{at}.id: duplicate launcher id '{}'.", preset.id));
        }
        if preset.title.trim().is_empty() {
            return Err(format!("{at}.title must not be empty."));
        }
        if preset.args.iter().any(|arg| arg.contains('\0')) {
            return Err(format!("{at}.args must not contain NUL bytes."));
        }
        if preset
            .binary
            .as_deref()
            .is_some_and(|binary| binary.trim().is_empty() || binary.contains('\0'))
        {
            return Err(format!(
                "{at}.binary must be a non-empty command or path without NUL bytes."
            ));
        }
        for (key, value) in &preset.env {
            if key.is_empty() || key.contains('=') || key.contains('\0') || value.contains('\0') {
                return Err(format!("{at}.env contains an invalid environment entry."));
            }
        }
        if let WorkingDirectory::Custom(path) = &preset.cwd {
            if path.trim().is_empty() || path.contains('\0') {
                return Err(format!("{at}.cwd custom path must not be empty."));
            }
        }
        match preset.kind {
            LauncherKind::Agent => {
                let agent_id = preset
                    .agent_id
                    .as_deref()
                    .ok_or_else(|| format!("{at}.agentId is required for an agent preset."))?;
                if !catalog_ids.contains(agent_id) && preset.binary.is_none() {
                    return Err(format!(
                        "{at} references unknown agent '{agent_id}' without a custom binary."
                    ));
                }
            }
            LauncherKind::Terminal if preset.agent_id.is_some() => {
                return Err(format!("{at}.agentId is not valid for a terminal preset."));
            }
            LauncherKind::Terminal => {}
        }
    }
    Ok(())
}

fn validate_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || !value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
    {
        return Err("must use lowercase letters, digits, '-' or '_'.".into());
    }
    Ok(())
}

pub fn resolve_launch(
    preset: &LauncherPreset,
    detected: &[DetectedAgent],
    workspace_path: Option<&str>,
    home_path: &Path,
    default_shell: &Path,
    mcp_url: &str,
) -> Result<ResolvedLaunch, String> {
    let cwd = match &preset.cwd {
        WorkingDirectory::Workspace => workspace_path
            .filter(|path| !path.trim().is_empty())
            .ok_or_else(|| format!("Launcher '{}' requires an open workspace.", preset.title))?
            .to_string(),
        WorkingDirectory::Home => home_path.to_string_lossy().into_owned(),
        WorkingDirectory::Custom(path) => path.clone(),
    };
    if !Path::new(&cwd).is_dir() {
        return Err(format!("Working directory does not exist: {cwd}"));
    }

    let (command, agent_id, resume_strategy) = match preset.kind {
        LauncherKind::Terminal => (
            preset
                .binary
                .clone()
                .unwrap_or_else(|| default_shell.to_string_lossy().into_owned()),
            None,
            ResumeStrategy::None,
        ),
        LauncherKind::Agent => {
            let agent_id = preset
                .agent_id
                .as_deref()
                .ok_or_else(|| format!("Launcher '{}' has no agent id.", preset.title))?;
            let definition = agent_catalog()
                .into_iter()
                .find(|agent| agent.id == agent_id);
            let resume_strategy = definition
                .as_ref()
                .map(|agent| agent.resume_strategy)
                .unwrap_or(ResumeStrategy::None);
            let command = if let Some(binary) = &preset.binary {
                validate_explicit_binary(binary)?;
                binary.clone()
            } else {
                let found = detected
                    .iter()
                    .find(|agent| agent.definition.id == agent_id)
                    .ok_or_else(|| format!("Agent detection has no result for '{agent_id}'."))?;
                found.binary_path.clone().ok_or_else(|| {
                    found
                        .diagnostic
                        .clone()
                        .unwrap_or_else(|| format!("{} is not installed.", found.definition.title))
                })?
            };
            (command, Some(agent_id.to_string()), resume_strategy)
        }
    };

    let mut environment = preset.env.clone();
    let inherited_path = std::env::var_os("PATH");
    let path = launcher_path(preset, home_path, default_shell, inherited_path.as_deref())?;
    environment.insert("PATH".into(), path.to_string_lossy().into_owned());
    environment.insert("MIMIR_MCP_URL".into(), mcp_url.to_string());
    if agent_id.as_deref() == Some("pi") {
        // Mimir reads program status in the native PTY supervisor, including
        // while no terminal view is attached. No renderer negotiation is needed.
        environment.insert("PI_PROGRAM_STATUS".into(), "1".into());
    } else if agent_id.as_deref() == Some("antigravity") {
        // AGY otherwise waits for an OSC 7501 capability reply. The native
        // supervisor already consumes these reports without a terminal view.
        environment.insert("AGY_CLI_OSC7501".into(), "on".into());
        // Never inherit a previous run's forwarded statusLine command.
        environment.insert("MIMIR_AGY_STATUS_LINE".into(), String::new());
    }
    // Never inherit a Scratchpad from the parent Mimir/terminal process.
    environment.insert("MIMIR_SCRATCHPAD_PATH".into(), String::new());
    if matches!(&preset.cwd, WorkingDirectory::Workspace) {
        if let Some(workspace) = workspace_path {
            match crate::scratchpad::prepare_project(home_path, Path::new(workspace)) {
                Ok(path) => {
                    environment.insert(
                        "MIMIR_SCRATCHPAD_PATH".into(),
                        path.to_string_lossy().into_owned(),
                    );
                }
                Err(error) => log::warn!("Project Scratchpad is unavailable: {error}"),
            }
        }
    }
    let mut args = preset.args.clone();
    let cli_session_id = agent_id
        .as_deref()
        .map(|agent_id| prepare_cli_session_id(agent_id, &mut args))
        .transpose()?
        .flatten();
    if let Some(agent_id) = agent_id.as_deref() {
        append_scratchpad_args(
            agent_id,
            home_path,
            Path::new(&cwd),
            &mut environment,
            &mut args,
        )?;
        append_antigravity_session_capture(
            agent_id,
            home_path,
            Path::new(&cwd),
            &mut environment,
            &mut args,
        )?;
        let skills = prepare_agent_skills(agent_id, home_path, Path::new(&cwd), &environment)?;
        append_mimir_connection_args(
            agent_id,
            home_path,
            mcp_url,
            &mut environment,
            &skills,
            &mut args,
        )?;
    }

    Ok(ResolvedLaunch {
        preset_id: preset.id.clone(),
        title: preset.title.clone(),
        kind: preset.kind,
        agent_id,
        resume_strategy,
        cli_session_id,
        command,
        args,
        cwd,
        env: environment,
    })
}

fn launcher_path(
    preset: &LauncherPreset,
    home: &Path,
    shell: &Path,
    inherited_path: Option<&OsStr>,
) -> Result<OsString, String> {
    if let Some(path) = preset.env.get("PATH") {
        return crate::mimir_cli::path_with_mimir_at(home, Some(OsStr::new(path)));
    }
    // Desktop apps can inherit a PATH that omits Homebrew and version managers.
    // Skill preparation and the agent child need the login-shell PATH used for
    // detection, including the runtime behind an /usr/bin/env shebang.
    #[cfg(not(windows))]
    if preset.kind == LauncherKind::Agent {
        let path = cached_login_shell_path(shell, inherited_path)?;
        return crate::mimir_cli::path_with_mimir_at(home, Some(&path));
    }
    #[cfg(windows)]
    let _ = shell;
    crate::mimir_cli::path_with_mimir_at(home, inherited_path)
}

#[cfg(not(windows))]
fn login_shell_path_cache() -> &'static Mutex<HashMap<(PathBuf, Option<OsString>), OsString>> {
    LOGIN_SHELL_PATH_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(not(windows))]
fn cached_login_shell_path(
    shell: &Path,
    inherited_path: Option<&OsStr>,
) -> Result<OsString, String> {
    let key = (shell.to_path_buf(), inherited_path.map(OsStr::to_os_string));
    {
        let cache = login_shell_path_cache()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(path) = cache.get(&key) {
            return Ok(path.clone());
        }
    }
    let path = login_shell_path(shell, inherited_path)?;
    login_shell_path_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(key, path.clone());
    Ok(path)
}

#[cfg(not(windows))]
fn refresh_login_shell_path(
    shell: &Path,
    inherited_path: Option<&OsStr>,
) -> Result<OsString, String> {
    let key = (shell.to_path_buf(), inherited_path.map(OsStr::to_os_string));
    let path = login_shell_path(shell, inherited_path)?;
    login_shell_path_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(key, path.clone());
    Ok(path)
}

#[cfg(not(windows))]
fn login_shell_flag(shell: &Path) -> &'static str {
    match shell.file_name().and_then(|name| name.to_str()) {
        Some("sh" | "dash") => "-lc",
        _ => "-lic",
    }
}

#[cfg(not(windows))]
fn login_shell_path(shell: &Path, inherited_path: Option<&OsStr>) -> Result<OsString, String> {
    let mut command = Command::new(shell);
    // NUL boundaries exclude profile output. printenv reads the exported PATH,
    // including shells such as fish that represent PATH as an array internally.
    command.args([
        login_shell_flag(shell),
        "printf '\\0'; /usr/bin/printenv PATH && printf '\\0'",
    ]);
    if let Some(path) = inherited_path {
        command.env("PATH", path);
    } else {
        command.env_remove("PATH");
    }
    let output = command
        .output()
        .map_err(|error| format!("Could not read the login-shell PATH: {error}"))?;
    if !output.status.success() {
        return Err("Could not read the login-shell PATH: the shell command failed.".into());
    }
    let mut fields = output.stdout.split(|byte| *byte == 0);
    let _ = fields.next();
    let path = fields.next().filter(|path| !path.is_empty());
    let path = path
        .filter(|_| fields.next().is_some())
        .ok_or_else(|| "The login shell returned no PATH.".to_string())?;
    let path = path.strip_suffix(b"\n").unwrap_or(path);
    if path.is_empty() {
        return Err("The login shell returned an empty PATH.".into());
    }
    Ok(OsString::from(String::from_utf8_lossy(path).into_owned()))
}

fn append_scratchpad_args(
    agent: &str,
    home: &Path,
    cwd: &Path,
    environment: &mut BTreeMap<String, String>,
    args: &mut Vec<String>,
) -> Result<(), String> {
    // Claude needs explicit completion for a Git-excluded file. No agent
    // needs an extra directory grant for a file inside its project.
    if agent != "claude"
        || environment
            .get("MIMIR_SCRATCHPAD_PATH")
            .is_none_or(String::is_empty)
    {
        return Ok(());
    }
    let config = environment
        .get("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".claude"));
    let mut previous = None;
    for file in [
        config.join("settings.json"),
        cwd.join(".claude/settings.json"),
        cwd.join(".claude/settings.local.json"),
    ] {
        if let Ok(raw) = fs::read_to_string(file) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(command) = value
                    .pointer("/fileSuggestion/command")
                    .and_then(|s| s.as_str())
                {
                    previous = Some(command.to_owned());
                }
            }
        }
    }
    // Preserve all explicit --settings values. Change only fileSuggestion in
    // the final settings object, which has precedence for this launch.
    let settings_index = args
        .iter()
        .rposition(|arg| arg == "--settings" || arg.starts_with("--settings="));
    let inline_settings =
        settings_index.is_some_and(|index| args[index].starts_with("--settings="));
    let mut settings = if let Some(index) = settings_index {
        let raw = if inline_settings {
            args[index].trim_start_matches("--settings=")
        } else {
            args.get(index + 1)
                .ok_or("Claude --settings needs a value.")?
        };
        let value = if raw.trim_start().starts_with('{') {
            raw.to_string()
        } else {
            fs::read_to_string(cwd.join(raw))
                .map_err(|e| format!("Could not read Claude settings: {e}"))?
        };
        serde_json::from_str::<serde_json::Value>(&value)
            .map_err(|e| format!("Could not read Claude settings: {e}"))?
    } else {
        serde_json::json!({})
    };
    if !settings.is_object() {
        return Err("Claude settings must contain a JSON object.".into());
    }
    if let Some(command) = settings
        .pointer("/fileSuggestion/command")
        .and_then(|s| s.as_str())
    {
        previous = Some(command.to_owned());
    }
    if let Some(command) = previous.filter(|s| !s.contains("mimir-file-suggestion.mjs")) {
        environment.insert("MIMIR_CLAUDE_FILE_SUGGESTION".into(), command);
    }
    let script = home.join(".mimir/bin/mimir-file-suggestion.mjs");
    let quoted = format!("'{}'", script.to_string_lossy().replace('\'', "'\\''"));
    settings["fileSuggestion"] =
        serde_json::json!({"type": "command", "command": format!("node {quoted}")});
    if let Some(index) = settings_index {
        if inline_settings {
            args[index] = format!("--settings={settings}");
        } else {
            args[index + 1] = settings.to_string();
        }
    } else {
        args.extend(["--settings".into(), settings.to_string()]);
    }
    Ok(())
}

fn append_antigravity_session_capture(
    agent: &str,
    home: &Path,
    cwd: &Path,
    environment: &mut BTreeMap<String, String>,
    args: &mut Vec<String>,
) -> Result<(), String> {
    if agent != "antigravity" {
        return Ok(());
    }
    let agy_home = environment
        .get("HOME")
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.to_path_buf());
    let mut user_status_line = fs::read_to_string(
        agy_home
            .join(".gemini")
            .join("antigravity-cli")
            .join("settings.json"),
    )
    .ok()
    .and_then(|raw| serde_json::from_str::<Value>(strip_utf8_bom(&raw)).ok())
    .and_then(|value| value.get("statusLine").and_then(Value::as_object).cloned());

    // Preserve any user-supplied --settings keys (inline JSON or file path).
    // Replace only statusLine for this session without writing to disk.
    let settings_index = args
        .iter()
        .rposition(|arg| arg == "--settings" || arg.starts_with("--settings="));
    let inline_settings =
        settings_index.is_some_and(|index| args[index].starts_with("--settings="));
    let mut settings = if let Some(index) = settings_index {
        let raw = if inline_settings {
            args[index].trim_start_matches("--settings=")
        } else {
            args.get(index + 1)
                .ok_or("Antigravity --settings needs a value.")?
        };
        let trimmed = strip_utf8_bom(raw).trim_start();
        let value = if trimmed.starts_with('{') {
            trimmed.to_string()
        } else {
            let path = expand_home_path(raw, &agy_home, cwd);
            let raw_file = fs::read_to_string(path)
                .map_err(|error| format!("Could not read Antigravity settings: {error}"))?;
            strip_utf8_bom(&raw_file).to_string()
        };
        serde_json::from_str::<Value>(&value)
            .map_err(|error| format!("Could not read Antigravity settings: {error}"))?
    } else {
        serde_json::json!({})
    };
    if !settings.is_object() {
        return Err("Antigravity settings must contain a JSON object.".into());
    }
    if let Some(override_status_line) = settings.get("statusLine") {
        user_status_line = override_status_line.as_object().cloned();
    }

    let wrapper_command = mimir_agy_statusline_command(home);
    let active_user = user_status_line.as_ref().and_then(|object| {
        let enabled = object
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if !enabled {
            return None;
        }
        let command = object
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|command| !command.is_empty() && !is_mimir_agy_statusline(command))?;
        Some((command.to_string(), object))
    });

    let status_line = if let Some((user_command, user_object)) = active_user {
        environment.insert("MIMIR_AGY_STATUS_LINE".into(), user_command);
        let mut merged = user_object.clone();
        merged.insert("type".into(), Value::String("command".into()));
        merged.insert("command".into(), Value::String(wrapper_command));
        merged.insert("enabled".into(), Value::Bool(true));
        Value::Object(merged)
    } else {
        environment.insert("MIMIR_AGY_STATUS_LINE".into(), String::new());
        serde_json::json!({
            "type": "command",
            "command": wrapper_command,
            "enabled": true,
            "padding": 0,
            "stack_with_default": true,
        })
    };
    settings["statusLine"] = status_line;

    if let Some(index) = settings_index {
        if inline_settings {
            args[index] = format!("--settings={settings}");
        } else {
            args[index + 1] = settings.to_string();
        }
    } else {
        args.extend(["--settings".into(), settings.to_string()]);
    }
    Ok(())
}

fn strip_utf8_bom(value: &str) -> &str {
    value.strip_prefix('\u{feff}').unwrap_or(value)
}

fn expand_home_path(raw: &str, home: &Path, cwd: &Path) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        home.join(rest)
    } else {
        cwd.join(raw)
    }
}

fn mimir_agy_statusline_command(home: &Path) -> String {
    #[cfg(windows)]
    {
        format!("\"{}\" internal agy-statusline", mimir_cli_command(home))
    }
    #[cfg(not(windows))]
    {
        format!("{} internal agy-statusline", mimir_cli_command(home))
    }
}

fn is_mimir_agy_statusline(command: &str) -> bool {
    let tokens: Vec<_> = command.split_whitespace().collect();
    tokens
        .windows(2)
        .any(|pair| pair == ["internal", "agy-statusline"])
}

fn prepare_cli_session_id(
    agent_id: &str,
    args: &mut Vec<String>,
) -> Result<Option<String>, String> {
    if matches!(agent_id, "codex" | "antigravity") {
        // Codex and Antigravity do not accept a caller-selected id for a new
        // interactive session. Mimir captures their exact id after launch.
        return Ok(None);
    }
    if !matches!(agent_id, "claude" | "pi" | "gemini") {
        return Ok(None);
    }

    let existing_values = option_values(args, "--session-id")?;
    if existing_values.len() > 1 {
        return Err(format!(
            "Launcher for {agent_id} must define --session-id at most once."
        ));
    }
    let existing = existing_values.into_iter().next();
    let session_id = existing
        .clone()
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    Uuid::parse_str(&session_id).map_err(|_| {
        format!("Launcher session id for {agent_id} must be a UUID, got '{session_id}'.")
    })?;
    if existing.is_none() {
        args.extend(["--session-id".into(), session_id.clone()]);
    }
    Ok(Some(session_id))
}

fn option_values(args: &[String], option: &str) -> Result<Vec<String>, String> {
    let prefix = format!("{option}=");
    let mut values = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == option {
            let value = args
                .get(index + 1)
                .filter(|value| !value.starts_with('-'))
                .ok_or_else(|| format!("{option} requires a UUID value."))?;
            values.push(value.clone());
            index += 2;
            continue;
        }
        if let Some(value) = args[index].strip_prefix(&prefix) {
            if value.is_empty() {
                return Err(format!("{option} requires a UUID value."));
            }
            values.push(value.to_string());
        }
        index += 1;
    }
    Ok(values)
}

fn validate_explicit_binary(binary: &str) -> Result<(), String> {
    let path = Path::new(binary);
    let has_path_components = path.is_absolute() || path.components().count() > 1;
    if !has_path_components {
        // A bare command intentionally resolves through the child PATH.
        return Ok(());
    }

    let metadata = path.metadata().map_err(|error| {
        format!("Configured launcher binary is unavailable at {binary}: {error}")
    })?;
    if !metadata.is_file() {
        return Err(format!(
            "Configured launcher binary is not a file: {binary}"
        ));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(format!(
                "Configured launcher binary is not executable: {binary}"
            ));
        }
    }

    Ok(())
}

fn append_mimir_connection_args(
    agent_id: &str,
    home: &Path,
    mcp_url: &str,
    environment: &mut BTreeMap<String, String>,
    skills: &PreparedSkills,
    args: &mut Vec<String>,
) -> Result<(), String> {
    if agent_id == "codex" {
        if !args
            .iter()
            .any(|arg| arg.contains(&format!("mcp_servers.{MIMIR_SERVER_ID}.")))
        {
            match crate::external_integrations::codex_global_mimir_transport(home, environment)? {
                crate::external_integrations::CodexMimirTransport::Stdio => {
                    // External Codex is already configured with Mimir's stdio
                    // mcp-proxy. Override only its env URL so Codex does not
                    // reject mixed command + url fields on the same server.
                    args.extend([
                        "-c".into(),
                        format!(
                            "mcp_servers.{MIMIR_SERVER_ID}.env.MIMIR_MCP_URL={}",
                            serde_json::to_string(mcp_url)
                                .expect("serializing an MCP URL string cannot fail")
                        ),
                    ]);
                }
                crate::external_integrations::CodexMimirTransport::None
                | crate::external_integrations::CodexMimirTransport::Http => {
                    // Keep Mimir's one-run HTTP entry under one stable, product-owned
                    // server id and avoid injecting the same URL override twice.
                    args.extend([
                        "-c".into(),
                        format!(
                            "mcp_servers.{MIMIR_SERVER_ID}.url={}",
                            serde_json::to_string(mcp_url)
                                .expect("serializing an MCP URL string cannot fail")
                        ),
                    ]);
                }
            }
        }
        append_codex_notify_capture(home, environment, args);
        // Mimir owns the PTY title as a status channel. The word status keeps
        // working with tui.animations=false; activity retains approval signals.
        // This is a launch override only, never a write to the user's config.
        const STATUS_TITLE: &str = r#"tui.terminal_title=["app-name","status","activity"]"#;
        if !args.iter().any(|arg| arg == STATUS_TITLE) {
            args.extend(["-c".into(), STATUS_TITLE.into()]);
        }
    }

    match agent_id {
        "codex" => {}
        "claude" if !args.iter().any(|arg| arg.contains(MIMIR_SERVER_ID)) => {
            if crate::external_integrations::claude_has_global_mimir_stdio(home, environment)? {
                // External Claude already loads Mimir's stdio mcp-proxy from
                // user config, which inherits this Activity's MIMIR_MCP_URL.
                environment.insert("MIMIR_CLAUDE_GLOBAL_MCP".into(), "1".into());
            } else {
                let config = serde_json::json!({
                    "mcpServers": {
                        (MIMIR_SERVER_ID): {
                            "type": "http",
                            "url": mcp_url,
                        }
                    }
                });
                args.extend(["--mcp-config".into(), config.to_string()]);
            }
        }
        "claude" => {}
        "pi" => {
            let extension = crate::mimir_cli::pi_extension_path_at(home)
                .to_string_lossy()
                .into_owned();
            if !args.iter().any(|arg| arg == &extension) {
                args.extend(["--extension".into(), extension]);
            }
        }
        "gemini" => ensure_gemini_mcp_config(home, environment)?,
        "antigravity" => ensure_antigravity_mcp_config(home)?,
        _ => {}
    }
    if agent_id == "claude" {
        if let Some(root) = skills.claude_root.as_ref() {
            if !args.iter().any(|arg| arg == root) {
                args.extend(["--add-dir".into(), root.clone()]);
            }
        }
    }
    if agent_id == "pi" {
        for skill in &skills.project_skill_files {
            if !args.iter().any(|arg| arg == skill) {
                args.extend(["--skill".into(), skill.clone()]);
            }
        }
    }
    Ok(())
}

fn append_codex_notify_capture(
    home: &Path,
    environment: &BTreeMap<String, String>,
    args: &mut Vec<String>,
) {
    let codex_home = environment
        .get("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    let previous = codex_notify_command(&codex_home, args);
    if previous
        .as_ref()
        .is_some_and(|value| is_mimir_codex_notify(value))
    {
        return;
    }
    let mut command = vec![
        mimir_cli_command(home),
        "internal".to_string(),
        "codex-notify".to_string(),
    ];
    if let Some(previous) = previous {
        command.extend([
            "--forward-json".into(),
            serde_json::to_string(&previous)
                .expect("serializing a Codex notify command cannot fail"),
        ]);
    }
    args.extend([
        "-c".into(),
        format!(
            "notify={}",
            serde_json::to_string(&command)
                .expect("serializing Mimir's Codex notify command cannot fail")
        ),
    ]);
}

fn codex_notify_command(codex_home: &Path, args: &[String]) -> Option<Vec<String>> {
    let mut command = fs::read_to_string(codex_home.join("config.toml"))
        .ok()
        .and_then(|source| toml::from_str::<CodexNotifyConfig>(&source).ok())
        .and_then(|config| config.notify);

    for pair in args.windows(2) {
        if matches!(pair[0].as_str(), "-c" | "--config") {
            if let Some(value) = pair[1].strip_prefix("notify=") {
                command = parse_toml_string_array(value);
            }
        }
    }
    command
}

fn parse_toml_string_array(value: &str) -> Option<Vec<String>> {
    toml::from_str::<CodexNotifyConfig>(&format!("notify={value}"))
        .ok()
        .and_then(|config| config.notify)
        .filter(|values| !values.is_empty())
}

fn is_mimir_codex_notify(command: &[String]) -> bool {
    command.len() >= 3
        && Path::new(&command[0])
            .file_stem()
            .and_then(|value| value.to_str())
            == Some("mimir")
        && command[1..3] == ["internal", "codex-notify"]
}

fn mimir_cli_command(home: &Path) -> String {
    #[cfg(windows)]
    {
        return home
            .join(".mimir")
            .join("bin")
            .join("mimir.cmd")
            .to_string_lossy()
            .into_owned();
    }
    #[cfg(not(windows))]
    {
        let _ = home;
        "mimir".into()
    }
}

fn prepare_agent_skills(
    agent_id: &str,
    home: &Path,
    cwd: &Path,
    environment: &BTreeMap<String, String>,
) -> Result<PreparedSkills, String> {
    #[cfg(windows)]
    let executable = home.join(".mimir").join("bin").join("mimir.cmd");
    #[cfg(not(windows))]
    let executable = home.join(".mimir").join("bin").join("mimir");

    if !executable.is_file() {
        return Ok(PreparedSkills::default());
    }
    let output = Command::new(&executable)
        .args(["skills", "prepare", agent_id, "--json"])
        .current_dir(cwd)
        .envs(environment)
        .env("MIMIR_HOME", home.join(".mimir"))
        .output()
        .map_err(|error| format!("Could not prepare Mimir skills: {error}"))?;
    if !output.status.success() {
        let diagnostic = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if diagnostic.is_empty() {
            "Mimir skill preparation failed.".into()
        } else {
            format!("Mimir skill preparation failed: {diagnostic}")
        });
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("Mimir skill preparation returned invalid data: {error}"))
}

pub(crate) fn ensure_antigravity_mcp_config(home: &Path) -> Result<(), String> {
    // Antigravity uses a separate MCP file, not Gemini's settings.json.
    // The proxy inherits this Activity's MIMIR_MCP_URL from the CLI process.
    let path = home.join(".gemini/config/mcp_config.json");
    let mut config: Value = match fs::read(&path) {
        // A blank file has no settings to preserve. Do not treat other EOF
        // errors as empty: a partial JSON document must remain untouched.
        Ok(bytes)
            if bytes
                .iter()
                .all(|&byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n')) =>
        {
            serde_json::json!({})
        }
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
            format!(
                "Antigravity configuration is invalid at {}: {error}",
                path.display()
            )
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    let root = config.as_object_mut().ok_or_else(|| {
        format!(
            "Antigravity configuration at {} must contain a JSON object.",
            path.display()
        )
    })?;
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or("Antigravity mcpServers must contain a JSON object.")?;
    #[cfg(windows)]
    let command = home.join(".mimir/bin/mimir.cmd");
    #[cfg(not(windows))]
    let command = home.join(".mimir/bin/mimir");
    let command = command.to_string_lossy().into_owned();
    if let Some(existing) = servers.get(MIMIR_SERVER_ID) {
        if existing.get("command").and_then(Value::as_str) != Some(command.as_str())
            || existing.get("args") != Some(&serde_json::json!(["mcp-proxy"]))
        {
            return Err(format!(
                "Antigravity already has an unrelated '{MIMIR_SERVER_ID}' MCP server in {}.",
                path.display()
            ));
        }
        if existing.get("disabled").and_then(Value::as_bool) == Some(true) {
            return Err(format!(
                "Antigravity disables '{MIMIR_SERVER_ID}' in {}.",
                path.display()
            ));
        }
        // Preserve user options on the owned connection and avoid a needless write.
        return Ok(());
    }
    servers.insert(
        MIMIR_SERVER_ID.into(),
        serde_json::json!({
            "command": command,
            "args": ["mcp-proxy"],
        }),
    );
    write_json_atomic(&path, &config)
        .map_err(|error| format!("Could not update {}: {error}", path.display()))
}

pub(crate) fn ensure_gemini_mcp_config(
    home: &Path,
    environment: &BTreeMap<String, String>,
) -> Result<(), String> {
    let config_home = environment
        .get("GEMINI_CLI_HOME")
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("GEMINI_CLI_HOME").map(PathBuf::from))
        .map(|value| value.join(".gemini"))
        .unwrap_or_else(|| home.join(".gemini"));
    let path = config_home.join("settings.json");
    let mut settings = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).map_err(|error| {
            format!("Gemini settings are invalid at {}: {error}", path.display())
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Value::Object(serde_json::Map::new())
        }
        Err(error) => {
            return Err(format!(
                "Could not read Gemini settings at {}: {error}",
                path.display()
            ))
        }
    };
    let root = settings.as_object_mut().ok_or_else(|| {
        format!(
            "Gemini settings at {} must contain a JSON object.",
            path.display()
        )
    })?;

    if root
        .get("mcp")
        .and_then(Value::as_object)
        .and_then(|mcp| mcp.get("excluded"))
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items
                .iter()
                .any(|item| item.as_str() == Some(MIMIR_SERVER_ID))
        })
    {
        return Err(format!(
            "Gemini excludes the '{MIMIR_SERVER_ID}' MCP server in {}.",
            path.display()
        ));
    }

    let mcp_servers = root
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(serde_json::Map::new()))
        .as_object_mut()
        .ok_or_else(|| {
            format!(
                "Gemini mcpServers at {} must be a JSON object.",
                path.display()
            )
        })?;
    #[cfg(windows)]
    let command = home.join(".mimir").join("bin").join("mimir.cmd");
    #[cfg(not(windows))]
    let command = home.join(".mimir").join("bin").join("mimir");
    let command = command.to_string_lossy().into_owned();
    let desired = serde_json::json!({
        "command": command.clone(),
        "args": ["mcp-proxy"],
        "env": {
            "MIMIR_MCP_URL": "$MIMIR_MCP_URL"
        }
    });
    if let Some(existing) = mcp_servers.get(MIMIR_SERVER_ID) {
        let is_mimir_proxy = existing
            .get("args")
            .and_then(Value::as_array)
            .is_some_and(|args| args.len() == 1 && args[0].as_str() == Some("mcp-proxy"))
            && existing.get("command").and_then(Value::as_str) == Some(command.as_str());
        if !is_mimir_proxy {
            return Err(format!(
                "Gemini already has an unrelated '{MIMIR_SERVER_ID}' MCP server in {}.",
                path.display()
            ));
        }
    }
    mcp_servers.insert(MIMIR_SERVER_ID.into(), desired);

    if let Some(allowed) = root
        .get_mut("mcp")
        .and_then(Value::as_object_mut)
        .and_then(|mcp| mcp.get_mut("allowed"))
        .and_then(Value::as_array_mut)
    {
        if !allowed
            .iter()
            .any(|item| item.as_str() == Some(MIMIR_SERVER_ID))
        {
            allowed.push(Value::String(MIMIR_SERVER_ID.into()));
        }
    }
    write_json_atomic(&path, &settings).map_err(|error| {
        format!(
            "Could not update Gemini settings at {}: {error}",
            path.display()
        )
    })
}

pub(crate) fn login_shell_path_for_integrations() -> Option<OsString> {
    #[cfg(not(windows))]
    {
        let shell = default_shell_path();
        let inherited = std::env::var_os("PATH");
        cached_login_shell_path(&shell, inherited.as_deref())
            .ok()
            .or(inherited)
    }
    #[cfg(windows)]
    {
        std::env::var_os("PATH")
    }
}

pub fn detect_agents() -> Vec<DetectedAgent> {
    #[cfg(not(windows))]
    let search_path = {
        let shell = default_shell_path();
        let inherited = std::env::var_os("PATH");
        cached_login_shell_path(&shell, inherited.as_deref())
            .ok()
            .or(inherited)
    };
    #[cfg(windows)]
    let search_path: Option<OsString> = None;

    let catalog = agent_catalog();
    std::thread::scope(|scope| {
        let handles: Vec<_> = catalog
            .into_iter()
            .map(|definition| {
                let search_path = search_path.as_deref();
                scope.spawn(move || detect_agent_with_path(definition, search_path))
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("agent detection thread panicked"))
            .collect()
    })
}

fn detection_cache() -> &'static AgentDetectionCache {
    DETECTED_AGENTS.get_or_init(AgentDetectionCache::default)
}

fn cached_detect_agents() -> Vec<DetectedAgent> {
    detection_cache().cached_or_detect_with(detect_agents)
}

fn refresh_detected_agents() -> Vec<DetectedAgent> {
    #[cfg(not(windows))]
    {
        let shell = default_shell_path();
        let inherited = std::env::var_os("PATH");
        let _ = refresh_login_shell_path(&shell, inherited.as_deref());
    }
    detection_cache().refresh_with(detect_agents)
}

fn detected_agents_for_resolution(
    preset: &LauncherPreset,
    detect: impl FnOnce() -> Vec<DetectedAgent>,
) -> Vec<DetectedAgent> {
    // Terminal resolution only needs the configured/default shell. A custom
    // agent binary is already exact. Neither path should pay for unrelated
    // login-shell probes or `--version` processes.
    if preset.kind == LauncherKind::Terminal || preset.binary.is_some() {
        Vec::new()
    } else {
        detect()
    }
}

fn detect_agent_with_path(
    definition: AgentDefinition,
    search_path: Option<&OsStr>,
) -> DetectedAgent {
    #[cfg(not(windows))]
    let result = match search_path {
        Some(path) => find_executable_in_path(&definition.binary, path).ok_or_else(|| {
            format!(
                "'{}' was not found in the login-shell environment.",
                definition.binary
            )
        }),
        None => detect_binary(&definition.binary),
    };
    #[cfg(windows)]
    let result = {
        let _ = search_path;
        detect_binary(&definition.binary)
    };
    match result {
        Ok(path) => {
            let mut command = Command::new(&path);
            command.arg("--version");
            if let Some(search_path) = search_path {
                command.env("PATH", search_path);
            }
            let version = command
                .output()
                .ok()
                .filter(|output| output.status.success())
                .and_then(|output| {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    first_version(&format!("{stdout}\n{stderr}"))
                });
            DetectedAgent {
                definition,
                installed: true,
                binary_path: Some(path),
                version,
                diagnostic: None,
            }
        }
        Err(diagnostic) => DetectedAgent {
            definition,
            installed: false,
            binary_path: None,
            version: None,
            diagnostic: Some(diagnostic),
        },
    }
}

#[cfg(not(windows))]
fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(not(windows))]
fn find_executable_in_path(binary: &str, search_path: &OsStr) -> Option<String> {
    let binary_path = Path::new(binary);
    if binary_path.is_absolute() {
        return is_executable_file(binary_path).then(|| binary.to_string());
    }
    if binary_path.components().count() > 1 {
        return None;
    }
    for directory in std::env::split_paths(search_path) {
        if directory.as_os_str().is_empty() {
            continue;
        }
        let candidate = directory.join(binary);
        if candidate.is_absolute() && is_executable_file(&candidate) {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

pub(crate) fn detect_binary(binary: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        let output = Command::new("where.exe")
            .arg(binary)
            .output()
            .map_err(|error| format!("Could not run binary detection: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "'{binary}' was not found in the login-shell environment."
            ));
        }
        return absolute_binary_from_output(&String::from_utf8_lossy(&output.stdout)).ok_or_else(
            || format!("Detection for '{binary}' returned no absolute executable path."),
        );
    }

    #[cfg(not(windows))]
    {
        let shell = default_shell_path();
        let inherited = std::env::var_os("PATH");
        let search_path = cached_login_shell_path(&shell, inherited.as_deref())
            .ok()
            .or(inherited)
            .ok_or_else(|| format!("'{binary}' was not found in the login-shell environment."))?;
        find_executable_in_path(binary, &search_path)
            .ok_or_else(|| format!("'{binary}' was not found in the login-shell environment."))
    }
}

#[cfg(test)]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

#[cfg(any(test, windows))]
fn absolute_binary_from_output(value: &str) -> Option<String> {
    value
        .lines()
        .map(str::trim)
        .rfind(|line| Path::new(line).is_absolute())
        .map(str::to_string)
}

fn first_version(value: &str) -> Option<String> {
    value.split_whitespace().find_map(|word| {
        let trimmed = word.trim_matches(|character: char| {
            !(character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '+'))
        });
        let mut pieces = trimmed.split('.');
        let valid = pieces.by_ref().take(3).all(|piece| {
            !piece.is_empty() && piece.chars().all(|character| character.is_ascii_digit())
        });
        if valid && trimmed.matches('.').count() >= 2 {
            Some(trimmed.to_string())
        } else {
            None
        }
    })
}

fn pi_model_catalog_cache() -> &'static Mutex<Option<PiModelCatalog>> {
    PI_MODEL_CATALOG.get_or_init(|| Mutex::new(None))
}

pub fn parse_pi_models_output(stdout: &str) -> PiModelCatalog {
    let mut lines = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let mut found_header = false;
    let mut first_line = None;

    for line in &mut lines {
        if first_line.is_none() {
            first_line = Some(line);
        }
        let columns: Vec<&str> = line.split_whitespace().collect();
        if columns
            == [
                "provider", "model", "context", "max-out", "thinking", "images",
            ]
        {
            found_header = true;
            break;
        }
    }

    if !found_header {
        let diagnostic = first_line.map(|_| {
            "No authenticated Pi models found. Run `pi` and `/login`, or type a model ID.".into()
        });
        return PiModelCatalog {
            models: Vec::new(),
            diagnostic,
        };
    }

    let mut models = Vec::new();
    for line in lines {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 6 {
            continue;
        }
        let thinking_token = tokens[tokens.len() - 2];
        let images_token = tokens[tokens.len() - 1];
        if !matches!(thinking_token, "yes" | "no") || !matches!(images_token, "yes" | "no") {
            continue;
        }
        models.push(PiModelEntry {
            provider: tokens[0].to_string(),
            model: tokens[1..tokens.len() - 4].join(" "),
            context: tokens[tokens.len() - 4].to_string(),
            max_out: tokens[tokens.len() - 3].to_string(),
            thinking: thinking_token == "yes",
            images: images_token == "yes",
        });
    }

    PiModelCatalog {
        models,
        diagnostic: None,
    }
}

fn query_pi_models() -> PiModelCatalog {
    let pi_binary = cached_detect_agents()
        .into_iter()
        .find(|agent| agent.definition.id == "pi")
        .and_then(|agent| agent.binary_path)
        .or_else(|| detect_binary("pi").ok());
    let Some(binary_path) = pi_binary else {
        return PiModelCatalog {
            models: Vec::new(),
            diagnostic: Some("Pi is not installed.".into()),
        };
    };

    let mut command = Command::new(&binary_path);
    command.args([
        "--no-mcp",
        "--no-skills",
        "--no-prompt-templates",
        "--no-themes",
        "--no-context-files",
        "--list-models",
    ]);
    #[cfg(not(windows))]
    {
        let shell = default_shell_path();
        let inherited = std::env::var_os("PATH");
        if let Ok(path) = cached_login_shell_path(&shell, inherited.as_deref()) {
            command.env("PATH", path);
        }
    }
    match command.output() {
        Ok(output) if output.status.success() => {
            parse_pi_models_output(&String::from_utf8_lossy(&output.stdout))
        }
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            PiModelCatalog {
                models: Vec::new(),
                diagnostic: Some(if stderr.is_empty() {
                    "Could not list Pi models.".into()
                } else {
                    format!("Could not list Pi models: {stderr}")
                }),
            }
        }
        Err(error) => PiModelCatalog {
            models: Vec::new(),
            diagnostic: Some(format!("Could not run Pi model discovery: {error}")),
        },
    }
}

pub fn list_pi_models(refresh: bool) -> PiModelCatalog {
    let cache = pi_model_catalog_cache();
    if !refresh {
        let guard = cache.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(catalog) = guard.as_ref() {
            return catalog.clone();
        }
    }
    let catalog = query_pi_models();
    *cache.lock().unwrap_or_else(|error| error.into_inner()) = Some(catalog.clone());
    catalog
}

#[tauri::command]
pub async fn launcher_detect_agents() -> Result<Vec<DetectedAgent>, String> {
    // Opening/reloading launcher settings is the explicit refresh boundary, so
    // installing or removing an agent is visible without restarting Mimir.
    tauri::async_runtime::spawn_blocking(refresh_detected_agents)
        .await
        .map_err(|error| format!("Agent detection task failed: {error}"))
}

#[tauri::command]
pub async fn launcher_list_pi_models(refresh: Option<bool>) -> Result<PiModelCatalog, String> {
    tauri::async_runtime::spawn_blocking(move || list_pi_models(refresh.unwrap_or(false)))
        .await
        .map_err(|error| format!("Pi model discovery task failed: {error}"))
}

#[tauri::command]
pub fn launcher_load_config() -> Result<LauncherConfigResponse, String> {
    load_config(&launcher_config_path()?)
}

#[tauri::command]
pub fn launcher_save_config(presets: Vec<LauncherPreset>) -> Result<(), String> {
    save_config(&launcher_config_path()?, presets)
}

#[tauri::command]
pub async fn launcher_resolve(
    preset: LauncherPreset,
    workspace_path: Option<String>,
) -> Result<ResolvedLaunch, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let detected = detected_agents_for_resolution(&preset, cached_detect_agents);
        let home = dirs::home_dir()
            .ok_or_else(|| "Could not resolve the home directory for this launcher.".to_string())?;
        let shell = default_shell_path();
        resolve_launch(
            &preset,
            &detected,
            workspace_path.as_deref(),
            &home,
            &shell,
            DEFAULT_MIMIR_MCP_URL,
        )
    })
    .await
    .map_err(|error| format!("Launcher resolution task failed: {error}"))?
}

pub(crate) fn default_shell_path() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("COMSPEC")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("powershell.exe"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("SHELL")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/bin/sh"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn pi_model_output_parses_table_and_handles_unauthenticated_guidance() {
        let table = "\
provider      model                         context  max-out  thinking  images
google        gemini-3.1-pro-preview        1.0M     65.5K    yes       yes
openrouter    openai/gpt-5.4                400K     128K     yes       no
zai           glm-5.3                       1M       131.1K   no        no
";
        let parsed = parse_pi_models_output(table);
        assert_eq!(parsed.diagnostic, None);
        assert_eq!(
            parsed.models,
            vec![
                PiModelEntry {
                    provider: "google".into(),
                    model: "gemini-3.1-pro-preview".into(),
                    context: "1.0M".into(),
                    max_out: "65.5K".into(),
                    thinking: true,
                    images: true,
                },
                PiModelEntry {
                    provider: "openrouter".into(),
                    model: "openai/gpt-5.4".into(),
                    context: "400K".into(),
                    max_out: "128K".into(),
                    thinking: true,
                    images: false,
                },
                PiModelEntry {
                    provider: "zai".into(),
                    model: "glm-5.3".into(),
                    context: "1M".into(),
                    max_out: "131.1K".into(),
                    thinking: false,
                    images: false,
                },
            ]
        );

        let unauthenticated = parse_pi_models_output("No models available. Run /login first.\n");
        assert!(unauthenticated.models.is_empty());
        assert!(unauthenticated
            .diagnostic
            .as_deref()
            .is_some_and(|message| message.contains("No authenticated Pi models")));

        let empty = parse_pi_models_output("");
        assert!(empty.models.is_empty());
        assert_eq!(empty.diagnostic, None);
    }

    #[test]
    fn scratchpad_completion_preserves_explicit_claude_settings_and_user_hook() {
        let home = tempdir().unwrap();
        let mut environment = BTreeMap::from([(
            "MIMIR_SCRATCHPAD_PATH".into(),
            "/project/.mimir/scratchpad.md".into(),
        )]);
        let mut args = vec![
            "--settings={\"model\":\"custom\",\"fileSuggestion\":{\"type\":\"command\",\"command\":\"my-file-search\"}}".into(),
            "--permission-mode".into(), "default".into(),
        ];
        append_scratchpad_args(
            "claude",
            home.path(),
            home.path(),
            &mut environment,
            &mut args,
        )
        .unwrap();
        let settings: serde_json::Value =
            serde_json::from_str(args[0].strip_prefix("--settings=").unwrap()).unwrap();
        assert_eq!(settings["model"], "custom");
        assert_eq!(
            environment.get("MIMIR_CLAUDE_FILE_SUGGESTION").unwrap(),
            "my-file-search"
        );
        assert!(settings["fileSuggestion"]["command"]
            .as_str()
            .unwrap()
            .contains("mimir-file-suggestion.mjs"));
        assert_eq!(&args[1..3], &["--permission-mode", "default"]);
        assert!(!home.path().join(".claude/settings.json").exists());
    }

    #[test]
    fn scratchpad_binding_is_explicit_for_project_terminals_and_empty_for_global_launchers() {
        let home = tempdir().unwrap();
        let workspace = tempdir().unwrap();
        let custom = tempdir().unwrap();
        let mut preset = default_config()
            .presets
            .into_iter()
            .find(|preset| preset.kind == LauncherKind::Terminal)
            .unwrap();
        preset.env.insert(
            "MIMIR_SCRATCHPAD_PATH".into(),
            "/stale/project/scratchpad.md".into(),
        );
        for policy in [
            WorkingDirectory::Workspace,
            WorkingDirectory::Home,
            WorkingDirectory::Custom(custom.path().to_string_lossy().into_owned()),
        ] {
            let project_owned = matches!(&policy, WorkingDirectory::Workspace);
            preset.cwd = policy;
            let launch = resolve_launch(
                &preset,
                &[],
                Some(workspace.path().to_str().unwrap()),
                home.path(),
                Path::new("/bin/sh"),
                DEFAULT_MIMIR_MCP_URL,
            )
            .unwrap();
            let expected = if project_owned {
                crate::scratchpad::path_at(&workspace.path().canonicalize().unwrap())
                    .to_string_lossy()
                    .into_owned()
            } else {
                String::new()
            };
            assert_eq!(launch.env["MIMIR_SCRATCHPAD_PATH"], expected);
            assert!(!launch
                .args
                .iter()
                .any(|arg| arg == "--add-dir" || arg == "--include-directories"));
        }
        assert!(!home.path().join(".mimir/scratchpad.md").exists());
        assert!(!custom.path().join(".mimir/scratchpad.md").exists());
    }

    fn append_test_args(agent_id: &str, home: &Path, mcp_url: &str, args: &mut Vec<String>) {
        let mut env = BTreeMap::new();
        append_mimir_connection_args(
            agent_id,
            home,
            mcp_url,
            &mut env,
            &PreparedSkills::default(),
            args,
        )
        .unwrap();
    }

    #[test]
    fn defaults_are_small_real_and_valid() {
        let config = default_config();
        validate_config(&config).unwrap();
        assert_eq!(
            config
                .presets
                .iter()
                .map(|preset| preset.id.as_str())
                .collect::<Vec<_>>(),
            ["codex", "claude", "pi", "antigravity", "gemini", "terminal"]
        );
        assert!(config.presets.iter().all(|preset| preset.args.is_empty()));
    }

    #[test]
    fn configuration_round_trips_and_is_human_editable() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("nested").join("launchers.json");
        let defaults = default_config();

        save_config(&path, defaults.presets.clone()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let loaded = load_config(&path).unwrap();

        assert!(text.contains("\n  \"presets\": ["));
        assert_eq!(loaded.presets, defaults.presets);
        assert_eq!(loaded.diagnostic, None);
    }

    #[test]
    fn loading_existing_presets_does_not_restore_removed_defaults() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("launchers.json");
        let presets = vec![agent_preset("custom", "My Claude", "claude")];
        save_config(&path, presets.clone()).unwrap();
        assert_eq!(load_config(&path).unwrap().presets, presets);
        assert!(agent_catalog()
            .iter()
            .any(|agent| agent.id == "antigravity" && agent.binary == "agy"));
    }

    #[test]
    fn antigravity_launch_configures_exact_session_capture_without_guessing() {
        let home = tempdir().unwrap();
        let mut preset = agent_preset("antigravity", "Antigravity", "antigravity");
        preset.args = vec!["--effort".into(), "high".into()];
        let definition = agent_catalog()
            .into_iter()
            .find(|agent| agent.id == "antigravity")
            .unwrap();
        let detected = vec![DetectedAgent {
            definition,
            installed: true,
            binary_path: Some("/opt/bin/agy".into()),
            version: Some("1.5.26".into()),
            diagnostic: None,
        }];
        let launch = resolve_launch(
            &preset,
            &detected,
            Some(home.path().to_str().unwrap()),
            home.path(),
            Path::new("/bin/sh"),
            DEFAULT_MIMIR_MCP_URL,
        )
        .unwrap();
        assert_eq!(launch.command, "/opt/bin/agy");
        assert_eq!(
            launch.env.get("AGY_CLI_OSC7501").map(String::as_str),
            Some("on")
        );
        assert_eq!(
            launch.env.get("MIMIR_AGY_STATUS_LINE").map(String::as_str),
            Some("")
        );
        assert_eq!(launch.resume_strategy, ResumeStrategy::Antigravity);
        assert!(launch.cli_session_id.is_none());
        assert_eq!(&launch.args[..3], ["--effort", "high", "--settings"]);
        let settings: Value = serde_json::from_str(&launch.args[3]).unwrap();
        assert_eq!(
            settings["statusLine"],
            serde_json::json!({
                "type": "command",
                "command": mimir_agy_statusline_command(home.path()),
                "enabled": true,
                "padding": 0,
                "stack_with_default": true,
            })
        );
        assert!(home.path().join(".gemini/config/mcp_config.json").is_file());
        assert!(!home.path().join(".gemini/settings.json").exists());
        assert!(!home
            .path()
            .join(".gemini/antigravity-cli/settings.json")
            .exists());
    }

    #[test]
    fn antigravity_session_capture_preserves_user_statusline_and_settings_flags() {
        let home = tempdir().unwrap();
        let settings_path = home.path().join(".gemini/antigravity-cli/settings.json");
        let saved_settings = serde_json::json!({
            "theme": "tokyo",
            "statusLine": {
                "type": "command",
                "command": "~/.gemini/antigravity-cli/custom-sl.sh",
                "padding": 1,
                "enabled": true,
                "stack_with_default": false,
            }
        });
        write_json_atomic(&settings_path, &saved_settings).unwrap();
        let original_bytes = fs::read(&settings_path).unwrap();

        let mut preset = agent_preset("antigravity", "Antigravity", "antigravity");
        preset.binary = Some("agy".into());
        preset.args = vec![
            "--settings".into(),
            r#"{"modelProvider":"gemini","notifications":false}"#.into(),
        ];
        let launch = resolve_launch(
            &preset,
            &[],
            Some(home.path().to_str().unwrap()),
            home.path(),
            Path::new("/bin/sh"),
            DEFAULT_MIMIR_MCP_URL,
        )
        .unwrap();

        assert_eq!(
            launch.env.get("MIMIR_AGY_STATUS_LINE").map(String::as_str),
            Some("~/.gemini/antigravity-cli/custom-sl.sh")
        );
        assert_eq!(launch.args.len(), 2);
        assert_eq!(launch.args[0], "--settings");
        let merged: Value = serde_json::from_str(&launch.args[1]).unwrap();
        assert_eq!(merged["modelProvider"], "gemini");
        assert_eq!(merged["notifications"], false);
        assert_eq!(
            merged["statusLine"],
            serde_json::json!({
                "type": "command",
                "command": mimir_agy_statusline_command(home.path()),
                "padding": 1,
                "enabled": true,
                "stack_with_default": false,
            })
        );
        assert_eq!(fs::read(&settings_path).unwrap(), original_bytes);
    }

    #[test]
    fn antigravity_session_capture_ignores_disabled_user_statusline_and_reads_file_settings() {
        let home = tempdir().unwrap();
        let settings_path = home.path().join(".gemini/antigravity-cli/settings.json");
        write_json_atomic(
            &settings_path,
            &serde_json::json!({
                "statusLine": {
                    "type": "command",
                    "command": "~/disabled-sl.sh",
                    "enabled": false,
                    "stack_with_default": false,
                }
            }),
        )
        .unwrap();
        let override_file = home.path().join("session.json");
        fs::write(&override_file, "\u{feff}{\"agentMode\":\"plan\"}").unwrap();

        let mut preset = agent_preset("antigravity", "Antigravity", "antigravity");
        preset.binary = Some("agy".into());
        preset.args = vec!["--settings=session.json".into()];
        let launch = resolve_launch(
            &preset,
            &[],
            Some(home.path().to_str().unwrap()),
            home.path(),
            Path::new("/bin/sh"),
            DEFAULT_MIMIR_MCP_URL,
        )
        .unwrap();

        assert_eq!(launch.env["MIMIR_AGY_STATUS_LINE"], "");
        assert_eq!(launch.args.len(), 1);
        let raw = launch.args[0].strip_prefix("--settings=").unwrap();
        let merged: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(merged["agentMode"], "plan");
        assert_eq!(merged["statusLine"]["stack_with_default"], true);
        assert_eq!(merged["statusLine"]["padding"], 0);
        assert_eq!(
            merged["statusLine"]["command"],
            mimir_agy_statusline_command(home.path())
        );
    }

    #[test]
    fn antigravity_status_reporting_overrides_only_the_launch_environment() {
        let home = tempdir().unwrap();
        let settings_path = home.path().join(".gemini/antigravity-cli/settings.json");
        let settings = serde_json::json!({"title": {"enabled": false}});
        write_json_atomic(&settings_path, &settings).unwrap();
        let original_settings = fs::read(&settings_path).unwrap();
        let mut preset = agent_preset("agy-custom", "AGY", "antigravity");
        preset.binary = Some("agy".into());
        preset.env = BTreeMap::from([
            ("AGY_CLI_OSC7501".into(), "off".into()),
            ("AGY_CLI_OSC7501_MESSAGES".into(), "brief".into()),
            ("CUSTOM_SETTING".into(), "kept".into()),
        ]);
        let original_env = preset.env.clone();
        let launch = resolve_launch(
            &preset,
            &[],
            Some(home.path().to_str().unwrap()),
            home.path(),
            Path::new("/bin/sh"),
            DEFAULT_MIMIR_MCP_URL,
        )
        .unwrap();
        assert_eq!(launch.env["AGY_CLI_OSC7501"], "on");
        assert_eq!(launch.env["AGY_CLI_OSC7501_MESSAGES"], "brief");
        assert_eq!(launch.env["CUSTOM_SETTING"], "kept");
        assert!(!launch.env.contains_key("PI_PROGRAM_STATUS"));
        assert_eq!(preset.env, original_env);
        assert_eq!(fs::read(&settings_path).unwrap(), original_settings);
    }

    #[test]
    fn antigravity_connection_initializes_blank_configuration() {
        let home = tempdir().unwrap();
        let path = home.path().join(".gemini/config/mcp_config.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let executable = if cfg!(windows) { "mimir.cmd" } else { "mimir" };
        let expected = serde_json::json!({
            "mcpServers": {
                (MIMIR_SERVER_ID): {
                    "command": home.path().join(".mimir/bin").join(executable),
                    "args": ["mcp-proxy"],
                }
            }
        });
        for source in ["", " ", "\t\r\n  "] {
            fs::write(&path, source).unwrap();
            ensure_antigravity_mcp_config(home.path()).unwrap();
            let written = fs::read(&path).unwrap();
            let config: Value = serde_json::from_slice(&written).unwrap();
            assert_eq!(config, expected);
            ensure_antigravity_mcp_config(home.path()).unwrap();
            assert_eq!(fs::read(&path).unwrap(), written);
        }
    }

    #[test]
    fn antigravity_connection_preserves_unrelated_configuration_and_owned_options() {
        let home = tempdir().unwrap();
        let path = home.path().join(".gemini/config/mcp_config.json");
        let unrelated = serde_json::json!({"serverUrl": "https://example.com/mcp"});
        write_json_atomic(
            &path,
            &serde_json::json!({
                "custom": true, "mcpServers": {"other": unrelated}
            }),
        )
        .unwrap();
        ensure_antigravity_mcp_config(home.path()).unwrap();
        let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(config["custom"], true);
        assert_eq!(config["mcpServers"]["other"], unrelated);
        assert_eq!(
            config["mcpServers"][MIMIR_SERVER_ID]["args"],
            serde_json::json!(["mcp-proxy"])
        );
        // No saved Activity URL: each proxy must inherit its launching process's URL.
        assert!(config["mcpServers"][MIMIR_SERVER_ID].get("env").is_none());
        config["mcpServers"][MIMIR_SERVER_ID]["disabledTools"] =
            serde_json::json!(["mimir_propose"]);
        write_json_atomic(&path, &config).unwrap();
        let before = fs::read(&path).unwrap();
        ensure_antigravity_mcp_config(home.path()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn antigravity_connection_rejects_conflicts_and_invalid_config_without_writes() {
        let home = tempdir().unwrap();
        let path = home.path().join(".gemini/config/mcp_config.json");
        for source in [
            "{bad",
            "{",
            "\0",
            "\u{000b}",
            "null",
            "[]",
            r#"{"mcpServers":"#,
            r#"{"mcpServers":[]}"#,
            r#"{"mcpServers":{"mimir_workbench":{"serverUrl":"https://example.com/mcp"}}}"#,
        ] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, source).unwrap();
            assert!(ensure_antigravity_mcp_config(home.path()).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), source);
        }
        fs::remove_file(&path).unwrap();
        ensure_antigravity_mcp_config(home.path()).unwrap();
        let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        config["mcpServers"][MIMIR_SERVER_ID]["disabled"] = true.into();
        write_json_atomic(&path, &config).unwrap();
        assert!(ensure_antigravity_mcp_config(home.path())
            .unwrap_err()
            .contains("disables"));
    }

    #[test]
    fn missing_configuration_materializes_hackable_defaults() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("nested").join("launchers.json");

        let loaded = load_config(&path).unwrap();

        assert_eq!(loaded.presets, default_config().presets);
        let written: LauncherConfig =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(written, default_config());
    }

    #[test]
    fn version_one_presets_without_visibility_remain_enabled() {
        let config: LauncherConfig = serde_json::from_value(serde_json::json!({
            "version": 1,
            "presets": [{
                "id": "codex",
                "title": "Codex",
                "kind": "agent",
                "agentId": "codex",
                "args": [],
                "env": {},
                "cwd": { "mode": "workspace" }
            }]
        }))
        .unwrap();

        assert!(config.presets[0].enabled);
    }

    #[test]
    fn corrupt_configuration_is_quarantined_and_defaults_recover() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("launchers.json");
        std::fs::write(&path, b"{broken").unwrap();

        let loaded = load_config(&path).unwrap();

        assert_eq!(loaded.presets, default_config().presets);
        assert!(loaded.diagnostic.unwrap().contains("moved"));
        assert_eq!(
            serde_json::from_slice::<LauncherConfig>(&std::fs::read(&path).unwrap()).unwrap(),
            default_config()
        );
        assert!(std::fs::read_dir(directory.path())
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".corrupt-")));
    }

    #[test]
    fn validation_rejects_ambiguous_or_unsafe_presets() {
        let mut config = default_config();
        config.presets.push(config.presets[0].clone());
        assert!(validate_config(&config).unwrap_err().contains("duplicate"));

        let mut config = default_config();
        config.presets[0].args.push("bad\0arg".into());
        assert!(validate_config(&config).unwrap_err().contains("NUL"));

        let mut config = default_config();
        config.presets[0].env.insert("BAD=KEY".into(), "x".into());
        assert!(validate_config(&config)
            .unwrap_err()
            .contains("environment"));

        let mut config = default_config();
        config.presets[0].binary = Some(" ".into());
        assert!(validate_config(&config).unwrap_err().contains("binary"));
    }

    #[test]
    fn parses_login_shell_noise_and_versions() {
        assert_eq!(
            absolute_binary_from_output(
                "profile says hello\nnot/a/path\n/opt/homebrew/bin/codex\n"
            ),
            Some("/opt/homebrew/bin/codex".into())
        );
        assert_eq!(first_version("codex-cli 0.101.2\n"), Some("0.101.2".into()));
        assert_eq!(shell_quote("not'valid"), "'not'\"'\"'valid'");
    }

    #[cfg(unix)]
    fn write_executable(path: &Path, source: &str) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, source).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn desktop_launch_finds_node_for_skills_and_agent_through_login_shell() {
        let home = tempdir().unwrap();
        let bin = home.path().join(".mimir/bin");
        let runtime = home.path().join("runtime with spaces");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&runtime).unwrap();
        write_executable(&bin.join("mimir"), "#!/usr/bin/env node\n");
        let agent = home.path().join("codex");
        write_executable(&agent, "#!/usr/bin/env node\n");
        write_executable(
            &runtime.join("node"),
            "#!/bin/sh\ncase \"$1\" in\n*/mimir) printf '{}\\n';;\n*) printf 'agent started\\n';;\nesac\n",
        );
        let shell = home.path().join("login-shell");
        write_executable(
            &shell,
            &format!(
                "#!/bin/sh\nprintf 'profile output\\n'\nexport PATH={}\n/bin/sh -c \"$2\"\nresult=$?\nprintf 'logout output\\n'\nexit \"$result\"\n",
                shell_quote(runtime.to_str().unwrap())
            ),
        );
        let sparse_env = BTreeMap::from([("PATH".into(), bin.to_string_lossy().into_owned())]);
        assert!(prepare_agent_skills("codex", home.path(), home.path(), &sparse_env).is_err());
        assert_eq!(
            login_shell_path(&shell, Some(bin.as_os_str())).unwrap(),
            runtime.as_os_str()
        );

        let mut preset = default_config().presets[0].clone();
        preset.binary = Some(agent.to_string_lossy().into_owned());
        preset.cwd = WorkingDirectory::Home;
        let launch = resolve_launch(
            &preset,
            &[],
            None,
            home.path(),
            &shell,
            DEFAULT_MIMIR_MCP_URL,
        )
        .unwrap();
        assert_eq!(
            std::env::split_paths(launch.env.get("PATH").unwrap()).collect::<Vec<_>>(),
            vec![bin, runtime]
        );
        let child = Command::new(&launch.command)
            .args(&launch.args)
            .envs(&launch.env)
            .current_dir(&launch.cwd)
            .output()
            .unwrap();
        assert!(child.status.success());
        assert_eq!(child.stdout, b"agent started\n");
    }

    #[test]
    fn explicit_path_and_terminal_path_do_not_require_a_login_shell() {
        let home = tempdir().unwrap();
        let inherited = home.path().join("inherited bin");
        let explicit = home.path().join("explicit bin");
        let missing_shell = home.path().join("missing-shell");
        let mut preset = default_config().presets[0].clone();
        preset
            .env
            .insert("PATH".into(), explicit.to_string_lossy().into_owned());
        let path = launcher_path(
            &preset,
            home.path(),
            &missing_shell,
            Some(inherited.as_os_str()),
        )
        .unwrap();
        assert_eq!(
            std::env::split_paths(&path).collect::<Vec<_>>(),
            vec![home.path().join(".mimir/bin"), explicit]
        );

        preset.env.clear();
        preset.kind = LauncherKind::Terminal;
        let path = launcher_path(
            &preset,
            home.path(),
            &missing_shell,
            Some(inherited.as_os_str()),
        )
        .unwrap();
        assert_eq!(
            std::env::split_paths(&path).collect::<Vec<_>>(),
            vec![home.path().join(".mimir/bin"), inherited]
        );
    }

    #[cfg(unix)]
    #[test]
    fn login_shell_path_rejects_failed_or_incomplete_output() {
        let home = tempdir().unwrap();
        let shell = home.path().join("login-shell");
        for source in [
            "#!/bin/sh\nexit 1\n",
            "#!/bin/sh\nprintf 'profile output\\n'\n",
            "#!/bin/sh\nprintf '\\0/missing-end'\n",
            "#!/bin/sh\nprintf '\\0\\n\\0'\n",
            "#!/bin/sh\nprintf '\\0/valid/path\\n\\0'; exit 1\n",
        ] {
            write_executable(&shell, source);
            assert!(login_shell_path(&shell, Some(OsStr::new("/usr/bin:/bin"))).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn cached_login_shell_path_runs_shell_once_and_refresh_updates_it() {
        let home = tempdir().unwrap();
        let counter = home.path().join("invocations");
        let first_dir = home.path().join("first-bin");
        let second_dir = home.path().join("second-bin");
        fs::create_dir_all(&first_dir).unwrap();
        fs::create_dir_all(&second_dir).unwrap();
        let shell = home.path().join("counting-shell");
        write_executable(
            &shell,
            &format!(
                "#!/bin/sh\nprintf 'x' >> {}\nexport PATH={}\n/bin/sh -c \"$2\"\n",
                shell_quote(counter.to_str().unwrap()),
                shell_quote(first_dir.to_str().unwrap()),
            ),
        );

        let first = cached_login_shell_path(&shell, Some(OsStr::new("/usr/bin"))).unwrap();
        let second = cached_login_shell_path(&shell, Some(OsStr::new("/usr/bin"))).unwrap();
        assert_eq!(first, first_dir.as_os_str());
        assert_eq!(second, first_dir.as_os_str());
        assert_eq!(fs::read_to_string(&counter).unwrap().len(), 1);

        write_executable(
            &shell,
            &format!(
                "#!/bin/sh\nprintf 'x' >> {}\nexport PATH={}\n/bin/sh -c \"$2\"\n",
                shell_quote(counter.to_str().unwrap()),
                shell_quote(second_dir.to_str().unwrap()),
            ),
        );
        let refreshed = refresh_login_shell_path(&shell, Some(OsStr::new("/usr/bin"))).unwrap();
        assert_eq!(refreshed, second_dir.as_os_str());
        assert_eq!(
            cached_login_shell_path(&shell, Some(OsStr::new("/usr/bin"))).unwrap(),
            second_dir.as_os_str()
        );
        assert_eq!(fs::read_to_string(&counter).unwrap().len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn find_executable_in_path_respects_order_symlinks_and_permissions() {
        use std::os::unix::fs::symlink;

        let temp = tempdir().unwrap();
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();

        // Non-executable file in first should be skipped in favor of executable in second.
        fs::write(first.join("tool"), "#!/bin/sh\n").unwrap();
        let real_tool = second.join("tool-real");
        write_executable(&real_tool, "#!/bin/sh\n");
        symlink(&real_tool, second.join("tool")).unwrap();

        let joined = std::env::join_paths([&first, &second]).unwrap();
        assert_eq!(
            find_executable_in_path("tool", &joined).as_deref(),
            Some(second.join("tool").to_string_lossy().as_ref())
        );
        assert_eq!(find_executable_in_path("missing-tool", &joined), None);
    }

    #[test]
    fn resolves_exact_argv_and_workspace_without_shell_strings() {
        let directory = tempdir().unwrap();
        let preset = LauncherPreset {
            args: vec!["--model".into(), "gpt 5".into()],
            env: BTreeMap::from([("MIMIR_TEST".into(), "hello world".into())]),
            ..default_config().presets[0].clone()
        };
        let detected = vec![DetectedAgent {
            definition: agent_catalog()[0].clone(),
            installed: true,
            binary_path: Some("/opt/bin/codex".into()),
            version: None,
            diagnostic: None,
        }];

        let launch = resolve_launch(
            &preset,
            &detected,
            Some(directory.path().to_str().unwrap()),
            directory.path(),
            Path::new("/bin/sh"),
            "http://127.0.0.1:29999/mcp",
        )
        .unwrap();

        assert_eq!(launch.command, "/opt/bin/codex");
        assert_eq!(
            launch.args,
            [
                "--model",
                "gpt 5",
                "-c",
                r#"mcp_servers.mimir_workbench.url="http://127.0.0.1:29999/mcp""#,
                "-c",
                r#"notify=["mimir","internal","codex-notify"]"#,
                "-c",
                r#"tui.terminal_title=["app-name","status","activity"]"#,
            ]
        );
        assert_eq!(launch.cwd, directory.path().to_string_lossy());
        assert_eq!(launch.resume_strategy, ResumeStrategy::Codex);
        assert_eq!(
            launch.env.get("MIMIR_MCP_URL").map(String::as_str),
            Some("http://127.0.0.1:29999/mcp")
        );
    }

    #[test]
    fn supported_agents_create_exact_session_identity_without_latest_fallbacks() {
        let directory = tempdir().unwrap();
        for agent_id in ["claude", "pi", "gemini"] {
            let preset = LauncherPreset {
                id: format!("{agent_id}-exact"),
                title: agent_id.into(),
                kind: LauncherKind::Agent,
                enabled: true,
                agent_id: Some(agent_id.into()),
                binary: Some("/bin/sh".into()),
                args: Vec::new(),
                env: BTreeMap::new(),
                cwd: WorkingDirectory::Workspace,
            };
            let launch = resolve_launch(
                &preset,
                &[],
                Some(directory.path().to_str().unwrap()),
                directory.path(),
                Path::new("/bin/sh"),
                DEFAULT_MIMIR_MCP_URL,
            )
            .unwrap();
            assert_eq!(
                launch.env.get("PI_PROGRAM_STATUS").map(String::as_str),
                (agent_id == "pi").then_some("1")
            );
            assert!(!launch.env.contains_key("AGY_CLI_OSC7501"));
            let session_id = launch.cli_session_id.as_deref().unwrap();
            assert!(Uuid::parse_str(session_id).is_ok());
            assert!(launch
                .args
                .windows(2)
                .any(|pair| pair == ["--session-id", session_id]));
            assert!(!launch
                .args
                .iter()
                .any(|arg| { matches!(arg.as_str(), "latest" | "--last" | "--continue") }));
        }
    }

    #[test]
    fn pi_status_reporting_is_a_launch_override_without_changing_the_preset() {
        let directory = tempdir().unwrap();
        let preset = LauncherPreset {
            binary: Some("/bin/sh".into()),
            env: BTreeMap::from([("PI_PROGRAM_STATUS".into(), "0".into())]),
            ..default_config()
                .presets
                .into_iter()
                .find(|preset| preset.agent_id.as_deref() == Some("pi"))
                .unwrap()
        };
        let launch = resolve_launch(
            &preset,
            &[],
            Some(directory.path().to_str().unwrap()),
            directory.path(),
            Path::new("/bin/sh"),
            DEFAULT_MIMIR_MCP_URL,
        )
        .unwrap();
        assert_eq!(
            launch.env.get("PI_PROGRAM_STATUS").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            preset.env.get("PI_PROGRAM_STATUS").map(String::as_str),
            Some("0")
        );
    }

    #[test]
    fn named_pi_presets_keep_independent_launch_options_with_one_binary() {
        let directory = tempdir().unwrap();
        let presets = [
            ("review", "provider/review", "high"),
            ("draft", "provider/draft", "low"),
        ]
        .map(|(name, model, thinking)| LauncherPreset {
            id: format!("pi-{name}"),
            title: format!("Pi {name}"),
            kind: LauncherKind::Agent,
            enabled: true,
            agent_id: Some("pi".into()),
            binary: Some("/bin/sh".into()),
            args: vec![
                "--model".into(),
                model.into(),
                "--thinking".into(),
                thinking.into(),
            ],
            env: BTreeMap::from([("PI_OFFLINE".into(), "1".into())]),
            cwd: WorkingDirectory::Workspace,
        });
        let config_path = directory.path().join("launchers.json");
        save_config(&config_path, presets.to_vec()).unwrap();
        let loaded = load_config(&config_path).unwrap();
        assert_eq!(loaded.presets, presets);
        let launches = loaded
            .presets
            .iter()
            .map(|preset| {
                let launch = resolve_launch(
                    preset,
                    &[],
                    Some(directory.path().to_str().unwrap()),
                    directory.path(),
                    Path::new("/bin/sh"),
                    DEFAULT_MIMIR_MCP_URL,
                )
                .unwrap();
                assert!(launch.args.starts_with(&preset.args));
                assert_eq!(launch.preset_id, preset.id);
                assert_eq!(launch.title, preset.title);
                assert_eq!(launch.env.get("PI_OFFLINE").map(String::as_str), Some("1"));
                launch
            })
            .collect::<Vec<_>>();
        assert_eq!(launches[0].command, launches[1].command);
        assert_ne!(launches[0].cli_session_id, launches[1].cli_session_id);
    }

    #[test]
    fn explicit_session_identity_is_validated_and_never_ambiguous() {
        let id = "11111111-1111-4111-8111-111111111111";
        let mut exact = vec![format!("--session-id={id}")];
        assert_eq!(
            prepare_cli_session_id("claude", &mut exact)
                .unwrap()
                .as_deref(),
            Some(id)
        );
        assert_eq!(exact, [format!("--session-id={id}")]);

        assert!(
            prepare_cli_session_id("pi", &mut vec!["--session-id".into()])
                .unwrap_err()
                .contains("requires")
        );
        assert!(prepare_cli_session_id(
            "gemini",
            &mut vec![
                "--session-id".into(),
                id.into(),
                format!("--session-id={id}")
            ],
        )
        .unwrap_err()
        .contains("at most once"));
    }

    #[test]
    fn codex_capture_forwards_the_users_existing_notify_command() {
        let home = tempdir().unwrap();
        let config_dir = home.path().join(".codex");
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(
            config_dir.join("config.toml"),
            r#"notify = ["/opt/user-notify", "turn-ended"]"#,
        )
        .unwrap();
        let mut args = Vec::new();

        append_test_args("codex", home.path(), DEFAULT_MIMIR_MCP_URL, &mut args);

        let notify = args
            .windows(2)
            .find(|pair| pair[0] == "-c" && pair[1].starts_with("notify="))
            .map(|pair| pair[1].as_str())
            .unwrap();
        assert!(notify.contains("codex-notify"));
        assert!(notify.contains("--forward-json"));
        assert!(notify.contains("/opt/user-notify"));
    }

    #[test]
    fn terminal_and_exact_binary_resolution_run_zero_agent_probes() {
        let mut terminal_probes = 0;
        let terminal = default_config()
            .presets
            .into_iter()
            .find(|preset| preset.kind == LauncherKind::Terminal)
            .unwrap();
        let detected = detected_agents_for_resolution(&terminal, || {
            terminal_probes += 1;
            detect_agents()
        });
        assert!(detected.is_empty());
        assert_eq!(terminal_probes, 0);

        let mut exact_agent = default_config().presets[0].clone();
        exact_agent.binary = Some("/opt/bin/codex".into());
        let mut exact_probes = 0;
        let detected = detected_agents_for_resolution(&exact_agent, || {
            exact_probes += 1;
            detect_agents()
        });
        assert!(detected.is_empty());
        assert_eq!(exact_probes, 0);
    }

    #[cfg(unix)]
    #[test]
    fn exact_binary_paths_fail_precisely_without_running_a_probe() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempdir().unwrap();
        let mut preset = default_config().presets[0].clone();
        let binary = directory.path().join("custom-codex");
        preset.binary = Some(binary.to_string_lossy().into_owned());

        let missing = resolve_launch(
            &preset,
            &[],
            Some(directory.path().to_str().unwrap()),
            directory.path(),
            Path::new("/bin/sh"),
            DEFAULT_MIMIR_MCP_URL,
        )
        .unwrap_err();
        assert!(missing.contains("unavailable"));

        std::fs::write(&binary, b"#!/bin/sh\n").unwrap();
        let not_executable = resolve_launch(
            &preset,
            &[],
            Some(directory.path().to_str().unwrap()),
            directory.path(),
            Path::new("/bin/sh"),
            DEFAULT_MIMIR_MCP_URL,
        )
        .unwrap_err();
        assert!(not_executable.contains("not executable"));

        let mut permissions = std::fs::metadata(&binary).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&binary, permissions).unwrap();
        let resolved = resolve_launch(
            &preset,
            &[],
            Some(directory.path().to_str().unwrap()),
            directory.path(),
            Path::new("/bin/sh"),
            DEFAULT_MIMIR_MCP_URL,
        )
        .unwrap();
        assert_eq!(resolved.command, binary.to_string_lossy());
    }

    #[test]
    fn detected_agent_resolution_requests_the_shared_catalog_once() {
        let agent = default_config().presets[0].clone();
        let mut probes = 0;
        let detected = detected_agents_for_resolution(&agent, || {
            probes += 1;
            vec![DetectedAgent {
                definition: agent_catalog()[0].clone(),
                installed: true,
                binary_path: Some("/opt/bin/codex".into()),
                version: None,
                diagnostic: None,
            }]
        });

        assert_eq!(probes, 1);
        assert_eq!(detected[0].binary_path.as_deref(), Some("/opt/bin/codex"));
    }

    #[test]
    fn detection_cache_reuses_launch_data_but_explicit_refresh_updates_it() {
        let cache = AgentDetectionCache::default();
        let definition = agent_catalog()[0].clone();
        let old = DetectedAgent {
            definition: definition.clone(),
            installed: true,
            binary_path: Some("/old/codex".into()),
            version: Some("1.0.0".into()),
            diagnostic: None,
        };
        let new = DetectedAgent {
            definition,
            installed: true,
            binary_path: Some("/new/codex".into()),
            version: Some("2.0.0".into()),
            diagnostic: None,
        };
        let mut probes = 0;

        let first = cache.cached_or_detect_with(|| {
            probes += 1;
            vec![old.clone()]
        });
        let reused = cache.cached_or_detect_with(|| {
            probes += 1;
            Vec::new()
        });
        let refreshed = cache.refresh_with(|| {
            probes += 1;
            vec![new.clone()]
        });
        let reused_refresh = cache.cached_or_detect_with(|| {
            probes += 1;
            Vec::new()
        });

        assert_eq!(first[0].binary_path.as_deref(), Some("/old/codex"));
        assert_eq!(reused[0].binary_path.as_deref(), Some("/old/codex"));
        assert_eq!(refreshed[0].binary_path.as_deref(), Some("/new/codex"));
        assert_eq!(reused_refresh[0].version.as_deref(), Some("2.0.0"));
        assert_eq!(probes, 2);
    }

    #[test]
    fn reports_missing_workspace_and_missing_agent_precisely() {
        let preset = default_config().presets[0].clone();
        let error = resolve_launch(
            &preset,
            &[],
            None,
            Path::new("/"),
            Path::new("/bin/sh"),
            DEFAULT_MIMIR_MCP_URL,
        )
        .unwrap_err();
        assert!(error.contains("open workspace"));

        let directory = tempdir().unwrap();
        let error = resolve_launch(
            &preset,
            &[],
            Some(directory.path().to_str().unwrap()),
            directory.path(),
            Path::new("/bin/sh"),
            DEFAULT_MIMIR_MCP_URL,
        )
        .unwrap_err();
        assert!(error.contains("no result"));
    }

    #[test]
    fn every_builtin_agent_connects_to_the_mimir_capability_spine() {
        let home = Path::new("/Users/mimir");
        let mcp_url = "http://127.0.0.1:29999/mcp";

        let mut codex = Vec::new();
        append_test_args("codex", home, mcp_url, &mut codex);
        assert_eq!(
            codex,
            [
                "-c",
                r#"mcp_servers.mimir_workbench.url="http://127.0.0.1:29999/mcp""#,
                "-c",
                r#"notify=["mimir","internal","codex-notify"]"#,
                "-c",
                r#"tui.terminal_title=["app-name","status","activity"]"#
            ]
        );

        let mut claude = Vec::new();
        append_test_args("claude", home, mcp_url, &mut claude);
        assert_eq!(
            claude,
            [
                "--mcp-config",
                r#"{"mcpServers":{"mimir_workbench":{"type":"http","url":"http://127.0.0.1:29999/mcp"}}}"#
            ]
        );

        let mut pi = Vec::new();
        append_test_args("pi", home, mcp_url, &mut pi);
        assert_eq!(pi, ["--extension", "/Users/mimir/.mimir/pi/mimir-tools.ts"]);

        let gemini_home = tempdir().unwrap();
        let mut gemini = Vec::new();
        append_test_args("gemini", gemini_home.path(), mcp_url, &mut gemini);
        assert!(gemini.is_empty());
        let gemini_settings: Value = serde_json::from_slice(
            &fs::read(gemini_home.path().join(".gemini").join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            gemini_settings["mcpServers"][MIMIR_SERVER_ID]["args"],
            serde_json::json!(["mcp-proxy"])
        );

        append_test_args("codex", home, mcp_url, &mut codex);
        append_test_args("claude", home, mcp_url, &mut claude);
        append_test_args("pi", home, mcp_url, &mut pi);
        append_test_args("gemini", gemini_home.path(), mcp_url, &mut gemini);
        assert_eq!(codex.len(), 6);
        assert_eq!(claude.len(), 2);
        assert_eq!(pi.len(), 2);
    }

    #[test]
    fn preconfigured_connection_flags_are_preserved_without_duplicate_injection() {
        let home = Path::new("/Users/mimir");
        let mcp_url = "http://127.0.0.1:29999/mcp";

        let mut codex = vec![
            "--full-auto".into(),
            "-c".into(),
            r#"mcp_servers.mimir_workbench.url="http://custom.example/mcp""#.into(),
        ];
        let mut claude = vec![
            "--dangerously-skip-permissions".into(),
            format!(
                "--mcp-config={}",
                serde_json::json!({
                    "mcpServers": {
                        (MIMIR_SERVER_ID): {
                            "type": "http",
                            "url": "http://custom.example/mcp"
                        }
                    }
                })
            ),
        ];
        let mut pi = vec![
            "--model".into(),
            "anthropic/claude-sonnet-4".into(),
            "--extension".into(),
            "/Users/mimir/.mimir/pi/mimir-tools.ts".into(),
        ];
        let expected_claude = claude.clone();
        let expected_pi = pi.clone();

        append_test_args("codex", home, mcp_url, &mut codex);
        append_test_args("claude", home, mcp_url, &mut claude);
        append_test_args("pi", home, mcp_url, &mut pi);

        assert_eq!(
            codex,
            [
                "--full-auto",
                "-c",
                r#"mcp_servers.mimir_workbench.url="http://custom.example/mcp""#,
                "-c",
                r#"notify=["mimir","internal","codex-notify"]"#,
                "-c",
                r#"tui.terminal_title=["app-name","status","activity"]"#,
            ]
        );
        assert_eq!(claude, expected_claude);
        assert_eq!(pi, expected_pi);
    }

    #[test]
    fn claude_keeps_unrelated_mcp_config_and_adds_mimir_separately() {
        let mut args = vec!["--mcp-config=/tmp/user-servers.json".into()];

        append_test_args(
            "claude",
            Path::new("/Users/mimir"),
            "http://127.0.0.1:29999/mcp",
            &mut args,
        );

        assert_eq!(args[0], "--mcp-config=/tmp/user-servers.json");
        assert_eq!(args[1], "--mcp-config");
        assert!(args[2].contains(MIMIR_SERVER_ID));
    }

    #[test]
    fn codex_connection_ignores_unrelated_stdio_servers() {
        let mut args = vec![
            "-c".into(),
            r#"mcp_servers.other.command="other-server""#.into(),
        ];

        append_test_args(
            "codex",
            Path::new("/Users/mimir"),
            "http://127.0.0.1:29999/mcp",
            &mut args,
        );

        assert_eq!(
            args,
            [
                "-c",
                r#"mcp_servers.other.command="other-server""#,
                "-c",
                r#"mcp_servers.mimir_workbench.url="http://127.0.0.1:29999/mcp""#,
                "-c",
                r#"notify=["mimir","internal","codex-notify"]"#,
                "-c",
                r#"tui.terminal_title=["app-name","status","activity"]"#,
            ]
        );
    }

    #[test]
    fn claude_and_pi_receive_only_the_native_skill_paths_they_support() {
        let home = Path::new("/Users/mimir");
        let skills = PreparedSkills {
            claude_root: Some("/tmp/mimir-claude".into()),
            project_skill_files: vec!["/tmp/project/release/SKILL.md".into()],
        };
        let mut claude = Vec::new();
        let mut claude_env = BTreeMap::new();
        append_mimir_connection_args(
            "claude",
            home,
            DEFAULT_MIMIR_MCP_URL,
            &mut claude_env,
            &skills,
            &mut claude,
        )
        .unwrap();
        assert!(claude.ends_with(&["--add-dir".into(), "/tmp/mimir-claude".into()]));

        let mut pi = Vec::new();
        let mut pi_env = BTreeMap::new();
        append_mimir_connection_args(
            "pi",
            home,
            DEFAULT_MIMIR_MCP_URL,
            &mut pi_env,
            &skills,
            &mut pi,
        )
        .unwrap();
        assert!(pi.ends_with(&["--skill".into(), "/tmp/project/release/SKILL.md".into()]));
    }

    #[test]
    fn codex_and_claude_adapt_to_global_stdio_mimir_config_without_duplication() {
        let home = tempdir().unwrap();
        let mimir_cmd = crate::external_integrations::mimir_executable_path(home.path());
        fs::create_dir_all(home.path().join(".codex")).unwrap();
        fs::write(
            home.path().join(".codex/config.toml"),
            format!(
                "[mcp_servers.{MIMIR_SERVER_ID}]\ncommand = {}\nargs = [\"mcp-proxy\"]\n",
                serde_json::to_string(&mimir_cmd.to_string_lossy()).unwrap()
            ),
        )
        .unwrap();

        let mut codex_args = Vec::new();
        let mut codex_env = BTreeMap::new();
        append_mimir_connection_args(
            "codex",
            home.path(),
            "http://127.0.0.1:29999/mcp",
            &mut codex_env,
            &PreparedSkills::default(),
            &mut codex_args,
        )
        .unwrap();
        assert!(codex_args.contains(&format!(
            r#"mcp_servers.{MIMIR_SERVER_ID}.env.MIMIR_MCP_URL="http://127.0.0.1:29999/mcp""#
        )));
        assert!(!codex_args
            .iter()
            .any(|arg| arg.contains(&format!("mcp_servers.{MIMIR_SERVER_ID}.url"))));

        fs::write(
            home.path().join(".claude.json"),
            serde_json::json!({
                "mcpServers": {
                    (MIMIR_SERVER_ID): {
                        "type": "stdio",
                        "command": mimir_cmd.to_string_lossy(),
                        "args": ["mcp-proxy"],
                        "env": {}
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        let mut claude_args = Vec::new();
        let mut claude_env = BTreeMap::new();
        append_mimir_connection_args(
            "claude",
            home.path(),
            "http://127.0.0.1:29999/mcp",
            &mut claude_env,
            &PreparedSkills::default(),
            &mut claude_args,
        )
        .unwrap();
        assert!(!claude_args.iter().any(|arg| arg == "--mcp-config"));
        assert_eq!(
            claude_env
                .get("MIMIR_CLAUDE_GLOBAL_MCP")
                .map(String::as_str),
            Some("1")
        );
    }

    #[test]
    fn gemini_config_adds_only_the_owned_stdio_proxy() {
        let home = tempdir().unwrap();
        let gemini_cli_home = home.path().join("gemini-config");
        let gemini_home = gemini_cli_home.join(".gemini");
        fs::create_dir_all(&gemini_home).unwrap();
        fs::write(
            gemini_home.join("settings.json"),
            serde_json::to_vec(&serde_json::json!({
                "theme": "user-choice",
                "mcp": { "allowed": ["existing"] },
                "mcpServers": {
                    "existing": { "command": "existing-server" }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        let environment = BTreeMap::from([(
            "GEMINI_CLI_HOME".into(),
            gemini_cli_home.to_string_lossy().into_owned(),
        )]);

        ensure_gemini_mcp_config(home.path(), &environment).unwrap();

        let mut settings: Value =
            serde_json::from_slice(&fs::read(gemini_home.join("settings.json")).unwrap()).unwrap();
        assert_eq!(settings["theme"], "user-choice");
        assert_eq!(
            settings["mcpServers"][MIMIR_SERVER_ID]["args"],
            serde_json::json!(["mcp-proxy"])
        );
        assert_eq!(
            settings["mcp"]["allowed"],
            serde_json::json!(["existing", MIMIR_SERVER_ID])
        );

        settings["mcpServers"][MIMIR_SERVER_ID] = serde_json::json!({
            "command": "/opt/unrelated",
            "args": ["mcp-proxy"]
        });
        fs::write(
            gemini_home.join("settings.json"),
            serde_json::to_vec(&settings).unwrap(),
        )
        .unwrap();
        assert!(ensure_gemini_mcp_config(home.path(), &environment)
            .unwrap_err()
            .contains("unrelated"));
    }
}
