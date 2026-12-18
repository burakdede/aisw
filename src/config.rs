use std::collections::HashMap;
use std::fs;
use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use fs2::FileExt;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::AiswError;
use crate::types::{StateMode, Tool};

pub(crate) const CURRENT_VERSION: u32 = 2;
const CONFIG_FILE: &str = "config.json";
const CONFIG_LOCK_FILE: &str = "config.json.lock";
const SWITCH_LOCK_FILE: &str = "switch.lock";
const AISW_HOME_ENV: &str = "AISW_HOME";
const CONFIG_LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(25);
const CONFIG_LOCK_WAIT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub version: u32,
    pub active: ActiveProfiles,
    pub profiles: AllProfiles,
    #[serde(default)]
    pub contexts: Contexts,
    pub settings: Settings,
}

#[derive(Debug, Clone, Default)]
pub struct ActiveProfiles(HashMap<Tool, Option<String>>);

#[derive(Debug, Clone, Default)]
pub struct AllProfiles(HashMap<Tool, HashMap<String, ProfileMeta>>);

#[derive(Debug, Clone, Default)]
pub struct Contexts(HashMap<String, ContextEntry>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextEntry {
    pub profiles: ContextProfiles,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextProfiles(HashMap<Tool, String>);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileMeta {
    pub added_at: DateTime<Utc>,
    pub auth_method: AuthMethod,
    #[serde(default)]
    pub credential_backend: CredentialBackend,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    OAuth,
    ApiKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum CredentialBackend {
    #[default]
    File,
    #[serde(alias = "macos_keychain")]
    SystemKeyring,
}

impl CredentialBackend {
    pub fn display_name(self) -> &'static str {
        match self {
            CredentialBackend::File => "file",
            CredentialBackend::SystemKeyring => "system_keyring",
        }
    }

    pub fn validate_for_tool(self, tool: Tool) -> Result<()> {
        match (self, tool) {
            (CredentialBackend::File, _) => Ok(()),
            (CredentialBackend::SystemKeyring, Tool::Claude | Tool::Codex | Tool::Antigravity) => {
                Ok(())
            }
            (CredentialBackend::SystemKeyring, Tool::Deepseek) => {
                bail!("DeepSeek Harness owns its credentials. Use the file backend.")
            }
            (CredentialBackend::SystemKeyring, Tool::Gemini) => bail!(
                "credential backend '{}' is not supported for {}.\n  \
                 Gemini CLI auth remains file-managed because its local ~/.gemini state mixes \
                 credentials with broader tool state.",
                self.display_name(),
                tool
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub backup_on_switch: bool,
    pub max_backups: usize,
    pub tool_settings: HashMap<Tool, ToolSettings>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolSettings {
    #[serde(default)]
    pub state_mode: StateMode,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            active: ActiveProfiles::default(),
            profiles: AllProfiles::default(),
            contexts: Contexts::default(),
            settings: Settings::default(),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        let mut tool_settings = HashMap::new();
        for tool in Tool::ALL {
            if tool.supports_state_mode() {
                tool_settings.insert(tool, ToolSettings::default());
            }
        }

        Self {
            backup_on_switch: true,
            max_backups: 10,
            tool_settings,
        }
    }
}

impl Default for ToolSettings {
    fn default() -> Self {
        Self {
            state_mode: StateMode::Isolated,
        }
    }
}

impl Config {
    pub fn profiles_for(&self, tool: Tool) -> &HashMap<String, ProfileMeta> {
        tool_profiles(self, tool)
    }

    pub fn active_for(&self, tool: Tool) -> Option<&str> {
        tool_active(self, tool).as_deref()
    }

    pub fn state_mode_for(&self, tool: Tool) -> StateMode {
        self.settings.state_mode(tool)
    }

    pub fn contexts(&self) -> &HashMap<String, ContextEntry> {
        self.contexts.all()
    }

    pub fn context(&self, name: &str) -> Option<&ContextEntry> {
        self.contexts.get(name)
    }

    /// Names of saved contexts that map `tool` to `profile_name`, sorted.
    ///
    /// A profile cannot be removed while any context still references it, so
    /// callers must consult this *before* performing destructive work.
    pub fn contexts_referencing_profile(&self, tool: Tool, profile_name: &str) -> Vec<String> {
        contexts_referencing_profile(self, tool, profile_name)
    }
}

pub struct ConfigStore {
    path: PathBuf,
    lock_path: PathBuf,
    switch_lock_path: PathBuf,
}

impl ConfigStore {
    pub fn new(home: &Path) -> Self {
        Self {
            path: home.join(CONFIG_FILE),
            lock_path: home.join(CONFIG_LOCK_FILE),
            switch_lock_path: home.join(SWITCH_LOCK_FILE),
        }
    }

    pub(crate) fn acquire_switch_lock(&self) -> Result<SwitchLockGuard> {
        acquire_file_lock(
            &self.switch_lock_path,
            "switch lock",
            "Another aisw command is switching profiles. Wait for it to finish, then retry.",
        )
    }

    /// Resolve the aisw home directory from AISW_HOME env var or ~/.aisw/.
    pub fn aisw_home() -> Result<PathBuf> {
        if let Ok(val) = std::env::var(AISW_HOME_ENV) {
            return Ok(PathBuf::from(val));
        }
        let home = crate::runtime::user_home().context("could not determine home directory")?;
        Ok(home.join(".aisw"))
    }

    pub fn load(&self) -> Result<Config> {
        if self.path.exists() {
            return self.load_existing();
        }

        let _lock = self.acquire_lock()?;
        if self.path.exists() {
            return self.load_existing();
        }

        let config = Config::default();
        self.save_unlocked(&config)?;
        Ok(config)
    }

    pub fn save(&self, config: &Config) -> Result<()> {
        let _lock = self.acquire_lock()?;
        self.save_unlocked(config)
    }

    pub fn add_profile(&self, tool: Tool, name: &str, meta: ProfileMeta) -> Result<Config> {
        self.register_profile(tool, name, meta, false)
    }
    pub(crate) fn register_profile(
        &self,
        tool: Tool,
        name: &str,
        meta: ProfileMeta,
        active: bool,
    ) -> Result<Config> {
        self.with_mutating_config(|config| {
            let profiles = tool_profiles_mut(config, tool);

            if profiles.contains_key(name) {
                return Err(AiswError::ProfileAlreadyExists {
                    tool,
                    name: name.to_owned(),
                }
                .into());
            }

            profiles.insert(name.to_owned(), meta);
            if active {
                *tool_active_mut(config, tool) = Some(name.to_owned());
            }
            Ok(())
        })
    }

    pub fn upsert_profile(&self, tool: Tool, name: &str, meta: ProfileMeta) -> Result<Config> {
        self.with_mutating_config(|config| {
            tool_profiles_mut(config, tool).insert(name.to_owned(), meta);
            Ok(())
        })
    }

    /// Remove a profile and, in the same locked mutation, clear it from
    /// `active` if it was the active profile for `tool`.
    ///
    /// Clearing `active` here rather than in a follow-up `clear_active` call
    /// keeps the two writes atomic: a crash between them would otherwise leave
    /// `active` pointing at a profile that no longer exists.
    pub fn remove_profile(&self, tool: Tool, name: &str) -> Result<Config> {
        self.with_mutating_config(|config| {
            let context_refs = contexts_referencing_profile(config, tool, name);
            if !context_refs.is_empty() {
                let refs = context_refs.join(", ");
                bail!(
                    "cannot remove {} profile '{}' because it is referenced by contexts: {}.",
                    tool,
                    name,
                    refs
                );
            }
            let profiles = tool_profiles_mut(config, tool);

            if profiles.remove(name).is_none() {
                return Err(AiswError::ProfileNotFound {
                    tool,
                    name: name.to_owned(),
                }
                .into());
            }

            if tool_active(config, tool).as_deref() == Some(name) {
                *tool_active_mut(config, tool) = None;
            }

            Ok(())
        })
    }

    pub fn create_context(&self, name: &str, entry: ContextEntry) -> Result<Config> {
        self.with_mutating_config(|config| {
            let contexts = context_entries_mut(config);
            if contexts.contains_key(name) {
                return Err(AiswError::ContextAlreadyExists {
                    name: name.to_owned(),
                }
                .into());
            }
            contexts.insert(name.to_owned(), entry);
            Ok(())
        })
    }

    pub fn upsert_context(&self, name: &str, entry: ContextEntry) -> Result<Config> {
        self.with_mutating_config(|config| {
            context_entries_mut(config).insert(name.to_owned(), entry);
            Ok(())
        })
    }

    pub fn remove_context(&self, name: &str) -> Result<Config> {
        self.with_mutating_config(|config| {
            if context_entries_mut(config).remove(name).is_none() {
                return Err(AiswError::ContextNotFound {
                    name: name.to_owned(),
                }
                .into());
            }
            Ok(())
        })
    }

    pub fn rename_context(&self, old_name: &str, new_name: &str) -> Result<Config> {
        self.with_mutating_config(|config| {
            let contexts = context_entries_mut(config);
            if old_name == new_name {
                bail!("context '{}' is already named '{}'.", old_name, new_name);
            }
            let entry = contexts
                .remove(old_name)
                .ok_or_else(|| AiswError::ContextNotFound {
                    name: old_name.to_owned(),
                })?;
            if contexts.contains_key(new_name) {
                contexts.insert(old_name.to_owned(), entry);
                return Err(AiswError::ContextAlreadyExists {
                    name: new_name.to_owned(),
                }
                .into());
            }
            contexts.insert(new_name.to_owned(), entry);
            Ok(())
        })
    }

    pub fn rename_profile(&self, tool: Tool, old_name: &str, new_name: &str) -> Result<Config> {
        self.with_mutating_config(|config| {
            let profiles = tool_profiles_mut(config, tool);

            if old_name == new_name {
                bail!("profile '{}' is already named '{}'.", old_name, new_name);
            }

            let meta = profiles
                .remove(old_name)
                .ok_or_else(|| AiswError::ProfileNotFound {
                    tool,
                    name: old_name.to_owned(),
                })?;

            if profiles.contains_key(new_name) {
                profiles.insert(old_name.to_owned(), meta);
                return Err(AiswError::ProfileAlreadyExists {
                    tool,
                    name: new_name.to_owned(),
                }
                .into());
            }

            profiles.insert(new_name.to_owned(), meta);

            if tool_active(config, tool).as_deref() == Some(old_name) {
                *tool_active_mut(config, tool) = Some(new_name.to_owned());
            }

            for context in context_entries_mut(config).values_mut() {
                if context.profiles.get(tool) == Some(old_name) {
                    context.profiles.insert(tool, new_name.to_owned());
                    context.updated_at = Utc::now();
                }
            }

            Ok(())
        })
    }

    pub fn set_active(&self, tool: Tool, name: &str) -> Result<Config> {
        self.with_mutating_config(|config| {
            if !tool_profiles(config, tool).contains_key(name) {
                return Err(AiswError::ProfileNotFound {
                    tool,
                    name: name.to_owned(),
                }
                .into());
            }

            *tool_active_mut(config, tool) = Some(name.to_owned());
            Ok(())
        })
    }

    pub fn activate_profile(
        &self,
        tool: Tool,
        name: &str,
        state_mode: Option<StateMode>,
    ) -> Result<Config> {
        self.with_mutating_config(|config| {
            if !tool_profiles(config, tool).contains_key(name) {
                return Err(AiswError::ProfileNotFound {
                    tool,
                    name: name.to_owned(),
                }
                .into());
            }

            *tool_active_mut(config, tool) = Some(name.to_owned());
            if let Some(mode) = state_mode {
                *tool_state_mode_mut(config, tool) = mode;
            }
            Ok(())
        })
    }

    pub fn activate_profiles(
        &self,
        activations: &[(Tool, String, Option<StateMode>)],
    ) -> Result<Config> {
        self.with_mutating_config(|config| {
            for (tool, name, state_mode) in activations {
                if !tool_profiles(config, *tool).contains_key(name) {
                    return Err(AiswError::ProfileNotFound {
                        tool: *tool,
                        name: name.clone(),
                    }
                    .into());
                }

                *tool_active_mut(config, *tool) = Some(name.clone());
                if let Some(mode) = state_mode {
                    *tool_state_mode_mut(config, *tool) = *mode;
                }
            }
            Ok(())
        })
    }

    pub fn clear_active(&self, tool: Tool) -> Result<Config> {
        self.with_mutating_config(|config| {
            *tool_active_mut(config, tool) = None;
            Ok(())
        })
    }

    pub fn set_state_mode(&self, tool: Tool, mode: StateMode) -> Result<Config> {
        self.with_mutating_config(|config| {
            *tool_state_mode_mut(config, tool) = mode;
            Ok(())
        })
    }

    pub fn get_active<'c>(&self, config: &'c Config, tool: Tool) -> Option<&'c str> {
        tool_active(config, tool).as_deref()
    }

    fn with_mutating_config<F>(&self, mutate: F) -> Result<Config>
    where
        F: FnOnce(&mut Config) -> Result<()>,
    {
        let _lock = self.acquire_lock()?;
        let mut config = self.load_unlocked()?;
        mutate(&mut config)?;
        self.save_unlocked(&config)?;
        Ok(config)
    }

    #[cfg(test)]
    fn with_mutating_config_timeout_for_test<F>(
        &self,
        timeout: Duration,
        mutate: F,
    ) -> Result<Config>
    where
        F: FnOnce(&mut Config) -> Result<()>,
    {
        let _lock = self.acquire_lock_with_timeout(timeout)?;
        let mut config = self.load_unlocked()?;
        mutate(&mut config)?;
        self.save_unlocked(&config)?;
        Ok(config)
    }

    fn load_existing(&self) -> Result<Config> {
        let contents = fs::read_to_string(&self.path)
            .with_context(|| format!("could not read {}", self.path.display()))?;

        let mut config: Config = serde_json::from_str(&contents)
            .with_context(|| format!("could not parse {}", self.path.display()))?;

        validate_config_version(&config)?;
        if config.version < CURRENT_VERSION {
            config.version = CURRENT_VERSION;
        }
        Ok(config)
    }

    fn load_unlocked(&self) -> Result<Config> {
        if !self.path.exists() {
            let config = Config::default();
            self.save_unlocked(&config)?;
            return Ok(config);
        }

        self.load_existing()
    }

    fn save_unlocked(&self, config: &Config) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("could not create directory {}", parent.display()))?;
        }

        let json = serde_json::to_string_pretty(config).context("could not serialize config")?;

        // Write to a temp file alongside the target, then rename atomically.
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, &json).with_context(|| format!("could not write {}", tmp.display()))?;

        set_file_permissions_600(&tmp)?;

        fs::rename(&tmp, &self.path).with_context(|| {
            format!(
                "could not move config into place at {}",
                self.path.display()
            )
        })?;

        Ok(())
    }

    fn acquire_lock(&self) -> Result<ConfigLockGuard> {
        self.acquire_lock_with_timeout(CONFIG_LOCK_WAIT_TIMEOUT)
    }

    fn acquire_lock_with_timeout(&self, timeout: Duration) -> Result<ConfigLockGuard> {
        let file = acquire_file_lock_with_timeout(
            &self.lock_path,
            "config lock",
            "Another aisw command is updating configuration. Wait for it to finish, then retry.",
            timeout,
        )?;
        Ok(ConfigLockGuard { file })
    }
}

fn acquire_file_lock(
    path: &Path,
    lock_name: &str,
    timeout_message: &str,
) -> Result<SwitchLockGuard> {
    let file =
        acquire_file_lock_with_timeout(path, lock_name, timeout_message, CONFIG_LOCK_WAIT_TIMEOUT)?;
    Ok(SwitchLockGuard { file })
}

fn acquire_file_lock_with_timeout(
    path: &Path,
    lock_name: &str,
    timeout_message: &str,
    timeout: Duration,
) -> Result<fs::File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("could not create directory {}", parent.display()))?;
    }

    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .with_context(|| format!("could not open {}", path.display()))?;

    set_file_permissions_600(path)?;

    let started_at = Instant::now();
    loop {
        match file.try_lock_exclusive() {
            Ok(()) => return Ok(file),
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                if started_at.elapsed() >= timeout {
                    bail!(
                        "timed out waiting for {lock_name} at {}.\n  {timeout_message}",
                        path.display()
                    );
                }
                thread::sleep(CONFIG_LOCK_RETRY_INTERVAL);
            }
            Err(err) => {
                return Err(err).with_context(|| format!("could not lock {}", path.display()));
            }
        }
    }
}

impl ActiveProfiles {
    pub fn get(&self, tool: Tool) -> Option<&Option<String>> {
        self.0.get(&tool)
    }

    pub fn get_mut(&mut self, tool: Tool) -> &mut Option<String> {
        self.0.entry(tool).or_default()
    }
}

impl AllProfiles {
    pub fn get(&self, tool: Tool) -> Option<&HashMap<String, ProfileMeta>> {
        self.0.get(&tool)
    }

    pub fn get_mut(&mut self, tool: Tool) -> &mut HashMap<String, ProfileMeta> {
        self.0.entry(tool).or_default()
    }
}

impl Contexts {
    pub fn all(&self) -> &HashMap<String, ContextEntry> {
        &self.0
    }

    pub fn get(&self, name: &str) -> Option<&ContextEntry> {
        self.0.get(name)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut ContextEntry> {
        self.0.get_mut(name)
    }

    pub fn entries_mut(&mut self) -> &mut HashMap<String, ContextEntry> {
        &mut self.0
    }
}

impl ContextEntry {
    pub fn new(profiles: ContextProfiles, now: DateTime<Utc>) -> Self {
        Self {
            profiles,
            created_at: now,
            updated_at: now,
        }
    }
}

impl ContextProfiles {
    pub fn get(&self, tool: Tool) -> Option<&str> {
        self.0.get(&tool).map(String::as_str)
    }

    pub fn insert(&mut self, tool: Tool, profile: impl Into<String>) {
        self.0.insert(tool, profile.into());
    }

    pub fn remove(&mut self, tool: Tool) -> Option<String> {
        self.0.remove(&tool)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (Tool, &str)> {
        Tool::ALL
            .into_iter()
            .filter_map(|tool| self.get(tool).map(|profile| (tool, profile)))
    }
}

impl Settings {
    pub fn state_mode(&self, tool: Tool) -> StateMode {
        self.tool_settings
            .get(&tool)
            .map(|settings| settings.state_mode)
            .unwrap_or(StateMode::Isolated)
    }

    pub fn state_mode_mut(&mut self, tool: Tool) -> &mut StateMode {
        assert!(
            tool.supports_state_mode(),
            "{tool} does not support configurable state mode"
        );
        &mut self.tool_settings.entry(tool).or_default().state_mode
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct LegacyActiveProfiles {
    pub claude: Option<String>,
    pub codex: Option<String>,
    pub gemini: Option<String>,
    #[serde(default)]
    pub antigravity: Option<String>,
    #[serde(default)]
    pub deepseek: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct LegacyAllProfiles {
    pub claude: HashMap<String, ProfileMeta>,
    pub codex: HashMap<String, ProfileMeta>,
    pub gemini: HashMap<String, ProfileMeta>,
    #[serde(default)]
    pub antigravity: HashMap<String, ProfileMeta>,
    #[serde(default)]
    pub deepseek: HashMap<String, ProfileMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct LegacySettings {
    pub backup_on_switch: bool,
    pub max_backups: usize,
    #[serde(default)]
    pub claude: ToolSettings,
    #[serde(default)]
    pub codex: ToolSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
struct LegacyContextEntry {
    #[serde(default)]
    pub profiles: LegacyContextProfiles,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
struct LegacyContextProfiles {
    pub claude: Option<String>,
    pub codex: Option<String>,
    pub gemini: Option<String>,
    #[serde(default)]
    pub antigravity: Option<String>,
    #[serde(default)]
    pub deepseek: Option<String>,
}

impl Serialize for ActiveProfiles {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        LegacyActiveProfiles {
            claude: self.get(Tool::Claude).cloned().flatten(),
            codex: self.get(Tool::Codex).cloned().flatten(),
            gemini: self.get(Tool::Gemini).cloned().flatten(),
            antigravity: self.get(Tool::Antigravity).cloned().flatten(),
            deepseek: self.get(Tool::Deepseek).cloned().flatten(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ActiveProfiles {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let legacy = LegacyActiveProfiles::deserialize(deserializer)?;
        let mut inner = HashMap::new();
        inner.insert(Tool::Claude, legacy.claude);
        inner.insert(Tool::Codex, legacy.codex);
        inner.insert(Tool::Gemini, legacy.gemini);
        inner.insert(Tool::Antigravity, legacy.antigravity);
        inner.insert(Tool::Deepseek, legacy.deepseek);
        Ok(Self(inner))
    }
}

impl Serialize for AllProfiles {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        LegacyAllProfiles {
            claude: self.get(Tool::Claude).cloned().unwrap_or_default(),
            codex: self.get(Tool::Codex).cloned().unwrap_or_default(),
            gemini: self.get(Tool::Gemini).cloned().unwrap_or_default(),
            antigravity: self.get(Tool::Antigravity).cloned().unwrap_or_default(),
            deepseek: self.get(Tool::Deepseek).cloned().unwrap_or_default(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AllProfiles {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let legacy = LegacyAllProfiles::deserialize(deserializer)?;
        let mut inner = HashMap::new();
        inner.insert(Tool::Claude, legacy.claude);
        inner.insert(Tool::Codex, legacy.codex);
        inner.insert(Tool::Gemini, legacy.gemini);
        inner.insert(Tool::Antigravity, legacy.antigravity);
        inner.insert(Tool::Deepseek, legacy.deepseek);
        Ok(Self(inner))
    }
}

impl Serialize for ContextProfiles {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        LegacyContextProfiles {
            claude: self.get(Tool::Claude).map(str::to_owned),
            codex: self.get(Tool::Codex).map(str::to_owned),
            gemini: self.get(Tool::Gemini).map(str::to_owned),
            antigravity: self.get(Tool::Antigravity).map(str::to_owned),
            deepseek: self.get(Tool::Deepseek).map(str::to_owned),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ContextProfiles {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let legacy = LegacyContextProfiles::deserialize(deserializer)?;
        let mut inner = HashMap::new();
        if let Some(profile) = legacy.claude {
            inner.insert(Tool::Claude, profile);
        }
        if let Some(profile) = legacy.codex {
            inner.insert(Tool::Codex, profile);
        }
        if let Some(profile) = legacy.gemini {
            inner.insert(Tool::Gemini, profile);
        }
        if let Some(profile) = legacy.antigravity {
            inner.insert(Tool::Antigravity, profile);
        }
        if let Some(profile) = legacy.deepseek {
            inner.insert(Tool::Deepseek, profile);
        }
        Ok(Self(inner))
    }
}

impl Serialize for Contexts {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Contexts {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(Self(HashMap::<String, ContextEntry>::deserialize(
            deserializer,
        )?))
    }
}

impl Serialize for ContextEntry {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        LegacyContextEntry {
            profiles: self.profiles.clone().into(),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ContextEntry {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let legacy = LegacyContextEntry::deserialize(deserializer)?;
        Ok(Self {
            profiles: legacy.profiles.into(),
            created_at: legacy.created_at,
            updated_at: legacy.updated_at,
        })
    }
}

impl From<ContextProfiles> for LegacyContextProfiles {
    fn from(value: ContextProfiles) -> Self {
        Self {
            claude: value.get(Tool::Claude).map(str::to_owned),
            codex: value.get(Tool::Codex).map(str::to_owned),
            gemini: value.get(Tool::Gemini).map(str::to_owned),
            antigravity: value.get(Tool::Antigravity).map(str::to_owned),
            deepseek: value.get(Tool::Deepseek).map(str::to_owned),
        }
    }
}

impl From<LegacyContextProfiles> for ContextProfiles {
    fn from(value: LegacyContextProfiles) -> Self {
        let mut profiles = Self::default();
        if let Some(profile) = value.claude {
            profiles.insert(Tool::Claude, profile);
        }
        if let Some(profile) = value.codex {
            profiles.insert(Tool::Codex, profile);
        }
        if let Some(profile) = value.gemini {
            profiles.insert(Tool::Gemini, profile);
        }
        if let Some(profile) = value.antigravity {
            profiles.insert(Tool::Antigravity, profile);
        }
        if let Some(profile) = value.deepseek {
            profiles.insert(Tool::Deepseek, profile);
        }
        profiles
    }
}

impl Serialize for Settings {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        LegacySettings {
            backup_on_switch: self.backup_on_switch,
            max_backups: self.max_backups,
            claude: self
                .tool_settings
                .get(&Tool::Claude)
                .cloned()
                .unwrap_or_default(),
            codex: self
                .tool_settings
                .get(&Tool::Codex)
                .cloned()
                .unwrap_or_default(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Settings {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let legacy = LegacySettings::deserialize(deserializer)?;
        let mut tool_settings = HashMap::new();
        tool_settings.insert(Tool::Claude, legacy.claude);
        tool_settings.insert(Tool::Codex, legacy.codex);

        Ok(Self {
            backup_on_switch: legacy.backup_on_switch,
            max_backups: legacy.max_backups,
            tool_settings,
        })
    }
}

struct ConfigLockGuard {
    file: fs::File,
}

impl Drop for ConfigLockGuard {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}

pub(crate) struct SwitchLockGuard {
    file: fs::File,
}

impl Drop for SwitchLockGuard {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}

fn validate_config_version(config: &Config) -> Result<()> {
    if config.version > CURRENT_VERSION {
        bail!(
            "config version {} is newer than this version of aisw supports (max: {}).\n  \
             Upgrade aisw to continue: https://github.com/burakdede/aisw#install",
            config.version,
            CURRENT_VERSION
        );
    }

    Ok(())
}

fn tool_profiles(config: &Config, tool: Tool) -> &HashMap<String, ProfileMeta> {
    config.profiles.get(tool).unwrap_or(&EMPTY_PROFILES)
}

fn tool_profiles_mut(config: &mut Config, tool: Tool) -> &mut HashMap<String, ProfileMeta> {
    config.profiles.get_mut(tool)
}

fn tool_active(config: &Config, tool: Tool) -> &Option<String> {
    config.active.get(tool).unwrap_or(&EMPTY_ACTIVE)
}

fn tool_active_mut(config: &mut Config, tool: Tool) -> &mut Option<String> {
    config.active.get_mut(tool)
}

fn tool_state_mode_mut(config: &mut Config, tool: Tool) -> &mut StateMode {
    config.settings.state_mode_mut(tool)
}

fn context_entries_mut(config: &mut Config) -> &mut HashMap<String, ContextEntry> {
    config.contexts.entries_mut()
}

fn contexts_referencing_profile(config: &Config, tool: Tool, profile_name: &str) -> Vec<String> {
    let mut refs: Vec<String> = config
        .contexts()
        .iter()
        .filter(|(_, entry)| entry.profiles.get(tool) == Some(profile_name))
        .map(|(context_name, _)| context_name.clone())
        .collect();
    refs.sort_unstable();
    refs
}

static EMPTY_ACTIVE: Option<String> = None;
static EMPTY_PROFILES: std::sync::LazyLock<HashMap<String, ProfileMeta>> =
    std::sync::LazyLock::new(HashMap::new);

#[cfg(unix)]
fn set_file_permissions_600(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("could not set permissions on {}", path.display()))
}

#[cfg(not(unix))]
fn set_file_permissions_600(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::thread;
    use std::time::Duration;

    use tempfile::tempdir;

    fn store(dir: &Path) -> ConfigStore {
        ConfigStore::new(dir)
    }

    fn meta(method: AuthMethod) -> ProfileMeta {
        ProfileMeta {
            added_at: Utc::now(),
            auth_method: method,
            credential_backend: CredentialBackend::File,
            label: None,
        }
    }

    fn sample_context() -> ContextEntry {
        let now = Utc::now();
        let mut profiles = ContextProfiles::default();
        profiles.insert(Tool::Claude, "acme-claude");
        profiles.insert(Tool::Codex, "acme-codex");
        ContextEntry {
            profiles,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn default_config_is_valid_v2() {
        let config = Config::default();
        assert_eq!(config.version, 2);
        assert!(config.contexts().is_empty());
        let json = serde_json::to_string(&config).unwrap();
        let parsed: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.version, 2);
        assert!(parsed.contexts().is_empty());
    }

    #[test]
    fn load_creates_file_when_absent() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());
        assert!(!store.path.exists());

        let config = store.load().unwrap();
        assert_eq!(config.version, 2);
        assert!(store.path.exists());
    }

    #[test]
    fn load_defaults_missing_codex_settings_to_isolated() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());
        fs::write(
            dir.path().join(CONFIG_FILE),
            r#"{
  "version": 1,
  "active": {"claude": null, "codex": null, "gemini": null},
  "profiles": {"claude": {}, "codex": {}, "gemini": {}},
  "settings": {"backup_on_switch": true, "max_backups": 10}
}"#,
        )
        .unwrap();

        let config = store.load().unwrap();
        assert_eq!(config.version, 2);
        assert!(config.contexts().is_empty());
        assert_eq!(config.state_mode_for(Tool::Claude), StateMode::Isolated);
        assert_eq!(config.state_mode_for(Tool::Codex), StateMode::Isolated);
    }

    #[test]
    fn load_defaults_missing_credential_backend_to_file() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());
        fs::write(
            dir.path().join(CONFIG_FILE),
            r#"{
  "version": 1,
  "active": {"claude": "work", "codex": null, "gemini": null},
  "profiles": {
    "claude": {
      "work": {
        "added_at": "2026-03-30T00:00:00Z",
        "auth_method": "o_auth",
        "label": "legacy"
      }
    },
    "codex": {},
    "gemini": {}
  },
  "settings": {"backup_on_switch": true, "max_backups": 10}
}"#,
        )
        .unwrap();

        let config = store.load().unwrap();
        assert_eq!(config.version, 2);
        assert_eq!(
            config.profiles_for(Tool::Claude)["work"].credential_backend,
            CredentialBackend::File
        );
    }

    #[test]
    fn round_trip_preserves_contexts() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store.create_context("work", sample_context()).unwrap();

        let config = store.load().unwrap();
        let work = config.context("work").expect("context should exist");
        assert_eq!(work.profiles.get(Tool::Claude), Some("acme-claude"));
        assert_eq!(work.profiles.get(Tool::Codex), Some("acme-codex"));
        assert_eq!(work.profiles.get(Tool::Gemini), None);
    }

    #[test]
    fn round_trip_preserves_antigravity_profiles() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(Tool::Antigravity, "work", meta(AuthMethod::OAuth))
            .unwrap();

        let config = store.load().unwrap();
        assert!(config.profiles_for(Tool::Antigravity).contains_key("work"));
        assert_eq!(
            config.profiles_for(Tool::Antigravity)["work"].auth_method,
            AuthMethod::OAuth
        );
    }

    #[test]
    fn round_trip_preserves_active_antigravity_profile() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(Tool::Antigravity, "work", meta(AuthMethod::OAuth))
            .unwrap();
        store.set_active(Tool::Antigravity, "work").unwrap();

        let config = store.load().unwrap();
        assert_eq!(config.active_for(Tool::Antigravity), Some("work"));
    }

    #[test]
    fn round_trip_preserves_antigravity_context_mapping() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());
        let now = Utc::now();
        let mut profiles = ContextProfiles::default();
        profiles.insert(Tool::Antigravity, "ag-work");
        store
            .create_context(
                "work",
                ContextEntry {
                    profiles,
                    created_at: now,
                    updated_at: now,
                },
            )
            .unwrap();

        let config = store.load().unwrap();
        assert_eq!(
            config
                .context("work")
                .and_then(|context| context.profiles.get(Tool::Antigravity)),
            Some("ag-work")
        );
    }

    #[test]
    fn unrelated_profile_mutation_preserves_existing_contexts() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store.create_context("work", sample_context()).unwrap();
        store
            .add_profile(Tool::Gemini, "personal", meta(AuthMethod::ApiKey))
            .unwrap();

        let config = store.load().unwrap();
        assert!(config.context("work").is_some());
        assert!(config.profiles_for(Tool::Gemini).contains_key("personal"));
    }

    #[test]
    fn system_keyring_backend_is_rejected_for_gemini() {
        let err = CredentialBackend::SystemKeyring
            .validate_for_tool(Tool::Gemini)
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("credential backend 'system_keyring' is not supported for gemini"));
    }

    #[test]
    fn save_is_atomic_and_sets_permissions() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());
        let config = Config::default();

        store.save(&config).unwrap();

        assert!(store.path.exists());
        // Temp file should be gone
        assert!(!store.path.with_extension("json.tmp").exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&store.path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "config.json must be 0600");
        }
    }

    #[test]
    fn add_profile_and_retrieve() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(Tool::Claude, "work", meta(AuthMethod::OAuth))
            .unwrap();
        let config = store.load().unwrap();

        assert!(config.profiles_for(Tool::Claude).contains_key("work"));
        assert_eq!(
            config.profiles_for(Tool::Claude)["work"].auth_method,
            AuthMethod::OAuth
        );
    }

    #[test]
    fn duplicate_profile_is_rejected() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(Tool::Claude, "work", meta(AuthMethod::OAuth))
            .unwrap();
        let err = store
            .add_profile(Tool::Claude, "work", meta(AuthMethod::ApiKey))
            .unwrap_err();

        assert!(err.to_string().contains("already exists"));
        assert!(err.to_string().contains("work"));
    }

    #[test]
    fn set_state_mode_persists() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .set_state_mode(Tool::Codex, StateMode::Shared)
            .unwrap();

        let config = store.load().unwrap();
        assert_eq!(config.state_mode_for(Tool::Codex), StateMode::Shared);
    }

    #[test]
    fn remove_profile() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(Tool::Codex, "personal", meta(AuthMethod::ApiKey))
            .unwrap();
        store.remove_profile(Tool::Codex, "personal").unwrap();

        let config = store.load().unwrap();
        assert!(!config.profiles_for(Tool::Codex).contains_key("personal"));
    }

    #[test]
    fn remove_profile_rejects_context_reference() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(Tool::Codex, "acme-codex", meta(AuthMethod::ApiKey))
            .unwrap();
        store.create_context("work", sample_context()).unwrap();

        let err = store.remove_profile(Tool::Codex, "acme-codex").unwrap_err();
        assert!(err.to_string().contains("referenced by contexts"));
        assert!(err.to_string().contains("work"));
    }

    #[test]
    fn remove_nonexistent_profile_errors() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        let err = store.remove_profile(Tool::Gemini, "ghost").unwrap_err();
        assert!(err.to_string().contains("not found"));
        assert!(err.to_string().contains("ghost"));
    }

    #[test]
    fn upsert_profile_recreates_missing_entry() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .upsert_profile(Tool::Claude, "work", meta(AuthMethod::ApiKey))
            .unwrap();

        let config = store.load().unwrap();
        assert_eq!(
            config.profiles_for(Tool::Claude)["work"].auth_method,
            AuthMethod::ApiKey
        );
    }

    #[test]
    fn upsert_profile_overwrites_existing_entry() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(Tool::Claude, "work", meta(AuthMethod::OAuth))
            .unwrap();
        store
            .upsert_profile(Tool::Claude, "work", meta(AuthMethod::ApiKey))
            .unwrap();

        let config = store.load().unwrap();
        assert_eq!(
            config.profiles_for(Tool::Claude)["work"].auth_method,
            AuthMethod::ApiKey
        );
    }

    #[test]
    fn set_active_and_get_active() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(Tool::Claude, "work", meta(AuthMethod::OAuth))
            .unwrap();
        store.set_active(Tool::Claude, "work").unwrap();

        let config = store.load().unwrap();
        assert_eq!(store.get_active(&config, Tool::Claude), Some("work"));
        assert_eq!(store.get_active(&config, Tool::Codex), None);
    }

    #[test]
    fn rename_profile_updates_entry_and_active_reference() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(Tool::Claude, "default", meta(AuthMethod::OAuth))
            .unwrap();
        store.set_active(Tool::Claude, "default").unwrap();
        store
            .rename_profile(Tool::Claude, "default", "work")
            .unwrap();

        let config = store.load().unwrap();
        assert!(!config.profiles_for(Tool::Claude).contains_key("default"));
        assert!(config.profiles_for(Tool::Claude).contains_key("work"));
        assert_eq!(store.get_active(&config, Tool::Claude), Some("work"));
    }

    #[test]
    fn rename_profile_updates_context_references() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(Tool::Claude, "default", meta(AuthMethod::OAuth))
            .unwrap();
        let now = Utc::now();
        let mut profiles = ContextProfiles::default();
        profiles.insert(Tool::Claude, "default");
        store
            .create_context(
                "work",
                ContextEntry {
                    profiles,
                    created_at: now,
                    updated_at: now,
                },
            )
            .unwrap();

        store
            .rename_profile(Tool::Claude, "default", "work")
            .unwrap();

        let config = store.load().unwrap();
        assert_eq!(
            config
                .context("work")
                .and_then(|context| context.profiles.get(Tool::Claude)),
            Some("work")
        );
    }

    #[test]
    fn rename_profile_rejects_duplicate_target() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(Tool::Claude, "default", meta(AuthMethod::OAuth))
            .unwrap();
        store
            .add_profile(Tool::Claude, "work", meta(AuthMethod::ApiKey))
            .unwrap();

        let err = store
            .rename_profile(Tool::Claude, "default", "work")
            .unwrap_err();
        assert!(err.to_string().contains("already exists"));
    }

    #[test]
    fn set_active_nonexistent_errors() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        let err = store.set_active(Tool::Claude, "ghost").unwrap_err();
        assert!(err.to_string().contains("not found"));
    }

    #[test]
    fn clear_active() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(Tool::Gemini, "default", meta(AuthMethod::ApiKey))
            .unwrap();
        store.set_active(Tool::Gemini, "default").unwrap();
        store.clear_active(Tool::Gemini).unwrap();

        let config = store.load().unwrap();
        assert_eq!(store.get_active(&config, Tool::Gemini), None);
    }

    #[test]
    fn future_version_is_rejected() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        // Write a config with a version higher than supported
        let future = serde_json::json!({
            "version": 99,
            "active": { "claude": null, "codex": null, "gemini": null },
            "profiles": { "claude": {}, "codex": {}, "gemini": {} },
            "settings": { "backup_on_switch": true, "max_backups": 10 }
        });
        fs::write(&store.path, future.to_string()).unwrap();

        let err = store.load().unwrap_err();
        assert!(err.to_string().contains("99"));
        assert!(err.to_string().contains("Upgrade"));
    }

    #[test]
    fn round_trip_preserves_data() {
        let dir = tempdir().unwrap();
        let store = store(dir.path());

        store
            .add_profile(
                Tool::Claude,
                "work",
                ProfileMeta {
                    added_at: Utc::now(),
                    auth_method: AuthMethod::OAuth,
                    credential_backend: CredentialBackend::File,
                    label: Some("Work subscription".to_owned()),
                },
            )
            .unwrap();
        store.set_active(Tool::Claude, "work").unwrap();

        let config = store.load().unwrap();
        assert_eq!(
            config.profiles_for(Tool::Claude)["work"].label.as_deref(),
            Some("Work subscription")
        );
        assert_eq!(
            config.profiles_for(Tool::Claude)["work"].credential_backend,
            CredentialBackend::File
        );
        assert_eq!(config.active_for(Tool::Claude), Some("work"));
    }

    #[test]
    #[cfg(not(windows))]
    fn concurrent_process_writers_do_not_lose_updates() {
        let dir = tempdir().unwrap();
        let signal_path = dir.path().join("lock-held.signal");
        let mut child = spawn_lock_helper(dir.path(), &signal_path, 450, "child");

        wait_for_file(&signal_path);

        let started_at = Instant::now();
        store(dir.path())
            .add_profile(Tool::Claude, "parent", meta(AuthMethod::ApiKey))
            .unwrap();
        let elapsed = started_at.elapsed();

        let status = child.wait().unwrap();
        assert!(status.success(), "lock helper exited with {status}");
        assert!(
            elapsed >= Duration::from_millis(300),
            "expected parent writer to wait for child-held lock, only waited {elapsed:?}"
        );

        let config = store(dir.path()).load().unwrap();
        assert!(config.profiles_for(Tool::Claude).contains_key("child"));
        assert!(config.profiles_for(Tool::Claude).contains_key("parent"));

        let contents = fs::read_to_string(dir.path().join(CONFIG_FILE)).unwrap();
        serde_json::from_str::<serde_json::Value>(&contents).unwrap();
    }

    #[test]
    #[cfg(not(windows))]
    fn config_mutations_fail_with_clear_error_after_lock_timeout() {
        let dir = tempdir().unwrap();
        let signal_path = dir.path().join("lock-timeout.signal");
        let mut child = spawn_lock_helper(dir.path(), &signal_path, 500, "child");

        wait_for_file(&signal_path);
        let err = store(dir.path())
            .with_mutating_config_timeout_for_test(Duration::from_millis(100), |config| {
                tool_profiles_mut(config, Tool::Claude)
                    .insert("parent".to_owned(), meta(AuthMethod::ApiKey));
                Ok(())
            })
            .unwrap_err();

        let status = child.wait().unwrap();
        assert!(status.success(), "lock helper exited with {status}");
        assert!(err
            .to_string()
            .contains("timed out waiting for config lock"));
        assert!(err
            .to_string()
            .contains("Another aisw command is updating configuration"));
    }

    #[test]
    #[cfg(not(windows))]
    fn switch_lock_contention_has_clear_error() {
        let dir = tempdir().unwrap();
        let signal_path = dir.path().join("switch-lock-timeout.signal");
        let mut child = spawn_switch_lock_helper(dir.path(), &signal_path, 500);

        wait_for_file(&signal_path);
        let err = acquire_file_lock_with_timeout(
            &dir.path().join(SWITCH_LOCK_FILE),
            "switch lock",
            "Another aisw command is switching profiles. Wait for it to finish, then retry.",
            Duration::from_millis(100),
        )
        .unwrap_err();

        let status = child.wait().unwrap();
        assert!(status.success(), "lock helper exited with {status}");
        assert!(err
            .to_string()
            .contains("timed out waiting for switch lock"));
        assert!(err
            .to_string()
            .contains("Another aisw command is switching profiles"));
    }

    #[test]
    fn lock_helper_process() {
        let Some(home) = std::env::var_os("AISW_CONFIG_LOCK_HELPER_HOME") else {
            return;
        };

        let signal_path =
            PathBuf::from(std::env::var_os("AISW_CONFIG_LOCK_HELPER_SIGNAL").unwrap());
        let hold_ms = std::env::var("AISW_CONFIG_LOCK_HELPER_HOLD_MS")
            .unwrap()
            .parse::<u64>()
            .unwrap();
        let profile_name = std::env::var("AISW_CONFIG_LOCK_HELPER_PROFILE").unwrap();

        let store = store(Path::new(&home));
        let home = Path::new(&home);
        let _lock = if std::env::var_os("AISW_SWITCH_LOCK_HELPER_KIND").is_some() {
            acquire_file_lock_with_timeout(
                &home.join(SWITCH_LOCK_FILE),
                "switch lock",
                "Another aisw command is switching profiles. Wait for it to finish, then retry.",
                CONFIG_LOCK_WAIT_TIMEOUT,
            )
        } else {
            acquire_file_lock_with_timeout(
                &home.join(CONFIG_LOCK_FILE),
                "config lock",
                "Another aisw command is updating configuration. Wait for it to finish, then retry.",
                CONFIG_LOCK_WAIT_TIMEOUT,
            )
        }
        .unwrap();
        fs::write(&signal_path, b"locked").unwrap();
        thread::sleep(Duration::from_millis(hold_ms));

        let mut config = store.load_unlocked().unwrap();
        tool_profiles_mut(&mut config, Tool::Claude).insert(profile_name, meta(AuthMethod::OAuth));
        store.save_unlocked(&config).unwrap();
    }

    fn spawn_lock_helper(
        home: &Path,
        signal_path: &Path,
        hold_ms: u64,
        profile_name: &str,
    ) -> std::process::Child {
        Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("config::tests::lock_helper_process")
            .arg("--nocapture")
            .env("AISW_CONFIG_LOCK_HELPER_HOME", home)
            .env("AISW_CONFIG_LOCK_HELPER_SIGNAL", signal_path)
            .env("AISW_CONFIG_LOCK_HELPER_HOLD_MS", hold_ms.to_string())
            .env("AISW_CONFIG_LOCK_HELPER_PROFILE", profile_name)
            .spawn()
            .unwrap()
    }

    fn spawn_switch_lock_helper(
        home: &Path,
        signal_path: &Path,
        hold_ms: u64,
    ) -> std::process::Child {
        Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("config::tests::lock_helper_process")
            .arg("--nocapture")
            .env("AISW_CONFIG_LOCK_HELPER_HOME", home)
            .env("AISW_CONFIG_LOCK_HELPER_SIGNAL", signal_path)
            .env("AISW_CONFIG_LOCK_HELPER_HOLD_MS", hold_ms.to_string())
            .env("AISW_CONFIG_LOCK_HELPER_PROFILE", "switch-helper")
            .env("AISW_SWITCH_LOCK_HELPER_KIND", "switch")
            .spawn()
            .unwrap()
    }

    fn wait_for_file(path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if path.exists() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }

        panic!("timed out waiting for {}", path.display());
    }
}
