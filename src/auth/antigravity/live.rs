//! agy selects a session before consulting its keyring or fallback file.
//! A populated entry in the other session may belong to a different user.
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use super::{
    credential_json_value, live_app_dir, live_secret_bytes, normalize_secret, uses_oauth_provider,
};
use crate::auth::{system_keyring, trim_credential_payload};
use crate::compatibility::{parse_version, Version};
use crate::live_apply::{apply_transaction, validate_live_path, LiveFileChange};
use crate::types::Tool;

pub(crate) const SESSION_MARKER: &str = "antigravity-unified-session";
pub(super) const KEYRING_SERVICE: &str = "gemini";
pub(super) const KEYRING_ACCOUNT: &str = "antigravity";
const UNIFIED_ACCOUNT: &str = "antigravity-unified";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KeyringRef {
    pub service: String,
    pub account: String,
}

pub fn default_live_keyring_ref() -> KeyringRef {
    KeyringRef::agy(KEYRING_ACCOUNT)
}

pub fn live_token_file(home: &Path) -> PathBuf {
    live_app_dir(home).join("antigravity-oauth-token")
}

fn marker_path(home: &Path) -> PathBuf {
    home.join(".gemini").join(SESSION_MARKER)
}

fn unified_enabled(version: Version, flag: &str) -> bool {
    match flag.trim().to_ascii_lowercase().as_str() {
        "" => version >= Version(1, 5, 30),
        "true" | "1" | "on" => version >= Version(1, 5, 27),
        _ => false,
    }
}

impl KeyringRef {
    fn agy(account: &str) -> Self {
        Self {
            service: KEYRING_SERVICE.into(),
            account: account.into(),
        }
    }

    fn active(home: &Path) -> Result<Self> {
        let marker = marker_path(home);
        validate_live_path(home, &marker)?;
        if !marker.try_exists()? {
            return Ok(default_live_keyring_ref());
        }
        if !marker.is_file() {
            bail!(
                "Expected a regular Antigravity session marker at {}",
                marker.display()
            );
        }
        let version = crate::tool_detection::detect(Tool::Antigravity)
            .and_then(|tool| tool.version)
            .and_then(|raw| parse_version(&raw))
            .context("Cannot determine the active Antigravity session. Check 'agy --version' before switching accounts.")?;
        let flag = std::env::var_os("AGY_UNIFIED_LOGIN").unwrap_or_default();
        Ok(if unified_enabled(version, &flag.to_string_lossy()) {
            Self::agy(UNIFIED_ACCOUNT)
        } else {
            default_live_keyring_ref()
        })
    }

    pub(crate) fn token_path(&self, home: &Path) -> Option<PathBuf> {
        match (self.service.as_str(), self.account.as_str()) {
            (KEYRING_SERVICE, KEYRING_ACCOUNT) => Some(live_token_file(home)),
            (KEYRING_SERVICE, UNIFIED_ACCOUNT) => {
                Some(live_app_dir(home).join("antigravity-oauth-token-unified"))
            }
            _ => None,
        }
    }

    // Built-in references record where a profile was captured. Explicit custom
    // references must not be redirected to agy's shared credential stores.
    pub(super) fn resolve(self, home: &Path) -> Result<Self> {
        if self.token_path(home).is_some() {
            Self::active(home)
        } else {
            Ok(self)
        }
    }
}

/// What the live Go keyring held when a snapshot was taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveKeyringState {
    Present(Vec<u8>),
    Absent,
    /// The keyring could not be reached; the reason is kept for diagnostics.
    Unavailable(String),
}

#[derive(Debug, Clone)]
pub struct LiveSnapshot {
    pub keyring_ref: KeyringRef,
    /// The credential agy will use: the keyring entry, or agy's token file
    /// when the keyring is unavailable or empty.
    pub keyring_secret: Option<Vec<u8>>,
    pub settings: Option<Vec<u8>>,
    pub keyring_state: LiveKeyringState,
    /// Raw bytes of agy's token file, kept so rollback restores it exactly.
    pub token_file: Option<Vec<u8>>,
}

pub fn live_credentials_snapshot_for_import(user_home: &Path) -> Result<Option<LiveSnapshot>> {
    let snapshot = capture_live_snapshot(user_home)?;
    if snapshot.keyring_secret.is_none() {
        return Ok(None);
    }
    Ok(Some(snapshot))
}

pub fn capture_live_snapshot(user_home: &Path) -> Result<LiveSnapshot> {
    KeyringRef::active(user_home)?.capture(user_home)
}

impl LiveSnapshot {
    pub(super) fn apply(&self, home: &Path, secret: &[u8]) -> Result<()> {
        let target = &self.keyring_ref;
        if target.clone().resolve(home)? != *target {
            bail!("The active Antigravity session changed during the switch. Retry the command.");
        }
        let mut changes = Vec::new();
        changes.extend(super::provider_change(home, None)?);
        let token = &self.token_file;
        if let (Some(path), Some(existing)) = (target.token_path(home), token) {
            let value = credential_json_value(secret)?.context(
                "Antigravity credential is not a JSON object; cannot write agy's token file",
            )?;
            if credential_json_value(existing)?.as_ref() != Some(&value) {
                changes.push(LiveFileChange::write(path, serde_json::to_vec(&value)?));
            }
        }
        let wrote_keyring = target.write_keyring(secret, &self.keyring_state, token.is_some())?;
        apply_transaction(home, changes)?;
        target.verify(home, secret, wrote_keyring)
    }

    pub(crate) fn verify_active(&self, home: &Path) -> Result<()> {
        self.keyring_ref.verify(
            home,
            self.keyring_secret
                .as_deref()
                .context("Missing Antigravity credential")?,
            matches!(self.keyring_state, LiveKeyringState::Present(_)),
        )
    }

    /// Explains a missing credential when the keyring itself was unreadable,
    /// so users can tell "not signed in" from "keyring unreachable".
    pub fn keyring_unavailable_note(&self) -> String {
        match &self.keyring_state {
            LiveKeyringState::Unavailable(reason) => {
                format!("\n  The system keyring could not be read: {reason}")
            }
            _ => String::new(),
        }
    }
}

fn read_file(home: &Path, path: &Path) -> Result<Option<Vec<u8>>> {
    validate_live_path(home, path)?;
    if !path.try_exists()? {
        return Ok(None);
    }
    if !path.is_file() {
        bail!("Expected a regular file at {}", path.display());
    }
    fs::read(path)
        .map(Some)
        .with_context(|| format!("could not read {}", path.display()))
}

fn fallback_secret(file: Option<&[u8]>) -> Result<Option<&[u8]>> {
    let Some(bytes) = file.filter(|bytes| !trim_credential_payload(bytes).is_empty()) else {
        return Ok(None);
    };
    let value = serde_json::from_slice::<serde_json::Value>(bytes).ok();
    if !value
        .as_ref()
        .and_then(|v| v.as_object())
        .is_some_and(|obj| !obj.is_empty())
    {
        bail!("Invalid Antigravity OAuth token file. Sign in with agy and retry.");
    }
    Ok(Some(bytes))
}

pub(super) fn read_settings_file(home: &Path) -> Result<Option<Vec<u8>>> {
    read_file(home, &live_app_dir(home).join("settings.json"))
}

impl KeyringRef {
    fn read_keyring(&self) -> LiveKeyringState {
        match system_keyring::read_go_secret(&self.service, &self.account) {
            Ok(Some(bytes)) => LiveKeyringState::Present(bytes),
            Ok(None) => LiveKeyringState::Absent,
            Err(error) => LiveKeyringState::Unavailable(format!("{error:#}")),
        }
    }

    fn read_token_file(&self, home: &Path) -> Result<Option<Vec<u8>>> {
        match self.token_path(home) {
            Some(path) => read_file(home, &path),
            None => Ok(None),
        }
    }

    pub(super) fn capture(self, home: &Path) -> Result<LiveSnapshot> {
        let keyring_state = self.read_keyring();
        let token_file = self.read_token_file(home)?;
        let effective = match &keyring_state {
            LiveKeyringState::Present(bytes) => Some(bytes.as_slice()),
            _ => fallback_secret(token_file.as_deref())?,
        };
        let keyring_secret = effective
            .map(normalize_secret)
            .transpose()?
            .filter(|bytes| !bytes.is_empty());
        Ok(LiveSnapshot {
            keyring_ref: self,
            keyring_state,
            keyring_secret,
            token_file,
            settings: read_settings_file(home)?,
        })
    }

    fn write_keyring(
        &self,
        secret: &[u8],
        state: &LiveKeyringState,
        has_file: bool,
    ) -> Result<bool> {
        if let LiveKeyringState::Unavailable(reason) = state {
            if has_file {
                return Ok(false);
            }
            bail!("Antigravity keyring is unavailable: {reason}");
        }

        let bytes = live_secret_bytes(secret)?;
        let result = system_keyring::write_go_secret(&self.service, &self.account, &bytes);
        // A file can cover a failed create, never a failed replacement.
        if result.is_err()
            && has_file
            && *state == LiveKeyringState::Absent
            && self.read_keyring() == LiveKeyringState::Absent
        {
            return Ok(false);
        }
        result.map(|()| true)
    }

    fn verify(&self, home: &Path, secret: &[u8], require_keyring: bool) -> Result<()> {
        let current = self.clone().resolve(home)?.capture(home)?;
        if require_keyring && !matches!(current.keyring_state, LiveKeyringState::Present(_)) {
            bail!("Could not verify the active Antigravity keyring entry");
        }
        let actual = current
            .keyring_secret
            .as_deref()
            .context("No active Antigravity credential during verification")?;
        if current.keyring_ref != *self
            || !uses_oauth_provider(current.settings.as_deref())?
            || !same_payload(secret, actual)?
        {
            bail!("Antigravity did not select the requested credential. Check the active agy session and retry.");
        }
        Ok(())
    }

    fn restore(&self, original: &LiveKeyringState) -> Result<()> {
        if matches!(original, LiveKeyringState::Unavailable(_)) || self.read_keyring() == *original
        {
            return Ok(());
        }
        match original {
            LiveKeyringState::Present(bytes) => {
                system_keyring::write_go_secret(&self.service, &self.account, bytes)
            }
            LiveKeyringState::Absent => {
                system_keyring::delete_go_secret(&self.service, &self.account)
            }
            LiveKeyringState::Unavailable(_) => Ok(()),
        }
    }
}

pub(super) fn same_payload(expected: &[u8], actual: &[u8]) -> Result<bool> {
    if expected == actual {
        return Ok(true);
    }
    let Some(value) = credential_json_value(expected)? else {
        return Ok(false);
    };
    Ok(credential_json_value(actual)? == Some(value))
}

fn restore_file(
    home: &Path,
    path: PathBuf,
    original: &Option<Vec<u8>>,
    changes: &mut Vec<LiveFileChange>,
) -> Result<()> {
    if read_file(home, &path)? != *original {
        changes.push(match original {
            Some(bytes) => LiveFileChange::write(path, bytes.clone()),
            None => LiveFileChange::delete(path),
        });
    }
    Ok(())
}

pub fn restore_snapshot_to_live(snapshot: &LiveSnapshot, home: &Path) -> Result<()> {
    let mut changes = Vec::new();
    restore_file(
        home,
        live_app_dir(home).join("settings.json"),
        &snapshot.settings,
        &mut changes,
    )?;
    if let Some(path) = snapshot.keyring_ref.token_path(home) {
        restore_file(home, path, &snapshot.token_file, &mut changes)?;
    }
    apply_transaction(home, changes)?;
    snapshot.keyring_ref.restore(&snapshot.keyring_state)
}

// Interactive login can change the marker and write the previously inactive session.
pub(super) struct LoginSnapshot {
    pub(super) active: LiveSnapshot,
    other: KeyringRef,
    other_state: LiveKeyringState,
    other_file: Option<Vec<u8>>,
    marker: Option<Vec<u8>>,
}

impl LoginSnapshot {
    pub(super) fn capture(home: &Path) -> Result<Self> {
        let active = capture_live_snapshot(home)?;
        let other = if active.keyring_ref.account == KEYRING_ACCOUNT {
            KeyringRef::agy(UNIFIED_ACCOUNT)
        } else {
            default_live_keyring_ref()
        };
        Ok(Self {
            active,
            other_state: other.read_keyring(),
            other_file: other.read_token_file(home)?,
            other,
            marker: read_file(home, &marker_path(home))?,
        })
    }

    pub(super) fn restore_after<T>(self, home: &Path, result: Result<T>) -> Result<T> {
        match (result, self.restore(home)) {
            (result, Ok(())) => result,
            (Ok(_), Err(error)) => Err(error),
            (Err(error), Err(restore)) => Err(error.context(format!(
                "also failed to restore the prior live Antigravity state: {restore:#}"
            ))),
        }
    }

    fn restore(self, home: &Path) -> Result<()> {
        let mut changes = Vec::new();
        restore_file(home, marker_path(home), &self.marker, &mut changes)?;
        if let Some(path) = self.other.token_path(home) {
            restore_file(home, path, &self.other_file, &mut changes)?;
        }
        apply_transaction(home, changes)?;
        self.other.restore(&self.other_state)?;
        restore_snapshot_to_live(&self.active, home)
    }
}
