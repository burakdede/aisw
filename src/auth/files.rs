use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::config::AuthMethod;
use crate::profile::ProfileStore;
use crate::types::Tool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegularFile {
    pub file_name: OsString,
    pub path: PathBuf,
}

pub(crate) struct ProfileFileInventory {
    pub permission_files: Vec<RegularFile>,
    pub primary_present: bool,
    pub has_files: bool,
}

pub(crate) fn profile_file_inventory(
    dir: &Path,
    tool: Tool,
    auth_method: AuthMethod,
) -> Result<ProfileFileInventory> {
    let files = list_regular_files_recursive(dir)?;
    let primary = match (tool, auth_method) {
        (Tool::Deepseek, _) => "binding.json",
        (Tool::Claude, _) => ".credentials.json",
        (Tool::Codex, _) => "auth.json",
        (Tool::Gemini, AuthMethod::ApiKey) => ".env",
        (Tool::Gemini, AuthMethod::OAuth) => "oauth_creds.json",
        (Tool::Antigravity, AuthMethod::OAuth) => "keyring-secret.json",
        (Tool::Antigravity, AuthMethod::ApiKey) => "api-key.json",
    };
    let primary_present = files.iter().any(|file| file.file_name == primary);
    let has_files = !files.is_empty();
    // Unknown files remain checked so secondary or future secrets are not hidden.
    let permission_files = files
        .into_iter()
        .filter(|file| tool != Tool::Codex || !is_codex_helper_lock(Path::new(&file.file_name)))
        .collect();
    Ok(ProfileFileInventory {
        permission_files,
        primary_present,
        has_files,
    })
}

fn is_codex_helper_lock(path: &Path) -> bool {
    if path.file_name() != Some(std::ffi::OsStr::new(".lock")) {
        return false;
    }
    let Some(session) = path.parent() else {
        return false;
    };
    if !session
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("codex-arg0"))
    {
        return false;
    }
    let Some(namespace) = session.parent() else {
        return false;
    };
    [
        "tmp/arg0",
        "tmp/arg0-macos",
        "tmp/arg0-linux",
        "tmp/arg0-windows",
    ]
    .iter()
    .any(|root| namespace == Path::new(root))
}

pub fn cleanup_profile(profile_store: &ProfileStore, tool: Tool, name: &str) {
    let _ = profile_store.delete(tool, name);
}

pub fn cleanup_profile_on_error<T>(
    result: Result<T>,
    profile_store: &ProfileStore,
    tool: Tool,
    name: &str,
) -> Result<T> {
    result.inspect_err(|_| cleanup_profile(profile_store, tool, name))
}

pub(crate) fn remove_obsolete_plaintext(
    profile_store: &ProfileStore,
    tool: Tool,
    name: &str,
) -> Result<()> {
    let obsolete: &[&str] = match tool {
        Tool::Claude => &[".credentials.json"],
        Tool::Codex => &["auth.json"],
        Tool::Deepseek => &["binding.json"],
        Tool::Antigravity => &["keyring-secret.json", "api-key.json"],
        Tool::Gemini => &[],
    };
    for filename in obsolete {
        profile_store.remove_file(tool, name, filename)?;
    }
    Ok(())
}

pub fn stored_profile_file_matches_live(
    profile_store: &ProfileStore,
    tool: Tool,
    name: &str,
    stored_filename: &str,
    dest: &Path,
) -> Result<bool> {
    if !dest.exists() {
        return Ok(false);
    }
    let live = std::fs::read(dest).with_context(|| format!("could not read {}", dest.display()))?;
    let stored = profile_store.read_file(tool, name, stored_filename)?;
    Ok(live == stored)
}

pub fn list_regular_files_recursive(dir: &Path) -> Result<Vec<RegularFile>> {
    list_regular_files_recursive_excluding(dir, &[])
}

pub(crate) fn list_regular_files_recursive_excluding(
    dir: &Path,
    excluded_roots: &[&str],
) -> Result<Vec<RegularFile>> {
    let mut files = Vec::new();
    list_regular_files_recursive_inner(dir, dir, excluded_roots, &mut files)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

fn list_regular_files_recursive_inner(
    root: &Path,
    current: &Path,
    excluded_roots: &[&str],
    files: &mut Vec<RegularFile>,
) -> Result<()> {
    for entry in std::fs::read_dir(current)
        .with_context(|| format!("could not read {}", current.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if current == root && excluded_roots.iter().any(|name| entry.file_name() == *name) {
            continue;
        }
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            list_regular_files_recursive_inner(root, &path, excluded_roots, files)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .with_context(|| format!("could not relativize {}", path.display()))?;
        files.push(RegularFile {
            file_name: relative.as_os_str().to_owned(),
            path,
        });
    }
    Ok(())
}

pub fn json_equal(a: &[u8], b: &[u8]) -> Result<bool> {
    let va = serde_json::from_slice::<serde_json::Value>(a)
        .context("could not parse JSON for comparison")?;
    let vb = serde_json::from_slice::<serde_json::Value>(b)
        .context("could not parse JSON for comparison")?;
    Ok(va == vb)
}

#[cfg(unix)]
pub fn set_permissions_600(path: &Path) -> Result<()> {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("could not set permissions on {}", path.display()))
}

#[cfg(not(unix))]
pub fn set_permissions_600(_path: &Path) -> Result<()> {
    Ok(())
}

/// Wrap a shell word in single quotes, escaping any embedded single quotes.
///
/// Produces POSIX-compatible quoting (`'value'`, with embedded `'` replaced by
/// `'"'"'`).  Fish also accepts this quoting style, so a single function covers
/// both `emit_export` variants.
pub(crate) fn shell_single_quote(value: &str) -> String {
    let escaped = value.replace('\'', "'\"'\"'");
    format!("'{}'", escaped)
}

/// Emit a shell assignment for `key=value`, choosing the correct syntax for the
/// active shell.
///
/// Fish cannot `eval` POSIX `export KEY=value` lines; it needs `set -gx KEY value`.
/// The hook identifies Fish through `AISW_SHELL`; `FISH_VERSION` remains a
/// supported hint for existing callers.
pub(crate) fn emit_export(key: &str, value: &str) {
    println!("{}", export_line(key, value));
}

pub(crate) fn export_line(key: &str, value: &str) -> String {
    match std::env::var("AISW_SHELL").ok().as_deref() {
        Some("pwsh") => format!("$env:{} = {}", key, powershell_single_quote(value)),
        _ if is_fish_shell() => {
            format!("set -gx {} {}", key, shell_single_quote(value))
        }
        _ => format!("export {}={}", key, shell_single_quote(value)),
    }
}

/// Emit a shell unset statement for `key`, choosing the correct syntax for the
/// active shell.
pub(crate) fn emit_unset(key: &str) {
    println!("{}", unset_line(key));
}

pub(crate) fn unset_line(key: &str) -> String {
    match std::env::var("AISW_SHELL").ok().as_deref() {
        Some("pwsh") => format!("Remove-Item Env:{} -ErrorAction SilentlyContinue", key),
        _ if is_fish_shell() => format!("if set -q {key}; set -e {key}; end"),
        _ => format!("unset {}", key),
    }
}

fn is_fish_shell() -> bool {
    match std::env::var("AISW_SHELL") {
        Ok(shell) => shell == "fish",
        Err(_) => std::env::var_os("FISH_VERSION").is_some(),
    }
}

fn powershell_single_quote(value: &str) -> String {
    let escaped = value.replace('\'', "''");
    format!("'{}'", escaped)
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn profile_inventory_keeps_secondary_files_and_exact_runtime_boundaries() {
        for (tool, method, primary) in [
            (Tool::Claude, AuthMethod::OAuth, ".credentials.json"),
            (Tool::Codex, AuthMethod::ApiKey, "auth.json"),
            (Tool::Gemini, AuthMethod::ApiKey, ".env"),
            (Tool::Gemini, AuthMethod::OAuth, "oauth_creds.json"),
            (Tool::Antigravity, AuthMethod::ApiKey, "api-key.json"),
            (Tool::Antigravity, AuthMethod::OAuth, "keyring-secret.json"),
        ] {
            let dir = tempdir().unwrap();
            std::fs::write(dir.path().join(primary), b"{}").unwrap();
            for name in [
                "nested/auth.json",
                "unknown-secret",
                ".lock",
                "tmp/arg0/codex-arg0fixture/.lock",
            ] {
                let path = dir.path().join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, b"").unwrap();
            }
            let inventory = profile_file_inventory(dir.path(), tool, method).unwrap();
            assert!(inventory.primary_present);
            assert!(inventory.has_files);
            assert_eq!(
                inventory.permission_files.len(),
                if tool == Tool::Codex { 4 } else { 5 }
            );
        }
        for path in [
            ".lock",
            "tmp/arg0/other/.lock",
            "tmp/arg0-freebsd/codex-arg0fixture/.lock",
            "nested/tmp/arg0/codex-arg0fixture/.lock",
            "tmp/arg0/codex-arg0fixture/auth.json",
        ] {
            assert!(!is_codex_helper_lock(Path::new(path)));
        }
    }

    #[test]
    fn profile_inventory_reports_directory_read_failure() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("not-a-directory");
        std::fs::write(&file, b"").unwrap();
        assert!(profile_file_inventory(&file, Tool::Codex, AuthMethod::ApiKey).is_err());
    }

    #[test]
    fn json_equal_matches_semantically_equivalent_json() {
        assert!(json_equal(br#"{"a":1,"b":2}"#, br#"{"b":2,"a":1}"#).unwrap());
    }

    #[test]
    fn json_equal_differs_on_different_values() {
        assert!(!json_equal(br#"{"a":1}"#, br#"{"a":2}"#).unwrap());
    }

    #[test]
    fn json_equal_propagates_error_on_invalid_first() {
        json_equal(b"not json", br#"{"a":1}"#).unwrap_err();
    }

    #[test]
    fn json_equal_propagates_error_on_invalid_second() {
        json_equal(br#"{"a":1}"#, b"not json").unwrap_err();
    }

    #[test]
    fn cleanup_profile_on_error_deletes_profile() {
        let dir = tempdir().unwrap();
        let profile_store = ProfileStore::new(dir.path());
        profile_store.create(Tool::Claude, "work").unwrap();

        let result: Result<()> = Err(anyhow::anyhow!("boom"));
        cleanup_profile_on_error(result, &profile_store, Tool::Claude, "work").unwrap_err();

        assert!(!profile_store.exists(Tool::Claude, "work"));
    }

    #[cfg(unix)]
    #[test]
    fn list_regular_files_recursive_skips_symlink_entries() {
        use std::os::unix::fs::symlink;

        let dir = tempdir().unwrap();
        let file = dir.path().join("real.txt");
        let nested = dir.path().join("nested");
        let link = dir.path().join("link.txt");

        std::fs::write(&file, "x").unwrap();
        std::fs::create_dir(&nested).unwrap();
        symlink(&file, &link).unwrap();

        let files = list_regular_files_recursive(dir.path()).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file_name, OsString::from("real.txt"));
        assert_eq!(files[0].path, file);
    }

    #[cfg(unix)]
    #[test]
    fn list_regular_files_recursive_returns_relative_paths() {
        let dir = tempdir().unwrap();
        let nested = dir.path().join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let root_file = dir.path().join("root.txt");
        let nested_file = nested.join("child.txt");

        std::fs::write(&root_file, "root").unwrap();
        std::fs::write(&nested_file, "child").unwrap();

        let files = list_regular_files_recursive(dir.path()).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].file_name, OsString::from("nested/child.txt"));
        assert_eq!(files[1].file_name, OsString::from("root.txt"));
    }

    #[test]
    fn apply_and_match_profile_file_round_trip() {
        let dir = tempdir().unwrap();
        let profile_store = ProfileStore::new(dir.path());
        profile_store.create(Tool::Codex, "work").unwrap();
        profile_store
            .write_file(Tool::Codex, "work", "auth.json", br#"{"token":"tok"}"#)
            .unwrap();

        let live = dir.path().join("live-auth.json");
        crate::live_apply::apply_transaction(
            dir.path(),
            vec![crate::live_apply::LiveFileChange::write(
                live.clone(),
                profile_store
                    .read_file(Tool::Codex, "work", "auth.json")
                    .unwrap(),
            )],
        )
        .unwrap();

        assert!(stored_profile_file_matches_live(
            &profile_store,
            Tool::Codex,
            "work",
            "auth.json",
            &live
        )
        .unwrap());
    }

    // ---- shell quoting tests ----
    // emit_export / emit_unset are thin wrappers around shell_single_quote plus a
    // FISH_VERSION env check — the quoting correctness is fully covered here.

    #[test]
    fn shell_single_quote_wraps_plain_value() {
        assert_eq!(shell_single_quote("hello"), "'hello'");
    }

    #[test]
    fn shell_single_quote_escapes_embedded_single_quote() {
        assert_eq!(shell_single_quote("it's"), "'it'\"'\"'s'");
    }

    #[test]
    fn shell_single_quote_escapes_path_with_spaces() {
        assert_eq!(
            shell_single_quote("/home/user/my profiles/codex"),
            "'/home/user/my profiles/codex'"
        );
    }

    #[test]
    fn powershell_single_quote_escapes_embedded_single_quote() {
        assert_eq!(powershell_single_quote("it's"), "'it''s'");
    }
}
