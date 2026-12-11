//! API key add, validate, and read operations for Claude Code profiles.

use anyhow::{bail, Context, Result};
use chrono::Utc;

use crate::config::{AuthMethod, ConfigStore, CredentialBackend, ProfileMeta};
use crate::profile::ProfileStore;
use crate::types::Tool;
use sha2::{Digest, Sha256};

use super::super::files;
use super::super::identity;

/// Add a new Claude API-key profile.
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
        Tool::Claude,
        key,
    )? {
        bail!(
            "Claude Code API key already exists as profile '{}'.\n  \
             Use that profile or provide a different API key.",
            existing_name
        );
    }

    profile_store.create(Tool::Claude, name)?;

    let credentials = serde_json::to_string(&serde_json::json!({ "apiKey": key }))
        .context("could not serialize API key credentials")?;
    match backend {
        CredentialBackend::File => files::cleanup_profile_on_error(
            profile_store.write_file(
                Tool::Claude,
                name,
                super::CREDENTIALS_FILE,
                credentials.as_bytes(),
            ),
            profile_store,
            Tool::Claude,
            name,
        )?,
        CredentialBackend::SystemKeyring => files::cleanup_profile_on_error(
            super::super::secure_store::write_profile_secret(
                Tool::Claude,
                name,
                credentials.as_bytes(),
            ),
            profile_store,
            Tool::Claude,
            name,
        )?,
    };

    config_store
        .add_profile(
            Tool::Claude,
            name,
            ProfileMeta {
                added_at: Utc::now(),
                auth_method: AuthMethod::ApiKey,
                credential_backend: backend,
                label,
            },
        )
        .inspect_err(|_| {
            files::cleanup_profile(profile_store, Tool::Claude, name);
            if backend == CredentialBackend::SystemKeyring {
                let _ = super::super::secure_store::delete_profile_secret(Tool::Claude, name);
            }
        })?;

    Ok(())
}

/// Validates that the given API key is non-empty.
pub fn validate_api_key(key: &str) -> Result<()> {
    crate::auth::validate_api_key_charset(
        key,
        "Claude",
        "Get your API key at console.anthropic.com → API Keys.",
    )
}

/// Reads the stored API key from a profile's credentials file.
pub fn read_api_key(profile_store: &ProfileStore, name: &str) -> Result<String> {
    read_api_key_with_backend(profile_store, name, CredentialBackend::File)
}

pub fn read_api_key_with_backend(
    profile_store: &ProfileStore,
    name: &str,
    backend: CredentialBackend,
) -> Result<String> {
    let bytes = super::read_stored_credentials(profile_store, name, backend)?;
    let json: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| {
        anyhow::anyhow!(
            "could not parse credentials file for profile '{}'.\n  \
             The profile may be corrupted. Run 'aisw remove claude {}' \
             then 'aisw add claude {}' to reconfigure.\n  \
             ({})",
            name,
            name,
            name,
            e
        )
    })?;
    json["apiKey"]
        .as_str()
        .map(|s| s.to_owned())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "credentials file for profile '{}' is missing the 'apiKey' field.\n  \
                 Run 'aisw remove claude {}' then 'aisw add claude {}' to reconfigure.",
                name,
                name,
                name
            )
        })
}

const KEY_OWNER: &str = "AISW_CLAUDE_API_KEY_SHA256";

fn key_digest(key: &str) -> String {
    format!("{:x}", Sha256::digest(key.as_bytes()))
}

fn environment_value(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

pub(crate) fn overriding_auth_environment() -> Option<&'static str> {
    [
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
        "CLAUDE_CODE_USE_FOUNDRY",
    ]
    .into_iter()
    .find(|name| {
        environment_value(name).is_some_and(|value| {
            !name.starts_with("CLAUDE_CODE_USE_")
                || !matches!(value.to_ascii_lowercase().as_str(), "0" | "false")
        })
    })
}

pub(crate) fn api_key_environment_matches(
    profile_store: &ProfileStore,
    name: &str,
    backend: CredentialBackend,
) -> Result<bool> {
    let key = read_api_key_with_backend(profile_store, name, backend)?;
    Ok(overriding_auth_environment().is_none()
        && environment_value("ANTHROPIC_API_KEY").as_deref() == Some(key.as_str()))
}

pub(crate) fn oauth_environment_is_clear() -> bool {
    overriding_auth_environment().is_none()
        && environment_value("ANTHROPIC_API_KEY").is_none()
        && environment_value("CLAUDE_CODE_OAUTH_TOKEN").is_none()
        && environment_value("ANTHROPIC_PROFILE").is_none()
}

pub(crate) fn credential_env_lines(
    profile_store: &ProfileStore,
    name: &str,
    backend: CredentialBackend,
    auth_method: AuthMethod,
) -> Result<Vec<String>> {
    if let Some(variable) = overriding_auth_environment() {
        bail!(
            "{variable} overrides Claude profile authentication.\n  \
             Run '{}' in this shell, then retry the switch.",
            files::unset_line(variable)
        );
    }
    match auth_method {
        AuthMethod::ApiKey => {
            let key = read_api_key_with_backend(profile_store, name, backend)?;
            validate_api_key(&key)?;
            Ok(vec![
                files::export_line("ANTHROPIC_API_KEY", &key),
                files::export_line(KEY_OWNER, &key_digest(&key)),
            ])
        }
        AuthMethod::OAuth => {
            let mut lines = Vec::new();
            if let Some(key) = environment_value("ANTHROPIC_API_KEY") {
                if environment_value(KEY_OWNER).as_deref() != Some(key_digest(&key).as_str()) {
                    bail!(
                        "ANTHROPIC_API_KEY is set outside AISW and overrides Claude OAuth.\n  \
                         Run '{}' in this shell, then retry the switch.",
                        files::unset_line("ANTHROPIC_API_KEY")
                    );
                }
                lines.push(files::unset_line("ANTHROPIC_API_KEY"));
            }
            for variable in ["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_PROFILE"] {
                if environment_value(variable).is_some() {
                    bail!(
                        "{variable} overrides the stored Claude OAuth profile.\n  \
                         Run '{}' in this shell, then retry the switch.",
                        files::unset_line(variable)
                    );
                }
            }
            lines.push(files::unset_line(KEY_OWNER));
            Ok(lines)
        }
    }
}
