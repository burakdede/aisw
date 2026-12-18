use std::ffi::OsString;
use std::path::Path;

use anyhow::Result;
use serde::Serialize;

use crate::auth;
use crate::cli::StatusArgs;
use crate::config::{AuthMethod, Config, ConfigStore, CredentialBackend};
use crate::output;
use crate::profile::ProfileStore;
use crate::tool_detection;
use crate::types::Tool;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LiveActivation {
    Applied,
    NotApplied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CredentialState {
    Present,
    Missing,
    Unknown,
}

pub(crate) struct ToolStatus {
    pub tool: Tool,
    pub binary_found: bool,
    pub binary_path: Option<String>,
    pub binary_version: Option<String>,
    pub binary_compatibility: Option<String>,
    pub compatibility_baseline: &'static str,
    pub stored_profiles: usize,
    pub active_profile: Option<String>,
    /// False when `active` points at a profile with no config entry.
    pub active_profile_registered: bool,
    pub auth_method: Option<String>,
    pub credential_backend: Option<String>,
    pub claude_auth_classification: Option<String>,
    pub codex_auth_classification: Option<String>,
    pub antigravity_auth_classification: Option<String>,
    pub state_mode: Option<String>,
    pub active_profile_added_at: Option<chrono::DateTime<chrono::Utc>>,
    pub active_profile_applied: Option<bool>,
    pub live_state_diagnostic: Option<&'static str>,
    pub credential_state: CredentialState,
    pub credentials_present: bool,
    pub permissions_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DerivedContextStatus {
    pub(crate) status: &'static str,
    pub(crate) active: Option<String>,
    pub(crate) matches: Vec<String>,
    pub(crate) drift_candidates: Vec<String>,
    pub(crate) mapped_profiles: Option<std::collections::HashMap<Tool, String>>,
    pub(crate) unmanaged_tools: Vec<(Tool, Option<String>)>,
}

impl DerivedContextStatus {
    pub(crate) fn is_ambiguous(&self) -> bool {
        self.status == "ambiguous"
    }
}

pub fn run(args: StatusArgs, home: &Path) -> Result<()> {
    let user_home = crate::runtime::user_home().unwrap_or_else(|| Path::new(".").to_path_buf());
    run_in(
        args,
        home,
        &user_home,
        std::env::var_os("PATH").unwrap_or_default(),
    )
}

pub(crate) fn run_in(
    args: StatusArgs,
    home: &Path,
    user_home: &Path,
    tool_path: OsString,
) -> Result<()> {
    let all_statuses = collect_status(home, user_home, &tool_path)?;
    let context_status = if args.context {
        let config = ConfigStore::new(home).load()?;
        Some(derive_context_status(&config, &all_statuses))
    } else {
        None
    };
    let mut statuses = all_statuses;
    apply_status_filters(&mut statuses, &args);
    if args.json {
        print_json(&statuses, context_status.as_ref())?;
    } else {
        print_text(&statuses, context_status.as_ref());
    }
    Ok(())
}

fn assess_live_state(
    tool: Tool,
    auth_method: AuthMethod,
    credential_backend: crate::config::CredentialBackend,
    state_mode: crate::types::StateMode,
    profile_store: &ProfileStore,
    profile_name: &str,
    user_home: &Path,
) -> Result<LiveActivation> {
    let applied = match tool {
        Tool::Claude if auth_method == AuthMethod::ApiKey => {
            auth::claude::api_key_environment_matches(
                profile_store,
                profile_name,
                credential_backend,
            )?
        }
        Tool::Claude => {
            auth::claude::oauth_environment_is_clear()
                && auth::claude::live_credentials_match(
                    profile_store,
                    profile_name,
                    credential_backend,
                    user_home,
                    state_mode,
                )?
        }
        Tool::Codex => match auth_method {
            AuthMethod::ApiKey => auth::codex::api_key_live_files_match(
                profile_store,
                profile_name,
                credential_backend,
                user_home,
            )?,
            AuthMethod::OAuth => auth::codex::live_files_match(
                profile_store,
                profile_name,
                credential_backend,
                user_home,
            )?,
        },
        Tool::Gemini => match auth_method {
            AuthMethod::ApiKey => auth::gemini::live_env_matches(
                profile_store,
                profile_name,
                &user_home.join(".gemini").join(".env"),
            )?,
            AuthMethod::OAuth => auth::gemini::live_token_cache_matches(
                profile_store,
                profile_name,
                &user_home.join(".gemini"),
            )?,
        },
        Tool::Deepseek => auth::deepseek::matches(profile_store, profile_name, user_home)?,
        Tool::Antigravity => auth::antigravity::live_state_matches(
            profile_store,
            profile_name,
            auth_method,
            credential_backend,
            user_home,
        )?,
    };

    if applied {
        Ok(LiveActivation::Applied)
    } else {
        Ok(LiveActivation::NotApplied)
    }
}

fn should_skip_live_verification(tool: Tool, credential_backend: CredentialBackend) -> bool {
    cfg!(target_os = "macos")
        && tool == Tool::Claude
        && credential_backend == CredentialBackend::File
}

pub(crate) fn collect_status(
    home: &Path,
    user_home: &Path,
    tool_path: &OsString,
) -> Result<Vec<ToolStatus>> {
    let config_store = ConfigStore::new(home);
    let config = config_store.load()?;
    let profile_store = ProfileStore::new(home);

    let mut statuses = Vec::new();
    for tool in Tool::ALL {
        let detected = tool_detection::detect_at_path(tool, tool_path.as_os_str());
        let binary_found = detected.is_some();
        let binary_version = detected.as_ref().and_then(|tool| tool.version.clone());

        let active_name = config.active_for(tool);
        let stored_profiles = config.profiles_for(tool).len();

        let state_mode = if tool.supports_state_mode() {
            Some(config.state_mode_for(tool).display_name().to_owned())
        } else {
            None
        };

        let active = match active_name {
            Some(name) => {
                collect_active_profile_status(&config, &profile_store, user_home, tool, name)?
            }
            None => ActiveProfileStatus::default(),
        };

        statuses.push(ToolStatus {
            tool,
            binary_found,
            binary_path: detected
                .as_ref()
                .map(|tool| tool.binary_path.display().to_string()),
            binary_version: binary_version.clone(),
            binary_compatibility: detected.as_ref().map(|tool| {
                crate::compatibility::assess(tool.tool, binary_version.as_deref())
                    .as_str()
                    .to_owned()
            }),
            compatibility_baseline: crate::compatibility::baseline(tool),
            stored_profiles,
            active_profile: active.profile,
            active_profile_registered: active.registered,
            auth_method: active.auth_method,
            credential_backend: active.credential_backend,
            claude_auth_classification: active.claude_auth_classification,
            codex_auth_classification: active.codex_auth_classification,
            antigravity_auth_classification: active.antigravity_auth_classification,
            state_mode,
            active_profile_added_at: active.added_at,
            active_profile_applied: active.applied,
            live_state_diagnostic: active.live_state_diagnostic,
            credential_state: active.credential_state,
            credentials_present: active.credentials_present,
            permissions_ok: active.permissions_ok,
        });
    }
    Ok(statuses)
}

/// The part of a tool's status that only exists when a profile is active.
struct ActiveProfileStatus {
    profile: Option<String>,
    /// False when `active` names a profile with no entry in `profiles`. Config
    /// can reach that state through hand-editing or an interrupted `remove`;
    /// reporting it beats indexing into the map and panicking.
    registered: bool,
    auth_method: Option<String>,
    credential_backend: Option<String>,
    claude_auth_classification: Option<String>,
    codex_auth_classification: Option<String>,
    antigravity_auth_classification: Option<String>,
    added_at: Option<chrono::DateTime<chrono::Utc>>,
    applied: Option<bool>,
    live_state_diagnostic: Option<&'static str>,
    credential_state: CredentialState,
    credentials_present: bool,
    permissions_ok: bool,
}

impl Default for ActiveProfileStatus {
    fn default() -> Self {
        Self {
            profile: None,
            registered: true,
            auth_method: None,
            credential_backend: None,
            claude_auth_classification: None,
            codex_auth_classification: None,
            antigravity_auth_classification: None,
            added_at: None,
            applied: None,
            live_state_diagnostic: None,
            credential_state: CredentialState::Missing,
            credentials_present: false,
            permissions_ok: true,
        }
    }
}

fn collect_active_profile_status(
    config: &Config,
    profile_store: &ProfileStore,
    user_home: &Path,
    tool: Tool,
    name: &str,
) -> Result<ActiveProfileStatus> {
    let Some(meta) = config.profiles_for(tool).get(name) else {
        return Ok(ActiveProfileStatus {
            profile: Some(name.to_owned()),
            registered: false,
            ..ActiveProfileStatus::default()
        });
    };

    let (credential_state, permissions_ok) = match profile_store.validated_profile_dir(tool, name) {
        Ok(profile_dir) => check_profile_storage(
            &profile_dir,
            tool,
            name,
            meta.auth_method,
            meta.credential_backend,
        ),
        Err(_) => (CredentialState::Unknown, true),
    };
    let credentials_present = credential_state == CredentialState::Present;

    // Only the owning tool's classifier runs; the others stay `None`.
    let mut claude_auth_classification = None;
    let mut codex_auth_classification = None;
    let mut antigravity_auth_classification = None;
    match tool {
        Tool::Claude => {
            claude_auth_classification = Some(
                auth::claude::classify_profile(
                    user_home,
                    profile_store,
                    name,
                    meta.auth_method,
                    meta.credential_backend,
                )?
                .as_str()
                .to_owned(),
            );
        }
        Tool::Codex => {
            codex_auth_classification = Some(
                auth::codex::classify_profile(
                    profile_store,
                    name,
                    meta.auth_method,
                    meta.credential_backend,
                )?
                .as_str()
                .to_owned(),
            );
        }
        Tool::Antigravity => {
            antigravity_auth_classification = Some(
                auth::antigravity::classify_profile(
                    profile_store,
                    name,
                    meta.auth_method,
                    meta.credential_backend,
                )?
                .as_str()
                .to_owned(),
            );
        }
        Tool::Gemini | Tool::Deepseek => {}
    }

    let overridden_claude_oauth = tool == Tool::Claude
        && meta.auth_method == AuthMethod::OAuth
        && !auth::claude::oauth_environment_is_clear();
    let (applied, live_state_diagnostic) = if !credentials_present || overridden_claude_oauth {
        (Some(false), None)
    } else if meta.auth_method == AuthMethod::OAuth
        && should_skip_live_verification(tool, meta.credential_backend)
    {
        (None, None)
    } else {
        match assess_live_state(
            tool,
            meta.auth_method,
            meta.credential_backend,
            config.state_mode_for(tool),
            profile_store,
            name,
            user_home,
        ) {
            Ok(result) => (Some(result == LiveActivation::Applied), None),
            Err(_) => (None, Some("inspection_failed")),
        }
    };

    Ok(ActiveProfileStatus {
        profile: Some(name.to_owned()),
        registered: true,
        auth_method: Some(auth_label(meta.auth_method).to_owned()),
        credential_backend: Some(meta.credential_backend.display_name().to_owned()),
        claude_auth_classification,
        codex_auth_classification,
        antigravity_auth_classification,
        added_at: Some(meta.added_at),
        applied,
        live_state_diagnostic,
        credential_state,
        credentials_present,
        permissions_ok,
    })
}

fn apply_status_filters(statuses: &mut Vec<ToolStatus>, args: &StatusArgs) {
    if let Some(tool) = args.tool {
        statuses.retain(|s| s.tool == tool);
    }

    if args.active_only {
        statuses.retain(|s| s.active_profile.is_some());
    }

    if let Some(search) = args.search.as_deref() {
        let needle = search.trim().to_ascii_lowercase();
        if !needle.is_empty() {
            statuses.retain(|s| {
                s.tool.binary_name().to_ascii_lowercase().contains(&needle)
                    || s.tool.display_name().to_ascii_lowercase().contains(&needle)
                    || s.active_profile
                        .as_deref()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .contains(&needle)
                    || s.auth_method
                        .as_deref()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .contains(&needle)
                    || s.credential_backend
                        .as_deref()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .contains(&needle)
                    || s.binary_compatibility
                        .as_deref()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .contains(&needle)
            });
        }
    }

    match args.sort {
        Some(crate::cli::SortBy::Name) => {
            statuses.sort_by_key(|s| s.tool.binary_name());
        }
        Some(crate::cli::SortBy::Recent) => {
            statuses.sort_by(|a, b| {
                b.active_profile_added_at
                    .cmp(&a.active_profile_added_at)
                    .then_with(|| a.tool.binary_name().cmp(b.tool.binary_name()))
            });
        }
        None => {}
    }
}

fn auth_label(method: AuthMethod) -> &'static str {
    match method {
        AuthMethod::OAuth => "oauth",
        AuthMethod::ApiKey => "api_key",
    }
}

/// Returns (credential_state, permissions_ok).
/// permissions_ok: potential credential files have 0600 permissions (unix only).
fn check_profile_storage(
    dir: &Path,
    tool: Tool,
    profile_name: &str,
    auth_method: AuthMethod,
    credential_backend: CredentialBackend,
) -> (CredentialState, bool) {
    if !dir.is_dir() {
        return (CredentialState::Missing, true);
    }
    let Ok(inventory) = crate::auth::files::profile_file_inventory(dir, tool, auth_method) else {
        return (CredentialState::Unknown, false);
    };
    let mut perms_ok = true;
    for file in &inventory.permission_files {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let Ok(meta) = std::fs::metadata(&file.path) else {
                return (CredentialState::Unknown, false);
            };
            if meta.permissions().mode() & 0o777 != 0o600 {
                perms_ok = false;
            }
        }
    }
    let credential_state = match credential_backend {
        CredentialBackend::File => {
            if inventory.primary_present {
                CredentialState::Present
            } else if !inventory.has_files {
                CredentialState::Missing
            } else {
                CredentialState::Unknown
            }
        }
        CredentialBackend::SystemKeyring => {
            match auth::secure_store::read_profile_secret(tool, profile_name) {
                Ok(Some(_)) => CredentialState::Present,
                Ok(None) => CredentialState::Missing,
                Err(_) => CredentialState::Unknown,
            }
        }
    };

    (credential_state, perms_ok)
}

fn status_message(s: &ToolStatus) -> &'static str {
    if !s.binary_found {
        return "binary not found";
    }
    if s.active_profile.is_none() {
        if s.stored_profiles > 0 {
            return "profiles stored, but none is active";
        }
        return "no active profile";
    }
    if !s.active_profile_registered {
        return "active profile is missing from aisw config \u{2014} run 'aisw repair --apply' or re-add it";
    }
    if s.credential_state == CredentialState::Unknown {
        return "credential storage layout is unrecognized; inspect the profile before switching";
    }
    if !s.credentials_present {
        return match s.credential_backend.as_deref() {
            Some("system_keyring") => "secure credentials missing from the managed system keyring",
            _ => "credential files missing",
        };
    }
    if !s.permissions_ok {
        return "credentials present \u{2014} permissions too broad!";
    }
    if s.tool == Tool::Deepseek {
        return match s.active_profile_applied {
            Some(true) if s.auth_method.as_deref() == Some("api_key") => {
                "local match. Check API key owner and billing on DeepSeek Platform"
            }
            Some(true) => "local match. Confirm account in a fresh dsh web --port 0",
            Some(false) => "DSH_HOME differs. Use the shell hook or --emit-env",
            None => "cannot verify DeepSeek credentials. Run aisw doctor",
        };
    }
    if s.live_state_diagnostic == Some("inspection_failed") {
        return "credentials present, but live tool state could not be inspected";
    }
    if s.tool == Tool::Claude
        && s.credential_backend.as_deref() == Some("file")
        && cfg!(target_os = "macos")
        && s.active_profile_applied.is_none()
    {
        return "credentials present (stored in profile files; Claude reads live macOS Keychain)";
    }
    if s.active_profile_applied == Some(false) {
        if s.tool == Tool::Claude && s.auth_method.as_deref() == Some("api_key") {
            return "credentials present, but ANTHROPIC_API_KEY does not select this profile; use the shell hook or --emit-env";
        }
        return "credentials present, but live tool config does not match the active profile";
    }
    "credentials present (validity not checked)"
}

fn backend_diagnostic(s: &ToolStatus) -> Option<String> {
    if s.credential_backend.as_deref() == Some("system_keyring") {
        return auth::system_keyring::usability_diagnostic();
    }
    None
}

fn print_text(statuses: &[ToolStatus], context_status: Option<&DerivedContextStatus>) {
    const ACTIVE_WIDTH: usize = 36;
    const AUTH_WIDTH: usize = 18;
    const BACKEND_WIDTH: usize = 28;
    const STATE_MODE_WIDTH: usize = 14;
    const STATE_WIDTH: usize = 80;

    output::print_title("Status");

    if let Some(context_status) = context_status {
        output::print_kv("Context", context_status.status);
        if let Some(active) = context_status.active.as_deref() {
            output::print_kv("Active context", active);
        }
        if !context_status.matches.is_empty() {
            output::print_kv("Matches", context_status.matches.join(", "));
        }
        if !context_status.drift_candidates.is_empty() {
            output::print_kv("Drift", context_status.drift_candidates.join(", "));
        }
        if let Some(mapped_profiles) = context_status.mapped_profiles.as_ref() {
            for tool in Tool::ALL {
                if let Some(profile) = mapped_profiles.get(&tool) {
                    output::print_kv(tool.binary_name(), profile);
                }
            }
        }
        if !context_status.unmanaged_tools.is_empty() {
            let unmanaged = context_status
                .unmanaged_tools
                .iter()
                .map(|(tool, profile)| {
                    format!(
                        "{}={}",
                        tool.binary_name(),
                        profile.as_deref().unwrap_or("none")
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            output::print_kv("Unmanaged", &unmanaged);
        }
        output::print_blank_line();
    }

    for s in statuses {
        output::print_tool_section(s.tool);
        if let Some(version) = s.binary_version.as_deref() {
            output::print_kv("Version", version);
        }
        if let Some(compatibility) = s.binary_compatibility.as_deref() {
            output::print_kv("Compatibility", compatibility);
            if compatibility != "verified" {
                if let Some(advisory) =
                    crate::compatibility::advisory(s.tool, s.binary_version.as_deref())
                {
                    output::print_info(advisory);
                }
            }
        }
        output::print_kv(
            "Active",
            output::ellipsize(
                output::active_value(s.active_profile.as_deref()),
                ACTIVE_WIDTH,
            ),
        );
        if let Some(auth) = s.auth_method.as_deref() {
            output::print_kv("Auth", output::ellipsize(auth, AUTH_WIDTH));
        }
        if let Some(backend) = s.credential_backend.as_deref() {
            output::print_kv("Backend", output::ellipsize(backend, BACKEND_WIDTH));
        }
        if let Some(classification) = s.claude_auth_classification.as_deref() {
            output::print_kv("Claude auth", classification);
        }
        if let Some(classification) = s.codex_auth_classification.as_deref() {
            output::print_kv("Codex auth", classification);
        }
        if let Some(classification) = s.antigravity_auth_classification.as_deref() {
            output::print_kv("Antigravity auth", classification);
        }
        if let Some(mode) = s.state_mode.as_deref() {
            output::print_kv("State mode", output::ellipsize(mode, STATE_MODE_WIDTH));
        }
        output::print_kv("State", output::ellipsize(status_message(s), STATE_WIDTH));
        if let Some(diagnostic) = backend_diagnostic(s) {
            output::print_warning(diagnostic);
        }
        output::print_blank_line();
    }
}

fn print_json(
    statuses: &[ToolStatus],
    context_status: Option<&DerivedContextStatus>,
) -> Result<()> {
    let json: Vec<serde_json::Value> = statuses
        .iter()
        .map(|s| {
            serde_json::json!({
                "tool":                 s.tool.binary_name(),
                "binary_found":         s.binary_found,
                "binary_path":          s.binary_path,
                "binary_version":       s.binary_version,
                "binary_compatibility": s.binary_compatibility,
                "compatibility_baseline": s.compatibility_baseline,
                "stored_profiles":      s.stored_profiles,
                "active_profile":       s.active_profile,
                "auth_method":          s.auth_method,
                "credential_backend":   s.credential_backend,
                "claude_auth_classification": s.claude_auth_classification,
                "codex_auth_classification": s.codex_auth_classification,
                "antigravity_auth_classification": s.antigravity_auth_classification,
                "state_mode":           s.state_mode,
                "active_profile_applied": s.active_profile_applied,
                "live_state_diagnostic": s.live_state_diagnostic,
                "credential_state":     s.credential_state,
                "credentials_present":  s.credentials_present,
                "permissions_ok":       s.permissions_ok,
            })
        })
        .collect();
    if let Some(context_status) = context_status {
        let context_json = serde_json::json!({
            "status": context_status.status,
            "active": context_status.active,
            "matches": context_status.matches,
            "drift_candidates": context_status.drift_candidates,
            "profiles": context_status
                .mapped_profiles
                .as_ref()
                .map(mapped_profiles_json)
                .unwrap_or(serde_json::Value::Null),
            "unmanaged_tools": context_status.unmanaged_tools.iter().map(|(tool, active_profile)| {
                serde_json::json!({
                    "tool": tool.binary_name(),
                    "active_profile": active_profile,
                })
            }).collect::<Vec<_>>(),
            "tools": statuses.iter().map(|s| {
                serde_json::json!({
                    "tool": s.tool.binary_name(),
                    "active_profile": s.active_profile,
                })
            }).collect::<Vec<_>>()
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "tools": json,
                "context": context_json,
            }))?
        );
    } else {
        println!("{}", serde_json::to_string_pretty(&json)?);
    }
    Ok(())
}

/// Context-to-profile mapping as JSON, keyed by tool.
///
/// Iterates `Tool::ALL` so newly supported tools appear automatically rather
/// than being forgotten in a hand-written object literal.
fn mapped_profiles_json(
    mapped_profiles: &std::collections::HashMap<Tool, String>,
) -> serde_json::Value {
    let map = Tool::ALL
        .iter()
        .map(|tool| {
            (
                tool.context_flag().to_owned(),
                serde_json::json!(mapped_profiles.get(tool)),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    serde_json::Value::Object(map)
}

/// Map of each tool to its active profile name, read straight from config.
///
/// Context classification only needs profile *names*, so callers that do not
/// otherwise need a full `collect_status` (binary detection, credential reads,
/// keyring access, live-match comparison) should use this instead.
pub(crate) fn active_profiles_from_config(
    config: &Config,
) -> std::collections::HashMap<Tool, Option<String>> {
    Tool::ALL
        .iter()
        .map(|tool| (*tool, config.active_for(*tool).map(str::to_owned)))
        .collect()
}

pub(crate) fn derive_context_status(
    config: &Config,
    statuses: &[ToolStatus],
) -> DerivedContextStatus {
    let active_profiles = Tool::ALL
        .iter()
        .map(|tool| {
            (
                *tool,
                statuses
                    .iter()
                    .find(|status| status.tool == *tool)
                    .and_then(|status| status.active_profile.clone()),
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    derive_context_status_from_active(config, &active_profiles)
}

pub(crate) fn derive_context_status_from_active(
    config: &Config,
    active_profiles: &std::collections::HashMap<Tool, Option<String>>,
) -> DerivedContextStatus {
    let mut matches = Vec::new();
    let mut drift_candidates = Vec::new();
    for (name, context) in config.contexts() {
        let match_count = context
            .profiles
            .iter()
            .filter(|(tool, profile)| {
                active_profiles.get(tool).and_then(|value| value.as_deref()) == Some(profile)
            })
            .count();
        let total = context.profiles.iter().count();
        if total > 0 && match_count == total {
            matches.push(name.clone());
        } else if match_count > 0 {
            drift_candidates.push(name.clone());
        }
    }

    matches.sort();
    drift_candidates.sort();

    let (status, active, mapped_profiles, unmanaged_tools) = match matches.len() {
        0 if drift_candidates.is_empty() => ("none", None, None, Vec::new()),
        0 => ("drift", None, None, Vec::new()),
        1 => {
            let active = matches[0].clone();
            let context = config
                .context(&active)
                .expect("matched context should exist in config");
            let unmanaged_tools = Tool::ALL
                .iter()
                .filter(|tool| context.profiles.get(**tool).is_none())
                .map(|tool| (*tool, active_profiles.get(tool).cloned().flatten()))
                .collect::<Vec<_>>();
            (
                "exact",
                Some(active),
                Some(
                    context
                        .profiles
                        .iter()
                        .map(|(tool, profile)| (tool, profile.to_owned()))
                        .collect(),
                ),
                unmanaged_tools,
            )
        }
        _ => ("ambiguous", None, None, Vec::new()),
    };

    DerivedContextStatus {
        status,
        active,
        matches,
        drift_candidates,
        mapped_profiles,
        unmanaged_tools,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use tempfile::tempdir;

    use super::*;
    use crate::auth;
    use crate::cli::StatusArgs;
    use crate::config::ConfigStore;
    use crate::profile::ProfileStore;
    use crate::types::Tool;

    const CLAUDE_KEY: &str = "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    const CODEX_KEY: &str = "sk-codex-test-key-12345";
    const GEMINI_KEY: &str = "AIzatest1234567890ABCDEF";

    struct EnvVarGuard {
        key: &'static str,
        previous: Option<OsString>,
    }

    impl EnvVarGuard {
        fn set(key: &'static str, value: &str) -> Self {
            let previous = std::env::var_os(key);
            unsafe {
                std::env::set_var(key, value);
            }
            Self { key, previous }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => unsafe {
                    std::env::set_var(self.key, value);
                },
                None => unsafe {
                    std::env::remove_var(self.key);
                },
            }
        }
    }

    fn empty_path() -> OsString {
        OsString::from("")
    }

    fn make_fake_binary(dir: &Path, name: &str) {
        let path = dir.join(name);
        fs::write(&path, "#!/bin/sh\necho 'fake 1.0'\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn make_fake_security_binary(dir: &Path) -> PathBuf {
        let path = dir.join("security");
        fs::write(
            &path,
            "#!/bin/sh\n\
             store_root=\"${AISW_KEYRING_TEST_DIR:-$HOME/keychain}\"\n\
             item_dir() {\n\
               printf '%s/%s/%s' \"$store_root\" \"$1\" \"$2\"\n\
             }\n\
             cmd=\"$1\"\n\
             shift\n\
             service=''\n\
             account=''\n\
             password=''\n\
             want_secret='false'\n\
             while [ \"$#\" -gt 0 ]; do\n\
               case \"$1\" in\n\
                 -s)\n\
                   shift\n\
                   service=\"$1\"\n\
                   ;;\n\
                 -a)\n\
                   shift\n\
                   account=\"$1\"\n\
                   ;;\n\
                 -w)\n\
                   if [ \"$cmd\" = \"find-generic-password\" ]; then\n\
                     want_secret='true'\n\
                   else\n\
                     shift\n\
                     password=\"$1\"\n\
                   fi\n\
                   ;;\n\
               esac\n\
               shift\n\
             done\n\
             item=\"$(item_dir \"$service\" \"$account\")\"\n\
             case \"$cmd\" in\n\
               find-generic-password)\n\
                 if [ ! -f \"$item/secret\" ]; then\n\
                   echo 'security: SecKeychainSearchCopyNext: The specified item could not be found in the keychain.' >&2\n\
                   exit 44\n\
                 fi\n\
                 if [ \"$want_secret\" = 'true' ]; then\n\
                   /bin/cat \"$item/secret\"\n\
                 else\n\
                   acct=$(/bin/cat \"$item/account\")\n\
                   printf 'keychain: \"/fake/login.keychain-db\"\\n'\n\
                   printf 'attributes:\\n'\n\
                   printf '    \"acct\"<blob>=\"%s\"\\n' \"$acct\"\n\
                 fi\n\
                 ;;\n\
               add-generic-password)\n\
                 /bin/mkdir -p \"$item\"\n\
                 printf '%s' \"$account\" > \"$item/account\"\n\
                 printf '%s' \"$password\" > \"$item/secret\"\n\
                 ;;\n\
               delete-generic-password)\n\
                 if [ -d \"$item\" ]; then\n\
                   /bin/rm -rf \"$item\"\n\
                 else\n\
                   echo 'security: SecKeychainSearchCopyNext: The specified item could not be found in the keychain.' >&2\n\
                   exit 44\n\
                 fi\n\
                 ;;\n\
               *)\n\
                 echo \"unexpected security command: $cmd\" >&2\n\
                 exit 1\n\
                 ;;\n\
             esac\n",
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn status_args(json: bool) -> StatusArgs {
        StatusArgs {
            tool: None,
            search: None,
            sort: None,
            active_only: false,
            context: false,
            json,
        }
    }

    #[test]
    fn empty_config_no_path_all_not_found() {
        let tmp = tempdir().unwrap();
        let statuses = collect_status(tmp.path(), tmp.path(), &empty_path()).unwrap();
        assert_eq!(statuses.len(), Tool::ALL.len());
        assert!(statuses.iter().all(|s| !s.binary_found));
        assert!(statuses.iter().all(|s| s.active_profile.is_none()));
    }

    #[test]
    fn binary_found_when_in_path() {
        let tmp = tempdir().unwrap();
        let bin_dir = tmp.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        make_fake_binary(&bin_dir, "claude");

        let statuses =
            collect_status(tmp.path(), tmp.path(), &bin_dir.as_os_str().to_owned()).unwrap();
        let claude = statuses.iter().find(|s| s.tool == Tool::Claude).unwrap();
        assert!(claude.binary_found);
    }

    #[test]
    fn active_profile_reflected_in_status() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let _key = EnvVarGuard::set("ANTHROPIC_API_KEY", CLAUDE_KEY);
        let tmp = tempdir().unwrap();
        let ps = ProfileStore::new(tmp.path());
        let cs = ConfigStore::new(tmp.path());
        auth::claude::add_api_key(
            &ps,
            &cs,
            "work",
            "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            None,
        )
        .unwrap();
        cs.set_active(Tool::Claude, "work").unwrap();

        auth::claude::apply_live_credentials(
            &ps,
            "work",
            CredentialBackend::File,
            tmp.path(),
            crate::types::StateMode::Shared,
        )
        .unwrap();

        let statuses = collect_status(tmp.path(), tmp.path(), &empty_path()).unwrap();
        let claude = statuses.iter().find(|s| s.tool == Tool::Claude).unwrap();
        assert_eq!(claude.active_profile.as_deref(), Some("work"));
        assert_eq!(claude.active_profile_applied, Some(true));
        assert!(claude.credentials_present);
        assert!(claude.permissions_ok);
    }

    #[test]
    fn gemini_active_profile_applied_reflects_live_state() {
        let tmp = tempdir().unwrap();
        let ps = ProfileStore::new(tmp.path());
        let cs = ConfigStore::new(tmp.path());
        auth::gemini::add_api_key(&ps, &cs, "work", "AIzatest1234567890ABCDEF", None).unwrap();
        cs.set_active(Tool::Gemini, "work").unwrap();
        std::fs::create_dir_all(tmp.path().join(".gemini")).unwrap();
        auth::gemini::apply_env_file(&ps, "work", &tmp.path().join(".gemini").join(".env"))
            .unwrap();

        let statuses = collect_status(tmp.path(), tmp.path(), &empty_path()).unwrap();
        let gemini = statuses.iter().find(|s| s.tool == Tool::Gemini).unwrap();
        assert_eq!(gemini.active_profile_applied, Some(true));
    }

    #[test]
    fn broad_permissions_detected() {
        let tmp = tempdir().unwrap();
        let ps = ProfileStore::new(tmp.path());
        let cs = ConfigStore::new(tmp.path());
        auth::claude::add_api_key(
            &ps,
            &cs,
            "work",
            "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            None,
        )
        .unwrap();
        cs.set_active(Tool::Claude, "work").unwrap();

        // Widen permissions on the credential file.
        let cred = ps
            .profile_dir(Tool::Claude, "work")
            .join(".credentials.json");
        fs::set_permissions(&cred, fs::Permissions::from_mode(0o644)).unwrap();

        let statuses = collect_status(tmp.path(), tmp.path(), &empty_path()).unwrap();
        let claude = statuses.iter().find(|s| s.tool == Tool::Claude).unwrap();
        assert!(claude.credentials_present);
        assert!(!claude.permissions_ok);
    }

    #[test]
    fn codex_runtime_locks_do_not_change_credential_permissions() {
        let tmp = tempdir().unwrap();
        let ps = ProfileStore::new(tmp.path());
        let cs = ConfigStore::new(tmp.path());
        auth::codex::add_api_key(&ps, &cs, "work", "sk-synthetic-permissions", None).unwrap();
        let dir = ps.profile_dir(Tool::Codex, "work");
        for root in ["arg0", "arg0-macos", "arg0-linux", "arg0-windows"] {
            let lock = dir.join("tmp").join(root).join("codex-arg0fixture/.lock");
            fs::create_dir_all(lock.parent().unwrap()).unwrap();
            fs::write(&lock, b"").unwrap();
            fs::set_permissions(&lock, fs::Permissions::from_mode(0o644)).unwrap();
        }
        let (state, permissions) = check_profile_storage(
            &dir,
            Tool::Codex,
            "work",
            AuthMethod::ApiKey,
            CredentialBackend::File,
        );
        assert_eq!(state, CredentialState::Present);
        assert!(permissions);
        let checks =
            crate::commands::doctor::check_profile_permissions(tmp.path(), Tool::Codex, &cs, &ps);
        assert_eq!(checks[0].status, crate::commands::doctor::CheckStatus::Pass);
        fs::set_permissions(dir.join("auth.json"), fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            !check_profile_storage(
                &dir,
                Tool::Codex,
                "work",
                AuthMethod::ApiKey,
                CredentialBackend::File
            )
            .1
        );
        let checks =
            crate::commands::doctor::check_profile_permissions(tmp.path(), Tool::Codex, &cs, &ps);
        assert_eq!(checks[0].status, crate::commands::doctor::CheckStatus::Fail);
    }

    #[test]
    fn secondary_and_unknown_files_remain_permission_checked() {
        for (tool, method, primary) in [
            (Tool::Claude, AuthMethod::ApiKey, ".credentials.json"),
            (Tool::Codex, AuthMethod::ApiKey, "auth.json"),
            (Tool::Gemini, AuthMethod::OAuth, "oauth_creds.json"),
            (Tool::Gemini, AuthMethod::ApiKey, ".env"),
            (Tool::Antigravity, AuthMethod::OAuth, "keyring-secret.json"),
            (Tool::Antigravity, AuthMethod::ApiKey, "api-key.json"),
        ] {
            let tmp = tempdir().unwrap();
            let ps = ProfileStore::new(tmp.path());
            let cs = ConfigStore::new(tmp.path());
            let name = "work";
            let dir = ps.create(tool, name).unwrap();
            ps.write_file(tool, name, primary, b"{}").unwrap();
            cs.add_profile(
                tool,
                name,
                crate::config::ProfileMeta {
                    added_at: chrono::Utc::now(),
                    auth_method: method,
                    credential_backend: CredentialBackend::File,
                    label: None,
                },
            )
            .unwrap();
            for secondary in [
                "nested/auth.json",
                "nested/oauth_creds.json",
                "unknown-secret",
                ".lock",
                "tmp/arg0/unrelated/.lock",
            ] {
                let path = dir.join(secondary);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, b"synthetic-secondary").unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
                assert!(
                    !check_profile_storage(&dir, tool, name, method, CredentialBackend::File).1
                );
                let checks =
                    crate::commands::doctor::check_profile_permissions(tmp.path(), tool, &cs, &ps);
                assert_eq!(
                    checks
                        .iter()
                        .find(|check| check.name == format!("permissions/{tool}/{name}"))
                        .unwrap()
                        .status,
                    crate::commands::doctor::CheckStatus::Fail
                );
                fs::remove_file(path).unwrap();
            }
        }
    }

    #[test]
    fn runtime_only_and_linked_primary_are_not_recognized_credentials() {
        let tmp = tempdir().unwrap();
        let ps = ProfileStore::new(tmp.path());
        let cs = ConfigStore::new(tmp.path());
        let dir = ps.create(Tool::Codex, "work").unwrap();
        cs.add_profile(
            Tool::Codex,
            "work",
            crate::config::ProfileMeta {
                added_at: chrono::Utc::now(),
                auth_method: AuthMethod::ApiKey,
                credential_backend: CredentialBackend::File,
                label: None,
            },
        )
        .unwrap();
        assert_eq!(
            check_profile_storage(
                &dir,
                Tool::Codex,
                "work",
                AuthMethod::ApiKey,
                CredentialBackend::File
            )
            .0,
            CredentialState::Missing
        );
        let lock = dir.join("tmp/arg0/codex-arg0fixture/.lock");
        fs::create_dir_all(lock.parent().unwrap()).unwrap();
        fs::write(&lock, b"").unwrap();
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o644)).unwrap();
        let outside = tmp.path().join("outside-secret");
        fs::write(&outside, b"keep me").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("auth.json")).unwrap();
        assert_eq!(
            check_profile_storage(
                &dir,
                Tool::Codex,
                "work",
                AuthMethod::ApiKey,
                CredentialBackend::File
            )
            .0,
            CredentialState::Unknown
        );
        let checks =
            crate::commands::doctor::check_profile_permissions(tmp.path(), Tool::Codex, &cs, &ps);
        assert_eq!(checks[0].status, crate::commands::doctor::CheckStatus::Warn);
        assert_eq!(fs::read(outside).unwrap(), b"keep me");
    }

    #[test]
    fn keyring_health_and_residual_file_permissions_are_independent() {
        let tmp = tempdir().unwrap();
        let _keyring = EnvVarGuard::set(
            "AISW_KEYRING_TEST_DIR",
            tmp.path().join("keyring").to_str().unwrap(),
        );
        let ps = ProfileStore::new(tmp.path());
        let cs = ConfigStore::new(tmp.path());
        for tool in [Tool::Claude, Tool::Codex, Tool::Antigravity] {
            let dir = ps.create(tool, "work").unwrap();
            cs.add_profile(
                tool,
                "work",
                crate::config::ProfileMeta {
                    added_at: chrono::Utc::now(),
                    auth_method: AuthMethod::ApiKey,
                    credential_backend: CredentialBackend::SystemKeyring,
                    label: None,
                },
            )
            .unwrap();
            auth::secure_store::write_profile_secret(tool, "work", b"synthetic-managed-secret")
                .unwrap();
            assert_eq!(
                check_profile_storage(
                    &dir,
                    tool,
                    "work",
                    AuthMethod::ApiKey,
                    CredentialBackend::SystemKeyring
                ),
                (CredentialState::Present, true)
            );
            let leftover = dir.join("obsolete-secret.json");
            fs::write(&leftover, b"synthetic-leftover").unwrap();
            fs::set_permissions(&leftover, fs::Permissions::from_mode(0o644)).unwrap();
            assert_eq!(
                check_profile_storage(
                    &dir,
                    tool,
                    "work",
                    AuthMethod::ApiKey,
                    CredentialBackend::SystemKeyring
                ),
                (CredentialState::Present, false)
            );
            let checks =
                crate::commands::doctor::check_profile_permissions(tmp.path(), tool, &cs, &ps);
            assert_eq!(checks[0].status, crate::commands::doctor::CheckStatus::Fail);
            auth::secure_store::delete_profile_secret(tool, "work").unwrap();
            assert_eq!(
                check_profile_storage(
                    &dir,
                    tool,
                    "work",
                    AuthMethod::ApiKey,
                    CredentialBackend::SystemKeyring
                )
                .0,
                CredentialState::Missing
            );
        }
    }

    #[test]
    fn run_in_exits_ok_with_no_config() {
        let tmp = tempdir().unwrap();
        run_in(status_args(false), tmp.path(), tmp.path(), empty_path()).unwrap();
    }

    #[test]
    fn gemini_api_key_live_state_is_not_applied_without_live_env() {
        let tmp = tempdir().unwrap();
        let profile_store = ProfileStore::new(tmp.path());
        let config_store = ConfigStore::new(tmp.path());
        auth::gemini::add_api_key(&profile_store, &config_store, "work", GEMINI_KEY, None).unwrap();

        let status = assess_live_state(
            Tool::Gemini,
            AuthMethod::ApiKey,
            CredentialBackend::File,
            crate::types::StateMode::Shared,
            &profile_store,
            "work",
            tmp.path(),
        )
        .unwrap();

        assert_eq!(status, LiveActivation::NotApplied);
    }

    #[test]
    fn claude_api_key_live_state_is_applied_when_environment_matches() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let _key = EnvVarGuard::set("ANTHROPIC_API_KEY", CLAUDE_KEY);
        let tmp = tempdir().unwrap();
        let profile_store = ProfileStore::new(tmp.path());
        let config_store = ConfigStore::new(tmp.path());
        auth::claude::add_api_key(&profile_store, &config_store, "work", CLAUDE_KEY, None).unwrap();
        auth::claude::apply_live_credentials(
            &profile_store,
            "work",
            CredentialBackend::File,
            tmp.path(),
            crate::types::StateMode::Shared,
        )
        .unwrap();

        let status = assess_live_state(
            Tool::Claude,
            AuthMethod::ApiKey,
            CredentialBackend::File,
            crate::types::StateMode::Shared,
            &profile_store,
            "work",
            tmp.path(),
        )
        .unwrap();

        assert_eq!(status, LiveActivation::Applied);
    }

    #[test]
    fn claude_live_state_is_not_applied_when_live_credentials_are_missing() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let profile_store = ProfileStore::new(tmp.path());
        let config_store = ConfigStore::new(tmp.path());
        auth::claude::add_api_key(&profile_store, &config_store, "work", CLAUDE_KEY, None).unwrap();

        let status = assess_live_state(
            Tool::Claude,
            AuthMethod::ApiKey,
            CredentialBackend::File,
            crate::types::StateMode::Shared,
            &profile_store,
            "work",
            tmp.path(),
        )
        .unwrap();

        assert_eq!(status, LiveActivation::NotApplied);
    }

    #[test]
    fn macos_claude_file_api_profile_requires_environment_verification() {
        if !cfg!(target_os = "macos") {
            return;
        }

        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "keychain");
        let tmp = tempdir().unwrap();
        let profile_store = ProfileStore::new(tmp.path());
        let config_store = ConfigStore::new(tmp.path());
        auth::claude::add_api_key(&profile_store, &config_store, "work", CLAUDE_KEY, None).unwrap();
        config_store.set_active(Tool::Claude, "work").unwrap();

        let bin_dir = tmp.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        make_fake_binary(&bin_dir, "claude");

        let statuses =
            collect_status(tmp.path(), tmp.path(), &bin_dir.as_os_str().to_owned()).unwrap();
        let claude = statuses.iter().find(|s| s.tool == Tool::Claude).unwrap();
        assert_eq!(claude.credential_backend.as_deref(), Some("file"));
        assert_eq!(claude.active_profile_applied, Some(false));
        assert_eq!(
            status_message(claude),
            "credentials present, but ANTHROPIC_API_KEY does not select this profile; use the shell hook or --emit-env"
        );
    }

    #[test]
    fn codex_live_state_is_applied_when_live_files_match() {
        let tmp = tempdir().unwrap();
        let profile_store = ProfileStore::new(tmp.path());
        let config_store = ConfigStore::new(tmp.path());
        auth::codex::add_api_key(&profile_store, &config_store, "work", CODEX_KEY, None).unwrap();
        auth::codex::apply_live_files(&profile_store, "work", tmp.path()).unwrap();

        let status = assess_live_state(
            Tool::Codex,
            AuthMethod::ApiKey,
            CredentialBackend::File,
            crate::types::StateMode::Shared,
            &profile_store,
            "work",
            tmp.path(),
        )
        .unwrap();

        assert_eq!(status, LiveActivation::Applied);
    }

    #[test]
    fn codex_live_state_is_not_applied_when_live_files_are_missing() {
        let tmp = tempdir().unwrap();
        let profile_store = ProfileStore::new(tmp.path());
        let config_store = ConfigStore::new(tmp.path());
        auth::codex::add_api_key(&profile_store, &config_store, "work", CODEX_KEY, None).unwrap();

        let status = assess_live_state(
            Tool::Codex,
            AuthMethod::ApiKey,
            CredentialBackend::File,
            crate::types::StateMode::Shared,
            &profile_store,
            "work",
            tmp.path(),
        )
        .unwrap();

        assert_eq!(status, LiveActivation::NotApplied);
    }

    #[test]
    fn codex_system_keyring_live_state_is_applied_when_live_files_match() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let tmp = tempdir().unwrap();
        let bin_dir = tmp.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let security_bin = make_fake_security_binary(&bin_dir);
        let keyring_dir = tmp.path().join("keychain");
        let _security_bin_guard =
            EnvVarGuard::set("AISW_SECURITY_BIN", &security_bin.display().to_string());
        let _keyring_dir_guard =
            EnvVarGuard::set("AISW_KEYRING_TEST_DIR", &keyring_dir.display().to_string());
        let _user_guard = EnvVarGuard::set("USER", "tester");

        let profile_store = ProfileStore::new(tmp.path());
        let config_store = ConfigStore::new(tmp.path());
        auth::codex::add_api_key(&profile_store, &config_store, "work", CODEX_KEY, None).unwrap();
        let auth_bytes = profile_store
            .read_file(Tool::Codex, "work", "auth.json")
            .unwrap();
        auth::secure_store::write_profile_secret(Tool::Codex, "work", &auth_bytes).unwrap();
        std::fs::remove_file(
            profile_store
                .profile_dir(Tool::Codex, "work")
                .join("auth.json"),
        )
        .unwrap();
        auth::codex::apply_live_credentials(
            &profile_store,
            "work",
            CredentialBackend::SystemKeyring,
            tmp.path(),
        )
        .unwrap();

        let status = assess_live_state(
            Tool::Codex,
            AuthMethod::ApiKey,
            CredentialBackend::SystemKeyring,
            crate::types::StateMode::Shared,
            &profile_store,
            "work",
            tmp.path(),
        )
        .unwrap();

        assert_eq!(status, LiveActivation::Applied);
    }

    #[test]
    fn gemini_oauth_live_state_is_applied_when_cache_matches() {
        let tmp = tempdir().unwrap();
        let profile_store = ProfileStore::new(tmp.path());
        profile_store.create(Tool::Gemini, "work").unwrap();
        profile_store
            .write_file(
                Tool::Gemini,
                "work",
                "oauth_creds.json",
                br#"{"token":"tok"}"#,
            )
            .unwrap();
        profile_store
            .write_file(
                Tool::Gemini,
                "work",
                "settings.json",
                br#"{"account":"work"}"#,
            )
            .unwrap();
        auth::gemini::apply_token_cache(&profile_store, "work", &tmp.path().join(".gemini"))
            .unwrap();

        let status = assess_live_state(
            Tool::Gemini,
            AuthMethod::OAuth,
            CredentialBackend::File,
            crate::types::StateMode::Shared,
            &profile_store,
            "work",
            tmp.path(),
        )
        .unwrap();

        assert_eq!(status, LiveActivation::Applied);
    }

    #[test]
    fn gemini_oauth_live_state_is_not_applied_when_cache_is_missing() {
        let tmp = tempdir().unwrap();
        let profile_store = ProfileStore::new(tmp.path());
        profile_store.create(Tool::Gemini, "work").unwrap();
        profile_store
            .write_file(
                Tool::Gemini,
                "work",
                "oauth_creds.json",
                br#"{"token":"tok"}"#,
            )
            .unwrap();

        let status = assess_live_state(
            Tool::Gemini,
            AuthMethod::OAuth,
            CredentialBackend::File,
            crate::types::StateMode::Shared,
            &profile_store,
            "work",
            tmp.path(),
        )
        .unwrap();

        assert_eq!(status, LiveActivation::NotApplied);
    }

    #[test]
    fn apply_status_filters_honors_tool_search_and_active_only() {
        let mut statuses = vec![
            ToolStatus {
                tool: Tool::Claude,
                binary_found: true,
                binary_path: None,
                binary_version: None,
                binary_compatibility: None,
                compatibility_baseline: crate::compatibility::baseline(Tool::Claude),
                stored_profiles: 1,
                active_profile: Some("work".to_owned()),
                active_profile_registered: true,
                auth_method: Some("api_key".to_owned()),
                credential_backend: Some("file".to_owned()),
                claude_auth_classification: Some("api_key".to_owned()),
                codex_auth_classification: None,
                antigravity_auth_classification: None,
                state_mode: Some("isolated".to_owned()),
                active_profile_added_at: Some(chrono::Utc::now()),
                active_profile_applied: Some(true),
                live_state_diagnostic: None,
                credential_state: CredentialState::Present,
                credentials_present: true,
                permissions_ok: true,
            },
            ToolStatus {
                tool: Tool::Codex,
                binary_found: true,
                binary_path: None,
                binary_version: None,
                binary_compatibility: None,
                compatibility_baseline: crate::compatibility::baseline(Tool::Codex),
                stored_profiles: 1,
                active_profile: None,
                active_profile_registered: true,
                auth_method: None,
                credential_backend: None,
                claude_auth_classification: None,
                codex_auth_classification: None,
                antigravity_auth_classification: None,
                state_mode: Some("isolated".to_owned()),
                active_profile_added_at: None,
                active_profile_applied: None,
                live_state_diagnostic: None,
                credential_state: CredentialState::Missing,
                credentials_present: false,
                permissions_ok: true,
            },
        ];

        let args = StatusArgs {
            tool: Some(Tool::Claude),
            search: Some("work".to_owned()),
            sort: None,
            active_only: true,
            context: false,
            json: false,
        };
        apply_status_filters(&mut statuses, &args);
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].tool, Tool::Claude);
    }

    #[test]
    fn apply_status_filters_sort_recent_orders_newest_first() {
        let older = chrono::DateTime::parse_from_rfc3339("2025-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let newer = chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);

        let mut statuses = vec![
            ToolStatus {
                tool: Tool::Claude,
                binary_found: true,
                binary_path: None,
                binary_version: None,
                binary_compatibility: None,
                compatibility_baseline: crate::compatibility::baseline(Tool::Claude),
                stored_profiles: 1,
                active_profile: Some("old".to_owned()),
                active_profile_registered: true,
                auth_method: Some("api_key".to_owned()),
                credential_backend: Some("file".to_owned()),
                claude_auth_classification: Some("api_key".to_owned()),
                codex_auth_classification: None,
                antigravity_auth_classification: None,
                state_mode: Some("isolated".to_owned()),
                active_profile_added_at: Some(older),
                active_profile_applied: Some(true),
                live_state_diagnostic: None,
                credential_state: CredentialState::Present,
                credentials_present: true,
                permissions_ok: true,
            },
            ToolStatus {
                tool: Tool::Codex,
                binary_found: true,
                binary_path: None,
                binary_version: None,
                binary_compatibility: None,
                compatibility_baseline: crate::compatibility::baseline(Tool::Codex),
                stored_profiles: 1,
                active_profile: Some("new".to_owned()),
                active_profile_registered: true,
                auth_method: Some("api_key".to_owned()),
                credential_backend: Some("file".to_owned()),
                claude_auth_classification: None,
                codex_auth_classification: None,
                antigravity_auth_classification: None,
                state_mode: Some("isolated".to_owned()),
                active_profile_added_at: Some(newer),
                active_profile_applied: Some(true),
                live_state_diagnostic: None,
                credential_state: CredentialState::Present,
                credentials_present: true,
                permissions_ok: true,
            },
        ];
        let args = StatusArgs {
            tool: None,
            search: None,
            sort: Some(crate::cli::SortBy::Recent),
            active_only: false,
            context: false,
            json: false,
        };

        apply_status_filters(&mut statuses, &args);
        assert_eq!(statuses[0].tool, Tool::Codex);
        assert_eq!(statuses[1].tool, Tool::Claude);
    }

    #[test]
    fn shared_claude_oauth_status_is_observational_and_does_not_mutate() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(user_home.join(".claude")).unwrap();

        let ps = ProfileStore::new(&home);
        let cs = ConfigStore::new(&home);

        ps.create(Tool::Claude, "work").unwrap();
        let old_creds = br#"{"claudeAiOauth":{"accessToken":"old","refreshToken":"old-refresh","expiresAt":1000}}"#;
        ps.write_file(Tool::Claude, "work", ".credentials.json", old_creds)
            .unwrap();
        ps.write_file(
            Tool::Claude,
            "work",
            "oauth-account.json",
            br#"{"emailAddress":"work@example.com","organizationUuid":"org-123"}"#,
        )
        .unwrap();
        cs.add_profile(
            Tool::Claude,
            "work",
            crate::config::ProfileMeta {
                added_at: chrono::Utc::now(),
                auth_method: AuthMethod::OAuth,
                credential_backend: crate::config::CredentialBackend::File,
                label: None,
            },
        )
        .unwrap();
        cs.set_active(Tool::Claude, "work").unwrap();
        cs.set_state_mode(Tool::Claude, crate::types::StateMode::Shared)
            .unwrap();

        // Prepare live state with NEWER token but SAME identity
        fs::write(
            user_home.join(".claude").join(".credentials.json"),
            br#"{"claudeAiOauth":{"accessToken":"new","refreshToken":"new-refresh","expiresAt":2000}}"#,
        )
        .unwrap();
        fs::write(
            user_home.join(".claude.json"),
            br#"{"oauthAccount":{"emailAddress":"work@example.com","organizationUuid":"org-123"}}"#,
        )
        .unwrap();

        // Collect status - this should NOT trigger the refresh (observational)
        let statuses = collect_status(&home, &user_home, &OsString::new()).unwrap();
        let claude = statuses.iter().find(|s| s.tool == Tool::Claude).unwrap();
        assert_eq!(claude.active_profile.as_deref(), Some("work"));

        // Verify stored state is NOT updated
        let stored = ps
            .read_file(Tool::Claude, "work", ".credentials.json")
            .unwrap();
        assert_eq!(stored, old_creds);
    }
}
