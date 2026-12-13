use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use chrono::Utc;

use super::files;
use super::identity;
use crate::config::{AuthMethod, ConfigStore, CredentialBackend, ProfileMeta};
use crate::live_apply::LiveFileChange;
use crate::profile::ProfileStore;
use crate::terminal::TerminalGuard;
use crate::types::Tool;

const ENV_FILE: &str = ".env";
const KEY_VAR: &str = "GEMINI_API_KEY";

// Gemini CLI stores its OAuth token cache under $HOME/.gemini/.
// GEMINI_CLI_HOME overrides the home directory used for config storage
// (Gemini creates .gemini/ inside it). We set GEMINI_CLI_HOME to a scratch
// dir so Gemini writes its cache there, then copy everything into the aisw
// profile dir. On switch, copy back to $HOME/.gemini/ (see apply_token_cache).
const GEMINI_CACHE_DIR: &str = ".gemini";
const OAUTH_TIMEOUT: Duration = Duration::from_secs(120);
const OAUTH_PRIMARY_FILES: &[&str] = &["oauth_creds.json"];
const POST_AUTH_EXIT_GRACE: Duration = Duration::from_secs(2);

pub fn live_dir(user_home: &Path) -> PathBuf {
    user_home.join(GEMINI_CACHE_DIR)
}

fn uses_encrypted_oauth_storage() -> bool {
    std::env::var("GEMINI_FORCE_ENCRYPTED_FILE_STORAGE").as_deref() == Ok("true")
}

fn ensure_file_oauth_storage() -> Result<()> {
    if uses_encrypted_oauth_storage() {
        bail!("Gemini encrypted OAuth storage is not supported by aisw file profiles. Disable GEMINI_FORCE_ENCRYPTED_FILE_STORAGE and sign in with file storage, or use an API-key profile.");
    }
    Ok(())
}

fn selected_auth_type(gemini_dir: &Path) -> Result<Option<String>> {
    let path = gemini_dir.join("settings.json");
    crate::live_apply::validate_live_path(gemini_dir.parent().unwrap_or(gemini_dir), &path)?;
    if !path.exists() {
        return Ok(None);
    }
    let settings: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)
        .with_context(|| format!("could not parse {}", path.display()))?;
    Ok(settings
        .pointer("/security/auth/selectedType")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned))
}

fn provider_settings(bytes: Option<&[u8]>, selected_type: &str) -> Result<Vec<u8>> {
    let mut settings: serde_json::Value = match bytes {
        Some(bytes) => serde_json::from_slice(bytes).context("could not parse Gemini settings")?,
        None => serde_json::json!({}),
    };
    let root = settings
        .as_object_mut()
        .context("Gemini settings must be a JSON object")?;
    let security = root
        .entry("security")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .context("Gemini security settings must be a JSON object")?;
    let auth = security
        .entry("auth")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .context("Gemini auth settings must be a JSON object")?;
    auth.insert("selectedType".to_owned(), serde_json::json!(selected_type));
    serde_json::to_vec_pretty(&settings).context("could not serialize Gemini settings")
}

fn api_provider(env: &[u8]) -> &str {
    let vertex = std::str::from_utf8(env).ok().is_some_and(|text| {
        text.lines().rev().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == "GOOGLE_GENAI_USE_VERTEXAI")
                .then_some(value.trim().trim_matches(['\"', '\'']))
        }) == Some("true")
    });
    if vertex {
        "vertex-ai"
    } else {
        "gemini-api-key"
    }
}

pub(crate) fn copy_live_env_into_profile(
    profile_store: &ProfileStore,
    name: &str,
    env_path: &Path,
) -> Result<()> {
    let gemini_dir = env_path.parent().context("Gemini env file has no parent")?;
    crate::live_apply::validate_live_path(gemini_dir.parent().unwrap_or(gemini_dir), env_path)?;
    let mut bytes = std::fs::read(env_path)?;
    // A persisted provider can override the env flag; retain its choice in the env-only profile.
    match selected_auth_type(gemini_dir)?.as_deref() {
        Some("vertex-ai") if api_provider(&bytes) != "vertex-ai" => {
            bytes.extend_from_slice(b"\nGOOGLE_GENAI_USE_VERTEXAI=true\n")
        }
        Some("gemini-api-key") if api_provider(&bytes) == "vertex-ai" => {
            bytes.extend_from_slice(b"\nGOOGLE_GENAI_USE_VERTEXAI=false\n")
        }
        _ => {}
    }
    profile_store.write_file(Tool::Gemini, name, ENV_FILE, &bytes)
}

pub(crate) fn state_files(dir: &Path) -> Result<Vec<files::RegularFile>> {
    files::list_regular_files_recursive_excluding(
        dir,
        &[
            super::antigravity::SESSION_MARKER,
            "antigravity-cli",
            "antigravity",
            "antigravity-ide",
            "config",
        ],
    )
}

#[derive(Debug, Clone)]
pub struct LiveImportSelection {
    pub method: AuthMethod,
    pub source_description: String,
    pub env_file: PathBuf,
    pub oauth_files: Vec<files::RegularFile>,
    pub has_both_sources: bool,
}

pub fn detect_live_import_selection(user_home: &Path) -> Result<Option<LiveImportSelection>> {
    let gemini_dir = live_dir(user_home);
    let env_file = gemini_dir.join(ENV_FILE);
    let selected = selected_auth_type(&gemini_dir)?;
    if selected.as_deref() == Some("oauth-personal") {
        ensure_file_oauth_storage()?;
    }
    let oauth_files = if env_file.exists() && uses_encrypted_oauth_storage() {
        Vec::new()
    } else {
        live_oauth_files_for_import(user_home)?
    };
    let has_env = env_file.exists();
    let has_oauth = !oauth_files.is_empty();

    if !has_env && !has_oauth {
        return Ok(None);
    }

    let (method, source_description) =
        if has_env && !(has_oauth && selected.as_deref() == Some("oauth-personal")) {
            (AuthMethod::ApiKey, format!("found {}", env_file.display()))
        } else {
            let primary_file = preferred_live_oauth_file(&oauth_files)
                .context("could not determine primary Gemini OAuth credential file")?;
            (
                AuthMethod::OAuth,
                live_import_source_description(&primary_file.path, oauth_files.len()),
            )
        };

    Ok(Some(LiveImportSelection {
        method,
        source_description,
        env_file,
        oauth_files,
        has_both_sources: has_env && has_oauth,
    }))
}

pub fn live_oauth_files_for_import(user_home: &Path) -> Result<Vec<files::RegularFile>> {
    let gemini_dir = live_dir(user_home);
    if !gemini_dir.exists() || !has_oauth_credentials(&gemini_dir)? {
        return Ok(Vec::new());
    }
    ensure_file_oauth_storage()?;
    if selected_auth_type(&gemini_dir)?
        .as_deref()
        .is_some_and(|selected| selected != "oauth-personal")
    {
        return Ok(Vec::new());
    }
    let mut files = state_files(&gemini_dir)?
        .into_iter()
        .filter(|file| file.file_name != OsStr::new(ENV_FILE))
        .collect::<Vec<_>>();
    files.sort_by(|a, b| a.file_name.cmp(&b.file_name));
    Ok(files)
}

pub fn preferred_live_oauth_file(files: &[files::RegularFile]) -> Option<&files::RegularFile> {
    files
        .iter()
        .find(|file| {
            Path::new(&file.file_name)
                .file_name()
                .is_some_and(|name| name == OsStr::new("settings.json"))
        })
        .or_else(|| {
            files.iter().find(|file| {
                Path::new(&file.file_name)
                    .file_name()
                    .is_some_and(|name| name == OsStr::new("oauth_creds.json"))
            })
        })
        .or_else(|| files.first())
}

pub fn live_import_source_description(path: &Path, total_files: usize) -> String {
    if total_files > 1 {
        format!("found {} (+{} more files)", path.display(), total_files - 1)
    } else {
        format!("found {}", path.display())
    }
}

pub fn existing_oauth_profile_for_live_files(
    profile_store: &ProfileStore,
    config_store: &ConfigStore,
    files: &[files::RegularFile],
) -> Result<Option<String>> {
    let Some(file) = preferred_live_oauth_file(files) else {
        return Ok(None);
    };
    let bytes = std::fs::read(&file.path)
        .with_context(|| format!("could not read {}", file.path.display()))?;
    identity::existing_oauth_profile_for_json_bytes(
        profile_store,
        config_store,
        Tool::Gemini,
        &bytes,
    )
}

pub fn copy_live_oauth_files_into_profile(
    profile_store: &ProfileStore,
    profile_name: &str,
    files: &[files::RegularFile],
) -> Result<()> {
    for file in files {
        let file_name = file.file_name.to_string_lossy().into_owned();
        profile_store.copy_file_into(Tool::Gemini, profile_name, &file.path, &file_name)?;
    }

    Ok(())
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
    debug_assert_eq!(backend, CredentialBackend::File);

    if let Some(existing_name) = identity::existing_api_key_profile_for_secret(
        profile_store,
        config_store,
        Tool::Gemini,
        key,
    )? {
        bail!(
            "Gemini API key already exists as profile '{}'.\n  \
             Use that profile or provide a different API key.",
            existing_name
        );
    }

    profile_store.create(Tool::Gemini, name)?;

    let env_contents = format!("{}={}\n", KEY_VAR, key);
    files::cleanup_profile_on_error(
        profile_store.write_file(Tool::Gemini, name, ENV_FILE, env_contents.as_bytes()),
        profile_store,
        Tool::Gemini,
        name,
    )?;

    files::cleanup_profile_on_error(
        config_store.add_profile(
            Tool::Gemini,
            name,
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::ApiKey,
                credential_backend: backend,
                label,
            },
        ),
        profile_store,
        Tool::Gemini,
        name,
    )?;

    Ok(())
}

pub fn validate_api_key(key: &str) -> Result<()> {
    crate::auth::validate_api_key_charset(
        key,
        "Gemini",
        "Get your API key at aistudio.google.com → Get API Key.",
    )
}

/// Read the stored API key from a profile's .env file.
pub fn read_api_key(profile_store: &ProfileStore, name: &str) -> Result<String> {
    let bytes = profile_store.read_file(Tool::Gemini, name, ENV_FILE)?;
    let contents = std::str::from_utf8(&bytes)
        .map_err(|e| anyhow::anyhow!("could not read .env file: {}", e))?;
    for line in contents.lines() {
        if let Some(val) = line.strip_prefix(&format!("{}=", KEY_VAR)) {
            return Ok(val.to_owned());
        }
    }
    anyhow::bail!(
        ".env file for profile '{}' is missing the '{}' entry.\n  \
         Run 'aisw remove gemini {}' then 'aisw add gemini {}' to reconfigure.",
        name,
        KEY_VAR,
        name,
        name
    )
}

/// Apply a profile's .env file to `dest` (typically `~/.gemini/.env`).
pub fn apply_env_file(
    profile_store: &ProfileStore,
    name: &str,
    dest: &std::path::Path,
) -> Result<()> {
    let gemini_dir = dest.parent().context("Gemini env file has no parent")?;
    let root = gemini_dir.parent().unwrap_or(gemini_dir);
    let settings_path = gemini_dir.join("settings.json");
    crate::live_apply::validate_live_path(root, &settings_path)?;
    let previous = if settings_path.exists() {
        Some(std::fs::read(&settings_path)?)
    } else {
        None
    };
    let env = profile_store.read_file(Tool::Gemini, name, ENV_FILE)?;
    let settings = provider_settings(previous.as_deref(), api_provider(&env))?;
    crate::live_apply::apply_transaction(
        root,
        vec![
            LiveFileChange::write(dest.to_path_buf(), env),
            LiveFileChange::write(settings_path, settings),
        ],
    )
}

pub fn live_env_matches(profile_store: &ProfileStore, name: &str, dest: &Path) -> Result<bool> {
    if !files::stored_profile_file_matches_live(profile_store, Tool::Gemini, name, ENV_FILE, dest)?
    {
        return Ok(false);
    }
    let env = profile_store.read_file(Tool::Gemini, name, ENV_FILE)?;
    Ok(
        selected_auth_type(dest.parent().context("Gemini env file has no parent")?)?
            .as_deref()
            .map_or(true, |selected| selected == api_provider(&env)),
    )
}

/// Start the Gemini OAuth flow using the installed `gemini` binary.
///
/// Sets `GEMINI_CLI_HOME` so Gemini writes its token cache to a scratch
/// directory we control, without touching the real HOME. After the process
/// exits (or times out), copies all files from `<scratch>/.gemini/` into the
/// aisw profile dir with 0600 permissions.
pub fn add_oauth(
    profile_store: &ProfileStore,
    config_store: &ConfigStore,
    name: &str,
    label: Option<String>,
    gemini_bin: &Path,
) -> Result<()> {
    add_oauth_with(
        profile_store,
        config_store,
        name,
        label,
        gemini_bin,
        OAUTH_TIMEOUT,
        Duration::from_millis(500),
    )
}

#[cfg(any(test, debug_assertions))]
pub fn add_oauth_with_for_test(
    profile_store: &ProfileStore,
    config_store: &ConfigStore,
    name: &str,
    label: Option<String>,
    gemini_bin: &Path,
    timeout: Duration,
    poll_interval: Duration,
) -> Result<()> {
    add_oauth_with(
        profile_store,
        config_store,
        name,
        label,
        gemini_bin,
        timeout,
        poll_interval,
    )
}

fn add_oauth_with(
    profile_store: &ProfileStore,
    config_store: &ConfigStore,
    name: &str,
    label: Option<String>,
    gemini_bin: &Path,
    timeout: Duration,
    poll_interval: Duration,
) -> Result<()> {
    let profile_dir = profile_store.create(Tool::Gemini, name)?;

    let result = files::cleanup_profile_on_error(
        run_oauth_flow(gemini_bin, &profile_dir, timeout, poll_interval),
        profile_store,
        Tool::Gemini,
        name,
    )?;

    if result == 0 {
        files::cleanup_profile(profile_store, Tool::Gemini, name);
        bail!(
            "Gemini login completed but no credential files were found in the token cache.\n  \
             The OAuth flow may have failed silently. Try running 'aisw add gemini {}' again,\n  \
             or use an API key instead: 'aisw add gemini {} --api-key <key>'.",
            name,
            name
        );
    }

    files::cleanup_profile_on_error(
        identity::ensure_unique_oauth_identity(
            profile_store,
            config_store,
            Tool::Gemini,
            name,
            CredentialBackend::File,
        ),
        profile_store,
        Tool::Gemini,
        name,
    )?;

    files::cleanup_profile_on_error(
        config_store.add_profile(
            Tool::Gemini,
            name,
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::OAuth,
                credential_backend: CredentialBackend::File,
                label,
            },
        ),
        profile_store,
        Tool::Gemini,
        name,
    )?;

    // Best-effort identity display after capture
    match extract_captured_identity(profile_store, name) {
        Some(email) => crate::output::print_kv("Captured account", &email),
        None => crate::output::print_info("(could not verify captured identity)"),
    }

    Ok(())
}

/// Decode `oauth_creds.json` from the profile dir and extract the identity using canonical project logic.
pub fn extract_captured_identity(profile_store: &ProfileStore, name: &str) -> Option<String> {
    let bytes = profile_store
        .read_file(Tool::Gemini, name, "oauth_creds.json")
        .ok()?;
    identity::resolve_identity_from_json_bytes(&bytes)
        .ok()
        .flatten()
}

/// Spawn `gemini` with an overridden HOME, wait for it to exit, then copy
/// the resulting `$scratch/.gemini/` files into `profile_dir`.
/// Returns the number of files captured.
fn run_oauth_flow(
    gemini_bin: &Path,
    profile_dir: &Path,
    timeout: Duration,
    poll_interval: Duration,
) -> Result<usize> {
    ensure_file_oauth_storage()?;
    let scratch = create_scratch_dir()?;
    let scratch_workdir = scratch.join("workspace");
    std::fs::create_dir(&scratch_workdir).with_context(|| {
        format!(
            "could not create Gemini scratch workspace {}",
            scratch_workdir.display()
        )
    })?;
    prepare_scratch_home(&scratch, &scratch_workdir)?;

    crate::output::print_info("Steps:");
    crate::output::print_info("  1. Complete Gemini sign-in in your browser");
    crate::output::print_info("  2. Stay in this terminal; aisw will detect completion");

    let result = (|| {
        let terminal = TerminalGuard::capture_for_restore();
        let mut child = spawn_oauth_child(gemini_bin, &scratch, &scratch_workdir)?;

        let cache_dir = scratch.join(GEMINI_CACHE_DIR);
        let deadline = std::time::Instant::now() + timeout;

        loop {
            let captured = capture_oauth_cache_into_profile(&cache_dir, profile_dir)?;
            if captured > 0 {
                terminal.restore();
                finalize_child_after_success(&mut child, POST_AUTH_EXIT_GRACE);
                return Ok(captured);
            }

            if let Some(status) = child.try_wait().context("could not poll child process")? {
                terminal.restore();
                if !status.success() {
                    bail!(
                        "gemini exited with status {}. Check for errors above.",
                        status
                    );
                }
                return capture_oauth_cache_into_profile(&cache_dir, profile_dir);
            }

            if std::time::Instant::now() >= deadline {
                terminal.restore();
                stop_interactive_child(&mut child);
                bail!("Gemini login timed out after {}s.", timeout.as_secs());
            }

            std::thread::sleep(poll_interval);
        }
    })();

    // Always clean up the scratch HOME regardless of outcome. On success the
    // credential files have already been copied into the profile directory.
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

fn spawn_oauth_child(
    gemini_bin: &Path,
    scratch: &Path,
    scratch_workdir: &Path,
) -> Result<std::process::Child> {
    #[cfg(target_os = "macos")]
    {
        let child = Command::new("/usr/bin/script")
            .arg("-q")
            .arg("/dev/null")
            .arg(gemini_bin)
            .env("GEMINI_CLI_HOME", scratch)
            .current_dir(scratch_workdir)
            .spawn()
            .with_context(|| format!("could not spawn {}", gemini_bin.display()))?;
        Ok(child)
    }

    #[cfg(not(target_os = "macos"))]
    {
        let mut cmd = Command::new(gemini_bin);
        cmd.env("GEMINI_CLI_HOME", scratch)
            .current_dir(scratch_workdir);
        let child = cmd
            .spawn()
            .with_context(|| format!("could not spawn {}", gemini_bin.display()))?;
        Ok(child)
    }
}

fn stop_interactive_child(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as i32;
        let _ = unsafe { libc::kill(pid, libc::SIGINT) };
        for _ in 0..10 {
            if child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        // Best effort: terminate direct descendants before escalating parent.
        #[cfg(target_os = "linux")]
        kill_child_descendants(pid, libc::SIGTERM);

        let _ = unsafe { libc::kill(pid, libc::SIGTERM) };
        for _ in 0..10 {
            if child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        #[cfg(target_os = "linux")]
        kill_child_descendants(pid, libc::SIGKILL);
    }

    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(target_os = "linux")]
fn kill_child_descendants(root_pid: i32, signal: i32) {
    fn read_children(pid: i32) -> Vec<i32> {
        let path = format!("/proc/{}/task/{}/children", pid, pid);
        let Ok(contents) = std::fs::read_to_string(path) else {
            return Vec::new();
        };
        contents
            .split_whitespace()
            .filter_map(|s| s.parse::<i32>().ok())
            .collect()
    }

    fn walk(pid: i32, out: &mut Vec<i32>) {
        for child in read_children(pid) {
            out.push(child);
            walk(child, out);
        }
    }

    let mut descendants = Vec::new();
    walk(root_pid, &mut descendants);
    for pid in descendants.into_iter().rev() {
        let _ = unsafe { libc::kill(pid, signal) };
    }
}

fn finalize_child_after_success(child: &mut std::process::Child, grace: Duration) {
    let deadline = std::time::Instant::now() + grace;
    while std::time::Instant::now() < deadline {
        if child.try_wait().ok().flatten().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    stop_interactive_child(child);
}

fn prepare_scratch_home(scratch: &Path, scratch_workdir: &Path) -> Result<()> {
    let gemini_dir = scratch.join(GEMINI_CACHE_DIR);
    std::fs::create_dir(&gemini_dir)
        .with_context(|| format!("could not create {}", gemini_dir.display()))?;
    let trusted_folders = serde_json::json!({
        scratch_workdir.display().to_string(): "TRUST_FOLDER"
    });
    std::fs::write(
        gemini_dir.join("trustedFolders.json"),
        serde_json::to_vec_pretty(&trusted_folders)
            .context("could not serialize Gemini trusted folders")?,
    )
    .with_context(|| {
        format!(
            "could not write {}",
            gemini_dir.join("trustedFolders.json").display()
        )
    })?;
    Ok(())
}

fn create_scratch_dir() -> Result<std::path::PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    // Use an atomic counter for uniqueness within one process and a time-based
    // suffix to avoid collisions with stale directories from previous runs.
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let temp_root = std::env::temp_dir();
    let pid = std::process::id();

    for _ in 0..32 {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = temp_root.join(format!("aisw-gemini-{}-{}-{}", pid, id, nanos));

        match std::fs::create_dir(&dir) {
            Ok(_) => return Ok(dir),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("could not create scratch dir {}", dir.display()))
            }
        }
    }

    bail!("could not create a unique Gemini scratch directory after multiple attempts")
}

/// Copy every file from `cache_dir` into `profile_dir`, enforcing 0600.
/// Returns count of files copied.
fn capture_oauth_cache_into_profile(cache_dir: &Path, profile_dir: &Path) -> Result<usize> {
    if !cache_dir.exists() {
        return Ok(0);
    }
    if !has_oauth_credentials(cache_dir)? {
        return Ok(0);
    }
    let mut count = 0;
    for file in state_files(cache_dir)? {
        let dst = profile_dir.join(&file.file_name);
        crate::live_apply::validate_live_path(profile_dir, &dst)?;
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("could not create {}", parent.display()))?;
        }
        std::fs::copy(&file.path, &dst).with_context(|| {
            format!(
                "could not copy {} to {}",
                file.path.display(),
                dst.display()
            )
        })?;
        files::set_permissions_600(&dst)?;
        count += 1;
    }
    Ok(count)
}

fn has_oauth_credentials(cache_dir: &Path) -> Result<bool> {
    for file in state_files(cache_dir)? {
        let Some(name) = Path::new(&file.file_name).file_name() else {
            continue;
        };
        let name = name.to_string_lossy();
        if OAUTH_PRIMARY_FILES
            .iter()
            .any(|candidate| *candidate == name)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Copy token cache files from a profile dir back to `~/.gemini/` (the active location).
pub fn apply_token_cache(
    profile_store: &ProfileStore,
    name: &str,
    gemini_dir: &Path,
) -> Result<()> {
    ensure_file_oauth_storage()?;
    std::fs::create_dir_all(gemini_dir)
        .with_context(|| format!("could not create {}", gemini_dir.display()))?;

    let profile_dir = profile_store.validated_profile_dir(Tool::Gemini, name)?;
    let mut expected_files = std::collections::BTreeSet::new();
    let mut changes = Vec::new();
    for file in state_files(&profile_dir)? {
        // Skip the .env file — that's for API key profiles.
        if file.file_name == std::ffi::OsStr::new(ENV_FILE)
            || file.file_name == std::ffi::OsStr::new("settings.json")
        {
            continue;
        }
        expected_files.insert(file.file_name.clone());
        let dst = gemini_dir.join(&file.file_name);
        let contents = std::fs::read(&file.path)
            .with_context(|| format!("could not read {}", file.path.display()))?;
        changes.push(LiveFileChange::write(dst, contents));
    }

    let stored_settings_path = profile_dir.join("settings.json");
    let current_settings_path = gemini_dir.join("settings.json");
    crate::live_apply::validate_live_path(
        gemini_dir.parent().unwrap_or(gemini_dir),
        &current_settings_path,
    )?;
    let previous_settings = if stored_settings_path.exists() {
        Some(profile_store.read_file(Tool::Gemini, name, "settings.json")?)
    } else if current_settings_path.exists() {
        Some(std::fs::read(&current_settings_path)?)
    } else {
        None
    };
    expected_files.insert(std::ffi::OsString::from("settings.json"));
    changes.push(LiveFileChange::write(
        current_settings_path,
        provider_settings(previous_settings.as_deref(), "oauth-personal")?,
    ));

    for live_file in state_files(gemini_dir)? {
        if live_file.file_name == std::ffi::OsStr::new(ENV_FILE) {
            continue;
        }
        if !expected_files.contains(&live_file.file_name) {
            changes.push(LiveFileChange::delete(live_file.path));
        }
    }

    let env_file = gemini_dir.join(ENV_FILE);
    changes.push(LiveFileChange::delete(env_file));

    let root = gemini_dir.parent().unwrap_or(gemini_dir);
    crate::live_apply::apply_transaction(root, changes)
}

pub fn live_token_cache_matches(
    profile_store: &ProfileStore,
    name: &str,
    gemini_dir: &Path,
) -> Result<bool> {
    ensure_file_oauth_storage()?;
    let profile_dir = profile_store.validated_profile_dir(Tool::Gemini, name)?;
    if !gemini_dir.exists() {
        return Ok(false);
    }
    if gemini_dir.join(ENV_FILE).exists()
        && selected_auth_type(gemini_dir)?.as_deref() != Some("oauth-personal")
    {
        return Ok(false);
    }

    let stored_path = profile_dir.join("oauth_creds.json");
    let live_path = gemini_dir.join("oauth_creds.json");
    if !stored_path.exists() || !live_path.exists() {
        return Ok(false);
    }
    let stored = profile_store.read_file(Tool::Gemini, name, "oauth_creds.json")?;
    let live = std::fs::read(&live_path)
        .with_context(|| format!("could not read {}", live_path.display()))?;
    let same_account = files::json_equal(&stored, &live)?
        || identity::oauth_identity_matches(Tool::Gemini, &stored, &live)?;
    let settings_path = gemini_dir.join("settings.json");
    let provider_matches = if settings_path.exists() {
        let settings: serde_json::Value = serde_json::from_slice(&std::fs::read(&settings_path)?)?;
        settings
            .pointer("/security/auth/selectedType")
            .map_or(true, |provider| provider.as_str() == Some("oauth-personal"))
    } else {
        true
    };
    Ok(same_account && provider_matches)
}

// ---- Automatic synchronization ----

pub fn sync_profile_from_live_if_same_identity(
    profile_store: &ProfileStore,
    name: &str,
    user_home: &Path,
) -> Result<bool> {
    let gemini_dir = live_dir(user_home);
    if !gemini_dir.exists() {
        return Ok(false);
    }

    let stored = profile_store.read_file(Tool::Gemini, name, "oauth_creds.json")?;
    let oauth_files = live_oauth_files_for_import(user_home)?;
    let Some(live_file) = oauth_files
        .iter()
        .find(|file| file.file_name == "oauth_creds.json")
    else {
        return Ok(false);
    };
    let live = std::fs::read(&live_file.path)?;
    if !identity::oauth_identity_matches(Tool::Gemini, &stored, &live)? {
        return Ok(false);
    }

    for file in oauth_files {
        let file_name = file.file_name.to_string_lossy().into_owned();
        let bytes = std::fs::read(&file.path)?;
        profile_store.write_file(Tool::Gemini, name, &file_name, &bytes)?;
    }

    Ok(true)
}

#[cfg(test)]
fn make_fixture_jwt(email: &str) -> String {
    let payload_json = format!(r#"{{"email":"{}","exp":9999999999}}"#, email);
    let payload = crate::util::jwt::encode_jwt_payload_for_test(payload_json.as_bytes());
    format!("eyJhbGciOiJIUzI1NiJ9.{}.sig", payload)
}

#[cfg(test)]
mod sync_tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn sync_profile_from_live_updates_when_identity_matches() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("user");
        std::fs::create_dir_all(user_home.join(".gemini")).unwrap();

        let ps = ProfileStore::new(&home);
        let name = "work";

        // Mock a valid 3-part id_token with email (canonical logic requires 3 parts)
        let id_token = make_fixture_jwt("user@example.com");

        // 1. Create a profile with old credentials
        ps.create(Tool::Gemini, name).unwrap();
        let old_creds = serde_json::json!({
            "id_token": id_token,
            "access_token": "old"
        });
        ps.write_file(
            Tool::Gemini,
            name,
            "oauth_creds.json",
            &serde_json::to_vec(&old_creds).unwrap(),
        )
        .unwrap();

        // 2. Prepare live state with new token but SAME identity
        let new_creds = serde_json::json!({
            "id_token": id_token,
            "access_token": "new"
        });
        std::fs::write(
            user_home.join(".gemini").join("oauth_creds.json"),
            serde_json::to_vec(&new_creds).unwrap(),
        )
        .unwrap();

        // 3. Trigger sync
        let result = sync_profile_from_live_if_same_identity(&ps, name, &user_home).unwrap();

        assert!(
            result,
            "sync should have returned true because identities match"
        );
        let stored_bytes = ps
            .read_file(Tool::Gemini, name, "oauth_creds.json")
            .unwrap();
        let stored: serde_json::Value = serde_json::from_slice(&stored_bytes).unwrap();
        assert_eq!(stored["access_token"], "new");
    }

    #[test]
    fn sync_profile_from_live_skips_when_identity_differs() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("user");
        std::fs::create_dir_all(user_home.join(".gemini")).unwrap();

        let ps = ProfileStore::new(&home);
        let name = "work";

        // Identities (3-part JWTs)
        let id_token_1 = make_fixture_jwt("user@example.com");
        let id_token_2 = make_fixture_jwt("other@example.com");

        ps.create(Tool::Gemini, name).unwrap();
        ps.write_file(
            Tool::Gemini,
            name,
            "oauth_creds.json",
            &serde_json::to_vec(
                &serde_json::json!({"id_token": id_token_1, "access_token": "old"}),
            )
            .unwrap(),
        )
        .unwrap();

        // New token for DIFFERENT identity
        std::fs::write(
            user_home.join(".gemini").join("oauth_creds.json"),
            serde_json::to_vec(&serde_json::json!({"id_token": id_token_2, "access_token": "new"}))
                .unwrap(),
        )
        .unwrap();

        let result = sync_profile_from_live_if_same_identity(&ps, name, &user_home).unwrap();

        assert!(
            !result,
            "sync should have skipped because identities differ"
        );
        let stored_bytes = ps
            .read_file(Tool::Gemini, name, "oauth_creds.json")
            .unwrap();
        let stored: serde_json::Value = serde_json::from_slice(&stored_bytes).unwrap();
        assert_eq!(stored["access_token"], "old");
    }

    #[test]
    fn sync_works_when_live_state_has_both_settings_and_oauth_creds() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("user");
        let gemini_dir = user_home.join(".gemini");
        std::fs::create_dir_all(&gemini_dir).unwrap();

        let ps = ProfileStore::new(&home);
        let name = "work";
        let id_token = make_fixture_jwt("user@example.com");

        ps.create(Tool::Gemini, name).unwrap();
        let old_creds = serde_json::json!({"id_token": id_token, "access_token": "old"});
        ps.write_file(
            Tool::Gemini,
            name,
            "oauth_creds.json",
            &serde_json::to_vec(&old_creds).unwrap(),
        )
        .unwrap();

        // Live state has BOTH files — preferred_live_oauth_file returns settings.json,
        // which is what the old guard used to reject.
        let new_creds = serde_json::json!({"id_token": id_token, "access_token": "new"});
        std::fs::write(
            gemini_dir.join("oauth_creds.json"),
            serde_json::to_vec(&new_creds).unwrap(),
        )
        .unwrap();
        std::fs::write(gemini_dir.join("settings.json"), br#"{"theme":"dark"}"#).unwrap();

        let result = sync_profile_from_live_if_same_identity(&ps, name, &user_home).unwrap();

        assert!(result, "sync must run even when settings.json is present");
        let stored_bytes = ps
            .read_file(Tool::Gemini, name, "oauth_creds.json")
            .unwrap();
        let stored: serde_json::Value = serde_json::from_slice(&stored_bytes).unwrap();
        assert_eq!(stored["access_token"], "new");
        // settings.json must also have been written into the profile
        let settings_bytes = ps.read_file(Tool::Gemini, name, "settings.json").unwrap();
        assert_eq!(settings_bytes, br#"{"theme":"dark"}"#);
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;
    use crate::config::ConfigStore;
    use crate::profile::ProfileStore;

    fn valid_key() -> &'static str {
        "AIzaSyTest1234567890"
    }

    fn stores(dir: &std::path::Path) -> (ProfileStore, ConfigStore) {
        (ProfileStore::new(dir), ConfigStore::new(dir))
    }

    #[test]
    fn validate_accepts_nonempty_key() {
        assert!(validate_api_key(valid_key()).is_ok());
    }

    #[test]
    fn validate_rejects_empty() {
        assert!(validate_api_key("").is_err());
        assert!(validate_api_key("  ").is_err());
    }

    #[test]
    fn validate_empty_key_error_mentions_aistudio() {
        let err = validate_api_key("").unwrap_err();
        assert!(err.to_string().contains("aistudio.google.com"));
    }

    #[test]
    fn add_creates_env_file() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "default", valid_key(), None).unwrap();

        assert!(ps
            .profile_dir(Tool::Gemini, "default")
            .join(ENV_FILE)
            .exists());
    }

    #[test]
    fn env_file_has_correct_format() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "default", valid_key(), None).unwrap();

        let contents = ps.read_file(Tool::Gemini, "default", ENV_FILE).unwrap();
        let text = std::str::from_utf8(&contents).unwrap();
        assert_eq!(text, format!("GEMINI_API_KEY={}\n", valid_key()));
    }

    #[test]
    fn read_api_key_roundtrip() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "default", valid_key(), None).unwrap();
        assert_eq!(read_api_key(&ps, "default").unwrap(), valid_key());
    }

    #[test]
    fn apply_env_file_writes_to_dest() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "default", valid_key(), None).unwrap();

        let dest_dir = tempdir().unwrap();
        let dest = dest_dir.path().join(".env");
        apply_env_file(&ps, "default", &dest).unwrap();

        let written = std::fs::read_to_string(&dest).unwrap();
        assert!(written.contains(valid_key()));
    }

    #[test]
    fn add_registers_in_config() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "default", valid_key(), Some("AI Studio".into())).unwrap();

        let config = cs.load().unwrap();
        assert_eq!(
            config.profiles_for(Tool::Gemini)["default"].auth_method,
            AuthMethod::ApiKey
        );
        assert_eq!(
            config.profiles_for(Tool::Gemini)["default"]
                .label
                .as_deref(),
            Some("AI Studio")
        );
    }

    #[test]
    #[cfg(unix)]
    fn env_file_has_600_permissions() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "default", valid_key(), None).unwrap();

        let mode = fs::metadata(ps.profile_dir(Tool::Gemini, "default").join(ENV_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn duplicate_profile_errors() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "default", valid_key(), None).unwrap();
        let err = add_api_key(&ps, &cs, "default", valid_key(), None).unwrap_err();
        assert!(err.to_string().contains("already exists"));
    }

    #[test]
    fn invalid_key_does_not_create_profile() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        add_api_key(&ps, &cs, "default", "", None).unwrap_err();
        assert!(!ps.exists(Tool::Gemini, "default"));
    }

    #[test]
    fn api_key_add_cleans_profile_when_config_save_fails() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        cs.load().unwrap();
        std::fs::create_dir(dir.path().join("config.json.tmp")).unwrap();

        let err = add_api_key(&ps, &cs, "default", valid_key(), None).unwrap_err();

        assert!(err.to_string().contains("config.json.tmp"));
        assert!(!ps.exists(Tool::Gemini, "default"));
        assert!(!cs
            .load()
            .unwrap()
            .profiles_for(Tool::Gemini)
            .contains_key("default"));
    }

    // ---- OAuth tests ----

    // Poll interval used in all OAuth tests.
    const TEST_POLL: Duration = Duration::from_millis(10);

    /// Creates a mock gemini binary.
    ///
    /// `write_creds=true, long_running=false`  → writes oauth_creds.json and exits 0
    /// `write_creds=true, long_running=true`   → writes oauth_creds.json and keeps running
    /// `write_creds=false, long_running=false` → exits 0 immediately, no files
    /// `write_creds=false, long_running=true`  → sleeps briefly so timeout can fire.
    #[cfg(unix)]
    fn make_oauth_mock(dir: &std::path::Path, write_creds: bool, long_running: bool) -> PathBuf {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let bin = dir.join("gemini");
        let body = match (write_creds, long_running) {
            (true, _) => {
                if long_running {
                    "mkdir -p \"$GEMINI_CLI_HOME/.gemini\"\n\
                     echo '{\"token\":\"tok\"}' > \"$GEMINI_CLI_HOME/.gemini/oauth_creds.json\"\n\
                     sleep 5\n"
                } else {
                    "mkdir -p \"$GEMINI_CLI_HOME/.gemini\"\n\
                     echo '{\"token\":\"tok\"}' > \"$GEMINI_CLI_HOME/.gemini/oauth_creds.json\"\n\
                     exit 0\n"
                }
            }
            (false, false) => "exit 0\n",
            // Sleep briefly — long enough to outlast a 200ms test timeout, short
            // enough that any orphaned `sleep` process cleans itself up quickly.
            (false, true) => "sleep 0.5\n",
        };
        fs::write(&bin, format!("#!/bin/sh\n{}", body)).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        bin
    }

    #[test]
    #[cfg(unix)]
    fn oauth_flow_captures_credentials() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, true, false);

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        assert!(ps.exists(Tool::Gemini, "default"));
        let config = cs.load().unwrap();
        assert_eq!(
            config.profiles_for(Tool::Gemini)["default"].auth_method,
            AuthMethod::OAuth
        );
        assert!(ps
            .profile_dir(Tool::Gemini, "default")
            .join("oauth_creds.json")
            .exists());
    }

    #[test]
    #[cfg(unix)]
    fn oauth_add_cleans_profile_when_config_save_fails() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, true, false);
        let (ps, cs) = stores(dir.path());
        cs.load().unwrap();
        std::fs::create_dir(dir.path().join("config.json.tmp")).unwrap();

        let err = add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap_err();

        assert!(err.to_string().contains("config.json.tmp"));
        assert!(!ps.exists(Tool::Gemini, "default"));
        assert!(!cs
            .load()
            .unwrap()
            .profiles_for(Tool::Gemini)
            .contains_key("default"));
    }

    #[test]
    #[cfg(unix)]
    fn oauth_scratch_dir_cleaned_up_on_success() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, true, false);

        let tmp_before: std::collections::HashSet<_> = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("aisw-gemini-"))
                    .unwrap_or(false)
            })
            .collect();

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        let tmp_after: std::collections::HashSet<_> = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("aisw-gemini-"))
                    .unwrap_or(false)
            })
            .collect();

        let leaked: Vec<_> = tmp_after.difference(&tmp_before).collect();
        assert!(
            leaked.is_empty(),
            "scratch dirs leaked after successful OAuth: {leaked:?}"
        );
    }

    #[test]
    #[cfg(unix)]
    fn oauth_flow_captures_credentials_without_waiting_for_gemini_shell_exit() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, true, true);

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        assert!(ps
            .profile_dir(Tool::Gemini, "default")
            .join("oauth_creds.json")
            .exists());
    }

    #[test]
    #[cfg(unix)]
    fn oauth_child_stays_in_foreground_process_group() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let scratch = dir.path().join("scratch");
        let workspace = scratch.join("workspace");
        let bin_dir = dir.path().join("bin");
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();
        prepare_scratch_home(&scratch, &workspace).unwrap();

        let bin = bin_dir.join("gemini");
        fs::write(&bin, "#!/bin/sh\nsleep 5\n").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();

        let mut child = spawn_oauth_child(&bin, &scratch, &workspace).unwrap();
        let child_pgid = unsafe { libc::getpgid(child.id() as i32) };
        let parent_pgid = unsafe { libc::getpgrp() };
        stop_interactive_child(&mut child);

        assert_eq!(
            child_pgid, parent_pgid,
            "Gemini OAuth must stay in the foreground process group so its TUI can read stdin"
        );
    }

    #[test]
    #[cfg(all(unix, target_os = "linux"))]
    fn oauth_flow_stops_interactive_child_after_success() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let signal_file = dir.path().join("received-signal");
        let signal_file_escaped = signal_file.display().to_string().replace('\'', "'\"'\"'");

        let bin = bin_dir.join("gemini");
        fs::write(
            &bin,
            format!(
                "#!/bin/sh\n\
                 trap 'echo stopped > '{}' ; exit 0' INT TERM\n\
                 mkdir -p \"$GEMINI_CLI_HOME/.gemini\"\n\
                 echo '{{\"token\":\"tok\"}}' > \"$GEMINI_CLI_HOME/.gemini/oauth_creds.json\"\n\
                 while :; do sleep 1; done\n",
                signal_file_escaped
            ),
        )
        .unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        assert!(ps
            .profile_dir(Tool::Gemini, "default")
            .join("oauth_creds.json")
            .exists());
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while std::time::Instant::now() < deadline && !signal_file.exists() {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            signal_file.exists(),
            "expected OAuth child to receive shutdown signal after capture"
        );
    }

    #[test]
    #[cfg(unix)]
    fn oauth_flow_ignores_non_auth_startup_files() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let bin = bin_dir.join("gemini");
        fs::write(
            &bin,
            "#!/bin/sh\n\
             mkdir -p \"$GEMINI_CLI_HOME/.gemini\"\n\
             echo '{\"theme\":\"dark\"}' > \"$GEMINI_CLI_HOME/.gemini/settings.json\"\n\
             sleep 0.5\n",
        )
        .unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();

        let (ps, cs) = stores(dir.path());
        let err = add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_millis(200),
            TEST_POLL,
        )
        .unwrap_err();

        assert!(err.to_string().contains("timed out"));
        assert!(!ps.exists(Tool::Gemini, "default"));
    }

    #[test]
    #[cfg(unix)]
    fn oauth_flow_runs_gemini_in_isolated_workspace() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let bin = bin_dir.join("gemini");
        fs::write(
            &bin,
            "#!/bin/sh\n\
             [ \"$(basename \"$PWD\")\" = \"workspace\" ] || exit 7\n\
             mkdir -p \"$GEMINI_CLI_HOME/.gemini\"\n\
             echo '{\"token\":\"tok\"}' > \"$GEMINI_CLI_HOME/.gemini/oauth_creds.json\"\n",
        )
        .unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();
        assert!(ps
            .profile_dir(Tool::Gemini, "default")
            .join("oauth_creds.json")
            .exists());
    }

    #[test]
    #[cfg(not(windows))]
    fn prepare_scratch_home_pretrusts_workspace() {
        let dir = tempdir().unwrap();
        let scratch = dir.path().join("scratch");
        let workspace = scratch.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();

        prepare_scratch_home(&scratch, &workspace).unwrap();

        let trusted =
            std::fs::read_to_string(scratch.join(".gemini").join("trustedFolders.json")).unwrap();
        assert!(trusted.contains(&workspace.display().to_string()));
        assert!(trusted.contains("TRUST_FOLDER"));
    }

    #[test]
    #[cfg(unix)]
    fn oauth_flow_errors_when_no_files_written() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, false, false);

        let (ps, cs) = stores(dir.path());
        let err = add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap_err();

        assert!(err.to_string().contains("no credential files"));
        assert!(!ps.exists(Tool::Gemini, "default"));
    }

    #[test]
    #[cfg(unix)]
    fn oauth_flow_times_out_and_cleans_up() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        // Mock sleeps 0.5s — longer than the 200ms test timeout so the timeout
        // fires while the mock is still running.  The orphaned `sleep 0.5`
        // subprocess exits on its own within half a second.
        let bin = make_oauth_mock(&bin_dir, false, true);

        let (ps, cs) = stores(dir.path());
        let err = add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_millis(200),
            TEST_POLL,
        )
        .unwrap_err();

        assert!(err.to_string().contains("timed out"));
        assert!(!ps.exists(Tool::Gemini, "default"));
    }

    #[test]
    #[cfg(unix)]
    fn oauth_credentials_have_600_permissions() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, true, false);

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        let creds = ps
            .profile_dir(Tool::Gemini, "default")
            .join("oauth_creds.json");
        let mode = std::fs::metadata(&creds).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    #[cfg(unix)]
    fn apply_token_cache_copies_non_env_files() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, true, false);

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        let dest_dir = dir.path().join("fake_gemini_home");
        std::fs::create_dir_all(&dest_dir).unwrap();
        apply_token_cache(&ps, "default", &dest_dir).unwrap();

        assert!(dest_dir.join("oauth_creds.json").exists());
    }

    #[test]
    #[cfg(unix)]
    fn apply_token_cache_removes_stale_env_file() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, true, false);

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        let dest_dir = dir.path().join("fake_gemini_home");
        std::fs::create_dir_all(&dest_dir).unwrap();
        std::fs::write(dest_dir.join(ENV_FILE), b"GEMINI_API_KEY=stale\n").unwrap();

        apply_token_cache(&ps, "default", &dest_dir).unwrap();

        assert!(!dest_dir.join(ENV_FILE).exists());
        assert!(dest_dir.join("oauth_creds.json").exists());
    }

    #[test]
    #[cfg(unix)]
    fn apply_token_cache_removes_stale_live_oauth_files() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        ps.create(Tool::Gemini, "default").unwrap();
        ps.write_file(
            Tool::Gemini,
            "default",
            "oauth_creds.json",
            br#"{"token":"tok"}"#,
        )
        .unwrap();
        cs.add_profile(
            Tool::Gemini,
            "default",
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::OAuth,
                credential_backend: CredentialBackend::File,
                label: None,
            },
        )
        .unwrap();

        let dest_dir = dir.path().join("fake_gemini_home");
        std::fs::create_dir_all(&dest_dir).unwrap();
        std::fs::write(dest_dir.join("stale.json"), br#"{"stale":true}"#).unwrap();

        apply_token_cache(&ps, "default", &dest_dir).unwrap();

        assert!(!dest_dir.join("stale.json").exists());
        assert!(dest_dir.join("oauth_creds.json").exists());
    }

    #[test]
    fn apply_token_cache_restores_nested_profile_files() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        ps.create(Tool::Gemini, "default").unwrap();
        ps.write_file(
            Tool::Gemini,
            "default",
            "oauth_creds.json",
            br#"{"token":"tok"}"#,
        )
        .unwrap();
        ps.write_file(
            Tool::Gemini,
            "default",
            "mcp/state/token.json",
            br#"{"nested":true}"#,
        )
        .unwrap();
        cs.add_profile(
            Tool::Gemini,
            "default",
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::OAuth,
                credential_backend: CredentialBackend::File,
                label: None,
            },
        )
        .unwrap();

        let dest_dir = dir.path().join("fake_gemini_home");
        std::fs::create_dir_all(&dest_dir).unwrap();

        apply_token_cache(&ps, "default", &dest_dir).unwrap();

        assert_eq!(
            std::fs::read_to_string(dest_dir.join("mcp").join("state").join("token.json")).unwrap(),
            r#"{"nested":true}"#
        );
    }

    #[test]
    fn live_oauth_files_for_import_skips_env_and_sorts() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        let gemini_dir = user_home.join(".gemini");
        std::fs::create_dir_all(&gemini_dir).unwrap();
        std::fs::write(gemini_dir.join(".env"), "GEMINI_API_KEY=test\n").unwrap();
        std::fs::write(gemini_dir.join("z.json"), "{}").unwrap();
        std::fs::write(gemini_dir.join("oauth_creds.json"), "{}").unwrap();

        let files = live_oauth_files_for_import(&user_home).unwrap();
        let names = files
            .iter()
            .map(|file| file.file_name.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        assert_eq!(names, vec!["oauth_creds.json", "z.json"]);
    }

    #[test]
    fn live_oauth_files_for_import_includes_nested_regular_files() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        let gemini_dir = user_home.join(".gemini");
        std::fs::create_dir_all(gemini_dir.join("mcp/state")).unwrap();
        std::fs::write(gemini_dir.join("oauth_creds.json"), "{}").unwrap();
        std::fs::write(gemini_dir.join("mcp/state/token.json"), "{}").unwrap();

        let files = live_oauth_files_for_import(&user_home).unwrap();
        let names = files
            .iter()
            .map(|file| file.file_name.to_string_lossy().replace('\\', "/"))
            .collect::<Vec<_>>();

        assert_eq!(names, vec!["mcp/state/token.json", "oauth_creds.json"]);
    }

    #[test]
    fn preferred_live_oauth_file_prefers_settings_json() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        let gemini_dir = user_home.join(".gemini");
        std::fs::create_dir_all(&gemini_dir).unwrap();
        std::fs::write(gemini_dir.join("oauth_creds.json"), "{}").unwrap();
        std::fs::write(gemini_dir.join("settings.json"), "{}").unwrap();

        let files = live_oauth_files_for_import(&user_home).unwrap();
        let preferred = preferred_live_oauth_file(&files).expect("preferred file");

        assert_eq!(preferred.file_name, "settings.json");
    }

    #[test]
    fn preferred_live_oauth_file_prefers_oauth_creds_when_settings_missing() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        let gemini_dir = user_home.join(".gemini");
        std::fs::create_dir_all(&gemini_dir).unwrap();
        std::fs::write(gemini_dir.join("a.json"), "{}").unwrap();
        std::fs::write(gemini_dir.join("oauth_creds.json"), "{}").unwrap();

        let files = live_oauth_files_for_import(&user_home).unwrap();
        let preferred = preferred_live_oauth_file(&files).expect("preferred file");
        assert_eq!(preferred.file_name, "oauth_creds.json");
    }

    #[test]
    fn live_oauth_import_requires_a_primary_credential_file() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        let gemini_dir = user_home.join(".gemini");
        std::fs::create_dir_all(&gemini_dir).unwrap();
        std::fs::write(gemini_dir.join("b.json"), "{}").unwrap();
        std::fs::write(gemini_dir.join("a.json"), "{}").unwrap();

        let files = live_oauth_files_for_import(&user_home).unwrap();
        assert!(files.is_empty());
        assert!(detect_live_import_selection(&user_home).unwrap().is_none());
    }

    #[test]
    fn detect_live_import_selection_prefers_env_when_both_sources_exist() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        let gemini_dir = user_home.join(".gemini");
        std::fs::create_dir_all(&gemini_dir).unwrap();
        std::fs::write(gemini_dir.join(".env"), "GEMINI_API_KEY=test\n").unwrap();
        std::fs::write(gemini_dir.join("oauth_creds.json"), "{}").unwrap();

        let selection = detect_live_import_selection(&user_home)
            .unwrap()
            .expect("selection should be present");
        assert_eq!(selection.method, AuthMethod::ApiKey);
        assert!(selection.has_both_sources);
        assert_eq!(selection.oauth_files.len(), 1);
    }

    #[test]
    fn detect_live_import_selection_uses_oauth_when_env_absent() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        let gemini_dir = user_home.join(".gemini");
        std::fs::create_dir_all(&gemini_dir).unwrap();
        std::fs::write(gemini_dir.join("oauth_creds.json"), "{}").unwrap();
        std::fs::write(gemini_dir.join("z.json"), "{}").unwrap();

        let selection = detect_live_import_selection(&user_home)
            .unwrap()
            .expect("selection should be present");
        assert_eq!(selection.method, AuthMethod::OAuth);
        assert!(!selection.has_both_sources);
        assert_eq!(selection.oauth_files.len(), 2);
        assert!(
            selection.source_description.contains("oauth_creds.json")
                && selection.source_description.contains("(+1 more files)"),
            "unexpected source description: {}",
            selection.source_description
        );
    }

    #[test]
    fn detect_live_import_selection_returns_none_when_empty() {
        let dir = tempdir().unwrap();
        let user_home = dir.path().join("home");
        std::fs::create_dir_all(user_home.join(".gemini")).unwrap();

        let selection = detect_live_import_selection(&user_home).unwrap();
        assert!(selection.is_none());
    }

    #[test]
    #[cfg(unix)]
    fn live_token_cache_match_fails_when_stale_env_file_exists() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, true, false);

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        let dest_dir = dir.path().join("fake_gemini_home");
        std::fs::create_dir_all(&dest_dir).unwrap();
        apply_token_cache(&ps, "default", &dest_dir).unwrap();
        std::fs::write(dest_dir.join(ENV_FILE), b"GEMINI_API_KEY=stale\n").unwrap();
        std::fs::write(
            dest_dir.join("settings.json"),
            br#"{"security":{"auth":{"selectedType":"gemini-api-key"}}}"#,
        )
        .unwrap();

        assert!(!live_token_cache_matches(&ps, "default", &dest_dir).unwrap());
    }

    #[test]
    #[cfg(unix)]
    fn live_token_cache_matches_after_apply_token_cache() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = make_oauth_mock(&bin_dir, true, false);

        let (ps, cs) = stores(dir.path());
        add_oauth_with(
            &ps,
            &cs,
            "default",
            None,
            &bin,
            Duration::from_secs(2),
            TEST_POLL,
        )
        .unwrap();

        let dest_dir = dir.path().join("fake_gemini_home");
        std::fs::create_dir_all(&dest_dir).unwrap();
        apply_token_cache(&ps, "default", &dest_dir).unwrap();

        assert!(live_token_cache_matches(&ps, "default", &dest_dir).unwrap());
    }

    #[test]
    #[cfg(unix)]
    fn live_token_cache_match_rejects_a_changed_unknown_identity_credential() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        ps.create(Tool::Gemini, "default").unwrap();
        ps.write_file(
            Tool::Gemini,
            "default",
            "oauth_creds.json",
            br#"{"token":"tok"}"#,
        )
        .unwrap();
        cs.add_profile(
            Tool::Gemini,
            "default",
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::OAuth,
                credential_backend: CredentialBackend::File,
                label: None,
            },
        )
        .unwrap();

        let dest_dir = dir.path().join("fake_gemini_home");
        std::fs::create_dir_all(&dest_dir).unwrap();
        apply_token_cache(&ps, "default", &dest_dir).unwrap();
        std::fs::write(dest_dir.join("oauth_creds.json"), br#"{"stale":true}"#).unwrap();

        assert!(!live_token_cache_matches(&ps, "default", &dest_dir).unwrap());
    }

    #[test]
    fn live_token_cache_matches_nested_files_after_apply_token_cache() {
        let dir = tempdir().unwrap();
        let (ps, cs) = stores(dir.path());
        ps.create(Tool::Gemini, "default").unwrap();
        ps.write_file(
            Tool::Gemini,
            "default",
            "oauth_creds.json",
            br#"{"token":"tok"}"#,
        )
        .unwrap();
        ps.write_file(
            Tool::Gemini,
            "default",
            "mcp/state/token.json",
            br#"{"nested":true}"#,
        )
        .unwrap();
        cs.add_profile(
            Tool::Gemini,
            "default",
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::OAuth,
                credential_backend: CredentialBackend::File,
                label: None,
            },
        )
        .unwrap();

        let dest_dir = dir.path().join("fake_gemini_home");
        std::fs::create_dir_all(&dest_dir).unwrap();
        apply_token_cache(&ps, "default", &dest_dir).unwrap();

        assert!(live_token_cache_matches(&ps, "default", &dest_dir).unwrap());
    }

    #[test]
    fn capture_oauth_cache_preserves_nested_gemini_state() {
        let dir = tempdir().unwrap();
        let cache = dir.path().join("cache");
        let profile = dir.path().join("profile");
        std::fs::create_dir_all(cache.join("mcp/state")).unwrap();
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(cache.join("oauth_creds.json"), br#"{"token":"synthetic"}"#).unwrap();
        std::fs::write(cache.join("mcp/state/token.json"), br#"{"token":"nested"}"#).unwrap();
        assert_eq!(
            capture_oauth_cache_into_profile(&cache, &profile).unwrap(),
            2
        );
        assert_eq!(
            std::fs::read(profile.join("mcp/state/token.json")).unwrap(),
            br#"{"token":"nested"}"#
        );
    }

    #[test]
    fn read_api_key_errors_when_env_missing_expected_key_var() {
        let dir = tempdir().unwrap();
        let ps = ProfileStore::new(dir.path());
        ps.create(Tool::Gemini, "default").unwrap();
        ps.write_file(Tool::Gemini, "default", ENV_FILE, b"OTHER_VAR=value\n")
            .unwrap();

        let err = read_api_key(&ps, "default").unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("missing the 'GEMINI_API_KEY' entry")
                && msg.contains("aisw remove gemini default")
                && msg.contains("aisw add gemini default"),
            "unexpected error message: {msg}"
        );
    }

    #[test]
    fn live_import_source_description_formats_single_and_multiple() {
        let single = live_import_source_description(Path::new("/tmp/oauth_creds.json"), 1);
        let multiple = live_import_source_description(Path::new("/tmp/oauth_creds.json"), 3);
        assert_eq!(single, "found /tmp/oauth_creds.json");
        assert_eq!(multiple, "found /tmp/oauth_creds.json (+2 more files)");
    }

    // ---- extract_captured_identity tests ----

    #[test]
    fn extract_identity_with_valid_jwt() {
        let dir = tempdir().unwrap();
        let ps = ProfileStore::new(dir.path());
        ps.create(Tool::Gemini, "work").unwrap();
        let jwt = make_fixture_jwt("test@example.com");
        let creds = format!(r#"{{"id_token":"{}"}}"#, jwt);
        ps.write_file(Tool::Gemini, "work", "oauth_creds.json", creds.as_bytes())
            .unwrap();

        let identity = extract_captured_identity(&ps, "work");
        assert_eq!(identity.as_deref(), Some("test@example.com"));
    }

    #[test]
    fn extract_identity_with_malformed_id_token_returns_none() {
        let dir = tempdir().unwrap();
        let ps = ProfileStore::new(dir.path());
        ps.create(Tool::Gemini, "work").unwrap();
        ps.write_file(
            Tool::Gemini,
            "work",
            "oauth_creds.json",
            br#"{"id_token":"not.a.valid.jwt.at.all"}"#,
        )
        .unwrap();

        let identity = extract_captured_identity(&ps, "work");
        assert!(identity.is_none());
    }

    #[test]
    fn extract_identity_with_missing_id_token_returns_none() {
        let dir = tempdir().unwrap();
        let ps = ProfileStore::new(dir.path());
        ps.create(Tool::Gemini, "work").unwrap();
        ps.write_file(
            Tool::Gemini,
            "work",
            "oauth_creds.json",
            br#"{"token":"something"}"#,
        )
        .unwrap();

        let identity = extract_captured_identity(&ps, "work");
        assert!(identity.is_none());
    }
}
