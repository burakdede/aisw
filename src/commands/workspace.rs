use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::json;

use crate::cli::{
    WorkspaceArgs, WorkspaceBindArgs, WorkspaceCheckArgs, WorkspaceCommand, WorkspaceDoctorArgs,
    WorkspaceGuardArgs, WorkspaceStatusArgs, WorkspaceUnbindArgs,
};
use crate::commands::project_bindings::snapshot as project_bindings_snapshot;
use crate::config::ConfigStore;
use crate::machine;
use crate::output;
use crate::types::Tool;
use crate::workspace::{
    collect_workspace_status, detect_repo, guard_mode, load_repo_local_config,
    normalize_remote_pattern, repo_local_config_path, save_repo_local_config,
    validate_context_exists, GitRemoteRule, GuardMode, PathRule, WorkspaceConfig, WorkspaceState,
    WorkspaceStore,
};

pub fn run(args: WorkspaceArgs, home: &Path) -> Result<()> {
    match args.command {
        WorkspaceCommand::Bind(args) => with_operation_lock(home, || bind(args, home)),
        WorkspaceCommand::Unbind(args) => with_operation_lock(home, || unbind(args, home)),
        WorkspaceCommand::Status(args) => status(args, home),
        WorkspaceCommand::Doctor(args) => doctor(args, home),
        WorkspaceCommand::Guard(args) => with_operation_lock(home, || guard(args, home)),
        WorkspaceCommand::Check(args) => check(args, home),
    }
}

fn with_operation_lock<F>(home: &Path, operation: F) -> Result<()>
where
    F: FnOnce() -> Result<()>,
{
    let _switch_lock = ConfigStore::new(home).acquire_switch_lock()?;
    operation()
}

fn bind(args: WorkspaceBindArgs, home: &Path) -> Result<()> {
    let config = ConfigStore::new(home).load()?;
    validate_context_exists(&config, &args.context)?;
    let cwd = std::env::current_dir().context("could not determine current directory")?;

    if args.default {
        let store = WorkspaceStore::new(home);
        store.update(|workspace_config| {
            workspace_config.default_context = Some(args.context.clone());
            Ok(())
        })?;

        if args.json {
            machine::print_success(
                "workspace_bind",
                json!({
                    "binding": {
                        "scope": "default",
                        "context": args.context,
                    },
                    "project_bindings": project_bindings_snapshot(home, &cwd)?,
                }),
            )?;
            return Ok(());
        }

        output::print_title("Updated workspace default");
        output::print_kv("Context", &args.context);
        output::print_effects_header();
        output::print_effect("Default workspace context saved.");
        return Ok(());
    }

    if let Some(pattern) = args.git_remote.as_deref() {
        let store = WorkspaceStore::new(home);
        let normalized = normalize_remote_pattern(pattern);
        store.update(|workspace_config| {
            upsert_git_remote_rule(workspace_config, &normalized, &args.context);
            Ok(())
        })?;

        if args.json {
            machine::print_success(
                "workspace_bind",
                json!({
                    "binding": {
                        "scope": "git_remote",
                        "pattern": normalized,
                        "context": args.context,
                    },
                    "project_bindings": project_bindings_snapshot(home, &cwd)?,
                }),
            )?;
            return Ok(());
        }

        output::print_title("Bound workspace remote");
        output::print_kv("Pattern", &normalized);
        output::print_kv("Context", &args.context);
        output::print_effects_header();
        output::print_effect("Remote workspace rule saved.");
        return Ok(());
    }

    let target = args.path.as_deref().unwrap_or(".");
    let path = resolve_target_path(target)?;
    if let Some(repo) = detect_repo(&path)? {
        save_repo_local_config(&repo, &args.context)?;

        if args.json {
            machine::print_success(
                "workspace_bind",
                json!({
                    "binding": {
                        "scope": "repo_local",
                        "repo_root": repo.root.display().to_string(),
                        "config_path": repo_local_config_path(&repo).display().to_string(),
                        "context": args.context,
                    },
                    "project_bindings": project_bindings_snapshot(home, &cwd)?,
                }),
            )?;
            return Ok(());
        }

        output::print_title("Bound workspace repo");
        output::print_kv("Repo", repo.root.display().to_string());
        output::print_kv(
            "Config",
            repo_local_config_path(&repo).display().to_string(),
        );
        output::print_kv("Context", &args.context);
        output::print_effects_header();
        output::print_effect("Repo-local workspace binding saved.");
        return Ok(());
    }

    let store = WorkspaceStore::new(home);
    let path_text = path.display().to_string();
    store.update(|workspace_config| {
        upsert_path_rule(workspace_config, &path_text, &args.context);
        Ok(())
    })?;

    if args.json {
        machine::print_success(
            "workspace_bind",
            json!({
                "binding": {
                    "scope": "path",
                    "path": path_text,
                    "context": args.context,
                },
                "project_bindings": project_bindings_snapshot(home, &cwd)?,
            }),
        )?;
        return Ok(());
    }

    output::print_title("Bound workspace path");
    output::print_kv("Path", &path_text);
    output::print_kv("Context", &args.context);
    output::print_effects_header();
    output::print_effect("User workspace path rule saved.");
    Ok(())
}

fn unbind(args: WorkspaceUnbindArgs, home: &Path) -> Result<()> {
    let cwd = std::env::current_dir().context("could not determine current directory")?;

    if args.default {
        let store = WorkspaceStore::new(home);
        let mut removed_context = None;
        store.update(|workspace_config| {
            removed_context = Some(
                workspace_config
                    .default_context
                    .take()
                    .context("default workspace context is not set")?,
            );
            Ok(())
        })?;
        let removed_context = removed_context.expect("workspace default removal result missing");

        if args.json {
            machine::print_success(
                "workspace_unbind",
                json!({
                    "binding": {
                        "scope": "default",
                        "removed_context": removed_context,
                    },
                    "project_bindings": project_bindings_snapshot(home, &cwd)?,
                }),
            )?;
            return Ok(());
        }

        output::print_title("Removed workspace default");
        output::print_effects_header();
        output::print_effect("Default workspace context cleared.");
        return Ok(());
    }

    if let Some(pattern) = args.git_remote.as_deref() {
        let store = WorkspaceStore::new(home);
        let normalized = normalize_remote_pattern(pattern);
        let mut removed_context = None;
        store.update(|workspace_config| {
            removed_context = Some(
                remove_git_remote_rule(workspace_config, &normalized)
                    .with_context(|| format!("workspace remote rule '{}' not found", normalized))?,
            );
            Ok(())
        })?;
        let removed_context = removed_context.expect("workspace remote removal result missing");

        if args.json {
            machine::print_success(
                "workspace_unbind",
                json!({
                    "binding": {
                        "scope": "git_remote",
                        "pattern": normalized,
                        "removed_context": removed_context,
                    },
                    "project_bindings": project_bindings_snapshot(home, &cwd)?,
                }),
            )?;
            return Ok(());
        }

        output::print_title("Removed workspace remote");
        output::print_kv("Pattern", &normalized);
        output::print_effects_header();
        output::print_effect("Remote workspace rule removed.");
        return Ok(());
    }

    let target = args.path.as_deref().unwrap_or(".");
    let path = resolve_target_path(target)?;
    if let Some(repo) = detect_repo(&path)? {
        let config_path = repo_local_config_path(&repo);
        let removed = load_repo_local_config(&repo)?.with_context(|| {
            format!(
                "repo-local workspace binding not found at {}",
                config_path.display()
            )
        })?;
        std::fs::remove_file(&config_path)
            .with_context(|| format!("could not remove {}", config_path.display()))?;

        if args.json {
            machine::print_success(
                "workspace_unbind",
                json!({
                    "binding": {
                        "scope": "repo_local",
                        "repo_root": repo.root.display().to_string(),
                        "config_path": config_path.display().to_string(),
                        "removed_context": removed.context,
                    },
                    "project_bindings": project_bindings_snapshot(home, &cwd)?,
                }),
            )?;
            return Ok(());
        }

        output::print_title("Removed workspace repo");
        output::print_kv("Repo", repo.root.display().to_string());
        output::print_kv("Config", config_path.display().to_string());
        output::print_effects_header();
        output::print_effect("Repo-local workspace binding removed.");
        return Ok(());
    }

    let store = WorkspaceStore::new(home);
    let path_text = path.display().to_string();
    let mut removed_context = None;
    store.update(|workspace_config| {
        removed_context = Some(
            remove_path_rule(workspace_config, &path_text)
                .with_context(|| format!("workspace path rule '{}' not found", path_text))?,
        );
        Ok(())
    })?;
    let removed_context = removed_context.expect("workspace path removal result missing");

    if args.json {
        machine::print_success(
            "workspace_unbind",
            json!({
                "binding": {
                    "scope": "path",
                    "path": path_text,
                    "removed_context": removed_context,
                },
                "project_bindings": project_bindings_snapshot(home, &cwd)?,
            }),
        )?;
        return Ok(());
    }

    output::print_title("Removed workspace path");
    output::print_kv("Path", &path_text);
    output::print_effects_header();
    output::print_effect("User workspace path rule removed.");
    Ok(())
}

fn status(args: WorkspaceStatusArgs, home: &Path) -> Result<()> {
    let cwd = std::env::current_dir().context("could not determine current directory")?;
    let status = collect_workspace_status(home, &cwd)?;
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "workspace": status.workspace,
                "repo_root": status.repo_root,
                "matched_rule": status.matched_rule,
                "expected_context": status.expected_context,
                "active_context": status.active_context,
                "active_profiles": active_profiles_json(&status.active_profiles),
                "status": status.status.as_str(),
                "recommended_command": status.recommended_command,
            }))?
        );
        return Ok(());
    }

    output::print_title("Workspace");
    output::print_kv("Workspace", status.workspace.display().to_string());
    if let Some(repo_root) = status.repo_root.as_ref() {
        output::print_kv("Repo root", repo_root.display().to_string());
    }
    output::print_kv(
        "Expected",
        status.expected_context.as_deref().unwrap_or("none"),
    );
    output::print_kv("Active", active_profiles_summary(&status.active_profiles));
    if let Some(active_context) = status.active_context.as_deref() {
        output::print_kv("Active context", active_context);
    }
    output::print_kv("Status", status.status.as_str());
    if let Some(rule) = status.matched_rule.as_deref() {
        output::print_kv("Matched rule", rule);
    }
    if let Some(command) = status.recommended_command.as_deref() {
        output::print_kv("Action", command);
    }
    Ok(())
}

fn doctor(args: WorkspaceDoctorArgs, home: &Path) -> Result<()> {
    let cwd = std::env::current_dir().context("could not determine current directory")?;
    let store = WorkspaceStore::new(home);
    let config = store.load()?;
    let main_config = ConfigStore::new(home).load()?;
    let repo = detect_repo(&cwd)?;
    let mut checks = Vec::new();

    checks.push(doctor_check(
        "workspace config",
        if store.path().exists() {
            "pass"
        } else {
            "warn"
        },
        if store.path().exists() {
            format!("Loaded {}", store.path().display())
        } else {
            format!("{} not found; using defaults", store.path().display())
        },
    ));

    for rule in &config.path_rules {
        let status = if main_config.context(&rule.context).is_some() {
            "pass"
        } else {
            "fail"
        };
        checks.push(doctor_check(
            &format!("path rule {}", rule.path),
            status,
            format!("context={}", rule.context),
        ));
    }

    for rule in &config.git_remote_rules {
        let status = if main_config.context(&rule.context).is_some() {
            "pass"
        } else {
            "fail"
        };
        checks.push(doctor_check(
            &format!("remote rule {}", rule.pattern),
            status,
            format!("context={}", rule.context),
        ));
    }

    if let Some(default_context) = config.default_context.as_deref() {
        checks.push(doctor_check(
            "default context",
            if main_config.context(default_context).is_some() {
                "pass"
            } else {
                "fail"
            },
            default_context.to_owned(),
        ));
    }

    if let Some(repo) = repo.as_ref() {
        match load_repo_local_config(repo)? {
            Some(local) => checks.push(doctor_check(
                "repo-local config",
                if main_config.context(&local.context).is_some() {
                    "pass"
                } else {
                    "fail"
                },
                format!(
                    "{} -> {}",
                    repo_local_config_path(repo).display(),
                    local.context
                ),
            )),
            None => checks.push(doctor_check(
                "repo-local config",
                "warn",
                "not set for current repo".to_owned(),
            )),
        }
    }

    let workspace_status = collect_workspace_status(home, &cwd)?;
    let status_level = match workspace_status.status {
        WorkspaceState::Match => "pass",
        WorkspaceState::NoExpectedContext => "warn",
        WorkspaceState::InvalidContext => "fail",
        WorkspaceState::Mismatch | WorkspaceState::AmbiguousActive | WorkspaceState::Unmanaged => {
            "warn"
        }
    };
    checks.push(doctor_check(
        "current workspace",
        status_level,
        format!(
            "status={}, expected={}, active={}",
            workspace_status.status.as_str(),
            workspace_status
                .expected_context
                .as_deref()
                .unwrap_or("none"),
            workspace_status.active_context.as_deref().unwrap_or("none")
        ),
    ));

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "checks": checks }))?
        );
        return Ok(());
    }

    output::print_title("Workspace doctor");
    for check in checks {
        output::print_kv(&format!("{} [{}]", check.name, check.status), check.message);
    }
    Ok(())
}

fn guard(args: WorkspaceGuardArgs, home: &Path) -> Result<()> {
    let store = WorkspaceStore::new(home);
    let config = store.update(|config| {
        config.guard_mode = GuardMode::from(args.mode);
        Ok(())
    })?;

    if args.json {
        let cwd = std::env::current_dir().context("could not determine current directory")?;
        machine::print_success(
            "workspace_guard",
            json!({
                "guard_mode": config.guard_mode.display_name(),
                "project_bindings": project_bindings_snapshot(home, &cwd)?,
            }),
        )?;
        return Ok(());
    }

    output::print_title("Updated workspace guard");
    output::print_kv("Mode", config.guard_mode.display_name());
    output::print_effects_header();
    output::print_effect("Default workspace guard mode saved.");
    Ok(())
}

fn check(args: WorkspaceCheckArgs, home: &Path) -> Result<()> {
    let mode = guard_mode(home)?;
    if args.tool == Some(Tool::Deepseek) {
        let config = ConfigStore::new(home).load()?;
        if let Some(name) = config.active_for(Tool::Deepseek) {
            if args.dsh_override {
                bail!("Cannot verify an overridden Harness route. Start 'dsh web --port 0' without --patch or --public-url.");
            }
            let user = crate::runtime::user_home().context("could not determine home directory")?;
            if !crate::auth::deepseek::matches(
                &crate::profile::ProfileStore::new(home),
                name,
                &user,
            )? {
                bail!("DSH_HOME differs from the selected profile. Run 'aisw use deepseek {name}' with the shell hook first.");
            }
        }
    }
    let cwd = std::env::current_dir().context("could not determine current directory")?;
    let status = collect_workspace_status(home, &cwd)?;

    if matches!(
        status.status,
        WorkspaceState::Match | WorkspaceState::NoExpectedContext
    ) {
        return Ok(());
    }

    let expected = status.expected_context.as_deref().unwrap_or("none");
    let action = status
        .recommended_command
        .as_deref()
        .unwrap_or("aisw workspace status");
    let active = status
        .active_context
        .clone()
        .unwrap_or_else(|| active_profiles_summary(&status.active_profiles));

    let tool_label = args
        .tool
        .map(|tool| tool.display_name().to_owned())
        .unwrap_or_else(|| "agent".to_owned());

    if args.prompt {
        output::print_warning_stderr(format!(
            "Workspace guard: expected context '{expected}', current state '{active}' ({status}). Run '{action}'.",
            status = status.status.as_str()
        ));
        return Ok(());
    }

    match mode {
        GuardMode::Warn => {
            output::print_warning_stderr(format!(
                "Workspace guard warning: expected context '{expected}', current state '{active}' ({status}). Run '{action}' before launching {tool_label}.",
                status = status.status.as_str()
            ));
            Ok(())
        }
        GuardMode::Strict => {
            bail!(
                "workspace guard refused to launch {}.\n  Expected context: '{}'\n  Current state: '{}'\n  Status: {}\n  Run '{}'.",
                tool_label,
                expected,
                active,
                status.status.as_str(),
                action
            )
        }
    }
}

fn resolve_target_path(raw: &str) -> Result<PathBuf> {
    let path = Path::new(raw);
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    Ok(std::env::current_dir()
        .context("could not determine current directory")?
        .join(path))
}

fn upsert_path_rule(config: &mut WorkspaceConfig, path: &str, context: &str) {
    if let Some(existing) = config.path_rules.iter_mut().find(|rule| rule.path == path) {
        existing.context = context.to_owned();
    } else {
        config.path_rules.push(PathRule {
            path: path.to_owned(),
            context: context.to_owned(),
        });
    }
}

fn upsert_git_remote_rule(config: &mut WorkspaceConfig, pattern: &str, context: &str) {
    if let Some(existing) = config
        .git_remote_rules
        .iter_mut()
        .find(|rule| rule.pattern == pattern)
    {
        existing.context = context.to_owned();
    } else {
        config.git_remote_rules.push(GitRemoteRule {
            pattern: pattern.to_owned(),
            context: context.to_owned(),
        });
    }
}

fn remove_path_rule(config: &mut WorkspaceConfig, path: &str) -> Option<String> {
    let index = config
        .path_rules
        .iter()
        .position(|rule| rule.path == path)?;
    Some(config.path_rules.remove(index).context)
}

fn remove_git_remote_rule(config: &mut WorkspaceConfig, pattern: &str) -> Option<String> {
    let index = config
        .git_remote_rules
        .iter()
        .position(|rule| rule.pattern == pattern)?;
    Some(config.git_remote_rules.remove(index).context)
}

/// Machine-readable active-profile map, keyed by tool.
///
/// Built from `Tool::ALL` so a newly supported tool cannot be silently omitted
/// from the JSON contract the way Antigravity previously was.
fn active_profiles_json(
    active_profiles: &std::collections::HashMap<Tool, Option<String>>,
) -> serde_json::Value {
    let map = Tool::ALL
        .iter()
        .map(|tool| {
            (
                tool.context_flag().to_owned(),
                json!(active_profiles.get(tool).cloned().flatten()),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    serde_json::Value::Object(map)
}

fn active_profiles_summary(
    active_profiles: &std::collections::HashMap<Tool, Option<String>>,
) -> String {
    Tool::ALL
        .iter()
        .map(|tool| {
            format!(
                "{} {}",
                tool.binary_name(),
                active_profiles
                    .get(tool)
                    .and_then(|value| value.as_deref())
                    .unwrap_or("none")
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(serde::Serialize)]
struct DoctorCheck {
    name: String,
    status: &'static str,
    message: String,
}

fn doctor_check(name: &str, status: &'static str, message: String) -> DoctorCheck {
    DoctorCheck {
        name: name.to_owned(),
        status,
        message,
    }
}

#[cfg(test)]
mod tests {
    #[cfg(not(windows))]
    use std::{thread, time::Duration};

    #[cfg(not(windows))]
    use tempfile::tempdir;

    #[cfg(not(windows))]
    use super::*;
    #[cfg(not(windows))]
    use crate::cli::{WorkspaceCommand, WorkspaceGuardMode};

    #[test]
    #[cfg(not(windows))]
    fn workspace_guard_waits_for_an_in_progress_switch() {
        let dir = tempdir().unwrap();
        let home = dir.path().join("aisw");
        let config_store = ConfigStore::new(&home);
        let switch_lock = config_store.acquire_switch_lock().unwrap();
        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            drop(switch_lock);
        });

        run(
            WorkspaceArgs {
                command: WorkspaceCommand::Guard(WorkspaceGuardArgs {
                    mode: WorkspaceGuardMode::Strict,
                    json: true,
                }),
            },
            &home,
        )
        .unwrap();
        releaser.join().unwrap();

        assert_eq!(
            WorkspaceStore::new(&home).load().unwrap().guard_mode,
            GuardMode::Strict
        );
    }
}
