// Integration tests for `aisw use`.
mod common;

use common::add_fake_security_tool;
use common::assert_output_redacts_secret;
use common::TestEnv;
use predicates::str::contains;

const VALID_CLAUDE_KEY: &str = "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const VALID_CLAUDE_KEY_ALT: &str = "sk-ant-api03-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
const VALID_CODEX_KEY: &str = "sk-codex-test-key-12345";
const VALID_CODEX_KEY_ALT: &str = "sk-codex-test-key-67890";
const VALID_GEMINI_KEY: &str = "AIzatest1234567890ABCDEF";
const ANTIGRAVITY_SECRET_WORK: &str = r#"{"email":"work@example.com","token":"work-live"}"#;
const ANTIGRAVITY_SECRET_PERSONAL: &str =
    r#"{"email":"personal@example.com","token":"personal-live"}"#;

fn add_claude_profile(env: &TestEnv, name: &str) {
    env.add_fake_tool("claude", "claude 2.3.0");
    env.cmd()
        .args(["add", "claude", name, "--api-key", VALID_CLAUDE_KEY])
        .assert()
        .success();
}

fn add_gemini_profile(env: &TestEnv, name: &str) {
    env.add_fake_tool("gemini", "gemini 0.9.0");
    env.cmd()
        .args(["add", "gemini", name, "--api-key", VALID_GEMINI_KEY])
        .assert()
        .success();
}

fn add_codex_profile(env: &TestEnv, name: &str) {
    env.add_fake_tool("codex", "codex 1.0.0");
    env.cmd()
        .args(["add", "codex", name, "--api-key", VALID_CODEX_KEY])
        .assert()
        .success();
}

fn add_antigravity_api_key_profile(env: &TestEnv, name: &str) {
    env.add_fake_tool("agy", "agy 1.1.25");
    env.cmd()
        .args(["add", "antigravity", name, "--api-key", VALID_GEMINI_KEY])
        .assert()
        .success();
}

fn antigravity_live_keyring_secret_path(env: &TestEnv) -> std::path::PathBuf {
    env.fake_home
        .join("keychain")
        .join("gemini")
        .join("antigravity")
        .join("secret")
}

fn write_antigravity_live_state(
    env: &TestEnv,
    secret: &str,
    theme: &str,
    project_mode: &str,
    recent_project: &str,
) {
    let app_dir = env.fake_home.join(".gemini").join("antigravity-cli");
    let shared_dir = env.fake_home.join(".gemini").join("config");
    std::fs::create_dir_all(app_dir.join("cache")).unwrap();
    std::fs::create_dir_all(shared_dir.join("projects")).unwrap();
    std::fs::write(
        app_dir.join("settings.json"),
        format!(r#"{{"theme":"{theme}"}}"#),
    )
    .unwrap();
    std::fs::write(
        app_dir.join("cache").join("projects.json"),
        format!(r#"{{"current":"{recent_project}"}}"#),
    )
    .unwrap();
    std::fs::write(
        shared_dir.join("hooks.json"),
        format!(r#"{{"hooks":["{project_mode}"]}}"#),
    )
    .unwrap();
    std::fs::write(
        shared_dir.join("projects").join("repo.json"),
        format!(r#"{{"mode":"{project_mode}"}}"#),
    )
    .unwrap();

    let secret_path = antigravity_live_keyring_secret_path(env);
    std::fs::create_dir_all(secret_path.parent().unwrap()).unwrap();
    std::fs::write(secret_path.parent().unwrap().join("account"), "antigravity").unwrap();
    std::fs::write(secret_path, secret).unwrap();
}

fn add_antigravity_profile_from_live(
    env: &TestEnv,
    name: &str,
    secret: &str,
    theme: &str,
    project_mode: &str,
    recent_project: &str,
) {
    env.add_fake_tool("agy", "agy 1.0.0");
    write_antigravity_live_state(env, secret, theme, project_mode, recent_project);
    env.cmd()
        .args(["add", "antigravity", name, "--from-live"])
        .assert()
        .success();
}

fn write_config_json(env: &TestEnv, json: serde_json::Value) {
    std::fs::write(
        env.aisw_home.join("config.json"),
        serde_json::to_string_pretty(&json).unwrap(),
    )
    .unwrap();
}

fn write_codex_chatgpt_oauth_profile(env: &TestEnv, name: &str, imported_bootstrap: bool) {
    env.add_fake_tool("codex", "codex 1.0.0");
    let profile_dir = env.aisw_home.join("profiles").join("codex").join(name);
    std::fs::create_dir_all(&profile_dir).unwrap();
    std::fs::write(
        profile_dir.join("auth.json"),
        r#"{"auth_mode":"chatgpt","primaryEmail":"test@example.com","tokens":{"refresh_token":"refresh-token","account_id":"acc-123"},"last_refresh":"2026-07-16T00:00:00Z"}"#,
    )
    .unwrap();
    std::fs::write(
        profile_dir.join("config.toml"),
        "cli_auth_credentials_store = \"file\"\n",
    )
    .unwrap();
    if imported_bootstrap {
        std::fs::write(
            profile_dir.join(".aisw-chatgpt-bootstrap-from-live"),
            "chatgpt_from_live_bootstrap\n",
        )
        .unwrap();
    }
    write_config_json(
        env,
        serde_json::json!({
            "version": 2,
            "active": {"claude": null, "codex": null, "gemini": null},
            "profiles": {
                "claude": {},
                "codex": {
                    name: {
                        "added_at": "2026-07-16T00:00:00Z",
                        "auth_method": "o_auth",
                        "credential_backend": "file",
                        "label": null
                    }
                },
                "gemini": {}
            },
            "settings": {
                "backup_on_switch": true,
                "max_backups": 10,
                "tool_settings": {
                    "claude": {"state_mode": "isolated"},
                    "codex": {"state_mode": "isolated"}
                }
            }
        }),
    );
}

fn write_codex_personal_access_token_profile(env: &TestEnv, name: &str) {
    env.add_fake_tool("codex", "codex 1.0.0");
    let profile_dir = env.aisw_home.join("profiles").join("codex").join(name);
    std::fs::create_dir_all(&profile_dir).unwrap();
    std::fs::write(
        profile_dir.join("auth.json"),
        r#"{"agentIdentity":{"id":"agent-123"},"issuedAt":"2026-07-17T00:00:00Z"}"#,
    )
    .unwrap();
    std::fs::write(
        profile_dir.join("config.toml"),
        "cli_auth_credentials_store = \"file\"\n",
    )
    .unwrap();
    write_config_json(
        env,
        serde_json::json!({
            "version": 2,
            "active": {"claude": null, "codex": null, "gemini": null},
            "profiles": {
                "claude": {},
                "codex": {
                    name: {
                        "added_at": "2026-07-17T00:00:00Z",
                        "auth_method": "o_auth",
                        "credential_backend": "file",
                        "label": null
                    }
                },
                "gemini": {},
                "antigravity": {}
            },
            "contexts": {},
            "settings": {
                "backup_on_switch": true,
                "max_backups": 10,
                "tool_settings": {
                    "claude": {"state_mode": "isolated"},
                    "codex": {"state_mode": "isolated"}
                }
            }
        }),
    );
}

#[test]
fn use_claude_oauth_emit_env_prints_claude_config_dir() {
    let env = TestEnv::new();
    // Pre-populate an OAuth profile without going through the interactive flow.
    let profile_dir = env.aisw_home.join("profiles").join("claude").join("work");
    std::fs::create_dir_all(&profile_dir).unwrap();
    std::fs::write(
        profile_dir.join(".credentials.json"),
        r#"{"oauthToken":"tok"}"#,
    )
    .unwrap();
    let config_json = serde_json::json!({
        "version": 1,
        "active": {"claude": null, "codex": null, "gemini": null},
        "profiles": {
            "claude": {
                "work": {
                    "added_at": "2026-03-25T00:00:00Z",
                    "auth_method": "o_auth",
                    "label": null
                }
            },
            "codex": {},
            "gemini": {}
        },
        "settings": {"backup_on_switch": true, "max_backups": 10}
    });
    std::fs::write(
        env.aisw_home.join("config.json"),
        serde_json::to_string_pretty(&config_json).unwrap(),
    )
    .unwrap();

    env.cmd()
        .args(["use", "claude", "work", "--emit-env"])
        .assert()
        .success()
        .stdout(contains("export CLAUDE_CONFIG_DIR='"));
}

#[test]
fn use_claude_api_key_emit_env_prints_claude_config_dir() {
    let env = TestEnv::new();
    add_claude_profile(&env, "work");

    // API key profile should also isolate state through CLAUDE_CONFIG_DIR.
    env.cmd()
        .args(["use", "claude", "work", "--emit-env"])
        .assert()
        .success()
        .stdout(contains("export CLAUDE_CONFIG_DIR='"));
}

#[test]
#[cfg(unix)]
fn use_json_reports_non_fatal_profile_sync_warnings() {
    let env = TestEnv::new();
    env.add_fake_tool("claude", "claude 2.3.0");

    let work_dir = env.aisw_home.join("profiles").join("claude").join("work");
    let personal_dir = env
        .aisw_home
        .join("profiles")
        .join("claude")
        .join("personal");
    std::fs::create_dir_all(&work_dir).unwrap();
    std::fs::create_dir_all(&personal_dir).unwrap();

    let work_credentials = br#"{"oauthToken":"old","account":{"email":"work@example.com"}}"#;
    std::fs::write(work_dir.join(".credentials.json"), work_credentials).unwrap();
    std::fs::write(
        work_dir.join("oauth-account.json"),
        br#"{"emailAddress":"work@example.com"}"#,
    )
    .unwrap();
    std::fs::write(
        personal_dir.join(".credentials.json"),
        format!(r#"{{"apiKey":"{VALID_CLAUDE_KEY}"}}"#),
    )
    .unwrap();

    write_config_json(
        &env,
        serde_json::json!({
            "version": 2,
            "active": {"claude": "work", "codex": null, "gemini": null, "antigravity": null},
            "profiles": {
                "claude": {
                    "work": {
                        "added_at": "2026-03-25T00:00:00Z",
                        "auth_method": "o_auth",
                        "credential_backend": "file",
                        "label": null
                    },
                    "personal": {
                        "added_at": "2026-03-25T00:00:00Z",
                        "auth_method": "api_key",
                        "credential_backend": "file",
                        "label": null
                    }
                },
                "codex": {}, "gemini": {}, "antigravity": {}
            },
            "contexts": {},
            "settings": {
                "backup_on_switch": false,
                "max_backups": 10,
                "claude": {"state_mode": "shared"}
            }
        }),
    );
    std::fs::create_dir_all(env.fake_home.join(".claude")).unwrap();
    std::fs::write(
        env.fake_home.join(".claude").join(".credentials.json"),
        work_credentials,
    )
    .unwrap();
    std::fs::write(env.fake_home.join(".claude.json"), b"not-json").unwrap();

    let output = env
        .cmd()
        .env("AISW_CLAUDE_AUTH_STORAGE", "file")
        .args(["use", "claude", "personal", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["ok"], true);
    assert!(result["result"]["warnings"].is_array(), "result: {result}");
    assert_eq!(
        result["result"]["warnings"].as_array().unwrap().len(),
        1,
        "result: {result}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(result["result"]["warnings"][0]
        .as_str()
        .unwrap()
        .contains("could not sync active profile"));
    let warning = result["result"]["warnings"][0].as_str().unwrap();
    assert!(!warning.contains("oauthToken"));
    assert!(!warning.contains("old-refresh"));
}

#[test]
fn use_claude_shared_emit_env_unsets_claude_config_dir() {
    let env = TestEnv::new();
    add_claude_profile(&env, "work");

    env.cmd()
        .args([
            "use",
            "claude",
            "work",
            "--state-mode",
            "shared",
            "--emit-env",
        ])
        .assert()
        .success()
        .stdout(contains("unset CLAUDE_CONFIG_DIR"));

    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert_eq!(config["settings"]["claude"]["state_mode"], "shared");
}

#[test]
fn use_claude_applies_credentials_to_active_config_dir() {
    let env = TestEnv::new();
    add_claude_profile(&env, "work");
    let active_config_dir = env.fake_home.join("claude-isolated");
    std::fs::create_dir_all(&active_config_dir).unwrap();
    std::fs::write(
        active_config_dir.join(".credentials.json"),
        br#"{"apiKey":"stale"}"#,
    )
    .unwrap();

    env.cmd()
        .env("CLAUDE_CONFIG_DIR", &active_config_dir)
        .args(["use", "claude", "work"])
        .assert()
        .success();

    let credentials = std::fs::read_to_string(active_config_dir.join(".credentials.json"))
        .expect("active Claude config directory should contain credentials");
    assert!(credentials.contains(VALID_CLAUDE_KEY));
}

#[test]
fn use_codex_applies_credentials_to_active_codex_home() {
    let env = TestEnv::new();
    add_codex_profile(&env, "work");
    let active_codex_home = env.fake_home.join("codex-isolated");
    std::fs::create_dir_all(&active_codex_home).unwrap();
    std::fs::write(active_codex_home.join("auth.json"), br#"{"token":"stale"}"#).unwrap();

    env.cmd()
        .env("CODEX_HOME", &active_codex_home)
        .args(["use", "codex", "work"])
        .assert()
        .success();

    let credentials = std::fs::read_to_string(active_codex_home.join("auth.json"))
        .expect("active Codex home should contain credentials");
    assert!(credentials.contains(VALID_CODEX_KEY));
}

#[test]
fn use_claude_macos_oauth_isolated_mode_is_blocked_before_live_mutation() {
    let env = TestEnv::new();
    let profile_dir = env.aisw_home.join("profiles").join("claude").join("work");
    std::fs::create_dir_all(&profile_dir).unwrap();
    std::fs::write(
        profile_dir.join(".credentials.json"),
        r#"{"oauthToken":"tok"}"#,
    )
    .unwrap();
    write_config_json(
        &env,
        serde_json::json!({
            "version": 2,
            "active": {"claude": null, "codex": null, "gemini": null},
            "profiles": {
                "claude": {
                    "work": {
                        "added_at": "2026-07-16T00:00:00Z",
                        "auth_method": "o_auth",
                        "credential_backend": "file",
                        "label": null
                    }
                },
                "codex": {},
                "gemini": {}
            },
            "settings": {
                "backup_on_switch": true,
                "max_backups": 10,
                "tool_settings": {
                    "claude": {"state_mode": "isolated"},
                    "codex": {"state_mode": "isolated"}
                }
            }
        }),
    );
    let live_path = env.fake_home.join(".claude").join(".credentials.json");
    std::fs::create_dir_all(live_path.parent().unwrap()).unwrap();
    std::fs::write(&live_path, r#"{"sentinel":"keep"}"#).unwrap();

    env.cmd()
        .env("AISW_TEST_CLAUDE_PLATFORM", "macos")
        .env("AISW_CLAUDE_AUTH_STORAGE", "keychain")
        .env("AISW_CLAUDE_KEYCHAIN_SCHEME", "shared")
        .args(["use", "claude", "work", "--state-mode", "isolated"])
        .assert()
        .failure()
        .stderr(contains("expected upstream limitation"))
        .stderr(contains("state-mode shared"));

    assert_eq!(
        std::fs::read_to_string(&live_path).unwrap(),
        r#"{"sentinel":"keep"}"#
    );
    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert!(config["active"]["claude"].is_null());
    assert!(config["settings"]["claude"]["state_mode"].is_null());
}

#[test]
fn use_claude_macos_oauth_shared_mode_still_succeeds() {
    let env = TestEnv::new();
    let profile_dir = env.aisw_home.join("profiles").join("claude").join("work");
    std::fs::create_dir_all(&profile_dir).unwrap();
    std::fs::write(
        profile_dir.join(".credentials.json"),
        r#"{"oauthToken":"tok"}"#,
    )
    .unwrap();
    write_config_json(
        &env,
        serde_json::json!({
            "version": 2,
            "active": {"claude": null, "codex": null, "gemini": null},
            "profiles": {
                "claude": {
                    "work": {
                        "added_at": "2026-07-16T00:00:00Z",
                        "auth_method": "o_auth",
                        "credential_backend": "file",
                        "label": null
                    }
                },
                "codex": {},
                "gemini": {}
            },
            "settings": {
                "backup_on_switch": true,
                "max_backups": 10,
                "tool_settings": {
                    "claude": {"state_mode": "isolated"},
                    "codex": {"state_mode": "isolated"}
                }
            }
        }),
    );

    env.cmd()
        .env("AISW_TEST_CLAUDE_PLATFORM", "macos")
        .env("AISW_CLAUDE_AUTH_STORAGE", "keychain")
        .env("AISW_CLAUDE_KEYCHAIN_SCHEME", "shared")
        .args([
            "use",
            "claude",
            "work",
            "--state-mode",
            "shared",
            "--emit-env",
        ])
        .assert()
        .success()
        .stdout(contains("unset CLAUDE_CONFIG_DIR"));
}

#[test]
fn use_nonexistent_profile_fails() {
    TestEnv::new()
        .cmd()
        .args(["use", "claude", "ghost", "--emit-env"])
        .assert()
        .failure()
        .stderr(contains("not found"));
}

#[test]
fn use_without_profile_in_non_interactive_mode_fails_clearly() {
    let env = TestEnv::new();
    add_claude_profile(&env, "work");

    env.cmd()
        .args(["--non-interactive", "use", "claude"])
        .assert()
        .failure()
        .stderr(contains("requires a profile name in non-interactive mode"))
        .stderr(contains("aisw use claude <profile>"));
}

#[test]
fn use_without_profile_in_non_tty_fails_clearly() {
    let env = TestEnv::new();
    add_claude_profile(&env, "work");

    env.cmd()
        .args(["use", "claude"])
        .assert()
        .failure()
        .stderr(contains("requires an interactive TTY"))
        .stderr(contains("aisw use claude <profile>"));
}

#[test]
fn use_updates_active_profile_in_config() {
    let env = TestEnv::new();
    add_claude_profile(&env, "work");

    env.cmd()
        .args(["use", "claude", "work", "--emit-env"])
        .assert()
        .success();

    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert_eq!(config["active"]["claude"], "work");
}

#[test]
fn use_creates_backup_in_backups_dir() {
    let env = TestEnv::new();
    add_claude_profile(&env, "work");

    env.cmd()
        .args(["use", "claude", "work", "--emit-env"])
        .assert()
        .success();

    // backups/ should have been created with at least one entry.
    let backups_dir = env.home_file("backups");
    assert!(
        backups_dir.exists(),
        "backups dir should exist after switch"
    );
    let entries: Vec<_> = std::fs::read_dir(&backups_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .collect();
    assert!(!entries.is_empty(), "at least one backup expected");
}

#[test]
fn use_gemini_api_key_rewrites_gemini_env() {
    let env = TestEnv::new();
    add_gemini_profile(&env, "work");

    env.cmd().args(["use", "gemini", "work"]).assert().success();

    // ~/.gemini/.env (inside fake_home) should be written.
    let gemini_env = env.fake_home.join(".gemini").join(".env");
    assert!(gemini_env.exists(), "~/.gemini/.env should be written");
    let contents = std::fs::read_to_string(&gemini_env).unwrap();
    assert!(contents.contains("GEMINI_API_KEY="));
}

#[test]
fn use_gemini_api_key_emit_env_prints_gemini_key() {
    let env = TestEnv::new();
    add_gemini_profile(&env, "work");

    env.cmd()
        .args(["use", "gemini", "work", "--emit-env"])
        .assert()
        .success()
        .stdout(contains("export GEMINI_API_KEY='"));
}

#[test]
fn use_antigravity_api_key_selects_provider_and_emits_key() {
    let env = TestEnv::new();
    add_antigravity_api_key_profile(&env, "work");

    env.cmd()
        .args(["use", "antigravity", "work", "--emit-env"])
        .assert()
        .success()
        .stdout(contains("export GEMINI_API_KEY='"));

    env.cmd()
        .env("GEMINI_API_KEY", VALID_GEMINI_KEY)
        .args(["use", "antigravity", "work"])
        .assert()
        .success();
    let settings = std::fs::read_to_string(
        env.fake_home
            .join(".gemini")
            .join("antigravity-cli")
            .join("settings.json"),
    )
    .unwrap();
    let settings: serde_json::Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(settings["modelProvider"], "gemini");
}

#[test]
fn use_gemini_oauth_emit_env_unsets_gemini_key() {
    let env = TestEnv::new();
    env.add_fake_tool("gemini", "gemini 0.9.0");

    let profile_dir = env.aisw_home.join("profiles").join("gemini").join("work");
    std::fs::create_dir_all(&profile_dir).unwrap();
    std::fs::write(profile_dir.join("oauth_creds.json"), r#"{"token":"tok"}"#).unwrap();
    let config_json = serde_json::json!({
        "version": 1,
        "active": {"claude": null, "codex": null, "gemini": null},
        "profiles": {
            "claude": {},
            "codex": {},
            "gemini": {
                "work": {
                    "added_at": "2026-03-25T00:00:00Z",
                    "auth_method": "o_auth",
                    "label": null
                }
            }
        },
        "settings": {"backup_on_switch": true, "max_backups": 10}
    });
    std::fs::write(
        env.aisw_home.join("config.json"),
        serde_json::to_string_pretty(&config_json).unwrap(),
    )
    .unwrap();

    env.cmd()
        .args(["use", "gemini", "work", "--emit-env"])
        .assert()
        .success()
        .stdout(contains("unset GEMINI_API_KEY"));
}

#[test]
fn use_codex_oauth_emit_env_quotes_path_with_shell_chars() {
    let env = TestEnv::new();
    env.add_fake_tool("codex", "codex 1.0.0");

    let profile_dir = env.aisw_home.join("profiles").join("codex").join("work");
    std::fs::create_dir_all(&profile_dir).unwrap();
    std::fs::write(profile_dir.join("auth.json"), r#"{"token":"tok"}"#).unwrap();
    std::fs::write(
        profile_dir.join("config.toml"),
        "cli_auth_credentials_store = \"file\"\n",
    )
    .unwrap();
    let config_json = serde_json::json!({
        "version": 1,
        "active": {"claude": null, "codex": null, "gemini": null},
        "profiles": {
            "claude": {},
            "codex": {
                "work": {
                    "added_at": "2026-03-25T00:00:00Z",
                    "auth_method": "o_auth",
                    "label": null
                }
            },
            "gemini": {}
        },
        "settings": {"backup_on_switch": true, "max_backups": 10}
    });
    std::fs::write(
        env.aisw_home.join("config.json"),
        serde_json::to_string_pretty(&config_json).unwrap(),
    )
    .unwrap();

    env.cmd()
        .args(["use", "codex", "work", "--emit-env"])
        .assert()
        .success()
        .stdout(contains("export CODEX_HOME='"))
        .stdout(contains("/profiles/codex/work'"));
}

#[test]
fn use_codex_shared_emit_env_unsets_codex_home() {
    let env = TestEnv::new();
    add_codex_profile(&env, "work");

    env.cmd()
        .args([
            "use",
            "codex",
            "work",
            "--state-mode",
            "shared",
            "--emit-env",
        ])
        .assert()
        .success()
        .stdout(contains("unset CODEX_HOME"));

    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert_eq!(config["settings"]["codex"]["state_mode"], "shared");
}

#[test]
fn use_codex_chatgpt_shared_mode_is_blocked_before_live_mutation() {
    let env = TestEnv::new();
    write_codex_chatgpt_oauth_profile(&env, "work", false);
    let live_dir = env.fake_home.join(".codex");
    std::fs::create_dir_all(&live_dir).unwrap();
    std::fs::write(live_dir.join("auth.json"), r#"{"sentinel":"keep"}"#).unwrap();

    env.cmd()
        .args(["use", "codex", "work", "--state-mode", "shared"])
        .assert()
        .failure()
        .stderr(contains("expected upstream limitation"))
        .stderr(contains("state-mode isolated"));

    assert_eq!(
        std::fs::read_to_string(live_dir.join("auth.json")).unwrap(),
        r#"{"sentinel":"keep"}"#
    );
    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert!(config["active"]["codex"].is_null());
    assert!(config["settings"]["codex"]["state_mode"].is_null());
}

#[test]
fn use_codex_imported_chatgpt_shared_mode_mentions_bootstrap_remediation() {
    let env = TestEnv::new();
    write_codex_chatgpt_oauth_profile(&env, "bootstrap", true);

    env.cmd()
        .args(["use", "codex", "bootstrap", "--state-mode", "shared"])
        .assert()
        .failure()
        .stderr(contains("bootstrap session"))
        .stderr(contains("profile-owned CODEX_HOME"));
}

#[test]
fn use_codex_personal_access_token_shared_mode_is_allowed() {
    let env = TestEnv::new();
    write_codex_personal_access_token_profile(&env, "pat");

    env.cmd()
        .args(["use", "codex", "pat", "--state-mode", "shared"])
        .assert()
        .success()
        .stdout(contains("Codex CLI"))
        .stdout(contains("Personal access token"));

    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert_eq!(config["active"]["codex"], "pat");
    assert_eq!(config["settings"]["codex"]["state_mode"], "shared");
}

#[test]
fn use_without_emit_env_prints_switched_message() {
    let env = TestEnv::new();
    add_claude_profile(&env, "work");

    env.cmd()
        .args(["use", "claude", "work"])
        .assert()
        .success()
        .stdout(contains("Claude Code"))
        .stdout(contains("work"))
        .stdout(contains("Auth"))
        .stdout(contains("api-key"))
        .stdout(contains("Next"))
        .stdout(contains("aisw status"));

    let live = env.fake_home.join(".claude").join(".credentials.json");
    assert!(live.exists(), "live Claude credentials should be written");
}

#[test]
fn use_prints_switched_without_shell_env_matching() {
    let env = TestEnv::new();
    add_claude_profile(&env, "work");

    env.cmd()
        .args(["use", "claude", "work"])
        .assert()
        .success()
        .stdout(contains("Claude Code"))
        .stdout(contains("work"))
        .stdout(contains("Auth"))
        .stdout(contains("api-key"))
        .stdout(contains("Next"))
        .stdout(contains("aisw status"));
}

#[test]
fn use_codex_writes_live_auth_files() {
    let env = TestEnv::new();
    env.add_fake_tool("codex", "codex 1.0.0");
    std::fs::create_dir_all(env.fake_home.join(".codex")).unwrap();
    std::fs::write(
        env.fake_home.join(".codex").join("config.toml"),
        "model = \"gpt-5.4\"\n",
    )
    .unwrap();

    env.cmd()
        .args(["add", "codex", "work", "--api-key", VALID_CODEX_KEY])
        .assert()
        .success();

    env.cmd().args(["use", "codex", "work"]).assert().success();

    assert!(env.fake_home.join(".codex").join("auth.json").exists());
    let config = std::fs::read_to_string(env.fake_home.join(".codex").join("config.toml")).unwrap();
    assert!(config.contains("model = \"gpt-5.4\""));
    assert!(config.contains("cli_auth_credentials_store = \"file\""));
}

#[test]
fn use_codex_shared_mode_preserves_existing_shared_session_files() {
    let env = TestEnv::new();
    env.add_fake_tool("codex", "codex 1.0.0");
    let sessions_dir = env
        .fake_home
        .join(".codex")
        .join("sessions")
        .join("2026")
        .join("03")
        .join("30");
    std::fs::create_dir_all(&sessions_dir).unwrap();
    let sentinel = sessions_dir.join("existing-session.jsonl");
    std::fs::write(&sentinel, "session").unwrap();

    env.cmd()
        .args(["add", "codex", "work", "--api-key", VALID_CODEX_KEY])
        .assert()
        .success();

    env.cmd()
        .args(["use", "codex", "work", "--state-mode", "shared"])
        .assert()
        .success()
        .stdout(contains("State mode"))
        .stdout(contains("shared"));

    assert_eq!(std::fs::read_to_string(&sentinel).unwrap(), "session");
}

#[test]
fn use_claude_shared_mode_preserves_existing_shared_files() {
    let env = TestEnv::new();
    add_claude_profile(&env, "work");
    let claude_dir = env.fake_home.join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    let sentinel = claude_dir.join("workspace-state.json");
    std::fs::write(&sentinel, "shared").unwrap();

    env.cmd()
        .args(["use", "claude", "work", "--state-mode", "shared"])
        .assert()
        .success()
        .stdout(contains("State mode"))
        .stdout(contains("shared"));

    assert_eq!(std::fs::read_to_string(&sentinel).unwrap(), "shared");
}

#[test]
fn use_state_mode_is_rejected_for_unsupported_tools() {
    let env = TestEnv::new();
    add_gemini_profile(&env, "work");

    env.cmd()
        .args(["use", "gemini", "work", "--state-mode", "shared"])
        .assert()
        .failure()
        .stderr(contains("currently supported only for claude and codex"));

    add_antigravity_profile_from_live(
        &env,
        "antigravity-work",
        ANTIGRAVITY_SECRET_WORK,
        "terminal",
        "plan",
        "repo",
    );
    env.cmd()
        .args([
            "use",
            "antigravity",
            "antigravity-work",
            "--state-mode",
            "shared",
        ])
        .assert()
        .failure()
        .stderr(contains("currently supported only for claude and codex"));
}

#[test]
fn failed_codex_switch_does_not_advance_active_profile_when_first_write_fails() {
    let env = TestEnv::new();
    env.add_fake_tool("codex", "codex 1.0.0");

    env.cmd()
        .args(["add", "codex", "old", "--api-key", VALID_CODEX_KEY])
        .assert()
        .success();
    env.cmd()
        .args(["add", "codex", "new", "--api-key", VALID_CODEX_KEY_ALT])
        .assert()
        .success();
    env.cmd().args(["use", "codex", "old"]).assert().success();

    let auth_path = env.fake_home.join(".codex").join("auth.json");
    let config_path = env.fake_home.join(".codex").join("config.toml");
    let auth_before = std::fs::read(&auth_path).unwrap();
    let config_before = std::fs::read(&config_path).unwrap();

    env.cmd()
        .env("AISW_FAULT_INJECTION", "live_apply.commit_write:1")
        .args(["use", "codex", "new"])
        .assert()
        .failure()
        .stderr(contains("injected live-apply failure"));

    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert_eq!(config["active"]["codex"], "old");
    assert_eq!(std::fs::read(&auth_path).unwrap(), auth_before);
    assert_eq!(std::fs::read(&config_path).unwrap(), config_before);
}

#[test]
fn failed_codex_switch_rolls_back_partial_live_writes() {
    let env = TestEnv::new();
    env.add_fake_tool("codex", "codex 1.0.0");

    env.cmd()
        .args(["add", "codex", "old", "--api-key", VALID_CODEX_KEY])
        .assert()
        .success();
    env.cmd()
        .args(["add", "codex", "new", "--api-key", VALID_CODEX_KEY_ALT])
        .assert()
        .success();
    env.cmd().args(["use", "codex", "old"]).assert().success();

    let auth_path = env.fake_home.join(".codex").join("auth.json");
    let config_path = env.fake_home.join(".codex").join("config.toml");
    let auth_before = std::fs::read(&auth_path).unwrap();
    let config_before = std::fs::read(&config_path).unwrap();

    env.cmd()
        .env("AISW_FAULT_INJECTION", "live_apply.commit_write:2")
        .args(["use", "codex", "new"])
        .assert()
        .failure()
        .stderr(contains("injected live-apply failure"));

    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert_eq!(config["active"]["codex"], "old");
    assert_eq!(std::fs::read(&auth_path).unwrap(), auth_before);
    assert_eq!(std::fs::read(&config_path).unwrap(), config_before);
}

#[test]
fn failed_claude_switch_does_not_advance_active_profile_or_live_credentials() {
    let env = TestEnv::new();
    env.add_fake_tool("claude", "claude 2.3.0");

    env.cmd()
        .args(["add", "claude", "old", "--api-key", VALID_CLAUDE_KEY])
        .assert()
        .success();
    env.cmd()
        .args(["add", "claude", "new", "--api-key", VALID_CLAUDE_KEY_ALT])
        .assert()
        .success();
    env.cmd().args(["use", "claude", "old"]).assert().success();

    let live_path = env.fake_home.join(".claude").join(".credentials.json");
    let live_before = std::fs::read(&live_path).unwrap();

    env.cmd()
        .env("AISW_FAULT_INJECTION", "live_apply.commit_write:1")
        .args(["use", "claude", "new"])
        .assert()
        .failure()
        .stderr(contains("injected live-apply failure"));

    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert_eq!(config["active"]["claude"], "old");
    assert_eq!(std::fs::read(&live_path).unwrap(), live_before);
}

#[test]
fn failed_gemini_oauth_switch_rolls_back_partial_live_writes() {
    let env = TestEnv::new();

    let old_dir = env.aisw_home.join("profiles").join("gemini").join("old");
    let new_dir = env.aisw_home.join("profiles").join("gemini").join("new");
    std::fs::create_dir_all(&old_dir).unwrap();
    std::fs::create_dir_all(&new_dir).unwrap();
    std::fs::write(old_dir.join("oauth_creds.json"), r#"{"token":"old"}"#).unwrap();
    std::fs::write(old_dir.join("state.json"), r#"{"account":"old"}"#).unwrap();
    std::fs::write(new_dir.join("oauth_creds.json"), r#"{"token":"new"}"#).unwrap();
    std::fs::write(new_dir.join("state.json"), r#"{"account":"new"}"#).unwrap();

    write_config_json(
        &env,
        serde_json::json!({
            "version": 1,
            "active": {"claude": null, "codex": null, "gemini": null},
            "profiles": {
                "claude": {},
                "codex": {},
                "gemini": {
                    "old": {
                        "added_at": "2026-03-25T00:00:00Z",
                        "auth_method": "o_auth",
                        "label": null
                    },
                    "new": {
                        "added_at": "2026-03-25T00:00:00Z",
                        "auth_method": "o_auth",
                        "label": null
                    }
                }
            },
            "settings": {"backup_on_switch": true, "max_backups": 10}
        }),
    );

    env.cmd().args(["use", "gemini", "old"]).assert().success();

    let gemini_dir = env.fake_home.join(".gemini");
    let oauth_before = std::fs::read(gemini_dir.join("oauth_creds.json")).unwrap();
    let state_before = std::fs::read(gemini_dir.join("state.json")).unwrap();

    env.cmd()
        .env("AISW_FAULT_INJECTION", "live_apply.commit_write:2")
        .args(["use", "gemini", "new"])
        .assert()
        .failure()
        .stderr(contains("injected live-apply failure"));

    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert_eq!(config["active"]["gemini"], "old");
    assert_eq!(
        std::fs::read(gemini_dir.join("oauth_creds.json")).unwrap(),
        oauth_before
    );
    assert_eq!(
        std::fs::read(gemini_dir.join("state.json")).unwrap(),
        state_before
    );
}

#[test]
fn use_gemini_oauth_removes_stale_live_files() {
    let env = TestEnv::new();

    let work_dir = env.aisw_home.join("profiles").join("gemini").join("work");
    std::fs::create_dir_all(&work_dir).unwrap();
    std::fs::write(work_dir.join("oauth_creds.json"), r#"{"token":"work"}"#).unwrap();
    std::fs::write(work_dir.join("settings.json"), r#"{"account":"work"}"#).unwrap();

    write_config_json(
        &env,
        serde_json::json!({
            "version": 1,
            "active": {"claude": null, "codex": null, "gemini": null},
            "profiles": {
                "claude": {},
                "codex": {},
                "gemini": {
                    "work": {
                        "added_at": "2026-03-25T00:00:00Z",
                        "auth_method": "o_auth",
                        "label": null
                    }
                }
            },
            "settings": {"backup_on_switch": true, "max_backups": 10}
        }),
    );

    let gemini_dir = env.fake_home.join(".gemini");
    std::fs::create_dir_all(&gemini_dir).unwrap();
    std::fs::write(gemini_dir.join("oauth_creds.json"), r#"{"token":"old"}"#).unwrap();
    std::fs::write(gemini_dir.join("settings.json"), r#"{"account":"old"}"#).unwrap();
    std::fs::write(gemini_dir.join("stale.json"), br#"{"stale":true}"#).unwrap();

    env.cmd()
        .args(["use", "gemini", "work"])
        .assert()
        .success()
        .stdout(contains("Gemini CLI"))
        .stdout(contains("Active profile updated"));

    assert_eq!(
        std::fs::read_to_string(gemini_dir.join("oauth_creds.json")).unwrap(),
        r#"{"token":"work"}"#
    );
    let settings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(gemini_dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(settings["account"], "work");
    assert_eq!(
        settings.pointer("/security/auth/selectedType").unwrap(),
        "oauth-personal"
    );
    assert!(!gemini_dir.join("stale.json").exists());
}

#[test]
fn use_antigravity_restores_credentials_and_preserves_global_state() {
    let env = TestEnv::new();
    add_antigravity_profile_from_live(
        &env,
        "work",
        ANTIGRAVITY_SECRET_WORK,
        "terminal",
        "plan",
        "repo",
    );

    write_antigravity_live_state(&env, ANTIGRAVITY_SECRET_PERSONAL, "light", "chat", "other");
    std::fs::write(
        env.fake_home
            .join(".gemini")
            .join("antigravity-cli")
            .join("stale.json"),
        br#"{"stale":true}"#,
    )
    .unwrap();

    env.cmd()
        .args(["use", "antigravity", "work"])
        .assert()
        .success()
        .stdout(contains("Antigravity CLI"))
        .stdout(contains("Active profile updated"));

    assert_eq!(
        std::fs::read_to_string(antigravity_live_keyring_secret_path(&env)).unwrap(),
        ANTIGRAVITY_SECRET_WORK
    );
    assert_eq!(
        std::fs::read_to_string(
            env.fake_home
                .join(".gemini")
                .join("antigravity-cli")
                .join("settings.json")
        )
        .unwrap(),
        r#"{"theme":"light"}"#
    );
    assert_eq!(
        std::fs::read_to_string(
            env.fake_home
                .join(".gemini")
                .join("config")
                .join("projects")
                .join("repo.json")
        )
        .unwrap(),
        r#"{"mode":"chat"}"#
    );
    assert!(env
        .fake_home
        .join(".gemini")
        .join("antigravity-cli")
        .join("stale.json")
        .exists());

    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert_eq!(config["active"]["antigravity"], "work");
}

#[test]
fn failed_antigravity_switch_rolls_back_partial_live_writes() {
    let env = TestEnv::new();
    add_antigravity_profile_from_live(
        &env,
        "old",
        ANTIGRAVITY_SECRET_WORK,
        "terminal",
        "plan",
        "repo",
    );
    add_antigravity_profile_from_live(
        &env,
        "new",
        ANTIGRAVITY_SECRET_PERSONAL,
        "light",
        "chat",
        "other",
    );
    env.cmd()
        .args(["use", "antigravity", "old"])
        .assert()
        .success();

    let settings_path = env
        .fake_home
        .join(".gemini")
        .join("antigravity-cli")
        .join("settings.json");
    let hooks_path = env
        .fake_home
        .join(".gemini")
        .join("config")
        .join("hooks.json");
    let keyring_path = antigravity_live_keyring_secret_path(&env);
    std::fs::write(
        &settings_path,
        br#"{"theme":"light","modelProvider":"gemini"}"#,
    )
    .unwrap();
    let settings_before = std::fs::read(&settings_path).unwrap();
    let hooks_before = std::fs::read(&hooks_path).unwrap();
    let keyring_before = std::fs::read(&keyring_path).unwrap();

    env.cmd()
        .env("AISW_FAULT_INJECTION", "live_apply.commit_write:1")
        .args(["use", "antigravity", "new"])
        .assert()
        .failure()
        .stderr(contains("injected live-apply failure"));

    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert_eq!(config["active"]["antigravity"], "old");
    assert_eq!(std::fs::read(&settings_path).unwrap(), settings_before);
    assert_eq!(std::fs::read(&hooks_path).unwrap(), hooks_before);
    assert_eq!(std::fs::read(&keyring_path).unwrap(), keyring_before);
}

#[test]
fn use_quiet_suppresses_human_summary_output() {
    let env = TestEnv::new();
    add_claude_profile(&env, "work");

    let output = env.output(&["--quiet", "use", "claude", "work"]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.trim().is_empty(),
        "expected quiet use to be silent: {stdout}"
    );
}

#[test]
fn use_claude_writes_keychain_when_keychain_backend_selected() {
    let env = TestEnv::new();
    add_fake_security_tool(&env);
    add_claude_profile(&env, "work");

    env.cmd()
        .env("AISW_CLAUDE_AUTH_STORAGE", "keychain")
        .env("AISW_CLAUDE_KEYCHAIN_SCHEME", "shared")
        .env("AISW_SECURITY_BIN", env.bin_dir.join("security"))
        .env("USER", "tester")
        .args(["use", "claude", "work"])
        .assert()
        .success();

    let stored = std::fs::read(env.home_file("profiles/claude/work/.credentials.json")).unwrap();
    let live = std::fs::read(
        env.fake_home
            .join("keychain")
            .join("Claude Code-credentials")
            .join("tester")
            .join("secret"),
    )
    .unwrap();
    assert_eq!(live, stored);
}

#[test]
fn use_claude_decodes_hex_wrapped_credentials_before_writing_live_state() {
    let env = TestEnv::new();
    env.add_fake_tool("claude", "claude 2.3.0");

    let profile_dir = env.aisw_home.join("profiles").join("claude").join("work");
    std::fs::create_dir_all(&profile_dir).unwrap();
    std::fs::write(
        profile_dir.join(".credentials.json"),
        b"7b226f61757468546f6b656e223a22746f6b227d",
    )
    .unwrap();

    write_config_json(
        &env,
        serde_json::json!({
            "version": 1,
            "active": {"claude": null, "codex": null, "gemini": null},
            "profiles": {
                "claude": {
                    "work": {
                        "added_at": "2026-03-25T00:00:00Z",
                        "auth_method": "o_auth",
                        "credential_backend": "file",
                        "label": null
                    }
                },
                "codex": {},
                "gemini": {}
            },
            "settings": {"backup_on_switch": true, "max_backups": 10}
        }),
    );

    env.cmd().args(["use", "claude", "work"]).assert().success();

    let live =
        std::fs::read_to_string(env.fake_home.join(".claude").join(".credentials.json")).unwrap();
    let live_json: serde_json::Value = serde_json::from_str(&live).unwrap();
    assert_eq!(live_json["oauthToken"], "tok");
}

#[test]
fn failing_claude_use_does_not_leak_api_key() {
    let env = TestEnv::new();
    add_claude_profile(&env, "work");

    let live_dir = env.fake_home.join(".claude");
    std::fs::create_dir_all(&live_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&live_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    }

    let output = env.output(&["use", "claude", "work"]);
    assert!(!output.status.success(), "use should fail");
    assert_output_redacts_secret(&output, VALID_CLAUDE_KEY);
}

#[test]
fn failing_codex_use_does_not_leak_api_key() {
    let env = TestEnv::new();
    add_codex_profile(&env, "work");

    let live_dir = env.fake_home.join(".codex");
    std::fs::create_dir_all(&live_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&live_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    }

    let output = env.output(&["use", "codex", "work"]);
    assert!(!output.status.success(), "use should fail");
    assert_output_redacts_secret(&output, VALID_CODEX_KEY);
}

#[test]
fn failing_gemini_use_does_not_leak_api_key() {
    let env = TestEnv::new();
    add_gemini_profile(&env, "work");

    let live_dir = env.fake_home.join(".gemini");
    std::fs::create_dir_all(&live_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&live_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    }

    let output = env.output(&["use", "gemini", "work"]);
    assert!(!output.status.success(), "use should fail");
    assert_output_redacts_secret(&output, VALID_GEMINI_KEY);
}

// Headless Linux: agy keeps its token in a file when the Go keyring has no
// default Secret Service collection. aisw must capture and switch that file.
#[test]
fn antigravity_from_live_and_use_work_through_agy_token_file_without_keyring() {
    let env = TestEnv::new();
    env.add_fake_tool("agy", "agy 1.0.0");
    let token_file = env
        .fake_home
        .join(".gemini")
        .join("antigravity-cli")
        .join("antigravity-oauth-token");
    std::fs::create_dir_all(token_file.parent().unwrap()).unwrap();

    for (name, secret) in [
        ("work", ANTIGRAVITY_SECRET_WORK),
        ("personal", ANTIGRAVITY_SECRET_PERSONAL),
    ] {
        std::fs::write(&token_file, secret).unwrap();
        env.cmd()
            .env("AISW_GO_KEYRING_TEST_UNAVAILABLE", "1")
            .args(["add", "antigravity", name, "--from-live"])
            .assert()
            .success();
    }

    let live = || -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(&token_file).unwrap()).unwrap()
    };
    let expected = |secret: &str| -> serde_json::Value { serde_json::from_str(secret).unwrap() };

    env.cmd()
        .env("AISW_GO_KEYRING_TEST_UNAVAILABLE", "1")
        .args(["use", "antigravity", "work"])
        .assert()
        .success();
    assert_eq!(live(), expected(ANTIGRAVITY_SECRET_WORK));

    env.cmd()
        .env("AISW_GO_KEYRING_TEST_UNAVAILABLE", "1")
        .args(["use", "antigravity", "personal"])
        .assert()
        .success();
    assert_eq!(live(), expected(ANTIGRAVITY_SECRET_PERSONAL));
    env.assert_file_is_600(&token_file);
}

#[test]
fn antigravity_from_live_without_keyring_or_token_file_explains_why() {
    let env = TestEnv::new();
    env.add_fake_tool("agy", "agy 1.0.0");

    env.cmd()
        .env("AISW_GO_KEYRING_TEST_UNAVAILABLE", "1")
        .args(["add", "antigravity", "work", "--from-live"])
        .assert()
        .failure()
        .stderr(contains("agy's token file"))
        .stderr(contains("system keyring could not be read"));
}

#[test]
fn codex_keyring_isolated_exports_prepare_the_selected_runtime() {
    for route in ["single", "all", "context"] {
        let env = TestEnv::new();
        env.add_fake_tool("codex", "codex-cli 0.177.1");
        for (name, key) in [("old", VALID_CODEX_KEY), ("work", VALID_CODEX_KEY_ALT)] {
            env.cmd()
                .args([
                    "add",
                    "codex",
                    name,
                    "--api-key",
                    key,
                    "--credential-backend",
                    "system-keyring",
                ])
                .assert()
                .success();
        }
        env.cmd()
            .args(["context", "create", "work", "--codex", "work"])
            .assert()
            .success();
        let previous = env.aisw_home.join("profiles/codex/old");
        let selected = env.aisw_home.join("profiles/codex/work");
        std::fs::write(
            previous.join("auth.json"),
            br#"{"OPENAI_API_KEY":"previous-runtime"}"#,
        )
        .unwrap();
        std::fs::write(selected.join("sentinel"), "preserve runtime").unwrap();
        let arguments: &[&str] = match route {
            "single" => &["use", "codex", "work", "--emit-env"],
            "all" => &["use", "--all", "--profile", "work", "--emit-env"],
            _ => &["context", "use", "work", "--emit-env"],
        };
        env.cmd()
            .env("CODEX_HOME", &previous)
            .args(arguments)
            .assert()
            .success();
        let actual: serde_json::Value = serde_json::from_slice(
            &std::fs::read(selected.join("auth.json"))
                .expect("selected isolated runtime must be usable"),
        )
        .unwrap();
        assert_eq!(actual["OPENAI_API_KEY"], VALID_CODEX_KEY_ALT);
        assert_eq!(
            std::fs::read(previous.join("auth.json")).unwrap(),
            br#"{"OPENAI_API_KEY":"previous-runtime"}"#
        );
        assert_eq!(
            std::fs::read_to_string(selected.join("sentinel")).unwrap(),
            "preserve runtime"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(selected.join("auth.json"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }
}

#[test]
fn codex_keyring_failed_export_restores_runtime_without_emitting() {
    for route in ["single", "all", "context"] {
        let env = TestEnv::new();
        env.add_fake_tool("codex", "codex-cli 0.177.1");
        env.cmd()
            .args([
                "add",
                "codex",
                "work",
                "--api-key",
                VALID_CODEX_KEY,
                "--credential-backend",
                "system-keyring",
            ])
            .assert()
            .success();
        env.cmd()
            .args(["context", "create", "work", "--codex", "work"])
            .assert()
            .success();
        let selected = env.aisw_home.join("profiles/codex/work");
        let before_config = std::fs::read(selected.join("config.toml")).unwrap();
        std::fs::create_dir(env.aisw_home.join("config.json.tmp")).unwrap();
        let arguments: &[&str] = match route {
            "single" => &["use", "codex", "work", "--emit-env"],
            "all" => &["use", "--all", "--profile", "work", "--emit-env"],
            _ => &["context", "use", "work", "--emit-env"],
        };
        let output = env.cmd().args(arguments).output().unwrap();
        assert!(!output.status.success());
        assert!(
            output.stdout.is_empty(),
            "failed activation must not change the parent shell"
        );
        assert!(!selected.join("auth.json").exists());
        assert_eq!(
            std::fs::read(selected.join("config.toml")).unwrap(),
            before_config
        );
    }
}

#[test]
fn codex_runtime_preparation_preserves_config_and_secure_backups() {
    let env = TestEnv::new();
    env.add_fake_tool("codex", "codex-cli 0.177.1");
    env.cmd()
        .args([
            "add",
            "codex",
            "work",
            "--api-key",
            VALID_CODEX_KEY,
            "--credential-backend",
            "system-keyring",
        ])
        .assert()
        .success();
    let selected = env.aisw_home.join("profiles/codex/work");
    let custom = "# keep this comment\n[features]\nweb_search = true\n";
    std::fs::write(selected.join("config.toml"), custom).unwrap();
    for _ in 0..2 {
        env.cmd()
            .args(["use", "codex", "work", "--emit-env"])
            .assert()
            .success();
    }
    let contents = std::fs::read_to_string(selected.join("config.toml")).unwrap();
    let config: toml::Value = toml::from_str(&contents).unwrap();
    assert_eq!(config["cli_auth_credentials_store"].as_str(), Some("file"));
    assert_eq!(config["features"]["web_search"].as_bool(), Some(true));
    assert!(contents.contains(custom));
    for backup in std::fs::read_dir(env.aisw_home.join("backups")).unwrap() {
        assert!(!backup.unwrap().path().join("codex/work/auth.json").exists());
    }
}

#[test]
fn codex_keyring_oauth_export_preserves_imported_bytes() {
    let env = TestEnv::new();
    env.add_fake_tool("codex", "codex-cli 0.177.1");
    let live = env.fake_home.join(".codex");
    std::fs::create_dir_all(&live).unwrap();
    let original = b" {\n  \"tokens\": {\"access_token\":\"synthetic-access\",\"refresh_token\":\"synthetic-refresh\"},\n  \"account\": {\"email\":\"work@example.com\"}\n}\n";
    std::fs::write(live.join("auth.json"), original).unwrap();
    env.cmd()
        .args([
            "add",
            "codex",
            "work",
            "--from-live",
            "--yes",
            "--credential-backend",
            "system-keyring",
        ])
        .assert()
        .success();
    env.cmd()
        .args(["use", "codex", "work", "--emit-env"])
        .assert()
        .success();
    assert_eq!(
        std::fs::read(env.aisw_home.join("profiles/codex/work/auth.json")).unwrap(),
        original
    );
}

#[test]
fn codex_failed_switch_restores_an_external_codex_home() {
    let env = TestEnv::new();
    add_codex_profile(&env, "work");
    let live = env.dir.path().join("external-codex");
    std::fs::create_dir(&live).unwrap();
    let auth = br#"{"OPENAI_API_KEY":"previous-key"}"#;
    let config = b"cli_auth_credentials_store = \"file\"\n# keep external config\n";
    std::fs::write(live.join("auth.json"), auth).unwrap();
    std::fs::write(live.join("config.toml"), config).unwrap();
    std::fs::create_dir(env.aisw_home.join("config.json.tmp")).unwrap();
    env.cmd()
        .env("CODEX_HOME", &live)
        .args(["use", "codex", "work", "--state-mode", "shared"])
        .assert()
        .failure();
    assert_eq!(std::fs::read(live.join("auth.json")).unwrap(), auth);
    assert_eq!(std::fs::read(live.join("config.toml")).unwrap(), config);
}
