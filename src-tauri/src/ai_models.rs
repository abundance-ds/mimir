use crate::persistence::{load_json_optional_quarantining, write_json_atomic, QuarantinedLoad};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

const CONFIG_DIR_NAME: &str = ".mimir";
const DEFAULT_MODELS_JSON: &str = include_str!("../resources/ai-models.json");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRegistry {
    pub version: u32,
    pub models: Vec<AiModelConfig>,
    pub providers: HashMap<String, AiProviderConfig>,
    #[serde(default, alias = "autoOrder")]
    pub defaults: ModelDefaults,
    #[serde(default, rename = "legacyIds", alias = "legacy_ids")]
    pub legacy_ids: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ModelDefaults {
    #[serde(default)]
    pub chat: Vec<String>,
    #[serde(default)]
    pub agent: Vec<String>,
    #[serde(default)]
    pub rewrite: Vec<String>,
    #[serde(default)]
    pub ghost: Vec<String>,
    #[serde(default)]
    pub extract: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiModelConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub short_label: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub provider_label: Option<String>,
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default = "default_context_window")]
    pub context_window: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_output_tokens: Option<u32>,
    #[serde(default)]
    pub capabilities: AiModelCapabilities,
    #[serde(default)]
    pub pricing: AiModelPricing,
    #[serde(default)]
    pub control: Option<AiModelControl>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AiModelCapabilities {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<bool>,
    #[serde(default)]
    pub text: bool,
    #[serde(default)]
    pub json: bool,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default)]
    pub tools: bool,
    #[serde(default)]
    pub prompt_caching: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AiModelPricing {
    #[serde(default)]
    pub input_per_million: f64,
    #[serde(default)]
    pub cache_read_input_per_million: f64,
    #[serde(default)]
    pub cache_write_input_per_million: f64,
    #[serde(default)]
    pub output_per_million: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AiModelControl {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub default: String,
    #[serde(default)]
    pub options: Vec<AiModelControlOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AiModelControlOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub budget_tokens: Option<u32>,
    #[serde(default)]
    pub provider_value: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderConfig {
    pub url: String,
    pub api_key_env: String,
}

fn default_context_window() -> u32 {
    200_000
}

pub fn app_config_dir() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .ok_or_else(|| "Could not determine home directory".to_string())?;
    Ok(PathBuf::from(home).join(CONFIG_DIR_NAME))
}

pub fn ensure_config_dir() -> Result<PathBuf, String> {
    let dir = app_config_dir()?;
    fs::create_dir_all(&dir)
        .map_err(|err| format!("Could not create {}: {}", dir.display(), err))?;
    Ok(dir)
}

pub fn load_registry() -> Result<ModelRegistry, String> {
    let dir = ensure_config_dir()?;
    load_registry_at(&dir.join("models.json"))
}

fn load_registry_at(path: &Path) -> Result<ModelRegistry, String> {
    let defaults =
        parse_default_registry().map_err(|err| format!("Invalid embedded models: {}", err))?;
    let mut registry = match load_json_optional_quarantining::<ModelRegistry>(path)
        .map_err(|error| error.to_string())?
    {
        QuarantinedLoad::Loaded(registry) => registry,
        QuarantinedLoad::Missing => {
            write_json_atomic(path, &defaults).map_err(|error| error.to_string())?;
            return Ok(defaults);
        }
        QuarantinedLoad::Quarantined {
            path: quarantined,
            reason,
        } => {
            eprintln!(
                "[ai_models] Invalid model registry moved to {}: {reason}",
                quarantined.display()
            );
            write_json_atomic(path, &defaults).map_err(|error| error.to_string())?;
            return Ok(defaults);
        }
    };

    let mut changed = migrate_registry(&mut registry, &defaults);
    if registry.version < defaults.version {
        registry.version = defaults.version;
        changed = true;
    }

    // Always sync product config from embedded defaults
    registry.defaults = defaults.defaults.clone();
    registry.providers = defaults.providers.clone();
    registry.legacy_ids = defaults.legacy_ids.clone();

    if changed {
        write_json_atomic(path, &registry).map_err(|error| error.to_string())?;
    }

    Ok(registry)
}

fn migrate_registry(registry: &mut ModelRegistry, defaults: &ModelRegistry) -> bool {
    if registry.version >= defaults.version {
        return false;
    }

    // Re-sync providers and metadata from defaults
    registry.providers = defaults.providers.clone();
    registry.defaults = defaults.defaults.clone();
    registry.legacy_ids = defaults.legacy_ids.clone();

    // Refresh metadata without changing the provider or API model of a saved ID.
    // Hidden entries remain usable by existing settings, but are not new choices.
    let mut models = defaults.models.clone();
    for existing in &registry.models {
        if let Some(model) = models.iter_mut().find(|model| model.id == existing.id) {
            if model.hidden || model.provider != existing.provider || model.model != existing.model
            {
                let hidden = model.hidden;
                *model = existing.clone();
                model.hidden |= hidden;
            }
        } else {
            let mut model = existing.clone();
            model.hidden |= defaults.legacy_ids.contains_key(&model.id);
            models.push(model);
        }
    }
    registry.models = models;

    // Ensure all built-in provider models have prompt_caching
    for model in &mut registry.models {
        if !model.capabilities.prompt_caching
            && matches!(model.provider.as_str(), "anthropic" | "openai" | "google")
        {
            model.capabilities.prompt_caching = true;
        }

        // Default cache pricing for models that don't specify it
        if model.pricing.cache_read_input_per_million == 0.0 {
            let cache_read = match model.provider.as_str() {
                "anthropic" => model.pricing.input_per_million * 0.1,
                "openai" | "google" => model.pricing.input_per_million,
                _ => 0.0,
            };
            if cache_read > 0.0 {
                model.pricing.cache_read_input_per_million = cache_read;
            }
        }

        if model.pricing.cache_write_input_per_million == 0.0 && model.provider == "anthropic" {
            model.pricing.cache_write_input_per_million = model.pricing.input_per_million * 1.25;
        }
    }

    true
}

pub fn resolve_model(
    registry: &ModelRegistry,
    feature: &str,
    model_id: Option<&str>,
) -> Result<AiModelConfig, String> {
    if let Some(id) = model_id.filter(|id| !id.trim().is_empty() && id != &"auto") {
        return registry
            .models
            .iter()
            .find(|model| model.id == id)
            .or_else(|| {
                let alias = registry.legacy_ids.get(id)?;
                registry.models.iter().find(|model| &model.id == alias)
            })
            .cloned()
            .ok_or_else(|| format!("Unknown AI model id: {}", id));
    }

    let order = match feature {
        "chat" => &registry.defaults.chat,
        "agent" => &registry.defaults.agent,
        "rewrite" => &registry.defaults.rewrite,
        "ghost" => &registry.defaults.ghost,
        "extract" => &registry.defaults.extract,
        _ => &registry.defaults.chat,
    };

    for default_id in order {
        if let Some(model) = registry
            .models
            .iter()
            .find(|m| m.id == *default_id && !m.hidden)
        {
            return Ok(model.clone());
        }
    }

    registry
        .models
        .iter()
        .find(|model| !model.hidden)
        .cloned()
        .ok_or_else(|| "No AI models configured".to_string())
}

pub fn provider_hosts(registry: &ModelRegistry) -> Vec<String> {
    registry
        .providers
        .values()
        .filter_map(|provider| url::Url::parse(&provider.url).ok())
        .filter_map(|url| url.host_str().map(ToOwned::to_owned))
        .collect()
}

fn parse_default_registry() -> Result<ModelRegistry, serde_json::Error> {
    serde_json::from_str(DEFAULT_MODELS_JSON)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn catalog_aliases_resolve_for_native_and_renderer_requests() {
        let registry = parse_default_registry().unwrap();
        assert!(!registry.legacy_ids.is_empty());
        for (old_id, current_id) in &registry.legacy_ids {
            for feature in ["rewrite", "ghost"] {
                let model = resolve_model(&registry, feature, Some(old_id)).unwrap();
                assert_eq!(&model.id, current_id);
            }
        }

        let serialized = serde_json::to_value(&registry).unwrap();
        assert_eq!(serialized["legacyIds"]["gpt-main"], "gpt-5.4");
        assert!(serialized.get("legacy_ids").is_none());
        let old: ModelRegistry = serde_json::from_value(serde_json::json!({
            "version": 7, "models": [], "providers": {},
            "legacy_ids": {"old": "new"}
        }))
        .unwrap();
        assert_eq!(old.legacy_ids["old"], "new");
    }

    #[test]
    fn catalog_upgrade_restores_missing_old_entries_and_keeps_custom_models() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("models.json");
        let defaults = parse_default_registry().unwrap();
        let mut old = defaults.clone();
        old.version = 10;
        old.models.retain(|model| !model.hidden);
        let mut custom = defaults.models[0].clone();
        custom.id = "custom-model".to_string();
        custom.model = "custom-provider-model".to_string();
        old.models.push(custom);
        write_json_atomic(&path, &old).unwrap();

        let migrated = load_registry_at(&path).unwrap();
        assert_eq!(migrated.version, defaults.version);
        assert_eq!(migrated.models.len(), defaults.models.len() + 1);
        assert_eq!(
            resolve_model(&migrated, "ghost", Some("gpt-5.4-nano"))
                .unwrap()
                .model,
            "gpt-5.4-nano"
        );
        assert_eq!(
            resolve_model(&migrated, "rewrite", Some("custom-model"))
                .unwrap()
                .model,
            "custom-provider-model"
        );
        // A second load must preserve the migrated catalog and request constraints.
        let reloaded = load_registry_at(&path).unwrap();
        assert_eq!(
            serde_json::to_value(migrated).unwrap(),
            serde_json::to_value(reloaded).unwrap()
        );
    }

    #[test]
    fn custom_name_for_a_builtin_provider_model_survives_upgrade() {
        let defaults = parse_default_registry().unwrap();
        let mut custom = defaults.models[0].clone();
        custom.id = "my-writing-model".to_string();
        custom.name = "My writing model".to_string();
        let mut previous = defaults.clone();
        previous.version -= 1;
        previous.models.push(custom.clone());

        assert!(migrate_registry(&mut previous, &defaults));
        let selected = resolve_model(&previous, "rewrite", Some(&custom.id)).unwrap();
        assert_eq!(selected.name, custom.name);
        assert_eq!(selected.model, custom.model);
        assert_eq!(previous.models.len(), defaults.models.len() + 1);
    }

    #[test]
    fn shipped_registry_fixture_preserves_every_saved_model_choice() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("models.json");
        let previous: ModelRegistry = serde_json::from_str(include_str!(
            "../tests/fixtures/mimir-home/v0.1.0/models.json"
        ))
        .unwrap();
        write_json_atomic(&path, &previous).unwrap();

        let loaded = load_registry_at(&path).unwrap();
        for old in &previous.models {
            for feature in ["rewrite", "ghost"] {
                let selected = resolve_model(&loaded, feature, Some(&old.id)).unwrap();
                assert_eq!(selected.id, old.id);
                assert_eq!(selected.model, old.model);
                assert_eq!(selected.provider, old.provider);
                assert!(selected.hidden);
            }
        }
        for id in previous.defaults.ghost {
            let selected = resolve_model(&loaded, "ghost", Some(&id)).unwrap();
            assert_eq!(selected.model, id);
            assert!(!loaded.defaults.ghost.contains(&selected.id));
        }
    }

    #[test]
    fn version_eleven_upgrade_hides_superseded_models_without_changing_identity() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("models.json");
        let mut previous = parse_default_registry().unwrap();
        previous.version = 11;
        let superseded = [
            "claude-fable-5-1",
            "gemini-4-argon",
            "gemini-flash-latest",
            "gemini-flash-lite-latest",
            "gpt-6-astra",
            "gpt-6.1-sol",
        ];
        for id in superseded {
            previous
                .models
                .iter_mut()
                .find(|model| model.id == id)
                .unwrap()
                .hidden = false;
        }
        write_json_atomic(&path, &previous).unwrap();

        let loaded = load_registry_at(&path).unwrap();
        for id in superseded {
            let resolved = resolve_model(&loaded, "rewrite", Some(id)).unwrap();
            assert_eq!(resolved.model, id);
            assert!(resolved.hidden);
        }
    }

    #[test]
    fn version_nine_upgrade_hides_chat_latest_without_changing_its_identity() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("models.json");
        let mut previous = parse_default_registry().unwrap();
        previous.version = 9;
        previous
            .models
            .iter_mut()
            .find(|model| model.id == "chat-latest")
            .unwrap()
            .hidden = false;
        write_json_atomic(&path, &previous).unwrap();

        let loaded = load_registry_at(&path).unwrap();
        assert!(
            loaded
                .models
                .iter()
                .find(|model| model.id == "chat-latest")
                .unwrap()
                .hidden
        );
        assert_eq!(
            resolve_model(&loaded, "rewrite", Some("chat-latest"))
                .unwrap()
                .model,
            "chat-latest"
        );
        let persisted: ModelRegistry =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(
            persisted
                .models
                .iter()
                .find(|model| model.id == "chat-latest")
                .unwrap()
                .hidden
        );
    }

    #[test]
    fn saved_entry_takes_priority_over_an_app_nickname() {
        let defaults = parse_default_registry().unwrap();
        let mut previous = defaults.clone();
        previous.version -= 1;
        let mut custom = defaults.models[0].clone();
        custom.id = "gpt-main".to_string();
        custom.provider = "openai".to_string();
        custom.model = "gpt-4.1".to_string();
        previous.models.push(custom.clone());
        migrate_registry(&mut previous, &defaults);
        let selected = resolve_model(&previous, "rewrite", Some("gpt-main")).unwrap();
        assert_eq!(selected.model, custom.model);
        assert_eq!(selected.provider, custom.provider);
        assert!(selected.hidden);
    }

    #[test]
    fn upgrade_preserves_a_custom_endpoint_under_a_builtin_id() {
        let defaults = parse_default_registry().unwrap();
        let mut previous = defaults.clone();
        previous.version -= 1;
        previous.models[0].provider = "openai".to_string();
        previous.models[0].model = "custom-endpoint".to_string();
        migrate_registry(&mut previous, &defaults);
        let selected = resolve_model(&previous, "rewrite", Some(&defaults.models[0].id)).unwrap();
        assert_eq!(selected.provider, "openai");
        assert_eq!(selected.model, "custom-endpoint");
    }

    #[test]
    fn auto_skips_hidden_models_and_unknown_choices_do_not_fall_back() {
        let mut registry = parse_default_registry().unwrap();
        assert!(resolve_model(&registry, "ghost", Some("unknown-model")).is_err());
        registry.models.retain(|model| model.hidden);
        assert!(resolve_model(&registry, "ghost", None).is_err());
        // Even an old entry left in a default list must not be selected by Auto.
        registry.defaults.ghost = vec![registry.models[0].id.clone()];
        assert!(resolve_model(&registry, "ghost", None).is_err());
    }

    #[test]
    fn missing_registry_materializes_atomically() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("nested").join("models.json");

        let loaded = load_registry_at(&path).unwrap();
        let persisted: ModelRegistry =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();

        assert_eq!(persisted.version, loaded.version);
        assert_eq!(persisted.models.len(), loaded.models.len());
        assert!(std::fs::read_to_string(path).unwrap().ends_with('\n'));
    }

    #[test]
    fn corrupt_registry_is_quarantined_before_defaults_recover() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("models.json");
        let corrupt = b"{\"models\":";
        std::fs::write(&path, corrupt).unwrap();

        let loaded = load_registry_at(&path).unwrap();

        assert!(!loaded.models.is_empty());
        let quarantined = std::fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|candidate| {
                candidate
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().contains(".corrupt-"))
            })
            .unwrap();
        assert_eq!(std::fs::read(quarantined).unwrap(), corrupt);
        assert!(serde_json::from_slice::<ModelRegistry>(&std::fs::read(path).unwrap()).is_ok());
    }
}
