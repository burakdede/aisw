use std::io::IsTerminal;
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use dialoguer::{theme::ColorfulTheme, Input, Select};

use crate::auth;
use crate::backup::BackupManager;
use crate::cli::UseArgs;
use crate::commands::context::{
    restore_live_state_for_context, snapshot_live_state_for_context, LiveStateSnapshot,
};
use crate::config::{AuthMethod, ConfigStore, CredentialBackend, ProfileMeta};
use crate::error::AiswError;
use crate::machine;
use crate::output;
use crate::profile::ProfileStore;
use crate::runtime;
use crate::types::{StateMode, Tool};

#[derive(Debug, Clone)]
pub(crate) struct ResolvedProfileSwitch {
    pub tool: Tool,
    pub profile_name: String,
    pub profile_meta: ProfileMeta,
    pub state_mode: StateMode,
    pub backup_on_switch: bool,
}

pub fn run(args: UseArgs, home: &Path) -> Result<()> {
    let user_home = crate::runtime::user_home().context("could not determine home directory")?;
    if args.all {
        let profile_name = args.all_profile.as_deref().unwrap_or_default();
        if profile_name.is_empty() {
            anyhow::bail!("--all requires --profile <name>");
        }
        run_all_in(
            profile_name,
            args.state_mode,
            args.emit_env,
            args.json,
            home,
            &user_home,
        )
    } else {
        let tool = args
            .tool
            .context("use requires <tool> unless --all is provided")?;
        let _switch_lock = ConfigStore::new(home).acquire_switch_lock()?;
        run_for_tool_unlocked(
            tool,
            args.profile_name.as_deref(),
            args.state_mode,
            args.emit_env,
            args.json,
            home,
            &user_home,
        )
        .map(|_| ())
    }
}

pub(crate) fn run_all_in(
    profile_name: &str,
    state_mode_override: Option<StateMode>,
    emit_env: bool,
    json: bool,
    home: &Path,
    user_home: &Path,
) -> Result<()> {
    let config_store = ConfigStore::new(home);
    let _switch_lock = config_store.acquire_switch_lock()?;
    let config = config_store.load()?;
    let mut switches = Vec::new();
    let mut warnings = Vec::new();

    for tool in Tool::ALL {
        let profiles = config.profiles_for(tool);
        if !profiles.contains_key(profile_name) {
            if !emit_env {
                output::print_info(format!(
                    "(skipped {} — no profile named '{}')",
                    tool, profile_name
                ));
            }
            continue;
        }
        // `--state-mode` only applies to tools that support it; passing it to
        // the others would make the whole `--all` switch fail.
        let tool_state_mode = state_mode_override.filter(|_| tool.supports_state_mode());
        switches.push(resolve_profile_switch_request(
            tool,
            Some(profile_name),
            tool_state_mode,
            emit_env,
            home,
            user_home,
        )?);
    }

    if switches.is_empty() {
        anyhow::bail!("no tool has a profile named '{}'", profile_name);
    }

    let affected_tools = switches
        .iter()
        .map(|switch| switch.tool)
        .collect::<Vec<_>>();
    let before_backup_ids = backup_ids_for(home, None)?;

    if emit_env {
        return emit_profile_switches(&switches, home, user_home, || {
            config_store
                .activate_profiles(&activation_requests(&switches))
                .map(|_| ())
        });
    }

    let snapshots =
        crate::commands::context::snapshot_live_state_for_context(&switches, home, user_home)?;
    let apply_result = (|| -> Result<()> {
        for switch in &switches {
            warnings.extend(apply_resolved_profile_switch(
                switch,
                home,
                user_home,
                snapshots.get(&switch.tool),
            )?);
        }
        config_store.activate_profiles(&activation_requests(&switches))?;
        Ok(())
    })();

    if let Err(err) = apply_result {
        if let Err(rollback_err) =
            crate::commands::context::restore_live_state_for_context(&snapshots, user_home)
        {
            return Err(err.context(format!(
                "could not roll back the failed --all switch: {rollback_err:#}"
            )));
        }
        return Err(err);
    }

    if json {
        let after_backup_ids = backup_ids_for(home, None)?;
        machine::print_success(
            "use",
            serde_json::json!({
                "affected_tools": affected_tools.iter().map(|tool| tool.binary_name()).collect::<Vec<_>>(),
                "active": active_map(home, &affected_tools)?,
                "state_mode": state_mode_map(home, &affected_tools)?,
                "live_match": live_match_map(home, user_home, &affected_tools)?,
                "backup_ids": diff_backup_ids(&before_backup_ids, &after_backup_ids),
                "warnings": warnings,
            }),
        )?;
    }

    Ok(())
}

#[cfg(test)]
pub(crate) fn run_in(args: UseArgs, home: &Path, user_home: &Path) -> Result<()> {
    let tool = args
        .tool
        .context("run_in requires tool when --all is not set")?;
    let _switch_lock = ConfigStore::new(home).acquire_switch_lock()?;
    run_for_tool_unlocked(
        tool,
        args.profile_name.as_deref(),
        args.state_mode,
        args.emit_env,
        false,
        home,
        user_home,
    )
    .map(|_| ())
}

fn run_for_tool_unlocked(
    tool: Tool,
    requested_profile_name: Option<&str>,
    state_mode_override: Option<StateMode>,
    emit_env: bool,
    json: bool,
    home: &Path,
    user_home: &Path,
) -> Result<Vec<String>> {
    let before_backup_ids = backup_ids_for(home, Some(tool))?;
    let resolved = resolve_profile_switch_request(
        tool,
        requested_profile_name,
        state_mode_override,
        emit_env,
        home,
        user_home,
    )?;
    let warnings = apply_and_activate_profile_switch(&resolved, emit_env, home, user_home, || {
        ConfigStore::new(home).activate_profile(
            tool,
            &resolved.profile_name,
            tool.supports_state_mode().then_some(resolved.state_mode),
        )?;
        Ok(())
    })?;

    if json {
        let after_backup_ids = backup_ids_for(home, Some(tool))?;
        machine::print_success(
            "use",
            serde_json::json!({
                "affected_tools": [tool.binary_name()],
                "active": active_map(home, &[tool])?,
                "state_mode": state_mode_map(home, &[tool])?,
                "live_match": live_match_map(home, user_home, &[tool])?,
                "backup_ids": diff_backup_ids(&before_backup_ids, &after_backup_ids),
                "warnings": warnings.clone(),
            }),
        )?;
    } else if !emit_env {
        print_switch_summary(&resolved, home, user_home);
    } else if requested_profile_name.is_none() {
        // Only the shell hook gets here: it reuses this name for the switch.
        println!("{}", picked_profile_line(&resolved.profile_name)?);
    }

    Ok(warnings)
}

fn apply_and_activate_profile_switch<F>(
    resolved: &ResolvedProfileSwitch,
    emit_env: bool,
    home: &Path,
    user_home: &Path,
    activate: F,
) -> Result<Vec<String>>
where
    F: FnOnce() -> Result<()>,
{
    if emit_env {
        emit_profile_switches(std::slice::from_ref(resolved), home, user_home, activate)?;
        return Ok(Vec::new());
    }
    let snapshots =
        snapshot_live_state_for_context(std::slice::from_ref(resolved), home, user_home)?;
    let switch_result = (|| -> Result<Vec<String>> {
        let warnings = apply_resolved_profile_switch(
            resolved,
            home,
            user_home,
            snapshots.get(&resolved.tool),
        )?;
        activate()?;
        Ok(warnings)
    })();

    let warnings = match switch_result {
        Ok(warnings) => warnings,
        Err(err) => {
            return match restore_live_state_for_context(&snapshots, user_home) {
                Ok(()) => Err(err),
                Err(rollback_err) => Err(switch_failure_with_rollback_error(err, rollback_err)),
            };
        }
    };

    Ok(warnings)
}

fn switch_failure_with_rollback_error(
    switch_error: anyhow::Error,
    rollback_error: anyhow::Error,
) -> anyhow::Error {
    anyhow!("{switch_error:#}\nAutomatic rollback also failed: {rollback_error:#}")
}

fn activation_requests(
    switches: &[ResolvedProfileSwitch],
) -> Vec<(Tool, String, Option<StateMode>)> {
    switches
        .iter()
        .map(|switch| {
            (
                switch.tool,
                switch.profile_name.clone(),
                switch
                    .tool
                    .supports_state_mode()
                    .then_some(switch.state_mode),
            )
        })
        .collect()
}

pub(crate) fn resolve_profile_switch_request(
    tool: Tool,
    requested_profile_name: Option<&str>,
    state_mode_override: Option<StateMode>,
    emit_env: bool,
    home: &Path,
    user_home: &Path,
) -> Result<ResolvedProfileSwitch> {
    let config_store = ConfigStore::new(home);
    let config = config_store.load()?;
    let requested_state_mode = match (tool, state_mode_override) {
        (t, mode) if t.supports_state_mode() => mode,
        (_, Some(_)) => {
            anyhow::bail!(
                "--state-mode is currently supported only for claude and codex.\n  \
                 Gemini remains isolated-only because its native ~/.gemini directory mixes \
                 credentials with broader local state such as history, trusted folders, \
                 project mappings, settings, and MCP config.\n  \
                 Antigravity does not currently expose a documented isolated auth/data root, so aisw switches its shared live keyring-backed session without a state-mode selector."
            );
        }
        (_, None) => None,
    };
    let state_mode = if tool.supports_state_mode() {
        requested_state_mode.unwrap_or(config.state_mode_for(tool))
    } else {
        StateMode::Isolated
    };

    let profiles = config.profiles_for(tool);
    let profile_name = resolve_profile_name(
        tool,
        requested_profile_name,
        profiles,
        config.active_for(tool),
        emit_env,
    )?;

    let profile_meta = match profiles.get(&profile_name) {
        Some(m) => m.clone(),
        None => {
            let profile_names: Vec<&str> = profiles.keys().map(String::as_str).collect();
            let suggestion =
                crate::util::edit_distance::closest_match(&profile_name, &profile_names, 2);
            let err = AiswError::ProfileNotFound {
                tool,
                name: profile_name.clone(),
            };
            if runtime::is_machine_mode() {
                return Err(err.into());
            }
            if let Some(hint) = suggestion {
                anyhow::bail!("{}\n  Did you mean '{}'?", err, hint);
            } else {
                return Err(err.into());
            }
        }
    };
    profile_meta.credential_backend.validate_for_tool(tool)?;
    validate_state_mode_support(
        tool,
        &profile_name,
        &profile_meta,
        state_mode,
        home,
        user_home,
    )?;

    Ok(ResolvedProfileSwitch {
        tool,
        profile_name,
        profile_meta,
        state_mode,
        backup_on_switch: config.settings.backup_on_switch,
    })
}

pub(crate) fn validate_state_mode_support(
    tool: Tool,
    profile_name: &str,
    profile_meta: &ProfileMeta,
    state_mode: StateMode,
    home: &Path,
    user_home: &Path,
) -> Result<()> {
    let profile_store = ProfileStore::new(home);
    if tool == Tool::Deepseek {
        auth::deepseek::resolve(&profile_store, profile_name)?;
    }
    if tool == Tool::Codex && state_mode == StateMode::Shared {
        let classification = auth::codex::classify_profile(
            &profile_store,
            profile_name,
            profile_meta.auth_method,
            profile_meta.credential_backend,
        )?;

        if classification.is_chatgpt_managed() {
            return Err(AiswError::UnsupportedCodexSharedChatgptAuthSwitch {
                profile: profile_name.to_owned(),
                imported_bootstrap: classification.is_imported_bootstrap(),
            }
            .into());
        }
    }

    if tool == Tool::Claude && state_mode == StateMode::Isolated {
        let classification = auth::claude::classify_profile(
            user_home,
            &profile_store,
            profile_name,
            profile_meta.auth_method,
            profile_meta.credential_backend,
        )?;

        if classification.blocks_isolated_mode() {
            return Err(AiswError::UnsupportedClaudeMacosOauthIsolation {
                profile: profile_name.to_owned(),
            }
            .into());
        }
    }

    Ok(())
}

pub(crate) fn apply_resolved_profile_switch(
    resolved: &ResolvedProfileSwitch,
    home: &Path,
    user_home: &Path,
    before: Option<&LiveStateSnapshot>,
) -> Result<Vec<String>> {
    let profile_store = ProfileStore::new(home);
    let mut warnings = Vec::new();
    if resolved.tool == Tool::Claude {
        auth::claude::credential_env_lines(
            &profile_store,
            &resolved.profile_name,
            resolved.profile_meta.credential_backend,
            resolved.profile_meta.auth_method,
        )?;
    }
    if resolved.backup_on_switch {
        let backup_manager = BackupManager::new(home);
        let profile_dir =
            profile_store.validated_profile_dir(resolved.tool, &resolved.profile_name)?;
        backup_manager.snapshot(
            resolved.tool,
            &resolved.profile_name,
            &profile_dir,
            &resolved.profile_meta,
        )?;
    }

    if let Ok(config) = ConfigStore::new(home).load() {
        if let Err(e) = maybe_sync_active_profile_before_switch(
            &config,
            &profile_store,
            resolved.tool,
            user_home,
        ) {
            let warning = format!("could not sync active profile before switching: {e:#}");
            output::print_warning_stderr(format!("Warning: {warning}"));
            warnings.push(warning);
        }
    }

    match resolved.tool {
        Tool::Claude if resolved.profile_meta.auth_method == AuthMethod::ApiKey => {
            if !auth::claude::api_key_environment_matches(
                &profile_store,
                &resolved.profile_name,
                resolved.profile_meta.credential_backend,
            )? {
                warnings.push("Use the AISW shell hook or evaluate 'aisw use claude <profile> --emit-env' so ANTHROPIC_API_KEY reaches Claude. A child process cannot update its parent shell.".to_owned());
            }
        }
        Tool::Claude => {
            if cfg!(target_os = "macos") {
                output::print_info(
                    "Claude on macOS stores live auth in Keychain. Switching this profile may trigger a macOS Keychain prompt so aisw can update Claude's active credentials.",
                );
                output::print_blank_line();
            }
            auth::claude::apply_live_credentials(
                &profile_store,
                &resolved.profile_name,
                resolved.profile_meta.credential_backend,
                user_home,
                resolved.state_mode,
            )?;
        }
        Tool::Codex => match resolved.profile_meta.auth_method {
            AuthMethod::OAuth => auth::codex::apply_live_credentials(
                &profile_store,
                &resolved.profile_name,
                resolved.profile_meta.credential_backend,
                user_home,
            )?,
            AuthMethod::ApiKey => {
                if resolved.profile_meta.credential_backend == CredentialBackend::File {
                    auth::codex::prepare_file_api_key_profile(
                        &profile_store,
                        &resolved.profile_name,
                    )?;
                }
                auth::codex::apply_api_key_live_credentials(
                    &profile_store,
                    &resolved.profile_name,
                    resolved.profile_meta.credential_backend,
                    user_home,
                )?;
            }
        },
        Tool::Gemini => {
            let gemini_dir = user_home.join(".gemini");
            std::fs::create_dir_all(&gemini_dir)
                .with_context(|| format!("could not create {}", gemini_dir.display()))?;
            match resolved.profile_meta.auth_method {
                AuthMethod::ApiKey => auth::gemini::apply_env_file(
                    &profile_store,
                    &resolved.profile_name,
                    &gemini_dir.join(".env"),
                )?,
                AuthMethod::OAuth => auth::gemini::apply_token_cache(
                    &profile_store,
                    &resolved.profile_name,
                    &gemini_dir,
                )?,
            }
        }
        Tool::Deepseek => {
            if !auth::deepseek::matches(&profile_store, &resolved.profile_name, user_home)? {
                warnings.push("Activate DSH_HOME with the aisw shell hook or --emit-env before starting a fresh dsh web --port 0.".into());
            }
        }
        Tool::Antigravity => match resolved.profile_meta.auth_method {
            AuthMethod::ApiKey => auth::antigravity::apply_api_key_settings(user_home)?,
            AuthMethod::OAuth => {
                let Some(LiveStateSnapshot::Antigravity { snapshot }) = before else {
                    anyhow::bail!("Missing Antigravity rollback snapshot");
                };
                auth::antigravity::apply_profile(
                    &profile_store,
                    &resolved.profile_name,
                    resolved.profile_meta.credential_backend,
                    user_home,
                    snapshot,
                )?;
            }
        },
    }

    Ok(warnings)
}

fn prepare_profile_switch(
    resolved: &ResolvedProfileSwitch,
    home: &Path,
    user_home: &Path,
) -> Result<ProfileStore> {
    let profile_store = ProfileStore::new(home);
    if resolved.backup_on_switch {
        let backup_manager = BackupManager::new(home);
        let profile_dir = profile_store.profile_dir(resolved.tool, &resolved.profile_name);
        backup_manager.snapshot(
            resolved.tool,
            &resolved.profile_name,
            &profile_dir,
            &resolved.profile_meta,
        )?;
    }

    if let Ok(config) = ConfigStore::new(home).load() {
        if let Err(e) = maybe_sync_active_profile_before_switch(
            &config,
            &profile_store,
            resolved.tool,
            user_home,
        ) {
            output::print_warning_stderr(format!(
                "Warning: could not sync active profile before switching: {e:#}"
            ));
        }
    }
    if resolved.tool == Tool::Codex {
        if resolved.state_mode == StateMode::Isolated {
            auth::codex::prepare_isolated_credentials(
                &profile_store,
                &resolved.profile_name,
                resolved.profile_meta.auth_method,
                resolved.profile_meta.credential_backend,
            )?;
        } else if resolved.profile_meta.auth_method == AuthMethod::ApiKey
            && resolved.profile_meta.credential_backend == CredentialBackend::File
        {
            auth::codex::prepare_file_api_key_profile(&profile_store, &resolved.profile_name)?;
        }
    }
    if resolved.tool == Tool::Gemini {
        std::fs::create_dir_all(user_home.join(".gemini"))?;
    }
    Ok(profile_store)
}

pub(crate) fn emit_profile_switches<F>(
    switches: &[ResolvedProfileSwitch],
    home: &Path,
    user_home: &Path,
    activate: F,
) -> Result<()>
where
    F: FnOnce() -> Result<()>,
{
    let profile_store = ProfileStore::new(home);
    // The hook runs the live transaction under these exports. Only that
    // transaction may update backups, native files and active profiles.
    if std::env::var("AISW_SHELL_HOOK").as_deref() == Ok("preview") {
        let mut lines = Vec::new();
        for switch in switches {
            lines.extend(shell_env_lines(switch, &profile_store)?);
        }
        for line in lines {
            println!("{line}");
        }
        return Ok(());
    }
    let mut snapshots = std::collections::HashMap::new();
    for switch in switches {
        if switch.tool == Tool::Codex && switch.state_mode == StateMode::Isolated {
            snapshots.insert(
                Tool::Codex,
                crate::commands::context::snapshot_codex_runtime(
                    profile_store.validated_profile_dir(Tool::Codex, &switch.profile_name)?,
                )?,
            );
        }
    }
    let result = (|| {
        let mut lines = Vec::new();
        for switch in switches {
            let profile_store = prepare_profile_switch(switch, home, user_home)?;
            lines.extend(shell_env_lines(switch, &profile_store)?);
        }
        activate()?;
        Ok::<_, anyhow::Error>(lines)
    })();
    let lines = match result {
        Ok(lines) => lines,
        Err(error) => {
            return match restore_live_state_for_context(&snapshots, user_home) {
                Ok(()) => Err(error),
                Err(rollback) => Err(switch_failure_with_rollback_error(error, rollback)),
            };
        }
    };
    for line in lines {
        println!("{line}");
    }
    Ok(())
}

fn shell_env_lines(
    resolved: &ResolvedProfileSwitch,
    profile_store: &ProfileStore,
) -> Result<Vec<String>> {
    let lines = match resolved.tool {
        Tool::Claude => {
            let line = match resolved.state_mode {
                StateMode::Isolated => crate::auth::files::export_line(
                    "CLAUDE_CONFIG_DIR",
                    &profile_store
                        .profile_dir(Tool::Claude, &resolved.profile_name)
                        .display()
                        .to_string(),
                ),
                StateMode::Shared => crate::auth::files::unset_line("CLAUDE_CONFIG_DIR"),
            };
            let mut lines = auth::claude::credential_env_lines(
                profile_store,
                &resolved.profile_name,
                resolved.profile_meta.credential_backend,
                resolved.profile_meta.auth_method,
            )?;
            lines.push(line);
            lines
        }
        Tool::Codex => {
            let line = match resolved.state_mode {
                StateMode::Isolated => crate::auth::files::export_line(
                    "CODEX_HOME",
                    &profile_store
                        .profile_dir(Tool::Codex, &resolved.profile_name)
                        .display()
                        .to_string(),
                ),
                StateMode::Shared => crate::auth::files::unset_line("CODEX_HOME"),
            };
            vec![line]
        }
        Tool::Gemini => match resolved.profile_meta.auth_method {
            AuthMethod::ApiKey => vec![crate::auth::files::export_line(
                "GEMINI_API_KEY",
                &auth::gemini::read_api_key(profile_store, &resolved.profile_name)?,
            )],
            AuthMethod::OAuth => vec![crate::auth::files::unset_line("GEMINI_API_KEY")],
        },
        Tool::Deepseek => vec![auth::deepseek::export(
            profile_store,
            &resolved.profile_name,
        )?],
        Tool::Antigravity => match resolved.profile_meta.auth_method {
            AuthMethod::ApiKey => vec![crate::auth::files::export_line(
                "GEMINI_API_KEY",
                &auth::antigravity::read_api_key(
                    profile_store,
                    &resolved.profile_name,
                    resolved.profile_meta.credential_backend,
                )?,
            )],
            AuthMethod::OAuth => Vec::new(),
        },
    };
    Ok(lines)
}

fn maybe_sync_active_profile_before_switch(
    config: &crate::config::Config,
    profile_store: &ProfileStore,
    tool: Tool,
    user_home: &Path,
) -> Result<()> {
    let Some(active_name) = config.active_for(tool) else {
        return Ok(());
    };
    let Some(active_profile) = config.profiles_for(tool).get(active_name) else {
        return Ok(());
    };
    if active_profile.auth_method != AuthMethod::OAuth {
        return Ok(());
    }

    match tool {
        Tool::Claude => {
            let _ = auth::claude::sync_profile_from_active_state_if_same_identity(
                profile_store,
                active_name,
                active_profile.credential_backend,
                user_home,
                config.state_mode_for(Tool::Claude),
            )?;
        }
        Tool::Codex => {
            if config.state_mode_for(Tool::Codex) == StateMode::Shared {
                let _ = auth::codex::sync_profile_from_live_if_same_identity(
                    profile_store,
                    active_name,
                    active_profile.credential_backend,
                    user_home,
                )?;
            }
        }
        Tool::Gemini => {
            let _ = auth::gemini::sync_profile_from_live_if_same_identity(
                profile_store,
                active_name,
                user_home,
            )?;
        }
        Tool::Deepseek => {}
        Tool::Antigravity => {
            let _ = auth::antigravity::sync_profile_from_live_if_same_identity(
                profile_store,
                active_name,
                active_profile.credential_backend,
                user_home,
            )?;
        }
    }
    Ok(())
}

fn print_switch_summary(resolved: &ResolvedProfileSwitch, home: &Path, user_home: &Path) {
    let profile_store = ProfileStore::new(home);
    let title = format!(
        "{} \u{2192} {}",
        resolved.tool.display_name(),
        resolved.profile_name
    );
    output::print_title(&title);
    output::print_kv("Auth", auth_label(resolved.profile_meta.auth_method));
    if resolved.tool == Tool::Codex {
        if let Ok(classification) = auth::codex::classify_profile(
            &profile_store,
            &resolved.profile_name,
            resolved.profile_meta.auth_method,
            resolved.profile_meta.credential_backend,
        ) {
            output::print_kv("Codex auth", classification.human_label());
        }
    } else if resolved.tool == Tool::Antigravity {
        if let Ok(classification) = auth::antigravity::classify_profile(
            &profile_store,
            &resolved.profile_name,
            resolved.profile_meta.auth_method,
            resolved.profile_meta.credential_backend,
        ) {
            output::print_kv("Antigravity auth", classification.human_label());
        }
    }
    output::print_kv(
        "Backend",
        resolved.profile_meta.credential_backend.display_name(),
    );
    if let Some(identity) =
        extract_switch_identity(&profile_store, resolved.tool, &resolved.profile_name)
    {
        output::print_kv("Account", &identity);
    }
    if resolved.tool.supports_state_mode() {
        output::print_kv("State mode", resolved.state_mode.display_name());
    }
    output::print_blank_line();
    output::print_effects_header();
    if resolved.tool == Tool::Deepseek {
        output::print_effect("Use the shell hook or --emit-env to select DSH_HOME. Start a fresh dsh web --port 0 and check the account before sending a prompt.");
    } else if resolved.tool == Tool::Claude
        && resolved.profile_meta.auth_method == AuthMethod::ApiKey
    {
        output::print_effect("Use the shell hook or --emit-env to supply ANTHROPIC_API_KEY to Claude; direct use cannot change the parent shell.");
    } else {
        output::print_effect("Live tool configuration updated.");
    }
    output::print_effect("Active profile updated.");
    if resolved.tool.supports_state_mode() {
        output::print_effect(match (resolved.tool, resolved.state_mode) {
            (Tool::Claude, StateMode::Isolated) => {
                "Claude will use isolated profile state when shell integration is active."
            }
            (Tool::Claude, StateMode::Shared) => {
                "Claude will keep shared local state and only switch account credentials."
            }
            (Tool::Codex, StateMode::Isolated) => {
                "Codex will use isolated profile state when shell integration is active."
            }
            (Tool::Codex, StateMode::Shared) => {
                "Codex will keep shared local state and only switch account credentials."
            }
            (Tool::Gemini, _) => unreachable!(),
            (Tool::Antigravity | Tool::Deepseek, _) => unreachable!(),
        });
    }
    if resolved.backup_on_switch {
        output::print_effect("Backup created before switching.");
    }
    if resolved.tool == Tool::Codex {
        if let Ok(classification) = auth::codex::classify_profile(
            &profile_store,
            &resolved.profile_name,
            resolved.profile_meta.auth_method,
            resolved.profile_meta.credential_backend,
        ) {
            match classification {
                auth::codex::CodexAuthClassification::ChatgptManagedIsolated => {
                    output::print_effect(
                        "This Codex ChatGPT login is durable because it is tied to this profile-owned CODEX_HOME.",
                    );
                }
                auth::codex::CodexAuthClassification::ChatgptManagedImportedBootstrap => {
                    output::print_effect(
                        "This Codex ChatGPT profile is a bootstrap import; re-login directly inside its isolated CODEX_HOME for the durable path.",
                    );
                }
                auth::codex::CodexAuthClassification::PersonalAccessToken => {
                    output::print_effect(
                        "This Codex profile uses a personal access token, so it is not coupled to the ChatGPT refresh-token lifecycle that shared-mode switching blocks.",
                    );
                }
                auth::codex::CodexAuthClassification::ApiKey => {}
            }
        }
    } else if resolved.tool == Tool::Claude {
        if let Ok(classification) = auth::claude::classify_profile(
            user_home,
            &profile_store,
            &resolved.profile_name,
            resolved.profile_meta.auth_method,
            resolved.profile_meta.credential_backend,
        ) {
            if classification == auth::claude::ClaudeAuthClassification::OAuthFileBacked {
                output::print_effect(
                    "Claude OAuth for this profile stays file-backed, so CLAUDE_CONFIG_DIR can isolate profile state.",
                );
            } else if classification
                == auth::claude::ClaudeAuthClassification::OAuthKeychainScopedByConfigDir
            {
                output::print_effect(
                    "Claude OAuth for this install is scoped by CLAUDE_CONFIG_DIR, so isolated mode keeps refreshes tied to this profile.",
                );
            } else if classification
                == auth::claude::ClaudeAuthClassification::OAuthMacosKeychainSharedLive
            {
                output::print_effect(
                    "Claude OAuth on this install uses the legacy shared live Keychain auth; shared mode is the supported path for this profile.",
                );
            } else if classification == auth::claude::ClaudeAuthClassification::OAuthKeychainUnknown
            {
                output::print_effect(
                    "Claude OAuth keychain behavior is unknown for this install; isolated mode may not be durable unless Claude scopes credentials by config dir.",
                );
            }
        }
    } else if resolved.tool == Tool::Antigravity {
        if resolved.profile_meta.auth_method == AuthMethod::ApiKey {
            output::print_effect(
                "Antigravity selected modelProvider=gemini; use the shell hook or --emit-env so GEMINI_API_KEY is available to agy.",
            );
        } else {
            output::print_effect(
                "Antigravity switching restores the shared live OS keyring credential and selects the account provider for this profile; other configuration and runtime files stay shared.",
            );
            output::print_effect(
                "Upstream does not currently document an isolated per-profile auth root or profile selector for Antigravity.",
            );
        }
    }
    output::print_blank_line();
    output::print_next_step(output::next_step_after_use());
}

fn resolve_profile_name(
    tool: Tool,
    requested: Option<&str>,
    profiles: &std::collections::HashMap<String, crate::config::ProfileMeta>,
    active: Option<&str>,
    emit_env: bool,
) -> Result<String> {
    if let Some(name) = requested {
        return Ok(name.to_owned());
    }

    if profiles.is_empty() {
        anyhow::bail!(
            "no profiles stored for {}.\n  Add one first with: aisw add {} <profile> --api-key <key>",
            tool.display_name(),
            tool.cli_name()
        );
    }

    if crate::runtime::is_non_interactive() {
        anyhow::bail!(
            "use requires a profile name in non-interactive mode.\n  Re-run as: aisw use {} <profile>",
            tool.cli_name()
        );
    }

    // A current shell hook captures stdout in this preview, so the picker only
    // needs stdin and stderr, where dialoguer draws it.
    let hook_pick = emit_env
        && std::env::var("AISW_SHELL_HOOK").as_deref() == Ok("preview")
        && std::env::var("AISW_SHELL_PICK").as_deref() == Ok("1");

    if emit_env && !hook_pick {
        anyhow::bail!(
            "--emit-env requires an explicit profile name.\n  Re-run as: aisw use {} <profile> --emit-env",
            tool.cli_name()
        );
    }

    let interactive = if hook_pick {
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
    } else {
        stdin_stdout_are_tty()
    };
    if !interactive {
        anyhow::bail!(
            "use without a profile requires an interactive TTY.\n  Re-run as: aisw use {} <profile>",
            tool.cli_name()
        );
    }

    select_profile_interactively(tool, profiles, active)
}

/// The assignment that tells the shell hook which profile was picked.
fn picked_profile_line(name: &str) -> Result<String> {
    // The hook evaluates this line, so never emit anything but a plain name.
    crate::profile::validate_profile_name(name)?;
    Ok(match std::env::var("AISW_SHELL").ok().as_deref() {
        Some("pwsh") => format!("$__aisw_picked = '{name}'"),
        Some("fish") => format!("set __aisw_picked '{name}'"),
        _ => format!("__aisw_picked='{name}'"),
    })
}

fn stdin_stdout_are_tty() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

fn select_profile_interactively(
    tool: Tool,
    profiles: &std::collections::HashMap<String, crate::config::ProfileMeta>,
    active: Option<&str>,
) -> Result<String> {
    let mut current_filter = String::new();
    let theme = ColorfulTheme::default();

    loop {
        let candidates = filtered_profiles(profiles, active, &current_filter);
        let mut items = Vec::with_capacity(candidates.len() + 1);
        let filter_label = if current_filter.is_empty() {
            "Set filter".to_owned()
        } else {
            format!("Set filter (current: {})", current_filter)
        };
        items.push(filter_label);
        items.extend(candidates.iter().map(|c| c.display.clone()));

        let default_index = candidates
            .iter()
            .position(|c| c.is_active)
            .map(|idx| idx + 1)
            .unwrap_or(0);

        let selection = Select::with_theme(&theme)
            .with_prompt(format!(
                "Choose {} profile (Enter to select, Esc/Ctrl-C to cancel)",
                tool.display_name()
            ))
            .items(&items)
            .default(default_index)
            .interact()?;

        if selection == 0 {
            current_filter = Input::with_theme(&theme)
                .with_prompt("Filter profiles by name/label (blank shows all)")
                .allow_empty(true)
                .interact_text()?;
            continue;
        }

        return Ok(candidates[selection - 1].name.clone());
    }
}

#[derive(Clone)]
struct SelectableProfile {
    name: String,
    display: String,
    is_active: bool,
}

fn filtered_profiles(
    profiles: &std::collections::HashMap<String, crate::config::ProfileMeta>,
    active: Option<&str>,
    filter: &str,
) -> Vec<SelectableProfile> {
    let filter = filter.trim().to_ascii_lowercase();
    let mut rows: Vec<_> = profiles
        .iter()
        .filter_map(|(name, meta)| {
            let label = meta.label.clone().unwrap_or_default();
            if !filter.is_empty()
                && !name.to_ascii_lowercase().contains(&filter)
                && !label.to_ascii_lowercase().contains(&filter)
            {
                return None;
            }

            let is_active = active == Some(name.as_str());
            let marker = if is_active { "*" } else { " " };
            let label_suffix = if label.is_empty() {
                String::new()
            } else {
                format!("  ({})", label)
            };
            let display = format!(
                "{} {} [{}{}]",
                marker,
                name,
                auth_label(meta.auth_method),
                label_suffix
            );

            Some(SelectableProfile {
                name: name.clone(),
                display,
                is_active,
            })
        })
        .collect();

    rows.sort_by(|a, b| a.name.cmp(&b.name));
    rows
}

fn auth_label(method: AuthMethod) -> &'static str {
    match method {
        AuthMethod::OAuth => "oauth",
        AuthMethod::ApiKey => "api-key",
    }
}

pub(crate) fn backup_ids_for(home: &Path, tool: Option<Tool>) -> Result<Vec<String>> {
    let mut ids = BackupManager::new(home)
        .list()?
        .into_iter()
        .filter(|entry| match tool {
            Some(selected) => entry.tool == selected,
            None => true,
        })
        .map(|entry| entry.backup_id)
        .collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

pub(crate) fn diff_backup_ids(before: &[String], after: &[String]) -> Vec<String> {
    after
        .iter()
        .filter(|id| !before.iter().any(|existing| existing == *id))
        .cloned()
        .collect()
}

pub(crate) fn active_map(home: &Path, tools: &[Tool]) -> Result<serde_json::Value> {
    let config = ConfigStore::new(home).load()?;
    let mut map = serde_json::Map::new();
    for tool in tools {
        map.insert(
            tool.binary_name().to_owned(),
            config
                .active_for(*tool)
                .map(|value| serde_json::Value::String(value.to_owned()))
                .unwrap_or(serde_json::Value::Null),
        );
    }
    Ok(serde_json::Value::Object(map))
}

pub(crate) fn state_mode_map(home: &Path, tools: &[Tool]) -> Result<serde_json::Value> {
    let config = ConfigStore::new(home).load()?;
    let mut map = serde_json::Map::new();
    for tool in tools {
        map.insert(
            tool.binary_name().to_owned(),
            if tool.supports_state_mode() {
                serde_json::Value::String(config.state_mode_for(*tool).display_name().to_owned())
            } else {
                serde_json::Value::String(StateMode::Isolated.display_name().to_owned())
            },
        );
    }
    Ok(serde_json::Value::Object(map))
}

pub(crate) fn live_match_map(
    home: &Path,
    user_home: &Path,
    tools: &[Tool],
) -> Result<serde_json::Value> {
    let statuses = crate::commands::status::collect_status(
        home,
        user_home,
        &std::env::var_os("PATH").unwrap_or_default(),
    )?;
    let mut map = serde_json::Map::new();
    for tool in tools {
        let value = statuses
            .iter()
            .find(|status| status.tool == *tool)
            .and_then(|status| status.active_profile_applied)
            .map(serde_json::Value::Bool)
            .unwrap_or(serde_json::Value::Null);
        map.insert(tool.binary_name().to_owned(), value);
    }
    Ok(serde_json::Value::Object(map))
}

/// Best-effort: extract a human-readable account identity from stored credentials.
/// Returns `None` silently when no identity is parseable — never fails the switch.
fn extract_switch_identity(profile_store: &ProfileStore, tool: Tool, name: &str) -> Option<String> {
    let cred_file = match tool {
        Tool::Claude => ".credentials.json",
        Tool::Codex => "auth.json",
        Tool::Gemini => "oauth_creds.json",
        Tool::Deepseek => return None,
        Tool::Antigravity => "keyring-secret.json",
    };

    let bytes = if tool == Tool::Antigravity {
        profile_store
            .read_file(tool, name, cred_file)
            .or_else(|_| {
                auth::secure_store::read_profile_secret(tool, name).map(|v| v.unwrap_or_default())
            })
            .ok()?
    } else {
        profile_store.read_file(tool, name, cred_file).ok()?
    };
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;

    // Try common email/identity fields in order of specificity.
    // Claude OAuth: {"oauthAccount":{"emailAddress":"..."}}, {"account":{"email":"..."}}
    // Codex OAuth:  {"account":{"email":"..."}}
    // Codex JWT:    {"token":"<jwt>"} — decode middle segment
    for path in &[
        &["oauthAccount", "emailAddress"] as &[&str],
        &["account", "email"],
        &["emailAddress"],
        &["email"],
        &["account", "emailAddress"],
    ] {
        if let Some(s) = json_path(&v, path) {
            return Some(s);
        }
    }

    // For Codex API-key profiles the "token" field may be a JWT.
    if matches!(tool, Tool::Codex | Tool::Antigravity) {
        if let Some(jwt) = v.get("token").and_then(|t| t.as_str()) {
            if let Some(email) = decode_jwt_email(jwt) {
                return Some(email);
            }
        }
    }

    None
}

fn json_path(value: &serde_json::Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for key in path {
        current = current.get(key)?;
    }
    current.as_str().map(|s| s.to_owned())
}

/// Decode the payload segment of a JWT and extract the `email` claim, if present.
fn decode_jwt_email(jwt: &str) -> Option<String> {
    let payload = crate::util::jwt::decode_jwt_payload(jwt)?;
    payload
        .get("email")
        .and_then(|v| v.as_str())
        .map(|s| s.to_owned())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::path::Path;

    use tempfile::tempdir;

    use super::*;
    use crate::auth;
    use crate::cli::UseArgs;
    use crate::config::ConfigStore;
    use crate::profile::ProfileStore;
    use crate::types::Tool;

    struct EnvVarGuard {
        key: &'static str,
        previous: Option<OsString>,
    }

    struct RuntimeModeGuard {
        non_interactive: bool,
        quiet: bool,
    }

    impl RuntimeModeGuard {
        fn set(non_interactive: bool, quiet: bool) -> Self {
            let guard = Self {
                non_interactive: crate::runtime::is_non_interactive(),
                quiet: crate::runtime::is_quiet(),
            };
            crate::runtime::configure(non_interactive, quiet, crate::runtime::OutputMode::Human);
            guard
        }
    }

    impl Drop for RuntimeModeGuard {
        fn drop(&mut self) {
            crate::runtime::configure(
                self.non_interactive,
                self.quiet,
                crate::runtime::OutputMode::Human,
            );
        }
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

    fn claude_key() -> &'static str {
        "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    }

    fn setup_claude_api_key_profile(home: &Path, name: &str) {
        let ps = ProfileStore::new(home);
        let cs = ConfigStore::new(home);
        auth::claude::add_api_key(&ps, &cs, name, claude_key(), None).unwrap();
    }

    fn setup_gemini_api_key_profile(home: &Path, name: &str) {
        let ps = ProfileStore::new(home);
        let cs = ConfigStore::new(home);
        auth::gemini::add_api_key(&ps, &cs, name, "AIzatest1234567890ABCDEF", None).unwrap();
    }

    fn use_args(tool: Tool, name: &str, emit_env: bool) -> UseArgs {
        UseArgs {
            tool: Some(tool),
            profile_name: Some(name.to_owned()),
            state_mode: None,
            emit_env,
            all: false,
            all_profile: None,
            json: false,
        }
    }

    fn use_args_without_profile(tool: Tool, emit_env: bool) -> UseArgs {
        UseArgs {
            tool: Some(tool),
            profile_name: None,
            state_mode: None,
            emit_env,
            all: false,
            all_profile: None,
            json: false,
        }
    }

    #[test]
    fn nonexistent_profile_errors() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        fs::create_dir_all(&home).unwrap();

        let err = run_in(use_args(Tool::Claude, "ghost", false), &home, &user_home).unwrap_err();
        assert!(err.to_string().contains("not found"), "unexpected: {}", err);
    }

    #[test]
    fn missing_profile_without_tty_fails_clearly() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _runtime = RuntimeModeGuard::set(false, false);
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        fs::create_dir_all(&home).unwrap();
        setup_claude_api_key_profile(&home, "work");

        let err = run_in(
            use_args_without_profile(Tool::Claude, false),
            &home,
            &user_home,
        )
        .expect_err("expected explicit profile requirement without tty");
        let msg = err.to_string();
        assert!(
            msg.contains("use without a profile requires an interactive TTY")
                || msg.contains("use requires a profile name in non-interactive mode"),
            "unexpected: {msg}"
        );
    }

    #[test]
    fn missing_profile_with_emit_env_requires_explicit_name() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _runtime = RuntimeModeGuard::set(false, false);
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        fs::create_dir_all(&home).unwrap();
        setup_claude_api_key_profile(&home, "work");

        let err = run_in(
            use_args_without_profile(Tool::Claude, true),
            &home,
            &user_home,
        )
        .expect_err("expected explicit profile requirement for --emit-env");
        let msg = err.to_string();
        assert!(
            msg.contains("--emit-env requires an explicit profile")
                || msg.contains("use requires a profile name in non-interactive mode"),
            "unexpected: {msg}"
        );
    }

    #[test]
    fn typo_suggestion_did_you_mean() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        fs::create_dir_all(&home).unwrap();
        setup_claude_api_key_profile(&home, "work");

        let err = run_in(use_args(Tool::Claude, "wrk", false), &home, &user_home).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Did you mean 'work'?"), "unexpected: {}", msg);
    }

    #[test]
    fn claude_api_key_emit_env_updates_active() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        fs::create_dir_all(&home).unwrap();
        setup_claude_api_key_profile(&home, "work");

        // run_in with emit_env=true — output goes to stdout (captured by test runner,
        // not easily assertable here; we verify no error and config updated).
        run_in(use_args(Tool::Claude, "work", true), &home, &user_home).unwrap();

        let config = ConfigStore::new(&home).load().unwrap();
        assert_eq!(config.active_for(Tool::Claude), Some("work"));
    }

    #[test]
    fn use_updates_active_in_config() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        fs::create_dir_all(&home).unwrap();
        setup_claude_api_key_profile(&home, "work");

        run_in(use_args(Tool::Claude, "work", false), &home, &user_home).unwrap();

        let config = ConfigStore::new(&home).load().unwrap();
        assert_eq!(config.active_for(Tool::Claude), Some("work"));
    }

    #[test]
    fn failed_activation_restores_live_profile_state() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        fs::create_dir_all(&home).unwrap();
        setup_claude_api_key_profile(&home, "work");

        let resolved = resolve_profile_switch_request(
            Tool::Claude,
            Some("work"),
            None,
            false,
            &home,
            &user_home,
        )
        .unwrap();
        let err = apply_and_activate_profile_switch(&resolved, false, &home, &user_home, || {
            Err(anyhow!("config activation failed"))
        })
        .unwrap_err();

        assert!(err.to_string().contains("config activation failed"));
        assert!(!user_home.join(".claude/.credentials.json").exists());
    }

    #[test]
    fn rollback_failure_keeps_original_switch_error() {
        let err = switch_failure_with_rollback_error(
            anyhow!("config activation failed"),
            anyhow!("permission denied restoring credentials"),
        );
        let message = err.to_string();
        assert!(message.contains("config activation failed"));
        assert!(message.contains("permission denied restoring credentials"));
    }

    #[test]
    fn use_creates_backup_when_enabled() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        fs::create_dir_all(&home).unwrap();
        setup_claude_api_key_profile(&home, "work");

        run_in(use_args(Tool::Claude, "work", false), &home, &user_home).unwrap();

        let backups_dir = home.join("backups");
        assert!(backups_dir.exists(), "backups dir should be created");
        let entries: Vec<_> = fs::read_dir(&backups_dir).unwrap().collect();
        assert!(!entries.is_empty(), "at least one backup entry expected");
    }

    #[test]
    fn gemini_api_key_writes_env_file() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&user_home).unwrap();
        setup_gemini_api_key_profile(&home, "work");

        run_in(use_args(Tool::Gemini, "work", false), &home, &user_home).unwrap();

        let env_file = user_home.join(".gemini").join(".env");
        assert!(env_file.exists(), ".env should be written to gemini dir");
        let contents = fs::read_to_string(&env_file).unwrap();
        assert!(contents.contains("GEMINI_API_KEY="));
    }

    #[test]
    fn codex_api_key_emit_env_updates_active() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        fs::create_dir_all(&home).unwrap();
        let ps = ProfileStore::new(&home);
        let cs = ConfigStore::new(&home);
        auth::codex::add_api_key(&ps, &cs, "work", "sk-codex-test-key-12345", None).unwrap();

        run_in(use_args(Tool::Codex, "work", true), &home, &user_home).unwrap();

        let config = cs.load().unwrap();
        assert_eq!(config.active_for(Tool::Codex), Some("work"));
    }

    #[test]
    fn use_syncs_current_active_claude_oauth_profile_before_switching() {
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
        ps.write_file(
            Tool::Claude,
            "work",
            ".credentials.json",
            br#"{"claudeAiOauth":{"accessToken":"old","refreshToken":"old-refresh","expiresAt":1000}}"#,
        )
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
        setup_claude_api_key_profile(&home, "personal");
        cs.set_active(Tool::Claude, "work").unwrap();
        cs.set_state_mode(Tool::Claude, crate::types::StateMode::Shared)
            .unwrap();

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

        run_in(use_args(Tool::Claude, "personal", false), &home, &user_home).unwrap();

        let stored = ps
            .read_file(Tool::Claude, "work", ".credentials.json")
            .unwrap();
        let refreshed_live = br#"{"claudeAiOauth":{"accessToken":"new","refreshToken":"new-refresh","expiresAt":2000}}"#;
        assert_eq!(stored, refreshed_live);

        let config = cs.load().unwrap();
        assert_eq!(config.active_for(Tool::Claude), Some("personal"));
    }

    #[test]
    fn use_syncs_current_active_claude_scoped_keychain_profile_before_switching() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "keychain");
        let _platform = EnvVarGuard::set("AISW_TEST_CLAUDE_PLATFORM", "macos");
        let _scheme = EnvVarGuard::set("AISW_CLAUDE_KEYCHAIN_SCHEME", "scoped");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        let keyring_dir = tmp.path().join("keychain");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&user_home).unwrap();
        let _keyring = EnvVarGuard::set(
            "AISW_KEYRING_TEST_DIR",
            keyring_dir.to_str().expect("keyring path should be utf-8"),
        );

        let ps = ProfileStore::new(&home);
        let cs = ConfigStore::new(&home);

        ps.create(Tool::Claude, "work").unwrap();
        ps.write_file(
            Tool::Claude,
            "work",
            ".credentials.json",
            br#"{"claudeAiOauth":{"accessToken":"old","refreshToken":"old-refresh","expiresAt":1000}}"#,
        )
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
        setup_claude_api_key_profile(&home, "personal");
        cs.set_active(Tool::Claude, "work").unwrap();
        cs.set_state_mode(Tool::Claude, crate::types::StateMode::Isolated)
            .unwrap();

        let service = auth::claude::keychain_service_for_config_dir(
            &ps.profile_dir(Tool::Claude, "work"),
            &user_home,
            auth::claude::ClaudeKeychainScheme::ScopedByConfigDir,
        );
        crate::auth::secure_backend::upsert_generic_password(
            crate::auth::secure_backend::SecureBackend::SystemKeyring,
            &service,
            "tester",
            br#"{"claudeAiOauth":{"accessToken":"new","refreshToken":"new-refresh","expiresAt":2000},"account":{"email":"work@example.com"}}"#,
        )
        .unwrap();
        fs::write(
            user_home.join(".claude.json"),
            br#"{"oauthAccount":{"emailAddress":"work@example.com","organizationUuid":"org-123"}}"#,
        )
        .unwrap();

        run_in(use_args(Tool::Claude, "personal", false), &home, &user_home).unwrap();

        let stored = ps
            .read_file(Tool::Claude, "work", ".credentials.json")
            .unwrap();
        let refreshed: serde_json::Value = serde_json::from_slice(&stored).unwrap();
        assert_eq!(refreshed["claudeAiOauth"]["accessToken"], "new");

        let config = cs.load().unwrap();
        assert_eq!(config.active_for(Tool::Claude), Some("personal"));
    }

    // ---- extract_switch_identity tests ----

    #[test]
    fn identity_extracted_from_claude_oauth_account_email() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        let ps = ProfileStore::new(home);
        ps.create(Tool::Claude, "work").unwrap();
        ps.write_file(
            Tool::Claude,
            "work",
            ".credentials.json",
            br#"{"oauthToken":"tok","account":{"email":"work@example.com"}}"#,
        )
        .unwrap();

        let identity = extract_switch_identity(&ps, Tool::Claude, "work");
        assert_eq!(identity.as_deref(), Some("work@example.com"));
    }

    #[test]
    fn identity_extracted_from_claude_oauth_account_metadata() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        let ps = ProfileStore::new(home);
        ps.create(Tool::Claude, "work").unwrap();
        ps.write_file(
            Tool::Claude,
            "work",
            ".credentials.json",
            br#"{"claudeAiOauth":{"accessToken":"tok"},"oauthAccount":{"emailAddress":"team@example.com"}}"#,
        )
        .unwrap();

        let identity = extract_switch_identity(&ps, Tool::Claude, "work");
        assert_eq!(identity.as_deref(), Some("team@example.com"));
    }

    #[test]
    fn identity_none_for_api_key_profile() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        let ps = ProfileStore::new(home);
        let cs = ConfigStore::new(home);
        auth::claude::add_api_key(&ps, &cs, "work", claude_key(), None).unwrap();

        // API key JSON has no email field — should return None, not error.
        let identity = extract_switch_identity(&ps, Tool::Claude, "work");
        assert!(identity.is_none());
    }

    #[test]
    fn identity_none_when_cred_file_missing() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        let ps = ProfileStore::new(home);
        ps.create(Tool::Claude, "ghost").unwrap();
        // No credential file written.
        let identity = extract_switch_identity(&ps, Tool::Claude, "ghost");
        assert!(identity.is_none());
    }

    #[test]
    fn identity_extracted_from_codex_account_email() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        let ps = ProfileStore::new(home);
        ps.create(Tool::Codex, "work").unwrap();
        ps.write_file(
            Tool::Codex,
            "work",
            "auth.json",
            br#"{"account":{"email":"dev@example.com"}}"#,
        )
        .unwrap();

        let identity = extract_switch_identity(&ps, Tool::Codex, "work");
        assert_eq!(identity.as_deref(), Some("dev@example.com"));
    }

    #[test]
    fn decode_jwt_email_extracts_email_claim() {
        let payload = r#"{"email":"user@example.com"}"#;
        let b64 = crate::util::jwt::encode_jwt_payload_for_test(payload.as_bytes());
        let fake_jwt = format!("eyJhbGciOiJIUzI1NiJ9.{b64}.signature");
        let email = decode_jwt_email(&fake_jwt);
        assert_eq!(email.as_deref(), Some("user@example.com"));
    }

    #[test]
    fn filtered_profiles_matches_name_or_label_and_marks_active() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        let ps = ProfileStore::new(home);
        let cs = ConfigStore::new(home);
        auth::claude::add_api_key(&ps, &cs, "work", claude_key(), Some("billing".to_owned()))
            .unwrap();
        auth::claude::add_api_key(
            &ps,
            &cs,
            "personal",
            "sk-ant-api03-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB",
            None,
        )
        .unwrap();

        let config = cs.load().unwrap();
        let rows = filtered_profiles(config.profiles_for(Tool::Claude), Some("work"), "bill");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "work");
        assert!(rows[0].is_active);
        assert!(rows[0].display.contains("(billing)"));
    }

    fn setup_codex_api_key_profile(home: &Path, name: &str) {
        let ps = ProfileStore::new(home);
        let cs = ConfigStore::new(home);
        auth::codex::add_api_key(&ps, &cs, name, "sk-codex-test-key-12345", None).unwrap();
    }

    #[test]
    fn all_flag_switches_all_tools_with_profile() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&user_home).unwrap();
        setup_claude_api_key_profile(&home, "work");
        setup_codex_api_key_profile(&home, "work");
        setup_gemini_api_key_profile(&home, "work");

        run_all_in("work", None, false, false, &home, &user_home).unwrap();

        let config = ConfigStore::new(&home).load().unwrap();
        assert_eq!(config.active_for(Tool::Claude), Some("work"));
        assert_eq!(config.active_for(Tool::Codex), Some("work"));
        assert_eq!(config.active_for(Tool::Gemini), Some("work"));
    }

    #[test]
    fn all_flag_restores_live_state_when_a_later_tool_fails() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&user_home).unwrap();
        auth::claude::add_api_key(
            &ProfileStore::new(&home),
            &ConfigStore::new(&home),
            "old",
            "sk-ant-api03-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB",
            None,
        )
        .unwrap();
        setup_claude_api_key_profile(&home, "work");
        auth::codex::add_api_key(
            &ProfileStore::new(&home),
            &ConfigStore::new(&home),
            "old",
            "sk-codex-old-key-12345",
            None,
        )
        .unwrap();
        setup_codex_api_key_profile(&home, "work");
        let config_store = ConfigStore::new(&home);
        config_store.set_active(Tool::Claude, "old").unwrap();
        config_store.set_active(Tool::Codex, "old").unwrap();
        fs::remove_dir_all(ProfileStore::new(&home).profile_dir(Tool::Codex, "work")).unwrap();

        let err = run_all_in("work", None, false, false, &home, &user_home).unwrap_err();

        assert!(
            err.to_string().contains("codex"),
            "unexpected error: {err:#}"
        );
        assert!(!user_home.join(".claude").join(".credentials.json").exists());
        let config = config_store.load().unwrap();
        assert_eq!(config.active_for(Tool::Claude), Some("old"));
        assert_eq!(config.active_for(Tool::Codex), Some("old"));
    }

    #[test]
    fn all_flag_skips_tools_without_profile() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&user_home).unwrap();
        setup_claude_api_key_profile(&home, "work");
        // Only Claude has "work"

        run_all_in("work", None, false, false, &home, &user_home).unwrap();

        let config = ConfigStore::new(&home).load().unwrap();
        assert_eq!(config.active_for(Tool::Claude), Some("work"));
        assert_eq!(config.active_for(Tool::Codex), None);
        assert_eq!(config.active_for(Tool::Gemini), None);
    }

    #[test]
    fn all_flag_errors_when_no_tool_has_profile() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        std::fs::create_dir_all(&home).unwrap();

        let err = run_all_in("work", None, false, false, &home, &user_home).unwrap_err();
        assert!(
            err.to_string().contains("no tool has a profile"),
            "unexpected: {}",
            err
        );
    }

    #[test]
    fn all_flag_json_emits_machine_result_for_switched_tools() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&user_home).unwrap();
        setup_claude_api_key_profile(&home, "work");
        setup_codex_api_key_profile(&home, "work");

        run_all_in("work", None, false, true, &home, &user_home).unwrap();

        let config = ConfigStore::new(&home).load().unwrap();
        assert_eq!(config.active_for(Tool::Claude), Some("work"));
        assert_eq!(config.active_for(Tool::Codex), Some("work"));
    }

    #[test]
    fn print_switch_summary_covers_codex_bootstrap_classification() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&user_home).unwrap();

        let ps = ProfileStore::new(&home);
        let cs = ConfigStore::new(&home);
        ps.create(Tool::Codex, "work").unwrap();
        ps.write_file(
            Tool::Codex,
            "work",
            "auth.json",
            br#"{"auth_mode":"chatgpt","tokens":{"refresh_token":"rt","account_id":"acct-123"},"primaryEmail":"dev@example.com"}"#,
        )
        .unwrap();
        auth::codex::mark_imported_bootstrap(&ps, "work").unwrap();

        let profile_meta = ProfileMeta {
            added_at: chrono::Utc::now(),
            auth_method: AuthMethod::OAuth,
            credential_backend: crate::config::CredentialBackend::File,
            label: None,
        };
        cs.add_profile(Tool::Codex, "work", profile_meta.clone())
            .unwrap();

        print_switch_summary(
            &ResolvedProfileSwitch {
                tool: Tool::Codex,
                profile_name: "work".to_owned(),
                profile_meta,
                state_mode: StateMode::Isolated,
                backup_on_switch: true,
            },
            &home,
            &user_home,
        );
    }

    #[test]
    fn print_switch_summary_covers_claude_keychain_classifications() {
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "keychain");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&user_home).unwrap();

        let ps = ProfileStore::new(&home);
        let cs = ConfigStore::new(&home);
        ps.create(Tool::Claude, "work").unwrap();
        ps.write_file(
            Tool::Claude,
            "work",
            ".credentials.json",
            br#"{"claudeAiOauth":{"accessToken":"tok","refreshToken":"refresh","expiresAt":2000},"oauthAccount":{"emailAddress":"team@example.com"}}"#,
        )
        .unwrap();

        let profile_meta = ProfileMeta {
            added_at: chrono::Utc::now(),
            auth_method: AuthMethod::OAuth,
            credential_backend: crate::config::CredentialBackend::File,
            label: None,
        };
        cs.add_profile(Tool::Claude, "work", profile_meta.clone())
            .unwrap();

        {
            let _scheme = EnvVarGuard::set("AISW_CLAUDE_KEYCHAIN_SCHEME", "scoped");
            print_switch_summary(
                &ResolvedProfileSwitch {
                    tool: Tool::Claude,
                    profile_name: "work".to_owned(),
                    profile_meta: profile_meta.clone(),
                    state_mode: StateMode::Isolated,
                    backup_on_switch: false,
                },
                &home,
                &user_home,
            );
        }

        {
            let _scheme = EnvVarGuard::set("AISW_CLAUDE_KEYCHAIN_SCHEME", "unknown");
            print_switch_summary(
                &ResolvedProfileSwitch {
                    tool: Tool::Claude,
                    profile_name: "work".to_owned(),
                    profile_meta,
                    state_mode: StateMode::Shared,
                    backup_on_switch: false,
                },
                &home,
                &user_home,
            );
        }
    }

    #[test]
    fn diff_backup_ids_returns_only_new_ids() {
        let before = vec!["b".to_owned(), "a".to_owned()];
        let after = vec!["a".to_owned(), "b".to_owned(), "c".to_owned()];
        assert_eq!(diff_backup_ids(&before, &after), vec!["c".to_owned()]);
    }

    #[test]
    fn active_and_state_mode_maps_reflect_current_config() {
        let _g = crate::SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _storage = EnvVarGuard::set("AISW_CLAUDE_AUTH_STORAGE", "file");
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();

        setup_claude_api_key_profile(&home, "work");
        setup_gemini_api_key_profile(&home, "personal");
        let config_store = ConfigStore::new(&home);
        config_store
            .activate_profile(Tool::Claude, "work", Some(StateMode::Shared))
            .unwrap();

        let active = active_map(&home, &[Tool::Claude, Tool::Gemini]).unwrap();
        assert_eq!(active["claude"], "work");
        assert_eq!(active["gemini"], serde_json::Value::Null);

        let state_modes = state_mode_map(&home, &[Tool::Claude, Tool::Gemini]).unwrap();
        assert_eq!(state_modes["claude"], "shared");
        assert_eq!(state_modes["gemini"], "isolated");
    }

    #[test]
    fn backup_ids_for_returns_sorted_unique_ids() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(
            home.join("backups")
                .join("2026-01-01T00-00-00.000Z-0")
                .join("claude")
                .join("work"),
        )
        .unwrap();
        std::fs::create_dir_all(
            home.join("backups")
                .join("2026-01-02T00-00-00.000Z-0")
                .join("claude")
                .join("work"),
        )
        .unwrap();
        std::fs::create_dir_all(
            home.join("backups")
                .join("2026-01-02T00-00-00.000Z-0")
                .join("codex")
                .join("work"),
        )
        .unwrap();

        let claude_ids = backup_ids_for(&home, Some(Tool::Claude)).unwrap();
        assert_eq!(
            claude_ids,
            vec![
                "2026-01-01T00-00-00.000Z-0".to_owned(),
                "2026-01-02T00-00-00.000Z-0".to_owned()
            ]
        );

        let all_ids = backup_ids_for(&home, None).unwrap();
        assert_eq!(
            all_ids,
            vec![
                "2026-01-01T00-00-00.000Z-0".to_owned(),
                "2026-01-02T00-00-00.000Z-0".to_owned()
            ]
        );
    }

    #[test]
    fn live_match_map_returns_null_for_inactive_tools() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let user_home = tmp.path().join("uhome");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&user_home).unwrap();

        let live = live_match_map(&home, &user_home, &[Tool::Claude, Tool::Gemini]).unwrap();
        assert_eq!(live["claude"], serde_json::Value::Null);
        assert_eq!(live["gemini"], serde_json::Value::Null);
    }
}
