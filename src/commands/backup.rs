use std::path::Path;

use anyhow::{bail, Context, Result};
use dialoguer::{theme::ColorfulTheme, Select};
use std::io::IsTerminal;

use crate::backup::BackupManager;
use crate::cli::{BackupCommand, BackupListArgs, BackupRestoreArgs};
use crate::config::ConfigStore;
use crate::machine;
use crate::output;
use crate::profile::ProfileStore;
use crate::runtime;

pub fn run(command: BackupCommand, home: &Path) -> Result<()> {
    match command {
        BackupCommand::List(args) => run_list(args, home),
        BackupCommand::Restore(args) => run_restore(args, home),
    }
}

fn run_list(args: BackupListArgs, home: &Path) -> Result<()> {
    const PROFILE_WIDTH: usize = 40;

    let mut entries = BackupManager::new(home).list()?;
    apply_backup_filters(&mut entries, home, &args)?;
    if args.json {
        return print_json(&entries);
    }

    if entries.is_empty() {
        output::print_title("Backups");
        output::print_empty_state(
            "No backups found. Backups are created automatically before each switch.",
        );
        return Ok(());
    }

    output::print_title("Backups");
    output::print_table_header(&[("BACKUP ID", 31), ("TOOL", 8), ("PROFILE", 0)]);
    for e in &entries {
        let profile = output::ellipsize(&e.profile, PROFILE_WIDTH);
        output::print_table_row(&[
            (e.backup_id.as_str(), 31),
            (e.tool.binary_name(), 8),
            (profile.as_str(), 0),
        ]);
    }
    Ok(())
}

fn apply_backup_filters(
    entries: &mut Vec<crate::backup::BackupEntry>,
    home: &Path,
    args: &BackupListArgs,
) -> Result<()> {
    if let Some(tool) = args.tool {
        entries.retain(|e| e.tool == tool);
    }

    if args.active_only {
        let config = ConfigStore::new(home).load()?;
        entries.retain(|e| config.active_for(e.tool) == Some(e.profile.as_str()));
    }

    if let Some(search) = args.search.as_deref() {
        let needle = search.trim().to_ascii_lowercase();
        if !needle.is_empty() {
            entries.retain(|e| {
                e.backup_id.to_ascii_lowercase().contains(&needle)
                    || e.tool.binary_name().to_ascii_lowercase().contains(&needle)
                    || e.profile.to_ascii_lowercase().contains(&needle)
            });
        }
    }

    match args.sort {
        Some(crate::cli::SortBy::Name) => {
            entries.sort_by(|a, b| {
                a.tool
                    .binary_name()
                    .cmp(b.tool.binary_name())
                    .then_with(|| a.profile.cmp(&b.profile))
                    .then_with(|| b.backup_id.cmp(&a.backup_id))
            });
        }
        Some(crate::cli::SortBy::Recent) => {
            entries.sort_by(|a, b| b.backup_id.cmp(&a.backup_id));
        }
        None => {}
    }

    Ok(())
}

fn print_json(entries: &[crate::backup::BackupEntry]) -> Result<()> {
    let json_rows: Vec<serde_json::Value> = entries
        .iter()
        .map(|entry| {
            serde_json::json!({
                "backup_id": entry.backup_id,
                "tool": entry.tool.binary_name(),
                "profile": entry.profile,
            })
        })
        .collect();
    println!("{}", serde_json::to_string_pretty(&json_rows)?);
    Ok(())
}

fn run_restore(args: BackupRestoreArgs, home: &Path) -> Result<()> {
    let backup_id = resolve_backup_id(args.backup_id.clone(), home)?;
    let manager = BackupManager::new(home);
    let entries = manager.list()?;
    let matching: Vec<_> = entries
        .iter()
        .filter(|e| e.backup_id == backup_id.as_str())
        .collect();
    if matching.is_empty() {
        bail!(
            "no backup found with id '{}'.\n  \
             Run 'aisw backup list' to see available backups.",
            backup_id
        );
    }

    if !args.yes {
        if runtime::is_non_interactive() {
            bail!(
                "backup restore requires confirmation.\n  \
                 Re-run with --yes, or omit --non-interactive."
            );
        }
        let names: Vec<String> = matching
            .iter()
            .map(|e| format!("{}/{}", e.tool, e.profile))
            .collect();
        eprint!(
            "Restore {} from {}? This will overwrite the current profile files. [y/N] ",
            names.join(", "),
            backup_id
        );
        let mut line = String::new();
        std::io::stdin()
            .read_line(&mut line)
            .context("could not read confirmation from stdin")?;
        if !matches!(line.trim(), "y" | "Y") {
            bail!("operation cancelled by user.");
        }
    }

    let restored = run_restore_inner(&backup_id, home)?;
    if args.json {
        machine::print_success(
            "backup_restore",
            serde_json::json!({
                "backup_id": backup_id,
                "restored": restored.iter().map(|entry| {
                    serde_json::json!({
                        "tool": entry.tool.binary_name(),
                        "profile": entry.profile,
                    })
                }).collect::<Vec<_>>(),
                "activated": false,
                "next_action": restored.first().map(|entry| format!("aisw use {} {}", entry.tool.cli_name(), entry.profile)),
            }),
        )?;
    }
    Ok(())
}

fn resolve_backup_id(backup_id: Option<String>, home: &Path) -> Result<String> {
    if let Some(id) = backup_id {
        return Ok(id);
    }

    let entries = BackupManager::new(home).list()?;
    if entries.is_empty() {
        bail!(
            "no backups found.\n  Run 'aisw use <tool> <profile>' first to create one, then 'aisw backup list'."
        );
    }

    if runtime::is_non_interactive() {
        bail!(
            "backup restore requires a backup id in non-interactive mode.\n  Re-run as: aisw backup restore <backup_id>"
        );
    }

    if !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) {
        bail!(
            "backup restore without a backup id requires an interactive TTY.\n  Re-run as: aisw backup restore <backup_id>"
        );
    }

    let mut unique_ids: Vec<String> = Vec::new();
    let mut displays: Vec<String> = Vec::new();
    for entry in entries {
        if unique_ids.iter().any(|id| id == &entry.backup_id) {
            continue;
        }
        unique_ids.push(entry.backup_id.clone());
        displays.push(format!(
            "{}  ({}/{})",
            entry.backup_id,
            entry.tool.binary_name(),
            entry.profile
        ));
    }

    let selection = Select::with_theme(&ColorfulTheme::default())
        .with_prompt("Choose backup to restore (Esc/Ctrl-C to cancel)")
        .items(&displays)
        .default(0)
        .interact()?;

    Ok(unique_ids[selection].clone())
}

pub(crate) fn run_restore_inner(
    backup_id: &str,
    home: &Path,
) -> Result<Vec<crate::backup::BackupEntry>> {
    let manager = BackupManager::new(home);
    let profile_store = ProfileStore::new(home);
    let config_store = ConfigStore::new(home);
    // Restores mutate profile files and config, so they must not interleave
    // with switching or another profile lifecycle operation.
    let _switch_lock = config_store.acquire_switch_lock()?;

    let entries = manager.list()?;
    let matching: Vec<_> = entries
        .iter()
        .filter(|e| e.backup_id == backup_id)
        .collect();
    if matching.is_empty() {
        bail!(
            "no backup found with id '{}'.\n  \
             Run 'aisw backup list' to see available backups.",
            backup_id
        );
    }

    manager.restore(backup_id, &profile_store, &config_store)?;
    for e in &matching {
        if crate::runtime::is_json() {
            continue;
        }
        output::print_title("Restored backup");
        output::print_kv("Tool", e.tool.display_name());
        output::print_kv("Profile", &e.profile);
        output::print_kv("Backup", backup_id);
        output::print_blank_line();
        output::print_effects_header();
        output::print_effect("Stored profile files restored from backup.");
        output::print_effect("Config entry recreated if it was missing.");
        output::print_blank_line();
        output::print_next_step(output::next_step_after_restore(e.tool, &e.profile));
    }
    Ok(matching.into_iter().cloned().collect())
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::Duration;

    use tempfile::tempdir;

    use super::*;
    use crate::backup::BackupManager;
    use crate::config::{AuthMethod, ConfigStore, CredentialBackend, ProfileMeta};
    use crate::profile::ProfileStore;
    use crate::types::Tool;

    fn make_profile(home: &Path, tool: Tool, name: &str) {
        let ps = ProfileStore::new(home);
        let cs = ConfigStore::new(home);
        ps.create(tool, name).unwrap();
        ps.write_file(tool, name, "creds.json", b"{\"key\":\"val\"}")
            .unwrap();
        cs.add_profile(
            tool,
            name,
            ProfileMeta {
                added_at: chrono::Utc::now(),
                auth_method: AuthMethod::ApiKey,
                credential_backend: CredentialBackend::File,
                label: None,
            },
        )
        .unwrap();
    }

    fn snapshot(home: &Path, tool: Tool, name: &str) -> String {
        let ps = ProfileStore::new(home);
        let cs = ConfigStore::new(home);
        let config = cs.load().unwrap();
        let profile_meta = config.profiles_for(tool).get(name).unwrap();
        let profile_dir = ps.profile_dir(tool, name);
        let m = BackupManager::new(home);
        m.snapshot(tool, name, &profile_dir, profile_meta).unwrap();
        m.list().unwrap()[0].backup_id.clone()
    }

    #[test]
    fn list_empty_prints_no_backups_message() {
        let dir = tempdir().unwrap();
        // No error, no backups — run_list should succeed with no output (we can't
        // easily capture stdout in unit tests, but we verify it doesn't error).
        run_list(
            BackupListArgs {
                tool: None,
                search: None,
                sort: None,
                active_only: false,
                json: false,
            },
            dir.path(),
        )
        .unwrap();
    }

    #[test]
    fn list_with_backups_does_not_error() {
        let dir = tempdir().unwrap();
        make_profile(dir.path(), Tool::Claude, "work");
        snapshot(dir.path(), Tool::Claude, "work");
        run_list(
            BackupListArgs {
                tool: None,
                search: None,
                sort: None,
                active_only: false,
                json: false,
            },
            dir.path(),
        )
        .unwrap();
    }

    #[test]
    fn restore_inner_valid_timestamp_restores_files() {
        let dir = tempdir().unwrap();
        make_profile(dir.path(), Tool::Claude, "work");
        let ts = snapshot(dir.path(), Tool::Claude, "work");

        // Overwrite the profile file.
        let ps = ProfileStore::new(dir.path());
        ps.write_file(Tool::Claude, "work", "creds.json", b"changed")
            .unwrap();

        run_restore_inner(&ts, dir.path()).unwrap();

        let contents = ps.read_file(Tool::Claude, "work", "creds.json").unwrap();
        assert_eq!(contents, b"{\"key\":\"val\"}");
    }

    #[test]
    #[cfg(not(windows))]
    fn restore_waits_for_an_in_progress_switch() {
        let dir = tempdir().unwrap();
        make_profile(dir.path(), Tool::Claude, "work");
        let backup_id = snapshot(dir.path(), Tool::Claude, "work");

        let switch_lock = ConfigStore::new(dir.path()).acquire_switch_lock().unwrap();
        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            drop(switch_lock);
        });

        run_restore_inner(&backup_id, dir.path()).unwrap();
        releaser.join().unwrap();
    }

    #[test]
    fn restore_inner_invalid_timestamp_errors() {
        let dir = tempdir().unwrap();
        let err = run_restore_inner("9999-99-99T00-00-00Z", dir.path()).unwrap_err();
        assert!(err.to_string().contains("no backup found"));
    }

    #[test]
    fn restore_inner_error_message_mentions_list_command() {
        let dir = tempdir().unwrap();
        let err = run_restore_inner("bad-timestamp", dir.path()).unwrap_err();
        assert!(err.to_string().contains("aisw backup list"));
    }

    #[test]
    fn run_list_empty_dir_exits_ok() {
        let dir = tempdir().unwrap();
        // backups dir does not even exist yet
        run_list(
            BackupListArgs {
                tool: None,
                search: None,
                sort: None,
                active_only: false,
                json: false,
            },
            dir.path(),
        )
        .unwrap();
    }

    #[test]
    fn apply_backup_filters_active_only_keeps_only_active_profile_backups() {
        let dir = tempdir().unwrap();
        make_profile(dir.path(), Tool::Claude, "work");
        make_profile(dir.path(), Tool::Codex, "main");
        let ts1 = snapshot(dir.path(), Tool::Claude, "work");
        let _ts2 = snapshot(dir.path(), Tool::Codex, "main");

        let cs = ConfigStore::new(dir.path());
        cs.set_active(Tool::Claude, "work").unwrap();

        let mut entries = BackupManager::new(dir.path()).list().unwrap();
        apply_backup_filters(
            &mut entries,
            dir.path(),
            &BackupListArgs {
                tool: None,
                search: None,
                sort: None,
                active_only: true,
                json: false,
            },
        )
        .unwrap();

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].tool, Tool::Claude);
        assert_eq!(entries[0].profile, "work");
        assert_eq!(entries[0].backup_id, ts1);
    }

    #[test]
    fn apply_backup_filters_sort_name_orders_tool_then_profile() {
        let dir = tempdir().unwrap();
        make_profile(dir.path(), Tool::Claude, "zzz");
        make_profile(dir.path(), Tool::Claude, "aaa");
        snapshot(dir.path(), Tool::Claude, "zzz");
        snapshot(dir.path(), Tool::Claude, "aaa");

        let mut entries = BackupManager::new(dir.path()).list().unwrap();
        apply_backup_filters(
            &mut entries,
            dir.path(),
            &BackupListArgs {
                tool: Some(Tool::Claude),
                search: None,
                sort: Some(crate::cli::SortBy::Name),
                active_only: false,
                json: false,
            },
        )
        .unwrap();

        assert_eq!(entries[0].profile, "aaa");
        assert_eq!(entries[1].profile, "zzz");
    }
}
