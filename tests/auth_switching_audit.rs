mod common;

use base64::{engine::general_purpose::STANDARD, Engine};
use common::TestEnv;
use predicates::str::contains;
use std::fs;
use std::path::PathBuf;

fn agy_secret(email: &str, token: &str) -> String {
    let payload = serde_json::json!({"email": email, "token": {"access_token": token}});
    format!("go-keyring-base64:{}", STANDARD.encode(payload.to_string()))
}

fn expected_live_secret(secret: &str) -> String {
    if cfg!(target_os = "macos") {
        secret.to_owned()
    } else {
        String::from_utf8(
            STANDARD
                .decode(secret.strip_prefix("go-keyring-base64:").unwrap())
                .unwrap(),
        )
        .unwrap()
    }
}

fn keyring_secret(env: &TestEnv, service: &str, account: &str) -> PathBuf {
    let account = if cfg!(windows) {
        format!(
            "h_{}",
            account
                .bytes()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        )
    } else {
        account.to_owned()
    };
    env.fake_home
        .join("keychain")
        .join(service)
        .join(account)
        .join("secret")
}

fn agy_live_secret(env: &TestEnv) -> PathBuf {
    keyring_secret(env, "gemini", "antigravity")
}

fn seed_agy_live(env: &TestEnv, secret: &str) {
    env.add_fake_tool("agy", "agy 1.3.4");
    let path = agy_live_secret(env);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path.parent().unwrap().join("account"), "antigravity").unwrap();
    fs::write(path, secret).unwrap();
    let app = env.fake_home.join(".gemini/antigravity-cli");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("settings.json"), r#"{"theme":"dark"}"#).unwrap();
}

fn add_agy(env: &TestEnv, name: &str, secret: &str, backend: &str) {
    seed_agy_live(env, secret);
    env.cmd()
        .args([
            "add",
            "antigravity",
            name,
            "--from-live",
            "--credential-backend",
            backend,
        ])
        .assert()
        .success();
}

fn agy_status(env: &TestEnv) -> serde_json::Value {
    let output = env.output(&["status", "--json"]);
    assert!(output.status.success());
    let status: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
    status.into_iter().find(|s| s["tool"] == "agy").unwrap()
}

fn unified_agy(env: &TestEnv) -> PathBuf {
    env.add_fake_tool("agy", "1.5.30");
    fs::create_dir_all(env.fake_home.join(".gemini/antigravity-cli")).unwrap();
    fs::write(
        env.fake_home.join(".gemini/antigravity-unified-session"),
        b"",
    )
    .unwrap();
    let path = keyring_secret(env, "gemini", "antigravity-unified");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    path
}

#[test]
fn antigravity_unified_import_and_switch_follow_agy_across_upgrades() {
    for backend in ["file", "system-keyring"] {
        let env = TestEnv::new();
        let work = agy_secret("work@example.com", "work");
        let personal = agy_secret("personal@example.com", "personal");
        add_agy(&env, "work", &work, backend);
        let unified = unified_agy(&env);
        fs::write(&unified, &personal).unwrap();
        assert_eq!(agy_status(&env)["active_profile_applied"], false);
        env.cmd()
            .args([
                "add",
                "antigravity",
                "personal",
                "--from-live",
                "--credential-backend",
                backend,
            ])
            .assert()
            .success();
        let metadata: serde_json::Value = serde_json::from_slice(
            &fs::read(env.home_file("profiles/antigravity/personal/keyring.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(metadata["account"], "antigravity-unified");
        let inactive = agy_secret("inactive@example.com", "inactive");
        fs::write(agy_live_secret(&env), &inactive).unwrap();
        let refreshed = agy_secret("personal@example.com", "refreshed");
        fs::write(&unified, &refreshed).unwrap();
        for (profile, expected) in [("work", &work), ("personal", &refreshed)] {
            env.cmd()
                .args(["use", "antigravity", profile])
                .assert()
                .success();
            assert_eq!(
                fs::read_to_string(&unified).unwrap(),
                expected_live_secret(expected)
            );
            assert_eq!(fs::read_to_string(agy_live_secret(&env)).unwrap(), inactive);
            assert_eq!(agy_status(&env)["active_profile_applied"], true);
        }
        assert!(!env
            .fake_home
            .join(".gemini/antigravity-cli/antigravity-oauth-token-unified")
            .exists());
    }
}

#[test]
fn antigravity_context_and_all_follow_a_return_to_legacy_storage() {
    let env = TestEnv::new();
    let unified = unified_agy(&env);
    let work = agy_secret("work@example.com", "work");
    fs::write(&unified, &work).unwrap();
    env.cmd()
        .args(["add", "antigravity", "work", "--from-live"])
        .assert()
        .success();
    env.cmd()
        .args(["context", "create", "team", "--antigravity", "work"])
        .assert()
        .success();
    let other = agy_secret("other@example.com", "other");
    fs::write(&unified, &other).unwrap();
    fs::remove_file(env.fake_home.join(".gemini/antigravity-unified-session")).unwrap();
    let legacy = agy_live_secret(&env);
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    for args in [
        &["context", "use", "team"][..],
        &["use", "--all", "--profile", "work"],
    ] {
        fs::write(&legacy, &other).unwrap();
        env.cmd().args(args).assert().success();
        assert_eq!(
            fs::read_to_string(&legacy).unwrap(),
            expected_live_secret(&work)
        );
        assert_eq!(fs::read_to_string(&unified).unwrap(), other);
    }
}

#[test]
fn antigravity_unified_only_import_ignores_stale_legacy_file() {
    for stale in [false, true] {
        let env = TestEnv::new();
        let unified = unified_agy(&env);
        let secret = agy_secret("work@example.com", "work");
        fs::write(&unified, &secret).unwrap();
        let legacy = env
            .fake_home
            .join(".gemini/antigravity-cli/antigravity-oauth-token");
        if stale {
            fs::write(&legacy, b"{}").unwrap();
        }
        env.cmd()
            .args([
                "add",
                "antigravity",
                "work",
                "--from-live",
                "--non-interactive",
            ])
            .assert()
            .success();
        assert_eq!(
            env.read_home_file("profiles/antigravity/work/keyring-secret.json"),
            secret
        );
        assert!(!agy_live_secret(&env).exists());
        if stale {
            assert_eq!(fs::read(legacy).unwrap(), b"{}");
        }
    }
}

#[test]
fn antigravity_unified_file_fallback_never_uses_the_inactive_file() {
    let env = TestEnv::new();
    unified_agy(&env);
    let app = env.fake_home.join(".gemini/antigravity-cli");
    let file = app.join("antigravity-oauth-token-unified");
    let legacy = app.join("antigravity-oauth-token");
    fs::write(&legacy, b"{}").unwrap();
    let cmd = || {
        let mut cmd = env.cmd();
        cmd.env("AISW_GO_KEYRING_TEST_UNAVAILABLE", "1");
        cmd
    };
    cmd()
        .args(["add", "antigravity", "missing", "--from-live"])
        .assert()
        .failure()
        .stderr(contains("no live Antigravity credentials"));
    fs::write(&file, b"truncated").unwrap();
    cmd()
        .args(["add", "antigravity", "broken", "--from-live"])
        .assert()
        .failure()
        .stderr(contains("Invalid Antigravity OAuth token file"));
    assert!(!env.home_file("profiles/antigravity/broken").exists());
    let work = serde_json::json!({"id_token_email":"work@example.com","token":{"access_token":"work"},"auth_method":"consumer","extra":42});
    fs::write(&file, work.to_string()).unwrap();
    let detected = cmd()
        .args(["init", "--json", "--no-shell-hook", "--detect-live"])
        .output()
        .unwrap();
    assert!(detected.status.success());
    assert!(String::from_utf8_lossy(&detected.stdout).contains("antigravity-oauth-token-unified"));
    cmd()
        .args(["add", "antigravity", "work", "--from-live"])
        .assert()
        .success();
    fs::write(&file, br#"{"id_token_email":"other@example.com"}"#).unwrap();
    cmd()
        .args(["use", "antigravity", "work"])
        .assert()
        .success();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(file).unwrap()).unwrap(),
        work
    );
    assert_eq!(fs::read(legacy).unwrap(), b"{}");
}

#[test]
fn antigravity_session_selection_tracks_version_override_and_marker() {
    for (version, flag, marked, expected) in [
        ("1.5.26", "true", true, "antigravity"),
        ("1.5.27", "on", true, "antigravity-unified"),
        ("1.5.29", "", true, "antigravity"),
        ("1.5.29", "1", true, "antigravity-unified"),
        ("1.5.30", "false", true, "antigravity"),
        ("1.5.30", " true ", true, "antigravity-unified"),
        ("1.5.30", "true", false, "antigravity"),
        ("1.6.0", "", true, "antigravity-unified"),
    ] {
        let env = TestEnv::new();
        seed_agy_live(&env, &agy_secret("legacy@example.com", "legacy"));
        fs::write(unified_agy(&env), agy_secret("new@example.com", "new")).unwrap();
        env.add_fake_tool("agy", version);
        if !marked {
            fs::remove_file(env.fake_home.join(".gemini/antigravity-unified-session")).unwrap();
        }
        env.cmd()
            .env("AGY_UNIFIED_LOGIN", flag)
            .args(["add", "antigravity", "work", "--from-live"])
            .assert()
            .success();
        let metadata: serde_json::Value =
            serde_json::from_str(&env.read_home_file("profiles/antigravity/work/keyring.json"))
                .unwrap();
        assert_eq!(metadata["account"], expected, "{version} {flag}");
    }
}

#[test]
fn antigravity_unknown_version_with_marker_cannot_guess_or_mutate() {
    let env = TestEnv::new();
    let old = agy_secret("old@example.com", "old");
    add_agy(&env, "work", &old, "file");
    let new = agy_secret("new@example.com", "new");
    let unified = unified_agy(&env);
    fs::write(&unified, &new).unwrap();
    env.add_fake_tool("agy", "unknown");
    env.cmd()
        .args(["use", "antigravity", "work"])
        .assert()
        .failure()
        .stderr(contains("agy --version"));
    assert_eq!(fs::read_to_string(unified).unwrap(), new);
    assert_eq!(fs::read_to_string(agy_live_secret(&env)).unwrap(), old);
}

#[test]
fn antigravity_failed_keyring_update_cannot_succeed_through_a_file() {
    let env = TestEnv::new();
    add_agy(
        &env,
        "work",
        &agy_secret("work@example.com", "work"),
        "file",
    );
    let unified = unified_agy(&env);
    let current = agy_secret("other@example.com", "other");
    fs::write(&unified, &current).unwrap();
    let app = env.fake_home.join(".gemini/antigravity-cli");
    let token = app.join("antigravity-oauth-token-unified");
    fs::write(&token, b"{}").unwrap();
    let settings = app.join("settings.json");
    let original = br#"{"modelProvider":"gemini","theme":"dark"}"#;
    fs::write(&settings, original).unwrap();
    // The test keyring can read the old secret but cannot replace the account file.
    fs::create_dir(unified.with_file_name("account")).unwrap();
    let result = env.output(&["use", "antigravity", "work", "--json"]);
    assert!(!result.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["ok"],
        false
    );
    assert_eq!(fs::read(token).unwrap(), b"{}");
    assert_eq!(fs::read(settings).unwrap(), original);
    assert_eq!(fs::read_to_string(unified).unwrap(), current);
}

#[cfg(unix)]
#[test]
fn antigravity_interactive_login_restores_both_sessions_and_marker() {
    for cancel in [false, true] {
        let env = TestEnv::new();
        let old = agy_secret("old@example.com", "old");
        seed_agy_live(&env, &old);
        env.add_script_tool(
            "agy",
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo 1.5.30; exit 0; fi
root="$AISW_KEYRING_TEST_DIR/gemini/antigravity-unified"
/bin/mkdir -p "$root"
printf 'new' > "$HOME/.gemini/antigravity-unified-session"
printf '{"email":"new@example.com","token":{"access_token":"new"}}' > "$root/secret"
printf '{}' > "$HOME/.gemini/antigravity-cli/antigravity-oauth-token-unified"
printf '{}' > "$AISW_KEYRING_TEST_DIR/gemini/antigravity/secret"
exit "$LOGIN_EXIT"
"#,
        );
        let mut cmd = env.cmd();
        cmd.args(["add", "antigravity", "new"]);
        if cancel {
            cmd.env("LOGIN_EXIT", "1")
                .arg("--set-active")
                .assert()
                .failure();
            assert!(!env.home_file("profiles/antigravity/new").exists());
        } else {
            cmd.env("LOGIN_EXIT", "0").assert().success();
            assert!(env
                .read_home_file("profiles/antigravity/new/keyring.json")
                .contains("antigravity-unified"));
        }
        assert!(!env
            .fake_home
            .join(".gemini/antigravity-unified-session")
            .exists());
        assert!(!keyring_secret(&env, "gemini", "antigravity-unified").exists());
        assert!(!env
            .fake_home
            .join(".gemini/antigravity-cli/antigravity-oauth-token-unified")
            .exists());
        assert_eq!(fs::read_to_string(agy_live_secret(&env)).unwrap(), old);
    }
}

#[cfg(unix)]
#[test]
fn antigravity_failed_readback_rolls_back_before_activation() {
    let env = TestEnv::new();
    add_agy(
        &env,
        "work",
        &agy_secret("work@example.com", "work"),
        "file",
    );
    let path = unified_agy(&env);
    let original = r#"{"email":"personal@example.com","token":{"access_token":"original"}}"#;
    fs::write(&path, original).unwrap();
    env.cmd()
        .args(["add", "antigravity", "personal", "--from-live"])
        .assert()
        .success();
    let app = env.fake_home.join(".gemini/antigravity-cli");
    let file = app.join("antigravity-oauth-token-unified");
    fs::write(&file, original).unwrap();
    let settings = app.join("settings.json");
    fs::write(&settings, br#"{"modelProvider":"gemini"}"#).unwrap();
    // Simulate agy replacing the token between apply and readback.
    env.add_script_tool("agy",r#"#!/bin/sh
secret="$AISW_KEYRING_TEST_DIR/gemini/antigravity-unified/secret"
if ! /usr/bin/grep -q original "$secret"; then printf '{"email":"wrong@example.com"}' > "$secret"; fi
echo 1.5.30
"#);
    env.cmd()
        .args(["use", "antigravity", "work"])
        .assert()
        .failure()
        .stderr(contains("did not select the requested credential"));
    assert_eq!(fs::read_to_string(path).unwrap(), original);
    assert_eq!(fs::read_to_string(file).unwrap(), original);
    assert_eq!(
        fs::read(settings).unwrap(),
        br#"{"modelProvider":"gemini"}"#
    );
    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert_eq!(config["active"]["antigravity"], "personal");
}

#[cfg(unix)]
#[test]
fn antigravity_rejects_symlinked_session_state_before_import() {
    for name in [
        "antigravity-unified-session",
        "antigravity-cli/antigravity-oauth-token-unified",
    ] {
        let env = TestEnv::new();
        fs::write(unified_agy(&env), agy_secret("work@example.com", "work")).unwrap();
        let link = env.fake_home.join(".gemini").join(name);
        if link.exists() {
            fs::remove_file(&link).unwrap();
        }
        let target = env.fake_home.join("target");
        fs::write(&target, b"untouched").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        env.cmd()
            .args(["add", "antigravity", "work", "--from-live"])
            .assert()
            .failure()
            .stderr(contains("symlink"));
        assert!(!env.home_file("profiles/antigravity/work").exists());
        assert_eq!(fs::read(target).unwrap(), b"untouched");
    }
}

#[test]
fn antigravity_encoded_refresh_survives_switching_for_both_backends() {
    for backend in ["file", "system-keyring"] {
        let env = TestEnv::new();
        let first = agy_secret("first@example.com", "original");
        let second = agy_secret("second@example.com", "second");
        add_agy(&env, "first", &first, backend);
        add_agy(&env, "second", &second, backend);
        env.cmd()
            .args(["use", "antigravity", "first"])
            .assert()
            .success();
        let refreshed = agy_secret("first@example.com", "refreshed");
        fs::write(agy_live_secret(&env), &refreshed).unwrap();
        env.cmd()
            .args(["use", "antigravity", "second"])
            .assert()
            .success();
        env.cmd()
            .args(["use", "antigravity", "first"])
            .assert()
            .success();
        assert_eq!(
            fs::read_to_string(agy_live_secret(&env)).unwrap(),
            expected_live_secret(&refreshed)
        );
        assert_eq!(agy_status(&env)["active_profile_applied"], true);
    }
}

#[test]
fn antigravity_encoded_account_cannot_be_saved_under_another_alias() {
    for backend in ["file", "system-keyring"] {
        let env = TestEnv::new();
        add_agy(
            &env,
            "first",
            &agy_secret("first@example.com", "original"),
            backend,
        );
        fs::write(
            agy_live_secret(&env),
            agy_secret("first@example.com", "refreshed"),
        )
        .unwrap();
        env.cmd()
            .args([
                "add",
                "antigravity",
                "alias",
                "--from-live",
                "--credential-backend",
                backend,
            ])
            .assert()
            .failure()
            .stderr(contains("already exists"));
    }
}

#[test]
fn antigravity_health_ignores_runtime_changes_and_same_account_rotation() {
    let env = TestEnv::new();
    add_agy(
        &env,
        "first",
        &agy_secret("first@example.com", "original"),
        "file",
    );
    let app = env.fake_home.join(".gemini/antigravity-cli");
    fs::create_dir_all(app.join("updater")).unwrap();
    fs::write(app.join("updater/last_check.timestamp"), b"1791936000").unwrap();
    fs::write(app.join("settings.json"), r#"{"theme":"light"}"#).unwrap();
    assert_eq!(agy_status(&env)["active_profile_applied"], true);
    fs::write(
        agy_live_secret(&env),
        agy_secret("first@example.com", "refreshed"),
    )
    .unwrap();
    assert_eq!(agy_status(&env)["active_profile_applied"], true);
    fs::write(
        agy_live_secret(&env),
        agy_secret("other@example.com", "other"),
    )
    .unwrap();
    assert_eq!(agy_status(&env)["active_profile_applied"], false);
    fs::write(app.join("settings.json"), r#"{"modelProvider":"gemini"}"#).unwrap();
    fs::write(
        agy_live_secret(&env),
        agy_secret("first@example.com", "original"),
    )
    .unwrap();
    assert_eq!(agy_status(&env)["active_profile_applied"], false);
}

#[test]
fn antigravity_switch_preserves_global_state_and_ignores_legacy_config_snapshots() {
    let env = TestEnv::new();
    let secret = agy_secret("first@example.com", "original");
    add_agy(&env, "first", &secret, "file");
    let legacy = env.aisw_home.join("profiles/antigravity/first");
    fs::create_dir_all(legacy.join("app/updater")).unwrap();
    fs::create_dir_all(legacy.join("shared")).unwrap();
    fs::write(
        legacy.join("app/settings.json"),
        r#"{"theme":"obsolete","modelProvider":"gemini"}"#,
    )
    .unwrap();
    fs::write(legacy.join("app/updater/last_check.timestamp"), b"old").unwrap();
    fs::write(legacy.join("shared/mcp_config.json"), b"obsolete").unwrap();
    let app = env.fake_home.join(".gemini/antigravity-cli");
    fs::create_dir_all(app.join("updater")).unwrap();
    fs::write(app.join("updater/last_check.timestamp"), b"new").unwrap();
    fs::write(
        app.join("settings.json"),
        r#"{"theme":"light","modelProvider":"gemini","notifications":true}"#,
    )
    .unwrap();
    let global = env.fake_home.join(".gemini/config/mcp_config.json");
    fs::create_dir_all(global.parent().unwrap()).unwrap();
    fs::write(&global, b"current integration").unwrap();
    env.cmd()
        .args(["use", "antigravity", "first"])
        .assert()
        .success();
    let settings: serde_json::Value =
        serde_json::from_slice(&fs::read(app.join("settings.json")).unwrap()).unwrap();
    assert_eq!(settings["theme"], "light");
    assert_eq!(settings["notifications"], true);
    assert!(settings.get("modelProvider").is_none());
    assert_eq!(
        fs::read(app.join("updater/last_check.timestamp")).unwrap(),
        b"new"
    );
    assert_eq!(fs::read(global).unwrap(), b"current integration");
}

#[test]
fn antigravity_switch_repairs_hex_wrapped_legacy_credentials() {
    for backend in ["file", "system-keyring"] {
        let env = TestEnv::new();
        let clean = agy_secret("first@example.com", "original");
        add_agy(&env, "first", &clean, backend);
        let legacy: String = format!("{clean}\n")
            .bytes()
            .map(|b| format!("{b:02x}"))
            .collect();
        let managed = if backend == "file" {
            env.aisw_home
                .join("profiles/antigravity/first/keyring-secret.json")
        } else {
            keyring_secret(&env, "aisw", "profile:agy:first")
        };
        fs::write(managed, &legacy).unwrap();
        fs::write(agy_live_secret(&env), &legacy).unwrap();
        env.cmd()
            .args(["use", "antigravity", "first"])
            .assert()
            .success();
        assert_eq!(
            fs::read_to_string(agy_live_secret(&env)).unwrap(),
            expected_live_secret(&clean)
        );
        assert_eq!(agy_status(&env)["active_profile_applied"], true);
    }
}

#[test]
fn gemini_switch_and_import_preserve_antigravity_directories() {
    let env = TestEnv::new();
    env.add_fake_tool("gemini", "gemini 0.64.0");
    let gemini = env.fake_home.join(".gemini");
    fs::create_dir_all(&gemini).unwrap();
    fs::write(
        gemini.join("oauth_creds.json"),
        r#"{"email":"gemini@example.com","token":"original"}"#,
    )
    .unwrap();
    env.cmd()
        .args(["add", "gemini", "work", "--from-live"])
        .assert()
        .success();
    let stored = env.aisw_home.join("profiles/gemini/work");
    let marker = "antigravity-unified-session";
    fs::write(gemini.join(marker), b"live").unwrap();
    fs::write(stored.join(marker), b"stale").unwrap();
    for dir in [
        "antigravity-cli",
        "antigravity",
        "antigravity-ide",
        "config",
    ] {
        fs::create_dir_all(gemini.join(dir)).unwrap();
        fs::write(
            gemini.join(dir).join("state.json"),
            b"current Antigravity state",
        )
        .unwrap();
        fs::create_dir_all(stored.join(dir)).unwrap();
        fs::write(
            stored.join(dir).join("state.json"),
            b"old cross-tool capture",
        )
        .unwrap();
    }
    fs::write(
        gemini.join("oauth_creds.json"),
        r#"{"email":"different@example.com","token":"different"}"#,
    )
    .unwrap();
    env.cmd().args(["use", "gemini", "work"]).assert().success();
    assert_eq!(fs::read(gemini.join(marker)).unwrap(), b"live");
    for dir in [
        "antigravity-cli",
        "antigravity",
        "antigravity-ide",
        "config",
    ] {
        assert_eq!(
            fs::read(gemini.join(dir).join("state.json")).unwrap(),
            b"current Antigravity state"
        );
    }
    let output = env.output(&["status", "--json"]);
    let status: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        status.iter().find(|s| s["tool"] == "gemini").unwrap()["active_profile_applied"],
        true
    );
    fs::write(
        gemini.join("oauth_creds.json"),
        r#"{"email":"other@example.com","token":"other"}"#,
    )
    .unwrap();
    env.cmd()
        .args(["add", "gemini", "other", "--from-live"])
        .assert()
        .success();
    assert!(!env.home_file("profiles/gemini/other").join(marker).exists());
    for dir in [
        "antigravity-cli",
        "antigravity",
        "antigravity-ide",
        "config",
    ] {
        assert!(!env
            .aisw_home
            .join("profiles/gemini/other")
            .join(dir)
            .exists());
    }
}

#[test]
fn antigravity_rejects_oauth_capture_while_the_api_key_provider_is_active() {
    let env = TestEnv::new();
    seed_agy_live(&env, &agy_secret("first@example.com", "cached"));
    fs::write(
        env.fake_home.join(".gemini/antigravity-cli/settings.json"),
        r#"{"modelProvider":"gemini"}"#,
    )
    .unwrap();
    env.cmd()
        .args(["add", "antigravity", "wrong", "--from-live"])
        .assert()
        .failure()
        .stderr(contains("API-key provider"));
    assert!(!env.aisw_home.join("profiles/antigravity/wrong").exists());
}

#[test]
fn antigravity_switch_rejects_malformed_envelopes_without_changing_live_state() {
    let env = TestEnv::new();
    let secret = agy_secret("first@example.com", "original");
    add_agy(&env, "first", &secret, "file");
    fs::write(
        env.aisw_home
            .join("profiles/antigravity/first/keyring-secret.json"),
        b"go-keyring-base64:not-base64",
    )
    .unwrap();
    // A different live account must not synchronize over the broken managed capture.
    let other = expected_live_secret(&agy_secret("other@example.com", "other"));
    fs::write(agy_live_secret(&env), &other).unwrap();
    env.cmd()
        .args(["use", "antigravity", "first"])
        .assert()
        .failure();
    assert_eq!(fs::read_to_string(agy_live_secret(&env)).unwrap(), other);
}

#[test]
fn antigravity_provider_round_trip_preserves_preferences() {
    let env = TestEnv::new();
    let secret = agy_secret("first@example.com", "original");
    add_agy(&env, "first", &secret, "file");
    env.cmd()
        .args([
            "add",
            "antigravity",
            "api",
            "--api-key",
            "AIza-api-key-test",
        ])
        .assert()
        .success();
    env.cmd()
        .args(["use", "antigravity", "api"])
        .assert()
        .success();
    let settings_path = env.fake_home.join(".gemini/antigravity-cli/settings.json");
    let settings: serde_json::Value =
        serde_json::from_slice(&fs::read(&settings_path).unwrap()).unwrap();
    assert_eq!(settings["modelProvider"], "gemini");
    assert_eq!(settings["theme"], "dark");
    env.cmd()
        .args(["use", "antigravity", "first"])
        .assert()
        .success();
    let settings: serde_json::Value =
        serde_json::from_slice(&fs::read(&settings_path).unwrap()).unwrap();
    assert!(settings.get("modelProvider").is_none());
    assert_eq!(settings["theme"], "dark");
    assert_eq!(
        fs::read_to_string(agy_live_secret(&env)).unwrap(),
        expected_live_secret(&secret)
    );
}

#[test]
fn detection_does_not_claim_a_cached_antigravity_oauth_session_for_api_key_mode() {
    let env = TestEnv::new();
    seed_agy_live(&env, &agy_secret("cached@example.com", "cached"));
    fs::write(
        env.fake_home.join(".gemini/antigravity-cli/settings.json"),
        r#"{"modelProvider":"gemini"}"#,
    )
    .unwrap();
    let output = env.output(&["init", "--json", "--no-shell-hook", "--detect-live"]);
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let agy = report["result"]["live_accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tool"] == "agy")
        .unwrap();
    assert_eq!(agy["outcome"], "local_state_without_importable_auth");
    assert!(agy["auth_method"].is_null());
}

#[test]
fn gemini_encrypted_storage_rejects_file_switch_without_mutating_credentials() {
    let env = TestEnv::new();
    env.add_fake_tool("gemini", "gemini 0.64.0");
    let credentials = env.fake_home.join(".gemini/oauth_creds.json");
    fs::create_dir_all(credentials.parent().unwrap()).unwrap();
    fs::write(
        &credentials,
        r#"{"email":"work@example.com","token":"stored"}"#,
    )
    .unwrap();
    env.cmd()
        .args(["add", "gemini", "work", "--from-live"])
        .assert()
        .success();
    let live = br#"{"email":"other@example.com","token":"other"}"#;
    fs::write(&credentials, live).unwrap();
    env.cmd()
        .env("GEMINI_FORCE_ENCRYPTED_FILE_STORAGE", "true")
        .args(["use", "gemini", "work"])
        .assert()
        .failure()
        .stderr(contains("encrypted"));
    assert_eq!(fs::read(credentials).unwrap(), live);
}

#[test]
fn gemini_health_checks_authentication_instead_of_mutable_runtime_files() {
    let env = TestEnv::new();
    env.add_fake_tool("gemini", "gemini 0.64.0");
    let root = env.fake_home.join(".gemini");
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("oauth_creds.json"),
        r#"{"email":"work@example.com","token":"original"}"#,
    )
    .unwrap();
    fs::write(
        root.join("settings.json"),
        r#"{"security":{"auth":{"selectedType":"oauth-personal"}}}"#,
    )
    .unwrap();
    env.cmd()
        .args(["add", "gemini", "work", "--from-live"])
        .assert()
        .success();
    fs::create_dir_all(root.join("tmp/project")).unwrap();
    fs::write(root.join("tmp/project/chat.json"), b"runtime state").unwrap();
    let status = || {
        let output = env.output(&["status", "--json"]);
        let values: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
        values.into_iter().find(|s| s["tool"] == "gemini").unwrap()["active_profile_applied"]
            .clone()
    };
    assert_eq!(status(), true);
    fs::write(root.join(".env"), b"NO_COLOR=1\n").unwrap();
    assert_eq!(status(), true);
    fs::write(
        root.join("oauth_creds.json"),
        r#"{"email":"work@example.com","token":"refreshed"}"#,
    )
    .unwrap();
    assert_eq!(status(), true);
    fs::write(
        root.join("oauth_creds.json"),
        r#"{"email":"other@example.com","token":"other"}"#,
    )
    .unwrap();
    assert_eq!(status(), false);
    fs::write(
        root.join("oauth_creds.json"),
        r#"{"email":"work@example.com","token":"original"}"#,
    )
    .unwrap();
    fs::write(
        root.join("settings.json"),
        r#"{"security":{"auth":{"selectedType":"gemini-api-key"}}}"#,
    )
    .unwrap();
    assert_eq!(status(), false);
}

#[test]
fn gemini_provider_round_trip_selects_the_requested_authentication() {
    let env = TestEnv::new();
    env.add_fake_tool("gemini", "gemini 0.64.0");
    let root = env.fake_home.join(".gemini");
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("oauth_creds.json"),
        r#"{"email":"work@example.com","token":"stored"}"#,
    )
    .unwrap();
    fs::write(
        root.join("settings.json"),
        r#"{"theme":"dark","security":{"auth":{"selectedType":"oauth-personal"}}}"#,
    )
    .unwrap();
    env.cmd()
        .args(["add", "gemini", "oauth", "--from-live"])
        .assert()
        .success();
    env.cmd()
        .args(["add", "gemini", "api", "--api-key", "AIza-test-api-key"])
        .assert()
        .success();
    env.cmd().args(["use", "gemini", "api"]).assert().success();
    let settings: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("settings.json")).unwrap()).unwrap();
    assert_eq!(
        settings.pointer("/security/auth/selectedType").unwrap(),
        "gemini-api-key"
    );
    assert_eq!(settings["theme"], "dark");
    env.cmd()
        .args(["use", "gemini", "oauth"])
        .assert()
        .success();
    let settings: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("settings.json")).unwrap()).unwrap();
    assert_eq!(
        settings.pointer("/security/auth/selectedType").unwrap(),
        "oauth-personal"
    );
    assert!(!root.join(".env").exists());
}

#[test]
fn gemini_import_preserves_vertex_key_provider_selection() {
    let env = TestEnv::new();
    env.add_fake_tool("gemini", "gemini 0.64.0");
    let root = env.fake_home.join(".gemini");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(".env"), b"GEMINI_API_KEY=AIza-vertex-test-key\n").unwrap();
    fs::write(
        root.join("settings.json"),
        r#"{"security":{"auth":{"selectedType":"vertex-ai"}}}"#,
    )
    .unwrap();
    env.cmd()
        .args(["add", "gemini", "vertex", "--from-live"])
        .assert()
        .success();
    fs::write(
        root.join("settings.json"),
        r#"{"security":{"auth":{"selectedType":"oauth-personal"}}}"#,
    )
    .unwrap();
    env.cmd()
        .args(["use", "gemini", "vertex"])
        .assert()
        .success();
    let settings: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("settings.json")).unwrap()).unwrap();
    assert_eq!(
        settings.pointer("/security/auth/selectedType").unwrap(),
        "vertex-ai"
    );
    let output = env.output(&["status", "--json"]);
    let values: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        values.into_iter().find(|s| s["tool"] == "gemini").unwrap()["active_profile_applied"],
        true
    );
}

#[test]
fn gemini_live_import_uses_the_selected_oauth_provider_over_a_dormant_key() {
    let env = TestEnv::new();
    env.add_fake_tool("gemini", "gemini 0.64.0");
    let root = env.fake_home.join(".gemini");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(".env"), b"GEMINI_API_KEY=AIza-dormant-key\n").unwrap();
    fs::write(
        root.join("oauth_creds.json"),
        r#"{"email":"work@example.com","token":"live"}"#,
    )
    .unwrap();
    fs::write(
        root.join("settings.json"),
        r#"{"security":{"auth":{"selectedType":"oauth-personal"}}}"#,
    )
    .unwrap();
    env.cmd()
        .args(["add", "gemini", "oauth", "--from-live"])
        .assert()
        .success();
    let config: serde_json::Value =
        serde_json::from_str(&env.read_home_file("config.json")).unwrap();
    assert_eq!(
        config["profiles"]["gemini"]["oauth"]["auth_method"],
        "o_auth"
    );
    assert!(!root.join(".env").exists());
}

#[test]
#[cfg(unix)]
fn gemini_env_capture_preserves_the_source_symlink_guard() {
    let env = TestEnv::new();
    env.add_fake_tool("gemini", "gemini 0.64.0");
    let root = env.fake_home.join(".gemini");
    fs::create_dir_all(&root).unwrap();
    let source = env.dir.path().join("outside.env");
    fs::write(&source, b"GEMINI_API_KEY=AIza-synthetic-key\n").unwrap();
    std::os::unix::fs::symlink(&source, root.join(".env")).unwrap();
    env.cmd()
        .args(["add", "gemini", "unsafe", "--from-live"])
        .assert()
        .failure()
        .stderr(contains("symlink"));
    assert!(!env.aisw_home.join("profiles/gemini/unsafe").exists());
    assert_eq!(
        fs::read(source).unwrap(),
        b"GEMINI_API_KEY=AIza-synthetic-key\n"
    );
}

#[cfg(not(target_os = "macos"))]
#[test]
fn antigravity_restores_mac_envelopes_as_plain_go_credentials_without_identity() {
    let env = TestEnv::new();
    let payload = serde_json::json!({"access_token":"opaque-token", "name":"Gödel 👋"});
    let envelope = format!("go-keyring-base64:{}", STANDARD.encode(payload.to_string()));
    add_agy(&env, "portable", &envelope, "file");
    env.cmd()
        .args(["use", "antigravity", "portable"])
        .assert()
        .success();
    let live: serde_json::Value =
        serde_json::from_slice(&fs::read(agy_live_secret(&env)).unwrap()).unwrap();
    assert_eq!(live, payload);
    assert_eq!(agy_status(&env)["active_profile_applied"], true);
}

#[cfg(unix)]
mod deepseek {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::path::Path;

    fn grant(identity: &str) -> String {
        format!("version: 1\nrecords:\n  deepseek-account-platform/default:\n    kind: grant\n    payload:\n      version: 1\n      token: mock-secret-{identity}\n      issuer: https://platform.deepseek.com\n  client-connection/browser-session:\n    kind: grant\n    payload: {{secret: mock-secret-browser}}\n")
    }

    fn register(env: &TestEnv, name: &str) -> PathBuf {
        let home = env.fake_home.join(format!("Harness '{name}'"));
        fs::create_dir(&home).unwrap();
        let file = home.join(".credentials.yaml");
        fs::write(&file, grant(name)).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let output = env
            .cmd()
            .env("DSH_HOME", &home)
            .args(["add", "deepseek", name, "--from-live", "--json"])
            .assert()
            .success()
            .get_output()
            .clone();
        assert!(!String::from_utf8_lossy(&output.stdout).contains("mock-secret"));
        home
    }

    fn check_no_secrets(dir: &Path) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                check_no_secrets(&path);
            } else {
                assert!(
                    !String::from_utf8_lossy(&fs::read(&path).unwrap()).contains("mock-secret"),
                    "{}",
                    path.display()
                );
            }
        }
    }

    #[test]
    fn saved_model_must_match_the_native_billing_source() {
        let env = TestEnv::new();
        env.add_fake_tool("dsh", "0.3.0-rc.4");
        let account = register(&env, "personal");
        env.cmd()
            .args(["add", "deepseek", "billing", "--api-key-stdin"])
            .write_stdin("mock-secret-billing")
            .assert()
            .success();
        for (profile, home, allowed, rejected) in [
            ("personal", account, "deepseek-account", "deepseek-official"),
            (
                "billing",
                env.fake_home.join(".dsh-aisw/billing"),
                "deepseek-official",
                "deepseek-account",
            ),
        ] {
            let web = home.join("profiles/web");
            fs::create_dir_all(&web).unwrap();
            let patch = web.join("cordis.patch.yml");
            for provider in [allowed, rejected, "third-party"] {
                let body = format!("- id: agent-default-model\n  name: '@deepseek-ai/dsh-agent-default-model'\n  config:\n    provider: {provider}\n    model: deepseek-flash\n    reasoningEffort: high\n");
                fs::write(&patch, &body).unwrap();
                let result = env
                    .cmd()
                    .args(["use", "deepseek", profile, "--emit-env"])
                    .assert();
                if provider == allowed {
                    let output = result.success().get_output().stdout.clone();
                    let script = format!(
                        "{}printf '%s' \"$DSH_HOME\"",
                        String::from_utf8(output).unwrap()
                    );
                    let applied = env.run_shell_script("bash", &script).unwrap();
                    assert!(applied.status.success());
                    assert_eq!(
                        String::from_utf8(applied.stdout).unwrap(),
                        home.to_string_lossy()
                    );
                } else {
                    result
                        .failure()
                        .stdout("")
                        .stderr(contains("Custom Harness patch"));
                }
                assert_eq!(fs::read_to_string(&patch).unwrap(), body);
            }
        }
    }

    #[test]
    fn fresh_launches_follow_grants_across_context_and_all_switches() {
        let env = TestEnv::new();
        env.add_script_tool(
            "dsh",
            r#"#!/bin/sh
if [ "$1" = --version ]; then echo 0.3.0-rc.4; exit; fi
sed -n 's/^ *token: mock-secret-//p' "$DSH_HOME/.credentials.yaml"
"#,
        );
        let personal = register(&env, "personal");
        let work = register(&env, "work");
        let patch = work.join("profiles/web");
        fs::create_dir_all(&patch).unwrap();
        fs::write(patch.join("cordis.patch.yml"),"- id: ui-settings-general\n  name: '@deepseek-ai/dsh-client-ui-settings-general'\n  config:\n    welcomeNoticeVersion: 2026-09-28.1\n").unwrap();
        let out = env
            .run_shell_script(
                "bash",
                r#"
set -e
eval "$(aisw shell-hook bash)"
aisw use deepseek personal >/dev/null
dsh web
aisw context create business --deepseek work >/dev/null
aisw context use business >/dev/null
dsh web
aisw use --all --profile personal >/dev/null
dsh web
"#,
            )
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "personal\nwork\npersonal"
        );
        env.cmd()
            .args(["rename", "deepseek", "personal", "private"])
            .assert()
            .success();
        let status = env
            .cmd()
            .env("DSH_HOME", &personal)
            .args(["status", "--tool", "deepseek", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let row = &serde_json::from_slice::<serde_json::Value>(&status).unwrap()[0];
        assert_eq!(row["active_profile"], "private");
        assert_eq!(row["active_profile_applied"], true);
        env.cmd()
            .args(["use", "deepseek", "work"])
            .assert()
            .success();
        env.cmd()
            .args(["remove", "deepseek", "private", "--yes"])
            .assert()
            .success();
        assert_eq!(
            fs::read_to_string(personal.join(".credentials.yaml")).unwrap(),
            grant("personal")
        );
        assert_eq!(
            fs::read_to_string(work.join(".credentials.yaml")).unwrap(),
            grant("work")
        );
        assert!(env.aisw_home.join("backups").is_dir());
        check_no_secrets(&env.aisw_home);
    }

    #[test]
    fn invalidated_grant_blocks_launch_and_keeps_mixed_context_atomic() {
        let env = TestEnv::new();
        env.add_fake_tool("dsh", "0.3.0-rc.4");
        env.add_fake_tool("gemini", "0.73.0");
        let work = register(&env, "work");
        register(&env, "personal");
        env.cmd()
            .args(["add", "gemini", "work", "--api-key", "fake-gemini"])
            .assert()
            .success();
        env.cmd()
            .args([
                "context",
                "create",
                "business",
                "--gemini",
                "work",
                "--deepseek",
                "work",
            ])
            .assert()
            .success();
        let before = fs::read(env.aisw_home.join("config.json")).unwrap();
        let file = work.join(".credentials.yaml");
        for changed in [
            grant("replacement"),
            "version: 1\nrecords: {}\n".into(),
            "version: 1\nrecords: [mock-secret-broken".into(),
            format!(
                "{}refs:\n  DEEPSEEK_API_KEY: mock-secret-other\n",
                grant("work")
            ),
        ] {
            fs::write(&file, changed).unwrap();
            for args in [
                &["context", "use", "business", "--emit-env"][..],
                &["use", "--all", "--profile", "work", "--emit-env"],
                &["use", "deepseek", "work", "--emit-env"],
            ] {
                let output = env.cmd().args(args).assert().failure().get_output().clone();
                assert!(
                    output.stdout.is_empty(),
                    "a failed switch must not emit shell code"
                );
                assert!(!String::from_utf8_lossy(&output.stderr).contains("mock-secret"));
                assert_eq!(fs::read(env.aisw_home.join("config.json")).unwrap(), before);
                assert!(!env.fake_home.join(".gemini/.env").exists());
            }
        }
        fs::write(&file, grant("work")).unwrap();
        env.cmd()
            .args(["use", "deepseek", "work"])
            .assert()
            .success();
        fs::remove_file(&file).unwrap();
        env.cmd()
            .env("DSH_HOME", &work)
            .args(["workspace", "check", "--tool", "deepseek"])
            .assert()
            .failure()
            .stderr(contains("No DeepSeek browser grant"));
        let status = env
            .cmd()
            .env("DSH_HOME", &work)
            .args(["status", "--tool", "deepseek", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&status).unwrap()[0]
                ["live_state_diagnostic"],
            "inspection_failed"
        );
    }

    #[test]
    fn conflicting_sources_and_symlinks_never_select_a_new_payer() {
        let env = TestEnv::new();
        let work = register(&env, "work");
        register(&env, "personal");
        let before = fs::read(env.aisw_home.join("config.json")).unwrap();
        let args = ["use", "deepseek", "work", "--emit-env"];
        for key in ["DEEPSEEK_API_KEY", "DEEPSEEK_BASE_URL", "DSH_WEB_URL"] {
            env.cmd()
                .args(args)
                .env(key, "override")
                .assert()
                .failure()
                .stderr(contains(key));
        }
        for root in [&work, &env.fake_home] {
            let file = root.join(".env");
            fs::write(&file, "export DEEPSEEK_API_KEY=override\n").unwrap();
            env.cmd()
                .current_dir(&env.fake_home)
                .args(args)
                .assert()
                .failure()
                .stderr(contains("Conflicting"));
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                "export DEEPSEEK_API_KEY=override\n"
            );
            fs::remove_file(file).unwrap();
        }
        let patch = work.join("profiles/web/cordis.patch.yml");
        fs::create_dir_all(patch.parent().unwrap()).unwrap();
        fs::write(
            &patch,
            "- id: credentials-local\n  config: {path: /other}\n",
        )
        .unwrap();
        env.cmd()
            .args(args)
            .assert()
            .failure()
            .stderr(contains("Custom Harness patch"));
        fs::remove_file(patch).unwrap();
        let file = work.join(".credentials.yaml");
        let other = work.join("other");
        fs::rename(&file, &other).unwrap();
        symlink(&other, &file).unwrap();
        env.cmd()
            .args(args)
            .assert()
            .failure()
            .stderr(contains("symlink"));
        assert_eq!(fs::read(env.aisw_home.join("config.json")).unwrap(), before);
    }

    #[test]
    fn login_diagnoses_non_json_authorization_without_disclosing_server_output() {
        for (endpoint, stage, expected) in [
            ("auth_init", "parse-json", Some("starting sign-in")),
            (
                "auth_exchange",
                "parse-json",
                Some("exchanging authorization"),
            ),
            ("auth_exchange", "envelope", None),
            ("users/current", "parse-json", None),
        ] {
            let env = TestEnv::new();
            let path = if endpoint == "users/current" {
                "/auth-api/v0/users/current".to_owned()
            } else {
                format!("/auth-api/v0/dsh/{endpoint}")
            };
            env.add_script_tool(
                "dsh",
                &format!(
                    r#"#!/bin/sh
/bin/cat >&2 <<'DIAGNOSTIC'
dsh web: http://127.0.0.1:2345/mock-secret
[deepseek-account] response rejected {{
  path: '{path}',
  status: 202,
  stage: '{stage}',
  code: undefined,
  bizCode: undefined,
  issues: undefined,
  errorCode: 'protocol'
}}
[deepseek-account] sign-in failed {{ errorCode: 'protocol' }}
DIAGNOSTIC
exec /bin/sleep 5
"#
                ),
            );
            let out = env
                .cmd()
                .args(["add", "deepseek", "work", "--json"])
                .assert()
                .failure()
                .get_output()
                .clone();
            let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let message = json["error"]["message"].as_str().unwrap();
            assert!(message.contains("DeepSeek sign-in failed"));
            if let Some(phase) = expected {
                assert!(message.contains("HTTP 202"), "{message}");
                assert!(message.contains(phase), "{message}");
                assert!(message.contains("JSON"));
                assert!(message.contains("--api-key-stdin"));
            } else {
                assert!(!message.contains("HTTP 202"), "{message}");
            }
            assert!(!String::from_utf8_lossy(&out.stdout).contains("mock-secret"));
            assert!(!String::from_utf8_lossy(&out.stderr).contains("mock-secret"));
            assert!(!env.aisw_home.join("profiles/deepseek/work").exists());
        }
    }

    #[test]
    fn failed_platform_sign_in_stops_the_server_without_exposing_its_output() {
        let env = TestEnv::new();
        let original = register(&env, "personal");
        env.add_script_tool(
            "dsh",
            r#"#!/bin/sh
echo $$ > "$HOME/server.pid"
echo '[deepseek-account] sign-in failed { errorCode: protocol } mock-secret' >&2
exec /bin/sleep 5
"#,
        );
        let config = env.aisw_home.join("config.json");
        let before = fs::read(&config).unwrap();
        let result = env
            .cmd()
            .env("DSH_HOME", &original)
            .args(["add", "deepseek", "work", "--json"])
            .assert()
            .failure()
            .get_output()
            .clone();
        let message = format!(
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(message.contains("DeepSeek sign-in failed"), "{message}");
        assert!(!message.contains("mock-secret"));
        let pid = fs::read_to_string(env.fake_home.join("server.pid"))
            .unwrap()
            .trim()
            .parse::<i32>()
            .unwrap();
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(fs::read(config).unwrap(), before);
        assert!(!env.aisw_home.join("profiles/deepseek/work").exists());
    }

    #[test]
    fn native_login_uses_dedicated_home_and_never_relays_browser_tokens() {
        let env = TestEnv::new();
        let original = register(&env, "personal");
        env.add_script_tool(
            "dsh",
            &format!(
                r#"#!/bin/sh
[ "$*" = "web --host 127.0.0.1 --port 0" ] || exit 3
[ "$DSH_HOME" = "$HOME/.dsh-aisw/work" ] || exit 4
echo 'mock-secret-browser' >&2
echo 'mock-secret-browser'
umask 077
/bin/cat > "$DSH_HOME/tmp" <<'GRANT'
{}
GRANT
/bin/mv "$DSH_HOME/tmp" "$DSH_HOME/.credentials.yaml"
"#,
                grant("work")
            ),
        );
        let output = env
            .cmd()
            .env("DSH_HOME", &original)
            .args(["add", "deepseek", "work", "--json"])
            .assert()
            .success()
            .get_output()
            .clone();
        for channel in [output.stderr, output.stdout] {
            assert!(!String::from_utf8_lossy(&channel).contains("mock-secret"));
        }
        assert_eq!(
            fs::read_to_string(original.join(".credentials.yaml")).unwrap(),
            grant("personal")
        );
        let config: serde_json::Value =
            serde_json::from_slice(&fs::read(env.aisw_home.join("config.json")).unwrap()).unwrap();
        assert_eq!(config["active"]["deepseek"], "personal");
        let out = env
            .run_shell_script(
                "bash",
                r#"
eval "$(aisw shell-hook bash)"
aisw use deepseek work >/dev/null || exit 1
dsh web --patch /override.yml
"#,
            )
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("without --patch"));
        check_no_secrets(&env.aisw_home);
    }

    #[test]
    fn late_context_failure_preserves_shell_and_native_accounts() {
        for shell in ["bash", "zsh", "fish", "pwsh"] {
            let env = TestEnv::new();
            if env.shell_cmd(shell).is_none() {
                assert_ne!(shell, "bash");
                continue;
            }
            register(&env, "work");
            let personal = register(&env, "personal");
            add_agy(
                &env,
                "work",
                &agy_secret("work@example.com", "work"),
                "file",
            );
            let path = unified_agy(&env);
            let original =
                r#"{"email":"personal@example.com","token":{"access_token":"original"}}"#;
            fs::write(&path, original).unwrap();
            env.cmd()
                .args(["add", "antigravity", "personal", "--from-live"])
                .assert()
                .success();
            env.cmd()
                .args([
                    "context",
                    "create",
                    "business",
                    "--deepseek",
                    "work",
                    "--antigravity",
                    "work",
                ])
                .assert()
                .success();
            env.add_script_tool(
                "agy",
                r#"#!/bin/sh
secret="$AISW_KEYRING_TEST_DIR/gemini/antigravity-unified/secret"
if ! grep -q original "$secret"; then printf '{"email":"wrong@example.com"}' > "$secret"; fi
echo 1.5.30
"#,
            );
            let before = env.read_home_file("config.json");
            let script = match shell {
                "fish" => "command aisw shell-hook fish | source\naisw context use business; and exit 99\necho $DSH_HOME".to_owned(),
                "pwsh" => "aisw shell-hook pwsh | Out-String | Invoke-Expression\naisw context use business\nif ($LASTEXITCODE -eq 0) { exit 99 }\n$env:DSH_HOME".to_owned(),
                _ => format!("eval \"$(aisw shell-hook {shell})\"\naisw context use business && exit 99\necho \"$DSH_HOME\""),
            };
            let mut cmd = env.shell_cmd(shell).unwrap();
            if shell == "pwsh" {
                cmd.args(["-NoProfile", "-NonInteractive", "-Command"]);
            } else {
                cmd.arg("-c");
            }
            let out = cmd.env("DSH_HOME", &personal).arg(script).output().unwrap();
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                out.status.success() && stderr.contains("did not select the requested credential"),
                "{shell}: {stderr}"
            );
            assert_eq!(fs::read_to_string(path).unwrap(), original);
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                personal.to_string_lossy(),
                "{shell}"
            );
            assert_eq!(env.read_home_file("config.json"), before, "{shell}");
        }
    }

    #[test]
    fn failed_backup_leaves_previous_shell_and_active_profile_untouched() {
        let env = TestEnv::new();
        register(&env, "work");
        register(&env, "personal");
        let out = env
            .run_shell_script(
                "bash",
                r#"
set -e
eval "$(aisw shell-hook bash)"
aisw use deepseek personal >/dev/null
old=$DSH_HOME
cp "$AISW_HOME/config.json" "$HOME/before"
mv "$AISW_HOME/backups" "$HOME/saved"
touch "$AISW_HOME/backups"
if aisw use deepseek work; then exit 99; fi
test "$DSH_HOME" = "$old"
cmp "$HOME/before" "$AISW_HOME/config.json"
"#,
            )
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn api_key_and_browser_round_trip_with_no_credential_in_exports_or_backups() {
        let env = TestEnv::new();
        env.add_script_tool(
            "dsh",
            r#"#!/bin/sh
if [ "$1" = --version ]; then echo 0.3.0-rc.4; exit; fi
if grep -q 'mock-secret-api' "$DSH_HOME/.credentials.yaml"; then echo api
elif grep -q 'mock-secret-work' "$DSH_HOME/.credentials.yaml"; then echo browser
else exit 7; fi
"#,
        );
        register(&env, "work");
        let add = env
            .cmd()
            .args(["add", "deepseek", "billing", "--api-key-stdin", "--json"])
            .write_stdin("mock-secret-api\n")
            .assert()
            .success()
            .get_output()
            .clone();
        assert!(!String::from_utf8_lossy(&add.stdout).contains("mock-secret"));
        let file = env.fake_home.join(".dsh-aisw/billing/.credentials.yaml");
        env.assert_file_is_600(&file);
        let before = fs::read(&file).unwrap();
        env.cmd()
            .args(["add", "deepseek", "copy", "--from-env"])
            .env("DEEPSEEK_API_KEY", "mock-secret-api")
            .assert()
            .failure()
            .stderr(contains("already linked"));
        assert!(!env
            .fake_home
            .join(".dsh-aisw/copy/.credentials.yaml")
            .exists());
        env.cmd()
            .args(["add", "deepseek", "third", "--from-env"])
            .env("DEEPSEEK_API_KEY", "mock-secret-third")
            .assert()
            .success();
        for shell in ["bash", "zsh", "fish", "pwsh"] {
            let script = match shell {
                "fish" => r#"
command aisw shell-hook fish | source
for profile in work billing work
  aisw use deepseek $profile >/dev/null; or exit 1
  dsh web; or exit 2
end
"#
                .to_owned(),
                "pwsh" => r#"
aisw shell-hook pwsh | Out-String | Invoke-Expression
foreach ($profileName in 'work', 'billing', 'work') {
  aisw use deepseek $profileName | Out-Null
  if ($LASTEXITCODE -ne 0) { exit 1 }
  dsh web
  if ($LASTEXITCODE -ne 0) { exit 2 }
}
"#
                .to_owned(),
                _ => format!(
                    r#"
set -e
eval "$(aisw shell-hook {shell})"
for profile in work billing work; do
  aisw use deepseek "$profile" >/dev/null
  dsh web
done
"#
                ),
            };
            if env.shell_cmd(shell).is_none() {
                assert_ne!(shell, "bash");
                continue;
            }
            let out = env.run_shell_script(shell, &script).unwrap();
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{shell}: {stderr}");
            assert!(!stderr.contains("mock-secret"));
            assert_eq!(
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .collect::<Vec<_>>(),
                ["browser", "api", "browser"],
                "{shell}"
            );
        }
        let exports = env.output(&["use", "deepseek", "billing", "--emit-env"]);
        assert_eq!(
            String::from_utf8(exports.stdout).unwrap(),
            format!("export DSH_HOME='{}'\n", file.parent().unwrap().display())
        );
        assert_eq!(fs::read(&file).unwrap(), before);
        fs::write(&file, grant("replacement")).unwrap();
        env.cmd()
            .args(["use", "deepseek", "billing", "--emit-env"])
            .assert()
            .failure()
            .stdout("");
        check_no_secrets(&env.aisw_home);
    }

    #[test]
    fn machine_checks_distinguish_local_key_match_from_account_verification() {
        let env = TestEnv::new();
        env.add_fake_tool("dsh", "0.3.0-rc.4");
        let home = env.fake_home.join(".dsh-aisw/billing");
        let json = |args: &[&str]| {
            let out = env
                .cmd()
                .env("DSH_HOME", &home)
                .args(args)
                .arg("--json")
                .output()
                .unwrap();
            for channel in [&out.stdout, &out.stderr] {
                assert!(!String::from_utf8_lossy(channel).contains("mock-secret"));
            }
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
        };
        let verify = || {
            let result = json(&["verify"]);
            result["tools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["tool"] == "dsh")
                .unwrap()
                .clone()
        };
        let added = json(&["add", "deepseek", "billing", "--api-key", "mock-secret-one"]);
        assert_eq!(added["result"]["auth_method"], "api_key");
        let detected = json(&["init", "--no-shell-hook", "--detect-live"]);
        let account = detected["result"]["live_accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["tool"] == "dsh")
            .unwrap();
        assert_eq!(account["outcome"], "already_managed");
        assert_eq!(account["auth_method"], "api_key");
        assert_eq!(account["existing_profile"], "billing");
        let switch = json(&["use", "deepseek", "billing"]);
        assert_eq!(switch["result"]["active"]["dsh"], "billing");
        assert_eq!(switch["result"]["live_match"]["dsh"], true);
        assert_eq!(json(&["list"])["dsh"]["profiles"][0]["auth"], "api_key");
        env.cmd()
            .env("DSH_HOME", &home)
            .args(["status", "--tool", "deepseek"])
            .assert()
            .success()
            .stdout(contains("API key owner"));
        let matched = verify();
        assert_eq!(matched["status"], "warn");
        assert!(matched["issues"][0]
            .as_str()
            .unwrap()
            .contains("unverified"));
        assert!(matched["remediation"][0]
            .as_str()
            .unwrap()
            .contains("API key"));

        fs::write(
            home.join(".credentials.yaml"),
            "version: 1\nrefs:\n  DEEPSEEK_API_KEY: mock-secret-two\n",
        )
        .unwrap();
        assert_eq!(verify()["status"], "fail");
        let checks = json(&["doctor"]);
        assert!(checks["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|check| check["name"] == "binding/dsh/billing" && check["status"] == "fail"));
        env.cmd()
            .env("DSH_HOME", &home)
            .args(["workspace", "check", "--tool", "deepseek"])
            .assert()
            .failure()
            .stderr(contains("login changed"));
    }

    #[test]
    fn key_binding_survives_rename_removal_restore_and_native_reimport() {
        let env = TestEnv::new();
        env.add_fake_tool("dsh", "0.3.0-rc.4");
        env.cmd()
            .args([
                "add",
                "deepseek",
                "billing",
                "--api-key",
                "mock-secret-original",
            ])
            .assert()
            .success();
        let home = env.fake_home.join(".dsh-aisw/billing");
        let file = home.join(".credentials.yaml");
        let original = fs::read(&file).unwrap();
        env.cmd()
            .args(["rename", "deepseek", "billing", "team"])
            .assert()
            .success();
        let removed = env
            .cmd()
            .args(["remove", "deepseek", "team", "--yes", "--json"])
            .assert()
            .success()
            .get_output()
            .clone();
        let result: serde_json::Value = serde_json::from_slice(&removed.stdout).unwrap();
        let id = result["result"]["backup_ids"][0].as_str().unwrap();
        assert_eq!(fs::read(&file).unwrap(), original);
        env.cmd()
            .args(["backup", "restore", id, "--yes"])
            .assert()
            .success();
        env.cmd()
            .args(["use", "deepseek", "team", "--emit-env"])
            .assert()
            .success()
            .stdout(format!("export DSH_HOME='{}'\n", home.display()));
        env.cmd()
            .args(["remove", "deepseek", "team", "--yes", "--force"])
            .assert()
            .success();
        env.cmd()
            .env("DSH_HOME", &home)
            .args(["add", "deepseek", "linked", "--from-live", "--json"])
            .assert()
            .success()
            .stdout(contains("api_key"));
        assert_eq!(fs::read(&file).unwrap(), original);
        check_no_secrets(&env.aisw_home);
    }

    #[test]
    fn redirected_parent_of_managed_key_home_blocks_activation() {
        let env = TestEnv::new();
        env.add_fake_tool("dsh", "0.3.0-rc.4");
        env.cmd()
            .args(["add", "deepseek", "billing", "--api-key-stdin"])
            .write_stdin("mock-secret-original")
            .assert()
            .success();
        let parent = env.fake_home.join(".dsh-aisw");
        let moved = env.fake_home.join("moved");
        fs::rename(&parent, &moved).unwrap();
        symlink(&moved, &parent).unwrap();
        env.cmd()
            .args(["use", "deepseek", "billing", "--emit-env"])
            .assert()
            .failure()
            .stdout("")
            .stderr(contains("symlink"));
    }
}
