use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use chrono::Utc;

use super::files;
use super::identity;
use super::secure_store;
use crate::config::{AuthMethod, ConfigStore, CredentialBackend, ProfileMeta};
use crate::live_apply::LiveFileChange;
use crate::profile::ProfileStore;
use crate::types::{StateMode, Tool};

pub(crate) const AUTH_FILE: &str = "auth.json";
const CONFIG_FILE: &str = "config.toml";
const IMPORTED_BOOTSTRAP_MARKER_FILE: &str = ".aisw-chatgpt-bootstrap-from-live";

// Codex reads credentials from a file rather than the OS keyring when this is set.
// Managed AISW keyring storage is separate from this upstream file-store contract.
const CONFIG_TOML_CONTENTS: &str = "cli_auth_credentials_store = \"file\"\n";

const OAUTH_TIMEOUT: Duration = Duration::from_secs(120);
const POLL_INTERVAL: Duration = Duration::from_millis(500);
const OAUTH_CAPTURE_DIR: &str = ".oauth-capture";

fn live_dir(user_home: &Path) -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| user_home.join(".codex"))
}

pub fn live_auth_path(user_home: &Path) -> PathBuf {
    live_dir(user_home).join(AUTH_FILE)
}

fn live_config_path(user_home: &Path) -> PathBuf {
    live_dir(user_home).join(CONFIG_FILE)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveAuthStorage {
    Auto,
    File,
    Keyring,
    Ephemeral,
    Unknown,
}

impl LiveAuthStorage {
    pub fn description(self) -> &'static str {
        match self {
            LiveAuthStorage::Auto => "auto",
            LiveAuthStorage::File => "file",
            LiveAuthStorage::Keyring => "keyring",
            LiveAuthStorage::Ephemeral => "ephemeral",
            LiveAuthStorage::Unknown => "unknown",
        }
    }
}

pub struct LiveCredentialSnapshot {
    pub bytes: Vec<u8>,
    pub source_path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexAuthClassification {
    ApiKey,
    PersonalAccessToken,
    ChatgptManagedIsolated,
    ChatgptManagedImportedBootstrap,
}

impl CodexAuthClassification {
    pub fn as_str(self) -> &'static str {
        match self {
            CodexAuthClassification::ApiKey => "api_key",
            CodexAuthClassification::PersonalAccessToken => "personal_access_token",
            CodexAuthClassification::ChatgptManagedIsolated => "chatgpt_managed_isolated",
            CodexAuthClassification::ChatgptManagedImportedBootstrap => {
                "chatgpt_managed_imported_bootstrap"
            }
        }
    }

    pub fn human_label(self) -> &'static str {
        match self {
            CodexAuthClassification::ApiKey => "API key",
            CodexAuthClassification::PersonalAccessToken => "Personal access token",
            CodexAuthClassification::ChatgptManagedIsolated => "ChatGPT-managed isolated",
            CodexAuthClassification::ChatgptManagedImportedBootstrap => {
                "ChatGPT-managed bootstrap import"
            }
        }
    }

    pub fn is_chatgpt_managed(self) -> bool {
        matches!(
            self,
            CodexAuthClassification::ChatgptManagedIsolated
                | CodexAuthClassification::ChatgptManagedImportedBootstrap
        )
    }

    pub fn is_imported_bootstrap(self) -> bool {
        matches!(
            self,
            CodexAuthClassification::ChatgptManagedImportedBootstrap
        )
    }
}

pub fn live_local_state_dir(user_home: &Path) -> Option<PathBuf> {
    let dir = live_dir(user_home);
    dir.exists().then_some(dir)
}

pub fn live_auth_storage(user_home: &Path) -> Result<Option<LiveAuthStorage>> {
    let Some(_) = live_local_state_dir(user_home) else {
        return Ok(None);
    };

    let config_path = live_config_path(user_home);
    if !config_path.exists() {
        return Ok(Some(LiveAuthStorage::Auto));
    }

    let contents = fs::read_to_string(&config_path)
        .with_context(|| format!("could not read {}", config_path.display()))?;
    Ok(Some(parse_live_auth_storage(&contents)))
}

pub fn live_credentials_snapshot_for_import(
    user_home: &Path,
) -> Result<Option<LiveCredentialSnapshot>> {
    let Some(_) = live_local_state_dir(user_home) else {
        return Ok(None);
    };

    // Native keyring entries need their own audited adapter. A storage-setting
    // change alone does not export an existing login into this file snapshot.
    let auth_path = live_auth_path(user_home);
    if !auth_path.exists() {
        return Ok(None);
    }

    let bytes =
        fs::read(&auth_path).with_context(|| format!("could not read {}", auth_path.display()))?;
    Ok(Some(LiveCredentialSnapshot {
        bytes,
        source_path: auth_path,
    }))
}

fn parse_live_auth_storage(contents: &str) -> LiveAuthStorage {
    let parsed = toml::from_str::<toml::Value>(contents).ok();
    if let Some(raw) = parsed
        .as_ref()
        .and_then(|value| value.get("cli_auth_credentials_store"))
        .and_then(|value| value.as_str())
    {
        return auth_storage_from_str(raw);
    }

    for line in contents.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "cli_auth_credentials_store" {
            continue;
        }
        return auth_storage_from_str(value.trim().trim_matches('"'));
    }

    LiveAuthStorage::Auto
}

fn auth_storage_from_str(raw: &str) -> LiveAuthStorage {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" => LiveAuthStorage::Auto,
        "file" => LiveAuthStorage::File,
        "keyring" => LiveAuthStorage::Keyring,
        "ephemeral" => LiveAuthStorage::Ephemeral,
        _ => LiveAuthStorage::Unknown,
    }
}

pub(crate) fn write_file_store_config(profile_store: &ProfileStore, name: &str) -> Result<()> {
    profile_store.write_file(
        Tool::Codex,
        name,
        CONFIG_FILE,
        CONFIG_TOML_CONTENTS.as_bytes(),
    )
}

pub fn add_api_key(
    profile_store: &ProfileStore,
    config_store: &ConfigStore,
    name: &str,
    key: &str,
    label: Option<String>,
) -> Result<()> {
    add_api_key_with_backend(
        profile_store,
        config_store,
        name,
        key,
        label,
        CredentialBackend::File,
    )
}

pub fn add_api_key_with_backend(
    profile_store: &ProfileStore,
    config_store: &ConfigStore,
    name: &str,
    key: &str,
    label: Option<String>,
    backend: CredentialBackend,
) -> Result<()> {
    validate_api_key(key)?;

    if let Some(existing_name) = identity::existing_api_key_profile_for_secret(
        profile_store,
        config_store,
        Tool::Codex,
        key,
    )? {
        bail!(
            "Codex API key already exists as profile '{}'.\n  \
             Use that profile or provide a different API key.",
            existing_name
        );
    }

    profile_store.create(Tool::Codex, name)?;

    files::cleanup_profile_on_error(
        write_file_store_config(profile_store, name),
        profile_store,
        Tool::Codex,
        name,
    )?;

    let auth_json = serde_json::to_string(&serde_json::json!({ "OPENAI_API_KEY": key }))
        .context("could not serialize API key credentials")?;
    files::cleanup_profile_on_error(
        persist_managed_credentials(profile_store, name, backend, auth_json.as_bytes()),
        profile_store,
        Tool::Codex,
        name,
    )?;
    clear_imported_bootstrap_marker(profile_store, name)?;

    config_store
        .add_profile(
            Tool::Codex,
            name,
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::ApiKey,
                credential_backend: backend,
                label,
            },
        )
        .inspect_err(|_| {
            files::cleanup_profile(profile_store, Tool::Codex, name);
            if backend == CredentialBackend::SystemKeyring {
                let _ = secure_store::delete_profile_secret(Tool::Codex, name);
            }
        })?;

    Ok(())
}

pub fn validate_api_key(key: &str) -> Result<()> {
    crate::auth::validate_api_key_charset(
        key,
        "Codex",
        "Get your API key at platform.openai.com → API Keys.",
    )
}

/// Start the Codex OAuth flow using the installed `codex` binary.
///
/// On platforms where aisw has a native secure backend, Codex OAuth is captured
/// through a transient file-backed scratch dir and then persisted into the
/// secure backend. This avoids leaving `auth.json` in the managed profile while
/// also avoiding writes to the user's live Codex keyring item during `add`.
pub fn add_oauth(
    profile_store: &ProfileStore,
    config_store: &ConfigStore,
    name: &str,
    label: Option<String>,
    codex_bin: &Path,
) -> Result<()> {
    add_oauth_with_backend(
        profile_store,
        config_store,
        name,
        label,
        codex_bin,
        CredentialBackend::File,
    )
}

pub fn add_oauth_with_backend(
    profile_store: &ProfileStore,
    config_store: &ConfigStore,
    name: &str,
    label: Option<String>,
    codex_bin: &Path,
    backend: CredentialBackend,
) -> Result<()> {
    add_oauth_with(
        profile_store,
        config_store,
        name,
        label,
        codex_bin,
        backend,
        OAUTH_TIMEOUT,
        POLL_INTERVAL,
    )
}

#[allow(clippy::too_many_arguments)]
fn add_oauth_with(
    profile_store: &ProfileStore,
    config_store: &ConfigStore,
    name: &str,
    label: Option<String>,
    codex_bin: &Path,
    backend: CredentialBackend,
    timeout: Duration,
    poll_interval: Duration,
) -> Result<()> {
    let profile_dir = profile_store.create(Tool::Codex, name)?;
    let capture_dir = oauth_capture_dir(&profile_dir);
    fs::create_dir_all(&capture_dir)
        .with_context(|| format!("could not create {}", capture_dir.display()))?;

    files::cleanup_profile_on_error(
        write_capture_file_store_config(&capture_dir),
        profile_store,
        Tool::Codex,
        name,
    )?;

    let auth_path = files::cleanup_profile_on_error(
        run_oauth_flow(codex_bin, &capture_dir, timeout, poll_interval),
        profile_store,
        Tool::Codex,
        name,
    )?;

    files::set_permissions_600(&auth_path)?;
    let auth_bytes =
        fs::read(&auth_path).with_context(|| format!("could not read {}", auth_path.display()))?;
    store_oauth_profile(
        profile_store,
        config_store,
        name,
        label,
        backend,
        &auth_bytes,
    )
    .inspect_err(|_| {
        let _ = fs::remove_dir_all(&capture_dir);
    })?;
    let _ = fs::remove_dir_all(&capture_dir);

    Ok(())
}

fn store_oauth_profile(
    profile_store: &ProfileStore,
    config_store: &ConfigStore,
    name: &str,
    label: Option<String>,
    backend: CredentialBackend,
    auth_bytes: &[u8],
) -> Result<()> {
    files::cleanup_profile_on_error(
        persist_oauth_storage(profile_store, name, backend, auth_bytes),
        profile_store,
        Tool::Codex,
        name,
    )?;
    clear_imported_bootstrap_marker(profile_store, name)?;

    files::cleanup_profile_on_error(
        identity::ensure_unique_oauth_identity(
            profile_store,
            config_store,
            Tool::Codex,
            name,
            backend,
        ),
        profile_store,
        Tool::Codex,
        name,
    )?;

    config_store
        .add_profile(
            Tool::Codex,
            name,
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::OAuth,
                credential_backend: backend,
                label,
            },
        )
        .inspect_err(|_| {
            let _ = profile_store.delete(Tool::Codex, name);
            if backend == CredentialBackend::SystemKeyring {
                let _ = secure_store::delete_profile_secret(Tool::Codex, name);
            }
        })?;

    Ok(())
}

fn persist_oauth_storage(
    profile_store: &ProfileStore,
    name: &str,
    backend: CredentialBackend,
    auth_bytes: &[u8],
) -> Result<()> {
    write_file_store_config(profile_store, name)?;
    persist_managed_credentials(profile_store, name, backend, auth_bytes)
}

fn persist_managed_credentials(
    profile_store: &ProfileStore,
    name: &str,
    backend: CredentialBackend,
    auth_bytes: &[u8],
) -> Result<()> {
    match backend {
        CredentialBackend::File => {
            profile_store.write_file(Tool::Codex, name, AUTH_FILE, auth_bytes)
        }
        CredentialBackend::SystemKeyring => {
            secure_store::write_profile_secret(Tool::Codex, name, auth_bytes)
        }
    }
}

fn imported_bootstrap_marker_path(profile_store: &ProfileStore, name: &str) -> Result<PathBuf> {
    Ok(profile_store
        .validated_profile_dir(Tool::Codex, name)?
        .join(IMPORTED_BOOTSTRAP_MARKER_FILE))
}

pub fn mark_imported_bootstrap(profile_store: &ProfileStore, name: &str) -> Result<()> {
    let path = imported_bootstrap_marker_path(profile_store, name)?;
    fs::write(&path, b"chatgpt_from_live_bootstrap\n")
        .with_context(|| format!("could not write {}", path.display()))?;
    files::set_permissions_600(&path)
}

pub fn clear_imported_bootstrap_marker(profile_store: &ProfileStore, name: &str) -> Result<()> {
    let path = imported_bootstrap_marker_path(profile_store, name)?;
    if path.exists() {
        fs::remove_file(&path).with_context(|| format!("could not remove {}", path.display()))?;
    }
    Ok(())
}

pub fn is_imported_bootstrap(profile_store: &ProfileStore, name: &str) -> bool {
    imported_bootstrap_marker_path(profile_store, name).is_ok_and(|path| path.exists())
}

pub fn classify_profile(
    profile_store: &ProfileStore,
    name: &str,
    auth_method: AuthMethod,
    backend: CredentialBackend,
) -> Result<CodexAuthClassification> {
    if auth_method == AuthMethod::ApiKey {
        return Ok(CodexAuthClassification::ApiKey);
    }

    let bytes = read_stored_credentials(profile_store, name, backend)?;
    let imported_bootstrap = is_imported_bootstrap(profile_store, name);
    Ok(classify_profile_bytes(&bytes, imported_bootstrap))
}

pub fn classify_profile_bytes_for_import(bytes: &[u8]) -> CodexAuthClassification {
    classify_profile_bytes(bytes, true)
}

fn classify_profile_bytes(bytes: &[u8], imported_bootstrap: bool) -> CodexAuthClassification {
    if !auth_bytes_look_chatgpt_managed(bytes) {
        CodexAuthClassification::PersonalAccessToken
    } else if imported_bootstrap {
        CodexAuthClassification::ChatgptManagedImportedBootstrap
    } else {
        CodexAuthClassification::ChatgptManagedIsolated
    }
}

fn auth_bytes_look_chatgpt_managed(bytes: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };

    value
        .get("auth_mode")
        .and_then(|v| v.as_str())
        .is_some_and(|mode| mode.eq_ignore_ascii_case("chatgpt"))
        || value
            .get("tokens")
            .and_then(|v| v.get("refresh_token"))
            .and_then(|v| v.as_str())
            .is_some()
        || value.get("refreshToken").and_then(|v| v.as_str()).is_some()
        || value.get("oauthToken").and_then(|v| v.as_str()).is_some()
        || value.get("primaryEmail").and_then(|v| v.as_str()).is_some()
        || value
            .get("tokens")
            .and_then(|v| v.get("account_id"))
            .and_then(|v| v.as_str())
            .is_some()
        || value.get("last_refresh").is_some()
}

fn oauth_capture_dir(profile_dir: &Path) -> PathBuf {
    profile_dir.join(OAUTH_CAPTURE_DIR)
}

fn write_capture_file_store_config(capture_dir: &Path) -> Result<()> {
    let path = capture_dir.join(CONFIG_FILE);
    fs::write(&path, CONFIG_TOML_CONTENTS.as_bytes())
        .with_context(|| format!("could not write {}", path.display()))?;
    files::set_permissions_600(&path)
}

fn run_oauth_flow(
    codex_bin: &Path,
    capture_dir: &Path,
    timeout: Duration,
    poll_interval: Duration,
) -> Result<PathBuf> {
    let _spinner = crate::output::start_spinner("Waiting for Codex login to complete...");

    let child = Command::new(codex_bin)
        .arg("login")
        .env("CODEX_HOME", capture_dir)
        .spawn()
        .with_context(|| format!("could not spawn {}", codex_bin.display()))?;
    // Guarded so a failure in the poll loop below cannot orphan the
    // interactive login child.
    let mut child = crate::auth::child_guard::ChildGuard::new(child);

    let auth_path = capture_dir.join(AUTH_FILE);
    let deadline = Instant::now() + timeout;

    loop {
        if auth_path.exists() {
            child.terminate();
            return Ok(auth_path);
        }

        if let Some(status) = child
            .as_mut()
            .try_wait()
            .with_context(|| format!("could not poll {}", codex_bin.display()))?
        {
            let exit_note = if status.success() {
                "Codex exited"
            } else {
                "Codex exited with an error"
            };
            bail!(
                "{} before aisw could capture credentials.\n  \
                 Codex login completed without writing auth.json into CODEX_HOME.\n  \
                 If your Codex build stores auth somewhere else, use an API key instead.",
                exit_note
            );
        }

        if Instant::now() >= deadline {
            child.terminate();
            bail!(
                "Codex login timed out after {}s. \
                 If auth.json was not written, verify that config.toml has \
                 cli_auth_credentials_store = \"file\" (not \"keyring\").",
                timeout.as_secs()
            );
        }

        std::thread::sleep(poll_interval);
    }
}

/// Read an API key from current Codex or legacy AISW profile credentials.
pub fn read_api_key(profile_store: &ProfileStore, name: &str) -> Result<String> {
    read_api_key_with_backend(profile_store, name, CredentialBackend::File)
}

pub fn read_api_key_with_backend(
    profile_store: &ProfileStore,
    name: &str,
    backend: CredentialBackend,
) -> Result<String> {
    let bytes = read_stored_credentials(profile_store, name, backend)?;
    api_key_from_auth_bytes(&bytes)?.with_context(|| {
        format!(
            "auth file for profile '{}' does not contain an API key",
            name
        )
    })
}

pub(crate) fn api_key_from_auth_bytes(bytes: &[u8]) -> Result<Option<String>> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).context("Codex credentials are not valid JSON")?;
    fn field<'a>(value: &'a serde_json::Value, name: &str) -> Result<Option<&'a str>> {
        match value.get(name) {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(serde_json::Value::String(key)) => Ok(Some(key)),
            Some(_) => bail!("Codex credential field '{}' must be a string", name),
        }
    }
    let current = field(&value, "OPENAI_API_KEY")?;
    // AISW originally wrote this private field into its API-key profiles.
    let legacy = field(&value, "token")?;
    if matches!((current, legacy), (Some(a), Some(b)) if a != b) {
        bail!("Codex credentials contain conflicting API-key fields");
    }
    if let Some(key) = current.or(legacy) {
        validate_api_key(key)?;
        return Ok(Some(key.to_owned()));
    }
    Ok(None)
}

fn canonical_api_key_auth(bytes: &[u8]) -> Result<Vec<u8>> {
    let key =
        api_key_from_auth_bytes(bytes)?.context("Codex credentials do not contain an API key")?;
    let mut value: serde_json::Value = serde_json::from_slice(bytes)?;
    let fields = value
        .as_object_mut()
        .context("Codex credentials must be a JSON object")?;
    fields.remove("token");
    fields.insert("OPENAI_API_KEY".to_owned(), key.into());
    serde_json::to_vec(&value).context("could not serialize Codex API-key credentials")
}

pub(crate) fn prepare_file_api_key_profile(profile_store: &ProfileStore, name: &str) -> Result<()> {
    let stored = profile_store.read_file(Tool::Codex, name, AUTH_FILE)?;
    let canonical = canonical_api_key_auth(&stored)?;
    if stored != canonical {
        profile_store.write_file(Tool::Codex, name, AUTH_FILE, &canonical)?;
    }
    Ok(())
}

fn read_stored_credentials(
    profile_store: &ProfileStore,
    name: &str,
    backend: CredentialBackend,
) -> Result<Vec<u8>> {
    match backend {
        CredentialBackend::File => profile_store.read_file(Tool::Codex, name, AUTH_FILE),
        CredentialBackend::SystemKeyring => {
            secure_store::read_profile_secret(Tool::Codex, name)?.ok_or_else(|| {
                anyhow::anyhow!(
                    "secure credentials for codex profile '{}' are missing from the managed system keyring",
                    name
                )
            })
        }
    }
}

pub fn apply_live_credentials(
    profile_store: &ProfileStore,
    name: &str,
    backend: CredentialBackend,
    user_home: &Path,
) -> Result<()> {
    apply_auth_bytes(
        read_stored_credentials(profile_store, name, backend)?,
        user_home,
    )
}

pub(crate) fn apply_api_key_live_credentials(
    profile_store: &ProfileStore,
    name: &str,
    backend: CredentialBackend,
    user_home: &Path,
) -> Result<()> {
    let stored = read_stored_credentials(profile_store, name, backend)?;
    apply_auth_bytes(canonical_api_key_auth(&stored)?, user_home)
}

fn apply_auth_bytes(auth_bytes: Vec<u8>, user_home: &Path) -> Result<()> {
    let live_dir = live_dir(user_home);
    std::fs::create_dir_all(&live_dir)
        .with_context(|| format!("could not create {}", live_dir.display()))?;

    let auth_dest = live_auth_path(user_home);
    let config_dest = live_config_path(user_home);
    let config_bytes = desired_live_file_store_config(user_home)?.into_bytes();

    crate::live_apply::apply_transaction(
        user_home,
        vec![
            LiveFileChange::write(auth_dest, auth_bytes),
            LiveFileChange::write(config_dest, config_bytes),
        ],
    )
}

pub fn apply_live_files(profile_store: &ProfileStore, name: &str, user_home: &Path) -> Result<()> {
    apply_live_credentials(profile_store, name, CredentialBackend::File, user_home)
}

pub fn emit_shell_env(name: &str, profile_store: &ProfileStore, mode: StateMode) {
    match mode {
        StateMode::Isolated => {
            let profile_dir = profile_store.profile_dir(Tool::Codex, name);
            files::emit_export("CODEX_HOME", &profile_dir.display().to_string());
        }
        StateMode::Shared => {
            files::emit_unset("CODEX_HOME");
        }
    }
}

pub fn live_files_match(
    profile_store: &ProfileStore,
    name: &str,
    backend: CredentialBackend,
    user_home: &Path,
) -> Result<bool> {
    if !live_config_path(user_home).exists() || !live_auth_path(user_home).exists() {
        return Ok(false);
    }
    let stored = read_stored_credentials(profile_store, name, backend)?;
    live_files_match_bytes(&stored, user_home)
}

pub(crate) fn api_key_live_files_match(
    profile_store: &ProfileStore,
    name: &str,
    backend: CredentialBackend,
    user_home: &Path,
) -> Result<bool> {
    let stored = read_stored_credentials(profile_store, name, backend)?;
    live_files_match_bytes(&canonical_api_key_auth(&stored)?, user_home)
}

fn live_files_match_bytes(stored: &[u8], user_home: &Path) -> Result<bool> {
    let config_dest = live_config_path(user_home);
    if !config_dest.exists() {
        return Ok(false);
    }
    let config = std::fs::read_to_string(&config_dest)
        .with_context(|| format!("could not read {}", config_dest.display()))?;
    let live_auth = live_auth_path(user_home);
    if !live_auth.exists() {
        return Ok(false);
    }
    let live = std::fs::read(&live_auth)
        .with_context(|| format!("could not read {}", live_auth.display()))?;

    if !files::json_equal(stored, &live)? {
        return Ok(false);
    }
    Ok(config_uses_file_store(&config))
}

// ---- Automatic synchronization ----

pub fn sync_profile_from_live_if_same_identity(
    profile_store: &ProfileStore,
    name: &str,
    backend: CredentialBackend,
    user_home: &Path,
) -> Result<bool> {
    let Some(snapshot) = live_credentials_snapshot_for_import(user_home)? else {
        return Ok(false);
    };

    let stored_bytes = read_stored_credentials(profile_store, name, backend)?;
    if !identity::oauth_identity_matches(Tool::Codex, &stored_bytes, &snapshot.bytes)? {
        return Ok(false);
    }

    persist_oauth_storage(profile_store, name, backend, &snapshot.bytes)?;
    Ok(true)
}

#[cfg(test)]
mod sync_tests {
    use super::*;
    use crate::config::ConfigStore;
    use tempfile::tempdir;

    fn stores(dir: &std::path::Path) -> (ProfileStore, ConfigStore) {
        (ProfileStore::new(dir), ConfigStore::new(dir))
    }

    #[test]
    fn sync_profile_from_live_updates_when_identity_matches() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("user");
        fs::create_dir_all(user_home.join(".codex")).unwrap();

        let (ps, cs) = stores(&home);
        let name = "work";

        // 1. Create a profile with old credentials
        ps.create(Tool::Codex, name).unwrap();
        let old_auth = br#"{"token":"old-token","account":{"email":"user@example.com"}}"#;
        ps.write_file(Tool::Codex, name, AUTH_FILE, old_auth)
            .unwrap();
        cs.add_profile(
            Tool::Codex,
            name,
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::OAuth,
                credential_backend: CredentialBackend::File,
                label: None,
            },
        )
        .unwrap();

        // 2. Prepare live state with new token but SAME identity
        let new_auth = br#"{"token":"new-token","account":{"email":"user@example.com"}}"#;
        fs::write(user_home.join(".codex").join(AUTH_FILE), new_auth).unwrap();

        // 3. Trigger sync
        let result =
            sync_profile_from_live_if_same_identity(&ps, name, CredentialBackend::File, &user_home)
                .unwrap();

        assert!(result, "sync should have returned true");
        let stored = ps.read_file(Tool::Codex, name, AUTH_FILE).unwrap();
        assert_eq!(stored, new_auth);
    }

    #[test]
    fn sync_rejects_same_email_from_a_different_account() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("user");
        fs::create_dir_all(user_home.join(".codex")).unwrap();
        let (ps, _) = stores(dir.path());
        ps.create(Tool::Codex, "work").unwrap();
        let stored = br#"{"account":{"email":"work@example.com"},"tokens":{"account_id":"work-account","refresh_token":"stored"}}"#;
        ps.write_file(Tool::Codex, "work", AUTH_FILE, stored)
            .unwrap();
        fs::write(user_home.join(".codex/auth.json"), br#"{"account":{"email":"work@example.com"},"tokens":{"account_id":"other-account","refresh_token":"other"}}"#).unwrap();
        assert!(!sync_profile_from_live_if_same_identity(
            &ps,
            "work",
            CredentialBackend::File,
            &user_home
        )
        .unwrap());
        assert_eq!(
            ps.read_file(Tool::Codex, "work", AUTH_FILE).unwrap(),
            stored
        );
    }

    #[test]
    fn sync_profile_from_live_skips_when_identity_differs() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("user");
        fs::create_dir_all(user_home.join(".codex")).unwrap();

        let (ps, cs) = stores(&home);
        let name = "work";

        ps.create(Tool::Codex, name).unwrap();
        let old_auth = br#"{"token":"old-token","account":{"email":"user@example.com"}}"#;
        ps.write_file(Tool::Codex, name, AUTH_FILE, old_auth)
            .unwrap();
        cs.add_profile(
            Tool::Codex,
            name,
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::OAuth,
                credential_backend: CredentialBackend::File,
                label: None,
            },
        )
        .unwrap();

        // New token for DIFFERENT identity
        let diff_auth = br#"{"token":"new-token","account":{"email":"other@example.com"}}"#;
        fs::write(user_home.join(".codex").join(AUTH_FILE), diff_auth).unwrap();

        let result =
            sync_profile_from_live_if_same_identity(&ps, name, CredentialBackend::File, &user_home)
                .unwrap();

        assert!(!result, "sync should have skipped (returned false)");
        let stored = ps.read_file(Tool::Codex, name, AUTH_FILE).unwrap();
        assert_eq!(stored, old_auth);
    }
}

fn desired_live_file_store_config(user_home: &Path) -> Result<String> {
    let config_dest = live_config_path(user_home);
    if config_dest.exists() {
        let current = std::fs::read_to_string(&config_dest)
            .with_context(|| format!("could not read {}", config_dest.display()))?;
        // Validate before merging: a corrupt config.toml must not be silently
        // overwritten with a line-merged result that may still be invalid TOML.
        toml::from_str::<toml::Value>(&current).map_err(|e| {
            anyhow::anyhow!(
                "Codex config.toml is not valid TOML — cannot merge required settings.\n  \
                 Fix or remove {} and retry.\n  ({})",
                config_dest.display(),
                e
            )
        })?;
        Ok(merge_file_store_config(&current))
    } else {
        Ok(CONFIG_TOML_CONTENTS.to_owned())
    }
}

fn merge_file_store_config(current: &str) -> String {
    let mut replaced = false;
    let mut lines = Vec::new();
    for line in current.lines() {
        if line.trim_start().starts_with("cli_auth_credentials_store") {
            lines.push("cli_auth_credentials_store = \"file\"".to_owned());
            replaced = true;
        } else {
            lines.push(line.to_owned());
        }
    }
    if !replaced {
        if !current.is_empty() && !current.ends_with('\n') {
            lines.push(String::new());
        }
        lines.push("cli_auth_credentials_store = \"file\"".to_owned());
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn config_uses_file_store(contents: &str) -> bool {
    contents
        .lines()
        .any(|line| line.trim() == "cli_auth_credentials_store = \"file\"")
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires the opt-in disposable hosted-runner storage experiment"]
    fn native_store_interoperability_probe() {
        use sha2::{Digest, Sha256};
        use std::io::Write;
        use std::process::{Command, Output, Stdio};

        assert!(
            std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true"),
            "hosted runner required"
        );
        assert!(
            std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted"),
            "disposable hosted runner required"
        );
        assert!(
            std::env::var("AISW_ENABLE_REAL_CREDENTIAL_STORE_CANARY").as_deref() == Ok("1"),
            "native-store opt-in required"
        );
        assert!(
            std::env::var_os("AISW_KEYRING_TEST_DIR").is_none(),
            "fake transport must be absent"
        );
        let root = std::path::PathBuf::from(
            std::env::var_os("AISW_CODEX_INTEROP_ROOT").expect("disposable root required"),
        )
        .canonicalize()
        .unwrap();
        assert!(
            std::fs::read(root.join("interop-marker")).unwrap()
                == b"aisw-codex-native-interop-v1\n",
            "disposable marker required"
        );
        let home = std::path::PathBuf::from(
            std::env::var_os("CODEX_HOME").expect("isolated Codex home required"),
        )
        .canonicalize()
        .unwrap();
        let binary = std::path::PathBuf::from(
            std::env::var_os("AISW_CODEX_INTEROP_BINARY").expect("verified Codex binary required"),
        )
        .canonicalize()
        .unwrap();
        assert!(
            home.starts_with(&root) && home != root,
            "Codex home must be disposable"
        );
        assert!(
            binary.starts_with(root.parent().unwrap().join("bin")),
            "binary must be in the acquired executable directory"
        );
        assert!(
            !home.join("auth.json").exists(),
            "native fixture must start without plaintext auth"
        );
        let digest = format!("{:x}", Sha256::digest(home.to_string_lossy().as_bytes()));
        let (service, account) = if cfg!(windows) {
            ("codex", format!("secrets|{}", &digest[..16]))
        } else {
            ("Codex Auth", format!("cli|{}", &digest[..16]))
        };
        let encrypted = home.join("secrets/codex_auth.age");
        assert!(!encrypted.exists(), "encrypted fixture must start empty");
        let read = || {
            super::super::system_keyring::read_generic_password(service, Some(&account))
                .expect("AISW native read failed")
        };
        assert!(
            read().is_none(),
            "refuse to overwrite an existing native entry"
        );

        struct OwnedEntry<'a> {
            service: &'a str,
            account: &'a str,
        }
        impl Drop for OwnedEntry<'_> {
            fn drop(&mut self) {
                let _ = super::super::system_keyring::delete_generic_password(
                    self.service,
                    self.account,
                );
            }
        }
        let _owned_entry = OwnedEntry {
            service,
            account: &account,
        };
        let invoke = |args: &[&str], input: Option<&str>| -> Output {
            let mut child = Command::new(&binary)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("Codex could not start");
            if let Some(input) = input {
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(input.as_bytes())
                    .expect("Codex stdin failed");
            } else {
                drop(child.stdin.take());
            }
            child.wait_with_output().expect("Codex could not finish")
        };
        let selected = |marker: &str| {
            let output = invoke(&["login", "status"], None);
            let text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            output.status.success()
                && text.lines().any(|line| {
                    (line.starts_with("API key configured - ")
                        || line.starts_with("Logged in using an API key - "))
                        && line.contains(marker)
                })
        };
        let key_a = "sk-aaaaaaa-synthetic-aaaaaaaa";
        let key_b = "sk-bbbbbbb-synthetic-bbbbbbbb";
        assert!(
            invoke(&["login", "--with-api-key"], Some(key_a))
                .status
                .success(),
            "Codex native login A failed"
        );
        assert!(selected("aaaaa"), "Codex did not select A");
        let snapshot = read().expect("AISW could not see Codex native entry A");
        assert!(!snapshot.is_empty(), "empty native snapshot");
        let ciphertext = if cfg!(windows) {
            Some(std::fs::read(&encrypted).expect("encrypted auth snapshot missing"))
        } else {
            None
        };
        assert!(
            invoke(&["login", "--with-api-key"], Some(key_b))
                .status
                .success(),
            "Codex native login B failed"
        );
        assert!(selected("bbbbb"), "Codex did not select B");
        let current = read().expect("AISW could not see native entry B");
        if !cfg!(windows) {
            assert!(
                super::api_key_from_auth_bytes(&current).unwrap().as_deref() == Some(key_b),
                "AISW read stale native auth after Codex replacement"
            );
        }
        super::super::system_keyring::upsert_generic_password(
            service,
            &account,
            b"aisw-invalid-synthetic-native-value",
        )
        .expect("AISW could not replace the owned native entry");
        assert!(
            !selected("bbbbb"),
            "Codex ignored the native entry written by AISW"
        );
        super::super::system_keyring::upsert_generic_password(service, &account, &snapshot)
            .expect("AISW could not restore native snapshot A");
        if let Some(ciphertext) = ciphertext {
            std::fs::write(&encrypted, ciphertext).expect("encrypted snapshot restore failed");
            super::super::files::set_permissions_600(&encrypted).unwrap();
        }
        assert!(
            selected("aaaaa"),
            "Codex did not select the snapshot restored by AISW"
        );
        assert!(
            !home.join("auth.json").exists(),
            "native round trip left plaintext auth"
        );
        assert!(
            invoke(&["logout"], None).status.success(),
            "Codex logout failed"
        );
        super::super::system_keyring::delete_generic_password(service, &account)
            .expect("AISW owned native cleanup failed");
        assert!(read().is_none(), "owned native entry was not removed");
    }

    use tempfile::tempdir;

    use super::*;
    use crate::auth::test_overrides::EnvVarGuard;
    use crate::config::ConfigStore;
    use crate::profile::ProfileStore;

    fn valid_key() -> &'static str {
        "sk-codex-test-key-12345"
    }

    fn stores(dir: &std::path::Path) -> (ProfileStore, ConfigStore) {
        (ProfileStore::new(dir), ConfigStore::new(dir))
    }

    #[test]
    fn validate_accepts_nonempty_key() {
        assert!(validate_api_key(valid_key()).is_ok());
    }

    #[test]
    fn validate_rejects_empty_key() {
        assert!(validate_api_key("").is_err());
        assert!(validate_api_key("   ").is_err());
    }

    #[test]
    fn validate_empty_key_error_mentions_platform() {
        let err = validate_api_key("").unwrap_err();
        assert!(err.to_string().contains("platform.openai.com"));
    }

    #[test]
    fn add_creates_both_files() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());

        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();

        assert!(ps.profile_dir(Tool::Codex, "main").join(AUTH_FILE).exists());
        assert!(ps
            .profile_dir(Tool::Codex, "main")
            .join(CONFIG_FILE)
            .exists());
    }

    #[test]
    fn config_toml_sets_file_store() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();

        let contents = ps.read_file(Tool::Codex, "main", CONFIG_FILE).unwrap();
        let toml_str = std::str::from_utf8(&contents).unwrap();
        assert!(toml_str.contains("cli_auth_credentials_store"));
        assert!(toml_str.contains("file"));
    }

    #[test]
    fn parse_live_auth_storage_defaults_to_auto_when_missing() {
        assert_eq!(
            parse_live_auth_storage("model = \"gpt-5.4\"\n"),
            LiveAuthStorage::Auto
        );
    }

    #[test]
    fn parse_live_auth_storage_reads_keyring_backend() {
        assert_eq!(
            parse_live_auth_storage("cli_auth_credentials_store = \"keyring\"\n"),
            LiveAuthStorage::Keyring
        );
    }

    #[test]
    fn parse_live_auth_storage_reads_ephemeral_backend() {
        assert_eq!(
            parse_live_auth_storage("cli_auth_credentials_store = \"ephemeral\"\n"),
            LiveAuthStorage::Ephemeral
        );
        assert_eq!(LiveAuthStorage::Ephemeral.description(), "ephemeral");
    }

    #[test]
    fn parse_live_auth_storage_handles_unknown_backend() {
        assert_eq!(
            parse_live_auth_storage("cli_auth_credentials_store = \"mystery\"\n"),
            LiveAuthStorage::Unknown
        );
    }

    #[test]
    fn live_credentials_snapshot_reads_auth_json() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        std::fs::create_dir_all(user_home.join(".codex")).unwrap();
        std::fs::write(
            user_home.join(".codex").join(AUTH_FILE),
            br#"{"token":"tok"}"#,
        )
        .unwrap();

        let snapshot = live_credentials_snapshot_for_import(&user_home)
            .unwrap()
            .expect("snapshot should exist");

        assert_eq!(snapshot.bytes, br#"{"token":"tok"}"#);
        assert_eq!(
            snapshot.source_path,
            user_home.join(".codex").join(AUTH_FILE)
        );
    }

    #[test]
    fn live_credentials_snapshot_returns_none_when_no_auth_json() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        // ~/.codex exists but no auth.json — should return None.
        std::fs::create_dir_all(user_home.join(".codex")).unwrap();

        assert!(live_credentials_snapshot_for_import(&user_home)
            .unwrap()
            .is_none());
    }

    #[test]
    fn classify_profile_treats_non_chatgpt_oauth_payload_as_personal_access_token() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        ps.create(Tool::Codex, "pat").unwrap();
        write_file_store_config(&ps, "pat").unwrap();
        ps.write_file(
            Tool::Codex,
            "pat",
            AUTH_FILE,
            br#"{"agentIdentity":{"id":"agent-123"},"issuedAt":"2026-07-17T00:00:00Z"}"#,
        )
        .unwrap();
        cs.add_profile(
            Tool::Codex,
            "pat",
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::OAuth,
                credential_backend: CredentialBackend::File,
                label: None,
            },
        )
        .unwrap();

        let classification =
            classify_profile(&ps, "pat", AuthMethod::OAuth, CredentialBackend::File).unwrap();
        assert_eq!(classification, CodexAuthClassification::PersonalAccessToken);
        assert!(!classification.is_chatgpt_managed());
    }

    #[test]
    fn apply_live_files_preserves_existing_config_settings() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        std::fs::create_dir_all(user_home.join(".codex")).unwrap();
        std::fs::write(
            user_home.join(".codex").join(CONFIG_FILE),
            "model = \"gpt-5.4\"\n[features]\nunified_exec = true\n",
        )
        .unwrap();

        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();

        apply_live_files(&ps, "main", &user_home).unwrap();

        let contents = std::fs::read_to_string(user_home.join(".codex").join(CONFIG_FILE)).unwrap();
        assert!(contents.contains("model = \"gpt-5.4\""));
        assert!(contents.contains("[features]"));
        assert!(contents.contains("unified_exec = true"));
        assert!(contents.contains("cli_auth_credentials_store = \"file\""));
    }

    #[test]
    fn read_api_key_roundtrip() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();

        assert_eq!(read_api_key(&ps, "main").unwrap(), valid_key());
    }

    #[test]
    fn api_key_file_uses_the_upstream_field() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();
        let bytes = ps.read_file(Tool::Codex, "main", AUTH_FILE).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["OPENAI_API_KEY"], valid_key());
        assert!(json.get("token").is_none());
    }

    #[test]
    fn api_key_reader_accepts_current_and_legacy_profiles() {
        let dir = tempdir().unwrap();
        let (ps, _) = stores(dir.path());
        ps.create(Tool::Codex, "main").unwrap();
        for field in ["OPENAI_API_KEY", "token"] {
            let bytes = serde_json::to_vec(&serde_json::json!({field: valid_key()})).unwrap();
            ps.write_file(Tool::Codex, "main", AUTH_FILE, &bytes)
                .unwrap();
            assert_eq!(read_api_key(&ps, "main").unwrap(), valid_key());
        }
    }

    #[test]
    fn api_key_fields_reject_invalid_or_conflicting_values_without_disclosing_them() {
        for bytes in [
            br#"{"OPENAI_API_KEY":7}"#.as_slice(),
            br#"{"OPENAI_API_KEY":""}"#.as_slice(),
            br#"{"OPENAI_API_KEY":"secret-one","token":"secret-two"}"#.as_slice(),
        ] {
            let error = api_key_from_auth_bytes(bytes).unwrap_err();
            let message = format!("{error:#}");
            assert!(!message.contains("secret-one"));
            assert!(!message.contains("secret-two"));
        }
        assert_eq!(
            api_key_from_auth_bytes(
                br#"{"OPENAI_API_KEY":null,"tokens":{"refresh_token":"oauth"}}"#
            )
            .unwrap(),
            None
        );
        assert_eq!(
            api_key_from_auth_bytes(br#"{"OPENAI_API_KEY":"same","token":"same"}"#)
                .unwrap()
                .as_deref(),
            Some("same")
        );
    }

    #[test]
    fn legacy_api_key_activation_normalizes_live_auth_and_preserves_metadata() {
        let dir = tempdir().unwrap();
        let (ps, _) = stores(dir.path());
        ps.create(Tool::Codex, "work").unwrap();
        let original = br#"{"token":"sk-legacy-fixture","account":{"label":"preserve"}}"#;
        ps.write_file(Tool::Codex, "work", AUTH_FILE, original)
            .unwrap();
        write_file_store_config(&ps, "work").unwrap();
        let user_home = dir.path().join("user");
        std::fs::create_dir_all(user_home.join(".codex")).unwrap();
        std::fs::write(user_home.join(".codex/config.toml"), CONFIG_TOML_CONTENTS).unwrap();
        std::fs::write(user_home.join(".codex/auth.json"), original).unwrap();
        assert!(
            !api_key_live_files_match(&ps, "work", CredentialBackend::File, &user_home).unwrap()
        );
        apply_api_key_live_credentials(&ps, "work", CredentialBackend::File, &user_home).unwrap();
        assert!(
            api_key_live_files_match(&ps, "work", CredentialBackend::File, &user_home).unwrap()
        );
        assert_eq!(
            ps.read_file(Tool::Codex, "work", AUTH_FILE).unwrap(),
            original
        );
        prepare_file_api_key_profile(&ps, "work").unwrap();
        let stored: serde_json::Value =
            serde_json::from_slice(&ps.read_file(Tool::Codex, "work", AUTH_FILE).unwrap()).unwrap();
        assert_eq!(stored["OPENAI_API_KEY"], "sk-legacy-fixture");
        assert!(stored.get("token").is_none());
        assert_eq!(stored["account"]["label"], "preserve");
    }

    #[test]
    fn oauth_activation_preserves_upstream_token_bytes() {
        let dir = tempdir().unwrap();
        let (ps, _) = stores(dir.path());
        ps.create(Tool::Codex, "work").unwrap();
        let original =
            b"{ \"OPENAI_API_KEY\": null, \"tokens\": {\"refresh_token\": \"oauth-fixture\"} }\n";
        ps.write_file(Tool::Codex, "work", AUTH_FILE, original)
            .unwrap();
        let user_home = dir.path().join("user");
        apply_live_credentials(&ps, "work", CredentialBackend::File, &user_home).unwrap();
        assert_eq!(
            std::fs::read(user_home.join(".codex/auth.json")).unwrap(),
            original
        );
        assert_eq!(
            ps.read_file(Tool::Codex, "work", AUTH_FILE).unwrap(),
            original
        );
    }

    #[test]
    fn add_registers_in_config_as_api_key() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), Some("Work".into())).unwrap();

        let config = cs.load().unwrap();
        assert_eq!(
            config.profiles_for(Tool::Codex)["main"].auth_method,
            AuthMethod::ApiKey
        );
        assert_eq!(
            config.profiles_for(Tool::Codex)["main"].label.as_deref(),
            Some("Work")
        );
    }

    #[test]
    #[cfg(unix)]
    fn files_have_600_permissions() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();

        for file in [AUTH_FILE, CONFIG_FILE] {
            let mode = fs::metadata(ps.profile_dir(Tool::Codex, "main").join(file))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "{} should be 0600", file);
        }
    }

    #[test]
    fn duplicate_profile_errors() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();
        let err = add_api_key(&ps, &cs, "main", valid_key(), None).unwrap_err();
        assert!(err.to_string().contains("already exists"));
    }

    #[test]
    fn invalid_key_does_not_create_profile() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", "", None).unwrap_err();
        assert!(!ps.exists(Tool::Codex, "main"));
    }

    #[test]
    fn system_keyring_api_key_add_cleans_secret_when_config_save_fails() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let keyring_dir = dir.path().join("keyring");
        let _guard = EnvVarGuard::set("AISW_KEYRING_TEST_DIR", &keyring_dir);
        let (ps, cs) = stores(dir.path());
        cs.load().unwrap();
        std::fs::create_dir(dir.path().join("config.json.tmp")).unwrap();

        let err = add_api_key_with_backend(
            &ps,
            &cs,
            "main",
            valid_key(),
            None,
            CredentialBackend::SystemKeyring,
        )
        .unwrap_err();

        assert!(
            err.to_string().contains("config.json.tmp"),
            "unexpected error: {err:#}"
        );
        assert!(!ps.exists(Tool::Codex, "main"));
        assert!(secure_store::read_profile_secret(Tool::Codex, "main")
            .unwrap()
            .is_none());
        assert!(!cs
            .load()
            .unwrap()
            .profiles_for(Tool::Codex)
            .contains_key("main"));
    }

    // ---- OAuth tests ----

    // Poll interval used in all OAuth tests.
    const TEST_POLL: Duration = Duration::from_millis(10);

    /// Creates a mock binary that either writes auth.json immediately or exits
    /// without writing anything (for timeout tests).
    ///
    /// No `sleep` is used — `sleep` spawns a child process that becomes an orphan
    /// when the parent shell is SIGKILL'd, which can cause ETXTBSY on path reuse.
    #[cfg(unix)]
    fn make_oauth_mock(dir: &std::path::Path, write_auth: bool) -> PathBuf {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let bin = dir.join("codex");
        let body = if write_auth {
            "[ \"$1\" = \"login\" ] || exit 9\n\
             mkdir -p \"$CODEX_HOME\"\n\
             echo '{\"token\":\"tok\"}' > \"$CODEX_HOME/auth.json\"\n\
             exit 0\n"
        } else {
            "[ \"$1\" = \"login\" ] || exit 9\n\
             exit 0\n"
        };
        fs::write(&bin, format!("#!/bin/sh\n{}", body)).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        bin
    }

    #[test]
    #[cfg(unix)]
    fn oauth_config_toml_written_before_spawn() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        // Verify config.toml exists in the profile dir when the mock binary runs.
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let bin = bin_dir.join("codex");
        fs::write(
            &bin,
            "#!/bin/sh\n\
             [ \"$1\" = \"login\" ] || exit 9\n\
             mkdir -p \"$CODEX_HOME\"\n\
             [ -f \"$CODEX_HOME/config.toml\" ] && touch \"$CODEX_HOME/../config_was_present\"\n\
             echo '{}' > \"$CODEX_HOME/auth.json\"\n\
             exit 0\n",
        )
        .unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "main",
            None,
            &bin,
            CredentialBackend::File,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        let sentinel = ps
            .profile_dir(Tool::Codex, "main")
            .join("config_was_present");
        assert!(
            sentinel.exists(),
            "config.toml was not present when codex was spawned"
        );
    }

    #[test]
    #[cfg(unix)]
    fn oauth_flow_succeeds() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, true);

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "main",
            None,
            &bin,
            CredentialBackend::File,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        assert!(ps.exists(Tool::Codex, "main"));
        let config = cs.load().unwrap();
        assert_eq!(
            config.profiles_for(Tool::Codex)["main"].auth_method,
            AuthMethod::OAuth
        );
    }

    #[test]
    #[cfg(unix)]
    fn system_keyring_oauth_add_cleans_secret_when_config_save_fails() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let keyring_dir = dir.path().join("keyring");
        let _guard = EnvVarGuard::set("AISW_KEYRING_TEST_DIR", &keyring_dir);
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, true);

        let (ps, cs) = stores(dir.path());
        cs.load().unwrap();
        std::fs::create_dir(dir.path().join("config.json.tmp")).unwrap();

        let err = add_oauth_with(
            &ps,
            &cs,
            "main",
            None,
            &bin,
            CredentialBackend::SystemKeyring,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap_err();

        assert!(
            err.to_string().contains("config.json.tmp"),
            "unexpected error: {err:#}"
        );
        assert!(!ps.exists(Tool::Codex, "main"));
        assert!(secure_store::read_profile_secret(Tool::Codex, "main")
            .unwrap()
            .is_none());
        assert!(!cs
            .load()
            .unwrap()
            .profiles_for(Tool::Codex)
            .contains_key("main"));
    }

    #[test]
    #[cfg(unix)]
    fn oauth_flow_times_out_and_cleans_up() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        // Mock exits immediately without writing auth.json.  The poll loop checks
        // for the file (not whether the child is alive), so it keeps retrying until
        // the deadline — no long-lived orphan processes.
        let bin = make_oauth_mock(&bin_dir, false);

        let (ps, cs) = stores(dir.path());
        let err = add_oauth_with(
            &ps,
            &cs,
            "main",
            None,
            &bin,
            CredentialBackend::File,
            Duration::from_millis(200),
            TEST_POLL,
        )
        .unwrap_err();

        let message = err.to_string();
        assert!(
            message.contains("exited before aisw could capture credentials")
                || message.contains("timed out"),
            "unexpected error: {message}"
        );
        assert!(!ps.exists(Tool::Codex, "main"));
    }

    #[test]
    #[cfg(unix)]
    fn oauth_auth_json_has_600_permissions() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, true);

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "main",
            None,
            &bin,
            CredentialBackend::File,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        let path = ps.profile_dir(Tool::Codex, "main").join(AUTH_FILE);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    #[cfg(unix)]
    fn oauth_uses_standard_login_command() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let bin = bin_dir.join("codex");
        fs::write(
            &bin,
            "#!/bin/sh\n\
             mkdir -p \"$CODEX_HOME\"\n\
             printf '%s %s' \"$1\" \"$2\" > \"$CODEX_HOME/../login_args\"\n\
             echo '{}' > \"$CODEX_HOME/auth.json\"\n\
             exit 0\n",
        )
        .unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "main",
            None,
            &bin,
            CredentialBackend::File,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        let sentinel = ps.profile_dir(Tool::Codex, "main").join("login_args");
        assert_eq!(fs::read_to_string(&sentinel).unwrap(), "login ");
    }

    #[test]
    #[cfg(unix)]
    fn oauth_duplicate_identity_is_rejected_and_cleaned_up() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let bin = bin_dir.join("codex");
        fs::write(
            &bin,
            "#!/bin/sh\n\
             tmp=\"$CODEX_HOME/auth.json.tmp\"\n\
             echo '{\"account\":{\"email\":\"burak@example.com\"}}' > \"$tmp\"\n\
             mv \"$tmp\" \"$CODEX_HOME/auth.json\"\n",
        )
        .unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();

        let (ps, cs) = stores(dir.path());
        ps.create(Tool::Codex, "work").unwrap();
        write_file_store_config(&ps, "work").unwrap();
        ps.write_file(
            Tool::Codex,
            "work",
            AUTH_FILE,
            br#"{"account":{"email":"burak@example.com"}}"#,
        )
        .unwrap();
        cs.add_profile(
            Tool::Codex,
            "work",
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::OAuth,
                credential_backend: CredentialBackend::File,
                label: None,
            },
        )
        .unwrap();

        let err = add_oauth_with(
            &ps,
            &cs,
            "alias",
            None,
            &bin,
            CredentialBackend::File,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap_err();

        assert!(err.to_string().contains("already exists as 'work'"));
        assert!(!ps.exists(Tool::Codex, "alias"));
    }

    // ---- merge_file_store_config tests ----

    #[test]
    fn merge_file_store_config_replaces_existing_key() {
        let input = "model = \"gpt-5.4\"\ncli_auth_credentials_store = \"keyring\"\n";
        let output = merge_file_store_config(input);
        assert_eq!(
            output,
            "model = \"gpt-5.4\"\ncli_auth_credentials_store = \"file\"\n"
        );
    }

    #[test]
    fn merge_file_store_config_appends_when_key_absent() {
        let input = "model = \"gpt-5.4\"\n";
        let output = merge_file_store_config(input);
        assert_eq!(
            output,
            "model = \"gpt-5.4\"\ncli_auth_credentials_store = \"file\"\n"
        );
    }

    #[test]
    fn merge_file_store_config_handles_no_trailing_newline() {
        // The function inserts a blank line when the existing content has no trailing
        // newline, to ensure the appended key is separated from the final line.
        let input = "model = \"gpt-5.4\"";
        let output = merge_file_store_config(input);
        assert_eq!(
            output,
            "model = \"gpt-5.4\"\n\ncli_auth_credentials_store = \"file\"\n"
        );
    }

    #[test]
    fn merge_file_store_config_is_idempotent() {
        let first = merge_file_store_config("model = \"gpt-5.4\"\n");
        let second = merge_file_store_config(&first);
        assert_eq!(first, second);
    }

    // ---- config_uses_file_store tests ----

    #[test]
    fn config_uses_file_store_returns_true_for_file() {
        assert!(config_uses_file_store(
            "cli_auth_credentials_store = \"file\"\n"
        ));
    }

    #[test]
    fn config_uses_file_store_returns_false_for_keyring() {
        assert!(!config_uses_file_store(
            "cli_auth_credentials_store = \"keyring\"\n"
        ));
    }

    #[test]
    fn config_uses_file_store_returns_false_when_absent() {
        assert!(!config_uses_file_store("model = \"gpt-5.4\"\n"));
    }

    // ---- live_files_match tests ----

    #[test]
    fn live_files_match_returns_true_when_auth_and_config_match() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();
        apply_live_files(&ps, "main", &user_home).unwrap();

        assert!(live_files_match(&ps, "main", CredentialBackend::File, &user_home).unwrap());
    }

    #[test]
    fn live_files_match_returns_false_when_config_absent() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        std::fs::create_dir_all(user_home.join(".codex")).unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();
        // write auth.json but no config.toml
        let auth_bytes = ps.read_file(Tool::Codex, "main", AUTH_FILE).unwrap();
        std::fs::write(user_home.join(".codex").join(AUTH_FILE), &auth_bytes).unwrap();

        assert!(!live_files_match(&ps, "main", CredentialBackend::File, &user_home).unwrap());
    }

    #[test]
    fn live_files_match_returns_false_when_auth_differs() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();
        apply_live_files(&ps, "main", &user_home).unwrap();
        // Overwrite live auth.json with a different key.
        std::fs::write(
            user_home.join(".codex").join(AUTH_FILE),
            br#"{"token":"sk-different-key"}"#,
        )
        .unwrap();

        assert!(!live_files_match(&ps, "main", CredentialBackend::File, &user_home).unwrap());
    }

    // ---- desired_live_file_store_config / TOML validation tests ----

    #[test]
    fn apply_live_files_rejects_malformed_config_toml() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        std::fs::create_dir_all(user_home.join(".codex")).unwrap();
        // Write a config.toml that is not valid TOML.
        std::fs::write(
            user_home.join(".codex").join(CONFIG_FILE),
            b"this is not = valid [ toml !!!\n",
        )
        .unwrap();

        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();

        let err = apply_live_files(&ps, "main", &user_home).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("not valid TOML"),
            "expected TOML validation error, got: {msg}"
        );
        // The original file must be untouched — live_apply transaction never committed.
        let on_disk = std::fs::read_to_string(user_home.join(".codex").join(CONFIG_FILE)).unwrap();
        assert!(
            on_disk.contains("this is not"),
            "original config.toml was modified despite error"
        );
    }

    #[test]
    fn apply_live_files_merges_into_existing_valid_config() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        std::fs::create_dir_all(user_home.join(".codex")).unwrap();
        // Simulate a user's existing Codex config with custom settings.
        std::fs::write(
            user_home.join(".codex").join(CONFIG_FILE),
            b"model = \"o3\"\n[features]\nunified_exec = true\n",
        )
        .unwrap();

        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();
        apply_live_files(&ps, "main", &user_home).unwrap();

        let contents = std::fs::read_to_string(user_home.join(".codex").join(CONFIG_FILE)).unwrap();
        assert!(contents.contains("model = \"o3\""), "model key lost");
        assert!(contents.contains("[features]"), "[features] section lost");
        assert!(
            contents.contains("unified_exec = true"),
            "unified_exec key lost"
        );
        assert!(
            contents.contains("cli_auth_credentials_store = \"file\""),
            "required key not present"
        );
    }

    #[test]
    fn apply_live_files_replaces_keyring_store_with_file() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        std::fs::create_dir_all(user_home.join(".codex")).unwrap();
        std::fs::write(
            user_home.join(".codex").join(CONFIG_FILE),
            b"cli_auth_credentials_store = \"keyring\"\n",
        )
        .unwrap();

        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();
        apply_live_files(&ps, "main", &user_home).unwrap();

        let contents = std::fs::read_to_string(user_home.join(".codex").join(CONFIG_FILE)).unwrap();
        assert!(
            contents.contains("cli_auth_credentials_store = \"file\""),
            "keyring not replaced with file"
        );
        assert!(
            !contents.contains("keyring"),
            "keyring value still present after merge"
        );
    }

    #[test]
    fn apply_live_files_creates_config_when_absent() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        // No pre-existing config.toml.
        std::fs::create_dir_all(user_home.join(".codex")).unwrap();

        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "main", valid_key(), None).unwrap();
        apply_live_files(&ps, "main", &user_home).unwrap();

        let contents = std::fs::read_to_string(user_home.join(".codex").join(CONFIG_FILE)).unwrap();
        assert_eq!(contents, CONFIG_TOML_CONTENTS);
    }
}
