use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};

use super::macos_keychain;
use super::test_overrides;

pub fn is_available() -> bool {
    fake_root().is_some()
        || cfg!(any(
            target_os = "macos",
            target_os = "linux",
            target_os = "windows"
        ))
}

pub fn usability_diagnostic() -> Option<String> {
    if fake_root().is_some() {
        return None;
    }

    #[cfg(target_os = "linux")]
    {
        let probe_account = "__aisw_probe__";
        match read_generic_password("aisw", Some(probe_account)) {
            Ok(_) => None,
            Err(_) => Some(
                "Linux system keyring is not currently usable. aisw can fall back to file-backed storage where supported.\n  \
                 To enable secure keyring storage, make sure a session D-Bus is available and a Secret Service provider such as GNOME Keyring or KWallet is installed and running.\n  \
                 If you are on a headless or minimal Linux system, also check DBUS_SESSION_BUS_ADDRESS and your desktop/session keyring setup."
                    .to_owned(),
            ),
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

pub fn is_usable() -> bool {
    usability_diagnostic().is_none()
}

pub fn display_name() -> &'static str {
    if fake_root().is_some() {
        "system keyring"
    } else if cfg!(target_os = "macos") {
        "macOS Keychain"
    } else if cfg!(target_os = "windows") {
        "Windows Credential Manager"
    } else {
        "system keyring"
    }
}

pub fn read_generic_password(service: &str, account: Option<&str>) -> Result<Option<Vec<u8>>> {
    if let Some(root) = fake_root() {
        return read_fake_password(&root, service, account);
    }

    if cfg!(target_os = "macos") && service != "aisw" {
        return macos_keychain::read_generic_password(service, account);
    }

    let Some(account) = resolve_account(service, account)? else {
        return Ok(None);
    };
    let entry = keyring::Entry::new(service, &account).map_err(|err| {
        anyhow!("could not open system keyring entry for {service}/{account}: {err}")
    })?;

    match entry.get_password() {
        Ok(secret) => Ok(Some(secret.into_bytes())),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(anyhow!(
            "could not read system keyring entry for {service}/{account}: {err}"
        )),
    }
}

pub fn upsert_generic_password(service: &str, account: &str, secret: &[u8]) -> Result<()> {
    if let Some(root) = fake_root() {
        return write_fake_password(&root, service, account, secret);
    }

    // Use the native keyring backend for writes on every platform. On macOS
    // this avoids `security add-generic-password` TTY prompts leaking into
    // normal CLI flows when aisw stores its own managed secure profiles.
    let secret = std::str::from_utf8(secret).context("keyring secret is not valid UTF-8")?;
    let entry = keyring::Entry::new(service, account).map_err(|err| {
        anyhow!("could not open system keyring entry for {service}/{account}: {err}")
    })?;
    entry.set_password(secret).map_err(|err| {
        anyhow!("could not write system keyring entry for {service}/{account}: {err}")
    })
}

pub fn delete_generic_password(service: &str, account: &str) -> Result<()> {
    if let Some(root) = fake_root() {
        return delete_fake_password(&root, service, account);
    }

    let entry = keyring::Entry::new(service, account).map_err(|err| {
        anyhow!("could not open system keyring entry for {service}/{account}: {err}")
    })?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(anyhow!(
            "could not delete system keyring entry for {service}/{account}: {err}"
        )),
    }
}

/// Lets integration tests reproduce hosts where the Go keyring cannot be
/// reached (headless Linux without a default Secret Service collection).
/// `test_overrides` keeps this inert in release builds.
fn reject_if_go_keyring_unavailable_for_tests() -> Result<()> {
    if test_overrides::var("AISW_GO_KEYRING_TEST_UNAVAILABLE").is_some() {
        anyhow::bail!("Go keyring is unavailable (AISW_GO_KEYRING_TEST_UNAVAILABLE)");
    }
    Ok(())
}

fn validate_go_keyring_ref(service: &str, account: &str) -> Result<()> {
    if service.is_empty()
        || account.is_empty()
        || service.chars().chain(account.chars()).any(char::is_control)
    {
        anyhow::bail!(
            "Go keyring service and account must be non-empty and contain no control characters"
        );
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn go_windows_entry(service: &str, account: &str) -> Result<keyring::Entry> {
    keyring::Entry::new_with_target(&format!("{service}:{account}"), service, account)
        .context("could not open Go-compatible Windows credential")
}

#[cfg(target_os = "linux")]
fn go_collection(
    ss: &dbus_secret_service::SecretService,
) -> Result<dbus_secret_service::Collection<'_>> {
    if let Some(collection) = ss
        .get_all_collections()?
        .into_iter()
        .find(|collection| collection.path == "/org/freedesktop/secrets/collection/login")
    {
        return Ok(collection);
    }
    ss.get_default_collection()
        .context("could not find Go keyring's default collection")
}

pub(crate) fn read_go_secret(service: &str, account: &str) -> Result<Option<Vec<u8>>> {
    validate_go_keyring_ref(service, account)?;
    reject_if_go_keyring_unavailable_for_tests()?;
    if let Some(root) = fake_root() {
        return read_fake_password(&root, service, Some(account));
    }
    #[cfg(target_os = "macos")]
    {
        macos_keychain::read_generic_password(service, Some(account))
    }
    #[cfg(target_os = "windows")]
    {
        match go_windows_entry(service, account)?.get_secret() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error).context("could not read Go Windows credential"),
        }
    }
    #[cfg(target_os = "linux")]
    {
        use dbus_secret_service::{EncryptionType, SecretService};
        let ss = SecretService::connect(EncryptionType::Dh)?;
        let collection = go_collection(&ss)?;
        collection.ensure_unlocked()?;
        let items = collection.search_items(std::collections::HashMap::from([
            ("service", service),
            ("username", account),
        ]))?;
        match items.into_iter().next() {
            Some(item) => {
                item.ensure_unlocked()?;
                Ok(Some(item.get_secret()?))
            }
            None => Ok(None),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        anyhow::bail!("Go keyring is unsupported on this platform")
    }
}

pub(crate) fn write_go_secret(service: &str, account: &str, secret: &[u8]) -> Result<()> {
    validate_go_keyring_ref(service, account)?;
    reject_if_go_keyring_unavailable_for_tests()?;
    if let Some(root) = fake_root() {
        return write_fake_password(&root, service, account, secret);
    }
    #[cfg(target_os = "macos")]
    {
        macos_keychain::upsert_go_password(service, account, secret)
    }
    #[cfg(target_os = "windows")]
    {
        go_windows_entry(service, account)?
            .set_secret(secret)
            .context("could not write Go Windows credential")
    }
    #[cfg(target_os = "linux")]
    {
        use dbus_secret_service::{EncryptionType, SecretService};
        let ss = SecretService::connect(EncryptionType::Dh)?;
        let collection = go_collection(&ss)?;
        collection.ensure_unlocked()?;
        let attributes =
            std::collections::HashMap::from([("service", service), ("username", account)]);
        let items = collection.search_items(attributes.clone())?;
        match items.into_iter().next() {
            Some(item) => {
                item.ensure_unlocked()?;
                item.set_secret(secret, "text/plain; charset=utf-8")?;
            }
            None => {
                collection.create_item(
                    &format!("Password for '{account}' on '{service}'"),
                    attributes,
                    secret,
                    true,
                    "text/plain; charset=utf-8",
                )?;
            }
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        anyhow::bail!("Go keyring is unsupported on this platform")
    }
}

pub(crate) fn delete_go_secret(service: &str, account: &str) -> Result<()> {
    validate_go_keyring_ref(service, account)?;
    reject_if_go_keyring_unavailable_for_tests()?;
    if let Some(root) = fake_root() {
        return delete_fake_password(&root, service, account);
    }
    #[cfg(target_os = "macos")]
    {
        delete_generic_password(service, account)
    }
    #[cfg(target_os = "windows")]
    {
        match go_windows_entry(service, account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error).context("could not delete Go Windows credential"),
        }
    }
    #[cfg(target_os = "linux")]
    {
        use dbus_secret_service::{EncryptionType, SecretService};
        let ss = SecretService::connect(EncryptionType::Dh)?;
        let collection = go_collection(&ss)?;
        collection.ensure_unlocked()?;
        if let Some(item) = collection
            .search_items(std::collections::HashMap::from([
                ("service", service),
                ("username", account),
            ]))?
            .into_iter()
            .next()
        {
            item.ensure_unlocked()?;
            item.delete()?;
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        anyhow::bail!("Go keyring is unsupported on this platform")
    }
}

pub fn find_generic_password_account(service: &str) -> Result<Option<String>> {
    find_generic_password_account_with_candidates(service, &[])
}

pub fn find_generic_password_account_with_candidates(
    service: &str,
    candidates: &[String],
) -> Result<Option<String>> {
    for candidate in candidate_accounts(candidates) {
        if read_generic_password(service, Some(&candidate))?.is_some() {
            return Ok(Some(candidate));
        }
    }

    if let Some(root) = fake_root() {
        return find_fake_account(&root, service);
    }

    if cfg!(target_os = "macos") {
        return macos_keychain::find_generic_password_account(service);
    }

    let Some(account) = current_username() else {
        return Ok(None);
    };
    Ok(read_generic_password(service, Some(&account))?.map(|_| account))
}

fn resolve_account(service: &str, account: Option<&str>) -> Result<Option<String>> {
    if let Some(account) = account {
        return Ok(Some(account.to_owned()));
    }
    find_generic_password_account(service)
}

fn fake_root() -> Option<PathBuf> {
    if let Some(path) = test_overrides::string("AISW_KEYRING_TEST_DIR") {
        return Some(PathBuf::from(path));
    }

    // Safety default for unit-test binaries: never touch the developer's real
    // credential store unless explicitly opted in for canary validation.
    #[cfg(test)]
    {
        if std::env::var("AISW_ENABLE_REAL_CREDENTIAL_STORE_CANARY").as_deref() != Ok("1") {
            return Some(
                std::env::temp_dir().join(format!("aisw-test-keyring-{}", std::process::id())),
            );
        }
    }

    None
}

fn fake_item_component(account: &str) -> String {
    if !cfg!(windows) {
        return account.to_owned();
    }

    let mut encoded = String::with_capacity(2 + account.len() * 2);
    encoded.push_str("h_");
    for byte in account.as_bytes() {
        let _ = write!(&mut encoded, "{byte:02x}");
    }
    encoded
}

fn fake_item_dir(root: &Path, service: &str, account: &str) -> PathBuf {
    root.join(service).join(fake_item_component(account))
}

fn fake_legacy_item_dir(root: &Path, service: &str, account: &str) -> PathBuf {
    root.join(service).join(account)
}

fn candidate_accounts(candidates: &[String]) -> Vec<String> {
    let mut unique = Vec::new();
    for candidate in candidates {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            continue;
        }
        if unique.iter().all(|existing| existing != trimmed) {
            unique.push(trimmed.to_owned());
        }
    }
    unique
}

fn read_fake_password(
    root: &Path,
    service: &str,
    account: Option<&str>,
) -> Result<Option<Vec<u8>>> {
    let Some(account) = (match account {
        Some(account) => Some(account.to_owned()),
        None => find_fake_account(root, service)?,
    }) else {
        return Ok(None);
    };
    let preferred = fake_item_dir(root, service, &account).join("secret");
    if preferred.exists() {
        return fs::read(&preferred)
            .with_context(|| format!("could not read {}", preferred.display()))
            .map(Some);
    }

    let legacy = fake_legacy_item_dir(root, service, &account).join("secret");
    if !legacy.exists() {
        return Ok(None);
    }
    fs::read(&legacy)
        .with_context(|| format!("could not read {}", legacy.display()))
        .map(Some)
}

fn write_fake_password(root: &Path, service: &str, account: &str, secret: &[u8]) -> Result<()> {
    let item_dir = fake_item_dir(root, service, account);
    fs::create_dir_all(&item_dir)
        .with_context(|| format!("could not create {}", item_dir.display()))?;
    fs::write(item_dir.join("account"), account.as_bytes())
        .with_context(|| format!("could not write {}/account", item_dir.display()))?;
    fs::write(item_dir.join("secret"), secret)
        .with_context(|| format!("could not write {}/secret", item_dir.display()))
}

fn delete_fake_password(root: &Path, service: &str, account: &str) -> Result<()> {
    let mut deleted_any = false;

    let item_dir = fake_item_dir(root, service, account);
    if item_dir.exists() {
        fs::remove_dir_all(&item_dir)
            .with_context(|| format!("could not delete {}", item_dir.display()))?;
        deleted_any = true;
    }

    let legacy_dir = fake_legacy_item_dir(root, service, account);
    if legacy_dir.exists() {
        fs::remove_dir_all(&legacy_dir)
            .with_context(|| format!("could not delete {}", legacy_dir.display()))?;
        deleted_any = true;
    }

    if !deleted_any {
        return Ok(());
    }
    Ok(())
}

fn find_fake_account(root: &Path, service: &str) -> Result<Option<String>> {
    let service_dir = root.join(service);
    if !service_dir.exists() {
        return Ok(None);
    }

    let mut accounts = Vec::new();
    for entry in fs::read_dir(&service_dir)
        .with_context(|| format!("could not read {}", service_dir.display()))?
    {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            let account_path = entry.path().join("account");
            if let Ok(raw) = fs::read(&account_path) {
                if let Ok(text) = String::from_utf8(raw) {
                    accounts.push(text);
                    continue;
                }
            }
            if let Some(name) = entry.file_name().to_str() {
                accounts.push(name.to_owned());
            }
        }
    }
    accounts.sort();
    accounts.dedup();
    let Some(account) = accounts.into_iter().next() else {
        return Ok(None);
    };
    Ok(Some(account))
}

fn current_username() -> Option<String> {
    std::env::var("USER")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| {
            std::env::var("USERNAME")
                .ok()
                .filter(|value| !value.is_empty())
        })
        .or_else(current_username_from_os)
}

#[cfg(unix)]
fn current_username_from_os() -> Option<String> {
    let uid = unsafe { libc::geteuid() };
    let size = unsafe { libc::sysconf(libc::_SC_GETPW_R_SIZE_MAX) };
    let mut buf = vec![0u8; if size > 0 { size as usize } else { 4096 }];
    let mut pwd = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut result = std::ptr::null_mut();

    let rc = unsafe {
        libc::getpwuid_r(
            uid,
            pwd.as_mut_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut result,
        )
    };
    if rc != 0 || result.is_null() {
        return None;
    }

    let pwd = unsafe { pwd.assume_init() };
    if pwd.pw_name.is_null() {
        return None;
    }

    unsafe { std::ffi::CStr::from_ptr(pwd.pw_name) }
        .to_str()
        .ok()
        .map(ToOwned::to_owned)
}

#[cfg(not(unix))]
fn current_username_from_os() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use tempfile::tempdir;

    struct EnvVarGuard {
        key: &'static str,
        old: Option<OsString>,
    }

    impl EnvVarGuard {
        fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
            let old = std::env::var_os(key);
            std::env::set_var(key, value);
            Self { key, old }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            if let Some(value) = &self.old {
                std::env::set_var(self.key, value);
            } else {
                std::env::remove_var(self.key);
            }
        }
    }

    #[test]
    #[cfg(not(windows))]
    fn fake_keyring_round_trip_and_find_account() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let _root = EnvVarGuard::set("AISW_KEYRING_TEST_DIR", dir.path());

        upsert_generic_password("aisw", "profile:codex:work", br#"{"token":"tok"}"#).unwrap();

        assert_eq!(
            read_generic_password("aisw", Some("profile:codex:work"))
                .unwrap()
                .as_deref(),
            Some(br#"{"token":"tok"}"#.as_slice())
        );
        assert_eq!(
            find_generic_password_account("aisw").unwrap(),
            Some("profile:codex:work".to_owned())
        );
    }

    #[test]
    fn fake_keyring_delete_is_idempotent() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let _root = EnvVarGuard::set("AISW_KEYRING_TEST_DIR", dir.path());

        delete_generic_password("aisw", "missing").unwrap();
    }

    #[test]
    fn fake_keyring_prefers_matching_candidate_account() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let _root = EnvVarGuard::set("AISW_KEYRING_TEST_DIR", dir.path());

        upsert_generic_password("Codex Auth", "a-stale", br#"{"token":"stale"}"#).unwrap();
        upsert_generic_password("Codex Auth", "work@example.com", br#"{"token":"live"}"#).unwrap();

        let candidates = vec!["work@example.com".to_owned(), "a-stale".to_owned()];
        assert_eq!(
            find_generic_password_account_with_candidates("Codex Auth", &candidates).unwrap(),
            Some("work@example.com".to_owned())
        );
    }
}
