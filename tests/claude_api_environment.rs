mod common;

use common::TestEnv;
use predicates::str::contains;
use sha2::{Digest, Sha256};

const KEY: &str = "sk-ant-api03-aisw-synthetic-environment-key";

fn profile(backend: &str) -> TestEnv {
    let env = TestEnv::new();
    env.add_fake_tool("claude", "claude 2.1.345");
    env.cmd()
        .args([
            "add",
            "claude",
            "work",
            "--api-key",
            KEY,
            "--credential-backend",
            backend,
        ])
        .assert()
        .success();
    env
}

#[test]
fn claude_api_exports_supply_the_key_for_every_route_and_backend() {
    for backend in ["file", "system-keyring"] {
        let env = profile(backend);
        env.cmd()
            .args(["context", "create", "work", "--claude", "work"])
            .assert()
            .success();
        for mode in ["isolated", "shared"] {
            for args in [
                vec!["use", "claude", "work", "--state-mode", mode, "--emit-env"],
                vec!["use", "--all", "--profile", "work", "--emit-env"],
                vec!["context", "use", "work", "--emit-env"],
            ] {
                let output = env.cmd().args(args).output().unwrap();
                assert!(output.status.success());
                let text = String::from_utf8(output.stdout).unwrap();
                assert!(text.contains("ANTHROPIC_API_KEY"));
                assert!(text.contains(KEY));
            }
        }
    }
}

#[test]
fn claude_api_status_checks_environment_instead_of_ignored_files() {
    for backend in ["file", "system-keyring"] {
        let env = profile(backend);
        env.cmd()
            .args(["use", "claude", "work", "--emit-env"])
            .assert()
            .success();
        for key in [None, Some("sk-ant-wrong-key"), Some(KEY)] {
            let mut command = env.cmd();
            command.env_remove("ANTHROPIC_API_KEY");
            if let Some(key) = key {
                command.env("ANTHROPIC_API_KEY", key);
            }
            let output = command
                .args(["status", "--tool", "claude", "--json"])
                .output()
                .unwrap();
            assert!(output.status.success());
            let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            let result = json.get("result").unwrap_or(&json);
            let rows = result.as_array().unwrap();
            assert_eq!(rows[0]["active_profile_applied"], key == Some(KEY));
        }
    }
}

#[test]
fn claude_api_direct_use_explains_the_parent_shell_requirement() {
    let env = profile("system-keyring");
    env.cmd()
        .args(["use", "claude", "work"])
        .assert()
        .success()
        .stdout(contains("ANTHROPIC_API_KEY"));
    assert!(!env.fake_home.join(".claude/.credentials.json").exists());
    assert!(!env
        .aisw_home
        .join("profiles/claude/work/.credentials.json")
        .exists());
}

fn add_oauth(env: &TestEnv) {
    let dir = env.fake_home.join(".claude");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(".credentials.json"), br#"{"claudeAiOauth":{"accessToken":"synthetic-access","refreshToken":"synthetic-refresh","expiresAt":4102444800000,"scopes":["user:inference","user:profile"]}}"#).unwrap();
    env.cmd()
        .env("AISW_CLAUDE_AUTH_STORAGE", "file")
        .args(["add", "claude", "oauth", "--from-live", "--yes"])
        .assert()
        .success();
}

#[test]
fn claude_oauth_clears_only_the_unmodified_aisw_key_export() {
    let env = profile("file");
    add_oauth(&env);
    let marker = format!("{:x}", Sha256::digest(KEY.as_bytes()));
    let mut command = env.cmd();
    let output = command
        .env("ANTHROPIC_API_KEY", KEY)
        .env("AISW_CLAUDE_API_KEY_SHA256", &marker)
        .args(["use", "claude", "oauth", "--emit-env"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("unset ANTHROPIC_API_KEY"));
    assert!(text.contains("unset AISW_CLAUDE_API_KEY_SHA256"));
    assert!(!text.contains(KEY));
    for (key, owner) in [("external-key", Some(marker.as_str())), (KEY, None)] {
        let mut command = env.cmd();
        command.env("ANTHROPIC_API_KEY", key);
        if let Some(owner) = owner {
            command.env("AISW_CLAUDE_API_KEY_SHA256", owner);
        }
        let output = command
            .args(["use", "claude", "oauth", "--emit-env"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("set outside AISW"));
    }
}

#[test]
fn claude_api_failed_activation_emits_no_sensitive_shell_changes() {
    for backend in ["file", "system-keyring"] {
        let env = profile(backend);
        env.cmd()
            .args(["context", "create", "work", "--claude", "work"])
            .assert()
            .success();
        std::fs::create_dir(env.aisw_home.join("config.json.tmp")).unwrap();
        for args in [
            vec!["use", "claude", "work", "--emit-env"],
            vec!["use", "--all", "--profile", "work", "--emit-env"],
            vec!["context", "use", "work", "--emit-env"],
        ] {
            let output = env.cmd().args(args).output().unwrap();
            assert!(!output.status.success());
            assert!(output.stdout.is_empty());
            assert!(!String::from_utf8_lossy(&output.stderr).contains(KEY));
        }
    }
}

#[test]
fn claude_api_rejects_higher_priority_auth_without_emitting() {
    let env = profile("system-keyring");
    for (variable, value) in [
        ("ANTHROPIC_AUTH_TOKEN", "synthetic-token"),
        ("CLAUDE_CODE_USE_BEDROCK", "1"),
        ("CLAUDE_CODE_USE_VERTEX", "true"),
        ("CLAUDE_CODE_USE_FOUNDRY", "1"),
    ] {
        let output = env
            .cmd()
            .env(variable, value)
            .args(["use", "claude", "work", "--emit-env"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains(variable));
    }
}

#[test]
fn claude_oauth_rejects_external_token_and_named_profile() {
    let env = profile("file");
    add_oauth(&env);
    for variable in ["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_PROFILE"] {
        let output = env
            .cmd()
            .env(variable, "external-auth")
            .args(["use", "claude", "oauth", "--emit-env"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains(variable));
    }
}

#[test]
fn claude_api_exports_and_oauth_cleanup_use_native_shell_syntax() {
    let env = profile("system-keyring");
    add_oauth(&env);
    let marker = format!("{:x}", Sha256::digest(KEY.as_bytes()));
    for (shell, fish, export, unset) in [
        (
            "bash",
            true,
            "export ANTHROPIC_API_KEY",
            "unset ANTHROPIC_API_KEY",
        ),
        (
            "bash",
            false,
            "export ANTHROPIC_API_KEY=",
            "unset ANTHROPIC_API_KEY",
        ),
        (
            "pwsh",
            false,
            "$env:ANTHROPIC_API_KEY =",
            "Remove-Item Env:ANTHROPIC_API_KEY",
        ),
        (
            "fish",
            false,
            "set -gx ANTHROPIC_API_KEY",
            "set -e ANTHROPIC_API_KEY",
        ),
        (
            "fish",
            true,
            "set -gx ANTHROPIC_API_KEY",
            "set -e ANTHROPIC_API_KEY",
        ),
    ] {
        let mut command = env.cmd();
        command.env("AISW_SHELL", shell);
        if fish {
            command.env("FISH_VERSION", "4.0");
        }
        command
            .args(["use", "claude", "work", "--emit-env"])
            .assert()
            .success()
            .stdout(contains(export));
        let mut command = env.cmd();
        command
            .env("AISW_SHELL", shell)
            .env("ANTHROPIC_API_KEY", KEY)
            .env("AISW_CLAUDE_API_KEY_SHA256", &marker);
        if fish {
            command.env("FISH_VERSION", "4.0");
        }
        command
            .args(["use", "claude", "oauth", "--emit-env"])
            .assert()
            .success()
            .stdout(contains(unset));
    }
}

#[test]
fn claude_api_activation_preserves_existing_oauth_and_settings() {
    let env = profile("system-keyring");
    let dir = env.fake_home.join(".claude");
    std::fs::create_dir_all(&dir).unwrap();
    let credentials = br#"{"claudeAiOauth":{"accessToken":"preserve-this-session"}}"#;
    let settings = br#"{"theme":"dark","permissions":{"deny":["Read(secrets)"]}}"#;
    std::fs::write(dir.join(".credentials.json"), credentials).unwrap();
    std::fs::write(dir.join("settings.json"), settings).unwrap();
    env.cmd().args(["use", "claude", "work"]).assert().success();
    assert_eq!(
        std::fs::read(dir.join(".credentials.json")).unwrap(),
        credentials
    );
    assert_eq!(std::fs::read(dir.join("settings.json")).unwrap(), settings);
}
