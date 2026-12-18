use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;
use sha2::{Digest, Sha256};

use super::child_guard::ChildGuard;
use crate::config::{AuthMethod, ConfigStore, CredentialBackend, ProfileMeta};
use crate::live_apply::validate_live_path;
use crate::profile::{validate_profile_name, ProfileStore};
use crate::types::Tool;

const TOOL: Tool = Tool::Deepseek;
const BINDING: &str = "binding.json";
pub(crate) const API_KEY: &str = "DEEPSEEK_API_KEY";
const ACCOUNT: &str = "deepseek-account-platform/default";
const LOGIN: &str =
    "No DeepSeek browser grant or API key. Sign in with 'dsh web --port 0' in this DSH_HOME or add a new key with --api-key-stdin.";

// A Harness credentials file also contains device and browser session secrets.
// Bind to the selected credential without copying or restoring any of those secrets.
#[derive(Serialize, Deserialize)]
struct Binding {
    home: PathBuf,
    fingerprint: String,
}

fn live_home(user: &Path) -> PathBuf {
    env::var_os("DSH_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| user.join(".dsh"))
}

fn optional_file(root: &Path, path: &Path) -> Result<Option<Vec<u8>>> {
    validate_live_path(root, path)?;
    let metadata = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        metadata.is_file() && metadata.len() <= 4 * 1024 * 1024,
        "Expected a small regular file at {}",
        path.display()
    );
    Ok(Some(fs::read(path)?))
}

fn is_stock_setting(entry: &Value, method: AuthMethod) -> bool {
    let (Some(fields), Some(config)) = (entry.as_mapping(), entry["config"].as_mapping()) else {
        return false;
    };
    if !fields
        .keys()
        .all(|k| matches!(k.as_str(), Some("id" | "name" | "config")))
    {
        return false;
    }
    match (entry["id"].as_str(), entry["name"].as_str()) {
        (Some("ui-settings-general"), Some("@deepseek-ai/dsh-client-ui-settings-general")) => {
            config.keys().all(|k| k == "welcomeNoticeVersion")
        }
        (Some("agent-default-model"), Some("@deepseek-ai/dsh-agent-default-model")) => {
            // Harness saves the account model as part of successful browser sign-in.
            let provider = match method {
                AuthMethod::OAuth => "deepseek-account",
                AuthMethod::ApiKey => "deepseek-official",
            };
            entry["config"]["provider"] == provider
                && config.iter().all(|(key, value)| {
                    matches!(key.as_str(), Some("provider" | "model" | "reasoningEffort"))
                        && value.is_string()
                })
        }
        _ => false,
    }
}

fn preflight(home: &Path, importing_key: bool) -> Result<()> {
    ensure!(
        home.is_absolute() && home.to_str().is_some_and(|s| !s.contains(['\n', '\r'])),
        "Use an absolute, single-line DSH_HOME."
    );
    if let Some(user) = crate::runtime::user_home() {
        if home.starts_with(&user) && home != user {
            validate_live_path(&user, home)?;
        }
    }
    for key in [API_KEY, "DEEPSEEK_BASE_URL", "DSH_WEB_URL"] {
        if key == API_KEY && importing_key {
            continue;
        }
        ensure!(
            env::var_os(key).unwrap_or_default().is_empty(),
            "Unset {key} before switching DeepSeek accounts. Start a fresh local Harness process."
        );
    }
    for root in [home, &env::current_dir()?] {
        if let Some(bytes) = optional_file(root, &root.join(".env"))? {
            let text =
                std::str::from_utf8(&bytes).context("Cannot check DeepSeek .env overrides")?;
            ensure!(
                !text.lines().any(|line| !line.trim_start().starts_with('#')
                    && line.split(['=', ':']).next().is_some_and(|key| key
                        .contains("DEEPSEEK_API_KEY")
                        || key.contains("DEEPSEEK_BASE_URL")
                        || key.contains("DSH_HOME")
                        || key.contains("DSH_WEB_URL"))),
                "Conflicting DeepSeek override in {}. Use a clean workspace and home.",
                root.join(".env").display()
            );
        }
    }
    Ok(())
}

fn check_settings(home: &Path, method: AuthMethod) -> Result<()> {
    let profiles = home.join("profiles");
    validate_live_path(home, &profiles)?;
    if profiles.try_exists()? {
        for entry in fs::read_dir(profiles)? {
            let profile = entry?.path();
            for file in ["cordis.yml", "cordis.patch.yml"] {
                if let Some(bytes) = optional_file(home, &profile.join(file))? {
                    let patch = serde_yaml_ng::from_slice::<Value>(&bytes).ok();
                    let safe = patch
                        .as_ref()
                        .and_then(Value::as_sequence)
                        .is_some_and(|entries| {
                            entries.iter().all(|entry| is_stock_setting(entry, method))
                        });
                    ensure!(safe,
                        "Custom Harness patch in {}. Use stock settings and a model that matches the saved billing source.",
                        profile.display()
                    );
                }
            }
        }
    }
    Ok(())
}

fn digest(method: AuthMethod, secret: &str) -> String {
    let domain = match method {
        AuthMethod::OAuth => "grant",
        AuthMethod::ApiKey => "api-key",
    };
    let hash = Sha256::new()
        .chain_update(domain)
        .chain_update([0])
        .chain_update(secret)
        .finalize();
    format!("{hash:x}")
}

fn credential(home: &Path) -> Result<Option<(AuthMethod, String)>> {
    let saved = read_credential(home)?;
    if let Some((method, _)) = saved {
        check_settings(home, method)?;
    }
    Ok(saved)
}

fn read_credential(home: &Path) -> Result<Option<(AuthMethod, String)>> {
    let path = home.join(".credentials.yaml");
    let Some(bytes) = optional_file(home, &path)? else {
        return Ok(None);
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            fs::metadata(&path)?.permissions().mode() & 0o077 == 0,
            "DeepSeek credentials must be private. Restrict .credentials.yaml to mode 600."
        );
    }
    let data: Value = serde_yaml_ng::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("Cannot parse Harness credentials safely"))?;
    ensure!(
        data["version"].as_u64() == Some(1),
        "Unsupported DeepSeek credential format"
    );
    for section in ["refs", "records"] {
        ensure!(
            data[section].is_null() || data[section].is_mapping(),
            "Invalid Harness credentials section"
        );
    }
    let record = &data["records"][ACCOUNT];
    let key = &data["refs"][API_KEY];
    if !key.is_null() {
        ensure!(
            record.is_null(),
            "Both a DeepSeek API key and a browser login are present. Use separate Harness homes."
        );
        let key = key
            .as_str()
            .context("Unsupported DeepSeek API key format")?;
        validate_key(key)?;
        return Ok(Some((AuthMethod::ApiKey, digest(AuthMethod::ApiKey, key))));
    }
    if record.is_null() {
        return Ok(None);
    }
    let grant = &record["payload"];
    ensure!(
        record["kind"] == "grant"
            && grant["version"].as_u64() == Some(1)
            && grant["issuer"] == "https://platform.deepseek.com",
        "Unsupported DeepSeek login or issuer"
    );
    let token = grant["token"]
        .as_str()
        .filter(|v| !v.is_empty())
        .context(LOGIN)?;
    Ok(Some((AuthMethod::OAuth, digest(AuthMethod::OAuth, token))))
}

pub(crate) fn detect(user: &Path) -> Result<Option<AuthMethod>> {
    let home = live_home(user);
    if !home.try_exists()? {
        return Ok(None);
    }
    preflight(&home, false)?;
    Ok(credential(&home)?.map(|(method, _)| method))
}

fn read(store: &ProfileStore, name: &str) -> Result<Binding> {
    serde_json::from_slice(&store.read_file(TOOL, name, BINDING)?)
        .context("Invalid DeepSeek profile binding")
}

pub(crate) fn resolve(store: &ProfileStore, name: &str) -> Result<PathBuf> {
    let binding = read(store, name)?;
    preflight(&binding.home, false)?;
    ensure!(credential(&binding.home)?.context(LOGIN)?.1 == binding.fingerprint,
        "DeepSeek login changed. Check the account in Harness and register the signed-in home again.");
    Ok(binding.home)
}

pub(crate) fn matches(store: &ProfileStore, name: &str, user: &Path) -> Result<bool> {
    Ok(resolve(store, name)? == live_home(user))
}

pub(crate) fn export(store: &ProfileStore, name: &str) -> Result<String> {
    let path = resolve(store, name)?;
    Ok(super::files::export_line(
        "DSH_HOME",
        path.to_str().context("Invalid DSH_HOME")?,
    ))
}

fn create_home(home: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(home)?;
    Ok(())
}

fn validate_key(key: &str) -> Result<()> {
    super::validate_api_key_charset(
        key,
        "DeepSeek",
        "Provide a single key with --api-key-stdin.",
    )?;
    ensure!(
        key.bytes().all(|b| b.is_ascii_graphic()),
        "A DeepSeek API key must be a single printable token."
    );
    Ok(())
}

fn write_key(home: &Path, key: &str) -> Result<()> {
    create_home(home)?;
    let bytes = serde_yaml_ng::to_string(&serde_json::json!({"version":1,"refs":{(API_KEY):key}}))?;
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let path = home.join(".credentials.yaml");
    let mut file = options.open(&path).context(
        "DeepSeek credential file already exists or is inaccessible. Link a separate home with --from-live.",
    )?;
    if let Err(error) = file
        .write_all(bytes.as_bytes())
        .and_then(|_| file.sync_all())
    {
        drop(file);
        fs::remove_file(path)?;
        return Err(error.into());
    }
    Ok(())
}

// Harness logs a rejected response before the generic sign-in failure. Only
// use the known authorization diagnostics. Never forward arbitrary log text.
fn login_failure(stderr: impl BufRead) -> Option<String> {
    let mut rejected = false;
    let mut phase = None;
    let mut accepted = false;
    let mut invalid_json = false;
    for line in stderr.lines().map_while(Result::ok) {
        let line = line.trim();
        if line.starts_with("[deepseek-account] sign-in failed") {
            if let Some(phase) = phase.filter(|_| accepted && invalid_json) {
                return Some(format!(
                    "DeepSeek sign-in failed while {phase}. Harness received HTTP 202 but could not parse JSON. A security challenge is possible. No profile was added. Pause retries and check DeepSeek for unused Harness keys. For separate API billing, use --api-key-stdin."
                ));
            }
            return Some("DeepSeek sign-in failed. Check native login with 'dsh web --port 0'. See DeepSeek troubleshooting. No profile was added.".into());
        }
        if line.starts_with("[deepseek-account]") {
            rejected = line == "[deepseek-account] response rejected {";
            phase = None;
            accepted = false;
            invalid_json = false;
        } else if rejected {
            match line {
                "path: '/auth-api/v0/dsh/auth_init'," => phase = Some("starting sign-in"),
                "path: '/auth-api/v0/dsh/auth_exchange'," => {
                    phase = Some("exchanging authorization")
                }
                "status: 202," => accepted = true,
                "stage: 'parse-json'," => invalid_json = true,
                "}" => rejected = false,
                _ => {}
            }
        }
    }
    None
}

fn login(binary: &Path, home: &Path) -> Result<String> {
    create_home(home)?;
    crate::output::print_info(
        "Sign in to DeepSeek in the browser. The temporary server closes after login.",
    );
    let mut child = ChildGuard::new(
        Command::new(binary)
            .env("DSH_HOME", home)
            .args(["web", "--host", "127.0.0.1", "--port", "0"])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("Could not start dsh web")?,
    );
    // Harness keeps serving the login page after a failed authorization.
    // Its diagnostics can include session URLs, so only signal the failure.
    let stderr = child.as_mut().stderr.take().expect("piped dsh stderr");
    let (failed, failure) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Some(message) = login_failure(BufReader::new(stderr)) {
            let _ = failed.send(message);
        }
    });
    let start = Instant::now();
    loop {
        if let Some((method, hash)) = credential(home)? {
            ensure!(
                method == AuthMethod::OAuth,
                "Expected a DeepSeek browser login, found a stored API key."
            );
            return Ok(hash);
        }
        if let Ok(message) = failure.try_recv() {
            anyhow::bail!(message);
        }
        ensure!(
            child.as_mut().try_wait()?.is_none(),
            "Harness exited before login. Check 'dsh web --help' and your Node version."
        );
        ensure!(start.elapsed() < Duration::from_secs(300), "DeepSeek login timed out. Check 'dsh web --port 0' in the selected home and retry with --from-live.");
        std::thread::sleep(Duration::from_millis(300));
    }
}

pub(crate) enum Source<'a> {
    Live,
    Browser(&'a Path),
    Key(&'a str),
}

pub(crate) fn add(
    root: &Path,
    user: &Path,
    name: &str,
    label: Option<String>,
    source: Source<'_>,
    active: bool,
) -> Result<AuthMethod> {
    validate_profile_name(name)?;
    let store = ProfileStore::new(root);
    let config = ConfigStore::new(root);
    let existing = config.load()?;
    ensure!(
        !existing.profiles_for(TOOL).contains_key(name) && !store.exists(TOOL, name),
        "DeepSeek profile '{name}' already exists. Choose a different name."
    );
    let home = match source {
        Source::Live => live_home(user),
        _ => {
            let path = user.join(".dsh-aisw").join(name);
            validate_live_path(user, &path)?;
            path
        }
    };
    preflight(&home, matches!(source, Source::Key(_)))?;
    let (auth_method, fingerprint) = match source {
        Source::Live => credential(&home)?.context(LOGIN)?,
        Source::Key(key) => {
            check_settings(&home, AuthMethod::ApiKey)?;
            validate_key(key)?;
            (AuthMethod::ApiKey, digest(AuthMethod::ApiKey, key))
        }
        Source::Browser(bin) => {
            ensure!(credential(&home)?.is_none(), "This Harness home already has credentials. Verify the account and use --from-live.");
            check_settings(&home, AuthMethod::OAuth)?;
            let hash = login(bin, &home)?;
            preflight(&home, false)?;
            (AuthMethod::OAuth, hash)
        }
    };
    for other in existing.profiles_for(TOOL).keys() {
        let linked = read(&store, other)?;
        ensure!(
            linked.home != home && linked.fingerprint != fingerprint,
            "That DeepSeek home or credential is already linked to '{other}'."
        );
    }
    let bytes = serde_json::to_vec(&Binding {
        home: home.clone(),
        fingerprint,
    })?;
    store.create(TOOL, name)?;
    let mut created_key = false;
    let result = store.write_file(TOOL, name, BINDING, &bytes).and_then(|_| {
        if let Source::Key(key) = source {
            write_key(&home, key)?;
            created_key = true;
        }
        config.register_profile(
            TOOL,
            name,
            ProfileMeta {
                added_at: chrono::Utc::now(),
                auth_method,
                credential_backend: CredentialBackend::File,
                label,
            },
            active,
        )?;
        Ok(auth_method)
    });
    if result.is_err() {
        if created_key {
            fs::remove_file(home.join(".credentials.yaml"))?;
        }
        store.delete(TOOL, name)?;
    }
    result
}
