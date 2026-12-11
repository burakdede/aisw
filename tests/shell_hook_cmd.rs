// Integration tests for `aisw shell-hook`.
mod common;

use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

use common::TestEnv;
use predicates::str::contains;

const VALID_CODEX_KEY: &str = "sk-codex-test-key-12345";
const VALID_CODEX_KEY_ALT: &str = "sk-codex-test-key-67890";
const VALID_GEMINI_KEY: &str = "AIzatest1234567890ABCDEF";

fn hook_output(shell: &str) -> Vec<u8> {
    TestEnv::new()
        .cmd()
        .args(["shell-hook", shell])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone()
}

fn try_syntax_check(binary: &str, source: &[u8]) -> Option<bool> {
    let mut child = if binary == "fish" {
        Command::new(binary)
            .arg("--no-execute")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?
    } else if binary == "pwsh" {
        Command::new(binary)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$src = [Console]::In.ReadToEnd(); [scriptblock]::Create($src) | Out-Null",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?
    } else {
        Command::new(binary)
            .arg("-n")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?
    };
    child.stdin.take().unwrap().write_all(source).unwrap();
    Some(child.wait().unwrap().success())
}

fn add_codex_profile(env: &TestEnv, name: &str, key: &str) {
    env.add_fake_tool("codex", "codex 1.0.0");
    env.cmd()
        .args(["add", "codex", name, "--api-key", key])
        .assert()
        .success();
}

fn add_gemini_api_key_profile(env: &TestEnv, name: &str) {
    env.add_fake_tool("gemini", "gemini 0.9.0");
    env.cmd()
        .args(["add", "gemini", name, "--api-key", VALID_GEMINI_KEY])
        .assert()
        .success();
}

fn add_gemini_oauth_profile(env: &TestEnv, name: &str) {
    let profile_dir = env.aisw_home.join("profiles").join("gemini").join(name);
    fs::create_dir_all(&profile_dir).unwrap();
    fs::write(profile_dir.join("oauth_creds.json"), r#"{"token":"tok"}"#).unwrap();

    let config_path = env.aisw_home.join("config.json");
    let mut config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&config_path).unwrap()).unwrap();
    config["profiles"]["gemini"][name] = serde_json::json!({
        "added_at": "2026-03-30T00:00:00Z",
        "auth_method": "o_auth",
        "label": null
    });
    fs::write(config_path, serde_json::to_string_pretty(&config).unwrap()).unwrap();
}

fn assert_real_shell_hook_behavior(shell: &str) {
    let env = TestEnv::new();
    add_codex_profile(&env, "work", VALID_CODEX_KEY);
    add_codex_profile(&env, "oss", VALID_CODEX_KEY_ALT);
    add_gemini_api_key_profile(&env, "api");
    add_gemini_oauth_profile(&env, "oauth");

    let script = format!(
        r#"
export AISW_SHELL=fish FISH_VERSION=parent-fixture
eval "$(command aisw shell-hook {shell})"
printf 'sentinel=%s\n' "${{AISW_SHELL_HOOK-__unset__}}"
aisw use codex work >/dev/null
printf 'codex_isolated=%s\n' "${{CODEX_HOME-__unset__}}"
aisw use codex oss --state-mode shared >/dev/null
printf 'codex_shared=%s\n' "${{CODEX_HOME-__unset__}}"
aisw use gemini api >/dev/null
printf 'gemini_api=%s\n' "${{GEMINI_API_KEY-__unset__}}"
aisw use gemini oauth >/dev/null
printf 'gemini_oauth=%s\n' "${{GEMINI_API_KEY-__unset__}}"
aisw context create workspace --codex work --gemini api >/dev/null
aisw context use workspace >/dev/null
printf 'context_codex=%s\n' "${{CODEX_HOME-__unset__}}"
printf 'context_gemini=%s\n' "${{GEMINI_API_KEY-__unset__}}"
"#
    );

    let Some(output) = env.run_shell_script(shell, &script) else {
        return;
    };
    assert!(
        output.status.success(),
        "{shell} sourced hook script failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let expected_codex_home = env
        .aisw_home
        .join("profiles")
        .join("codex")
        .join("work")
        .display()
        .to_string();
    assert!(
        stdout.contains("sentinel=1"),
        "hook sentinel should be exported in {shell}\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("codex_isolated={expected_codex_home}")),
        "isolated codex use should export CODEX_HOME in {shell}\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains("codex_shared=__unset__"),
        "shared codex use should unset CODEX_HOME in {shell}\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("gemini_api={VALID_GEMINI_KEY}")),
        "gemini API key use should export GEMINI_API_KEY in {shell}\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains("gemini_oauth=__unset__"),
        "gemini OAuth use should unset GEMINI_API_KEY in {shell}\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("context_codex={expected_codex_home}")),
        "context use should export CODEX_HOME in {shell}\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("context_gemini={VALID_GEMINI_KEY}")),
        "context use should export GEMINI_API_KEY in {shell}\nstdout:\n{stdout}"
    );
}

fn assert_real_fish_shell_hook_behavior() {
    let env = TestEnv::new();
    add_codex_profile(&env, "work", VALID_CODEX_KEY);
    add_codex_profile(&env, "oss", VALID_CODEX_KEY_ALT);
    add_gemini_api_key_profile(&env, "api");
    add_gemini_oauth_profile(&env, "oauth");

    let script = r#"
command aisw shell-hook fish | source
printf 'sentinel=%s\n' "$AISW_SHELL_HOOK"
aisw use codex work >/dev/null
printf 'codex_isolated=%s\n' "$CODEX_HOME"
aisw use codex oss --state-mode shared >/dev/null
if set -q CODEX_HOME
    printf 'codex_shared=%s\n' "$CODEX_HOME"
else
    printf 'codex_shared=__unset__\n'
end
aisw use gemini api >/dev/null
printf 'gemini_api=%s\n' "$GEMINI_API_KEY"
aisw use gemini oauth >/dev/null
if set -q GEMINI_API_KEY
    printf 'gemini_oauth=%s\n' "$GEMINI_API_KEY"
else
    printf 'gemini_oauth=__unset__\n'
end
aisw use gemini oauth >/dev/null
printf 'gemini_oauth_repeat=%s\n' $status
aisw context create workspace --codex work --gemini api >/dev/null
aisw context use workspace >/dev/null
printf 'context_codex=%s\n' "$CODEX_HOME"
printf 'context_gemini=%s\n' "$GEMINI_API_KEY"
"#;

    let Some(output) = env.run_shell_script("fish", script) else {
        return;
    };
    assert!(
        output.status.success(),
        "fish sourced hook script failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("gemini_oauth_repeat=0"), "{stdout}");
    let expected_codex_home = env
        .aisw_home
        .join("profiles")
        .join("codex")
        .join("work")
        .display()
        .to_string();
    assert!(
        stdout.contains("sentinel=1"),
        "hook sentinel should be exported in fish\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("codex_isolated={expected_codex_home}")),
        "isolated codex use should export CODEX_HOME in fish\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains("codex_shared=__unset__"),
        "shared codex use should unset CODEX_HOME in fish\nstdout:\n{stdout}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains(&format!("gemini_api={VALID_GEMINI_KEY}")),
        "gemini API key use should export GEMINI_API_KEY in fish\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains("gemini_oauth=__unset__"),
        "gemini OAuth use should unset GEMINI_API_KEY in fish\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("context_codex={expected_codex_home}")),
        "context use should export CODEX_HOME in fish\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("context_gemini={VALID_GEMINI_KEY}")),
        "context use should export GEMINI_API_KEY in fish\nstdout:\n{stdout}"
    );
}

fn assert_real_pwsh_shell_hook_behavior() {
    let env = TestEnv::new();
    add_codex_profile(&env, "work", VALID_CODEX_KEY);
    add_codex_profile(&env, "oss", VALID_CODEX_KEY_ALT);
    add_gemini_api_key_profile(&env, "api");
    add_gemini_oauth_profile(&env, "oauth");

    let script = r#"
aisw shell-hook pwsh | Out-String | Invoke-Expression
Write-Output "sentinel=$env:AISW_SHELL_HOOK"
aisw use codex work *> $null
Write-Output "codex_isolated=$env:CODEX_HOME"
aisw use codex oss --state-mode shared *> $null
if ($null -eq $env:CODEX_HOME) {
    Write-Output "codex_shared=__unset__"
} else {
    Write-Output "codex_shared=$env:CODEX_HOME"
}
aisw use gemini api *> $null
Write-Output "gemini_api=$env:GEMINI_API_KEY"
aisw use gemini oauth *> $null
if ($null -eq $env:GEMINI_API_KEY) {
    Write-Output "gemini_oauth=__unset__"
} else {
    Write-Output "gemini_oauth=$env:GEMINI_API_KEY"
}
aisw context create workspace --codex work --gemini api *> $null
aisw context use workspace *> $null
Write-Output "context_codex=$env:CODEX_HOME"
Write-Output "context_gemini=$env:GEMINI_API_KEY"
"#;

    let Some(output) = env.run_shell_script("pwsh", script) else {
        return;
    };
    assert!(
        output.status.success(),
        "pwsh sourced hook script failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let expected_codex_home = env
        .aisw_home
        .join("profiles")
        .join("codex")
        .join("work")
        .display()
        .to_string();
    assert!(stdout.contains("sentinel=1"), "stdout:\n{stdout}");
    assert!(
        stdout.contains(&format!("codex_isolated={expected_codex_home}")),
        "stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("codex_shared=__unset__"),
        "stdout:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("gemini_api={VALID_GEMINI_KEY}")),
        "stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("gemini_oauth=__unset__"),
        "stdout:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("context_codex={expected_codex_home}")),
        "stdout:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("context_gemini={VALID_GEMINI_KEY}")),
        "stdout:\n{stdout}"
    );
}

#[test]
fn shell_hook_bash_exits_zero_with_expected_content() {
    TestEnv::new()
        .cmd()
        .args(["shell-hook", "bash"])
        .assert()
        .success()
        .stdout(contains("AISW_SHELL_HOOK"))
        .stdout(contains("aisw()"))
        .stdout(contains("--emit-env"));
}

#[test]
fn shell_hook_zsh_exits_zero_with_expected_content() {
    TestEnv::new()
        .cmd()
        .args(["shell-hook", "zsh"])
        .assert()
        .success()
        .stdout(contains("AISW_SHELL_HOOK"))
        .stdout(contains("aisw()"))
        .stdout(contains("--emit-env"));
}

#[test]
fn shell_hook_bash_and_zsh_output_identical() {
    let bash_out = hook_output("bash");
    let zsh_out = hook_output("zsh");
    assert_eq!(bash_out, zsh_out, "bash and zsh hooks should be identical");
}

#[test]
fn shell_hook_sentinel_is_exported() {
    TestEnv::new()
        .cmd()
        .args(["shell-hook", "bash"])
        .assert()
        .success()
        .stdout(contains("export AISW_SHELL_HOOK=1"));
}

#[test]
fn shell_hook_bash_is_valid_syntax() {
    let output = hook_output("bash");
    if let Some(ok) = try_syntax_check("bash", &output) {
        assert!(ok, "bash -n reported syntax errors in the hook");
    }
}

#[test]
fn shell_hook_zsh_is_valid_syntax() {
    let output = hook_output("zsh");
    if let Some(ok) = try_syntax_check("zsh", &output) {
        assert!(ok, "zsh -n reported syntax errors in the hook");
    }
}

#[test]
fn shell_hook_bash_updates_environment_in_real_shell() {
    assert_real_shell_hook_behavior("bash");
}

#[test]
fn shell_hook_zsh_updates_environment_in_real_shell() {
    assert_real_shell_hook_behavior("zsh");
}

#[test]
fn shell_hook_fish_exits_zero_with_expected_content() {
    TestEnv::new()
        .cmd()
        .args(["shell-hook", "fish"])
        .assert()
        .success()
        .stdout(contains("AISW_SHELL_HOOK"))
        .stdout(contains("function aisw"))
        .stdout(contains("--emit-env"))
        .stdout(contains("set -gx"));
}

#[test]
fn shell_hook_fish_sentinel_is_exported() {
    TestEnv::new()
        .cmd()
        .args(["shell-hook", "fish"])
        .assert()
        .success()
        .stdout(contains("set -gx AISW_SHELL_HOOK 1"));
}

#[test]
fn shell_hook_fish_is_valid_syntax() {
    let output = hook_output("fish");
    if let Some(ok) = try_syntax_check("fish", &output) {
        assert!(ok, "fish --no-execute reported syntax errors in the hook");
    }
}

#[test]
fn shell_hook_fish_updates_environment_in_real_shell() {
    assert_real_fish_shell_hook_behavior();
}

#[test]
fn shell_hook_pwsh_exits_zero_with_expected_content() {
    TestEnv::new()
        .cmd()
        .args(["shell-hook", "pwsh"])
        .assert()
        .success()
        .stdout(contains("AISW_SHELL_HOOK"))
        .stdout(contains("function global:aisw"))
        .stdout(contains("--emit-env"));
}

#[test]
fn shell_hook_pwsh_is_valid_syntax() {
    let output = hook_output("pwsh");
    if let Some(ok) = try_syntax_check("pwsh", &output) {
        assert!(ok, "pwsh reported syntax errors in the hook");
    }
}

#[test]
fn shell_hook_pwsh_updates_environment_in_real_shell() {
    assert_real_pwsh_shell_hook_behavior();
}

fn assert_shell_activation_recovery(shell: &str) {
    for (scenario, expected_status, expected_calls) in [
        ("export_failure", 17, 1),
        ("live_failure", 23, 2),
        ("prompt_failure", 0, 3),
    ] {
        let env = TestEnv::new();
        let hook = env.dir.path().join("hook");
        fs::write(&hook, hook_output(shell)).unwrap();
        #[cfg(unix)]
        env.add_script_tool(
            "aisw",
            r#"#!/bin/sh
printf '%s\n' "$*" >> "$AISW_CALL_LOG"
case "$1" in
  workspace) exit 31 ;;
esac
case " $* " in
  *' --emit-env '*)
    if [ "$AISW_SCENARIO" = export_failure ]; then
      case "$AISW_FIXTURE_SHELL" in
        fish) printf "set -gx ANTHROPIC_API_KEY 'must-not-apply'\n" ;;
        pwsh) printf "\044env:ANTHROPIC_API_KEY = 'must-not-apply'\n" ;;
        *) printf "export ANTHROPIC_API_KEY='must-not-apply'\n" ;;
      esac
      printf 'fixture activation refused\n' >&2
      exit 17
    fi
    exit 0 ;;
esac
if [ "$AISW_SCENARIO" = live_failure ]; then
  printf 'fixture live activation refused\n' >&2
  exit 23
fi
printf 'fixture switched\n'
"#,
        );
        #[cfg(windows)]
        {
            let source = env.dir.path().join("fixture.rs");
            fs::write(
                &source,
                r#"
use std::{env, fs::OpenOptions, io::Write, process::exit};
fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    let mut log = OpenOptions::new().create(true).append(true)
        .open(env::var("AISW_CALL_LOG").unwrap()).unwrap();
    writeln!(log, "{}", args.join(" ")).unwrap();
    if args[0] == "workspace" { exit(31); }
    let scenario = env::var("AISW_SCENARIO").unwrap();
    if args.iter().any(|arg| arg == "--emit-env") {
        if scenario == "export_failure" {
            println!("$env:ANTHROPIC_API_KEY = 'must-not-apply'");
            eprintln!("fixture activation refused");
            exit(17);
        }
        return;
    }
    if scenario == "live_failure" {
        eprintln!("fixture live activation refused");
        exit(23);
    }
    println!("fixture switched");
}
"#,
            )
            .unwrap();
            let output = Command::new("rustc")
                .arg(&source)
                .arg("-o")
                .arg(env.bin_dir.join("aisw.exe"))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let mut script = match shell {
            "fish" => format!(
                "source '{}'\nset -gx ANTHROPIC_API_KEY foreign-fixture\naisw use claude work\nset result $status\nprintf 'result=%s\\nkey=%s\\n' $result $ANTHROPIC_API_KEY\n",
                hook.display()
            ),
            "pwsh" => format!(
                "Get-Content -Raw '{}' | Invoke-Expression\n$env:ANTHROPIC_API_KEY = 'foreign-fixture'\naisw use claude work\n$result = $LASTEXITCODE\nWrite-Output \"result=$result\"\nWrite-Output \"key=$env:ANTHROPIC_API_KEY\"\n",
                hook.display()
            ),
            _ => format!(
                ". '{}'\nexport ANTHROPIC_API_KEY=foreign-fixture\naisw use claude work\nresult=$?\nprintf 'result=%s\\nkey=%s\\n' \"$result\" \"$ANTHROPIC_API_KEY\"\n",
                hook.display()
            ),
        };
        if scenario == "prompt_failure" && matches!(shell, "bash" | "zsh") {
            script.insert_str(0, "set -e\n");
        }
        let Some(mut command) = env.shell_cmd(shell) else {
            assert!(
                !cfg!(windows) || shell != "pwsh",
                "Windows requires PowerShell"
            );
            continue;
        };
        command
            .env("AISW_SCENARIO", scenario)
            .env("AISW_FIXTURE_SHELL", shell)
            .env("AISW_CALL_LOG", env.dir.path().join("calls"));
        if shell == "pwsh" {
            command.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
        } else {
            command.args(["-c", &script]);
        }
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stdout.contains(&format!("result={expected_status}")),
            "{shell}/{scenario}: stdout={stdout}\nstderr={stderr}"
        );
        assert!(
            stdout.contains("key=foreign-fixture"),
            "{shell}/{scenario}: {stdout}"
        );
        assert!(!stdout.contains("must-not-apply"));
        let calls = fs::read_to_string(env.dir.path().join("calls")).unwrap();
        assert_eq!(
            calls.lines().count(),
            expected_calls,
            "{shell}/{scenario}: {calls}"
        );
        if scenario == "export_failure" {
            assert_eq!(stderr.matches("fixture activation refused").count(), 1);
        }
        if scenario == "prompt_failure" {
            assert!(stdout.contains("fixture switched"));
        }
    }
}

#[test]
fn shell_hook_bash_preserves_activation_failures() {
    assert_shell_activation_recovery("bash");
}

#[test]
fn shell_hook_zsh_preserves_activation_failures() {
    assert_shell_activation_recovery("zsh");
}

#[test]
fn shell_hook_fish_preserves_activation_failures() {
    assert_shell_activation_recovery("fish");
}

#[test]
fn shell_hook_pwsh_preserves_activation_failures() {
    assert_shell_activation_recovery("pwsh");
}

fn assert_claude_conflict_preserves_shell(shell: &str) {
    let env = TestEnv::new();
    env.add_fake_tool("claude", "claude 2.1.346");
    env.cmd()
        .args([
            "add",
            "claude",
            "work",
            "--api-key",
            "sk-ant-synthetic-recovery",
        ])
        .assert()
        .success();
    let before = env.read_home_file("config.json");
    let hook = env.dir.path().join("hook");
    fs::write(&hook, hook_output(shell)).unwrap();
    let script = match shell {
        "fish" => format!(
            "source '{}'\nset -gx ANTHROPIC_AUTH_TOKEN foreign-token\nset -gx ANTHROPIC_API_KEY foreign-key\naisw use claude work\nset result $status\nprintf 'result=%s\\nkey=%s\\ntoken=%s\\n' $result $ANTHROPIC_API_KEY $ANTHROPIC_AUTH_TOKEN\n",
            hook.display()
        ),
        "pwsh" => format!(
            "Get-Content -Raw '{}' | Invoke-Expression\n$env:ANTHROPIC_AUTH_TOKEN = 'foreign-token'\n$env:ANTHROPIC_API_KEY = 'foreign-key'\naisw use claude work\n$result = $LASTEXITCODE\nWrite-Output \"result=$result\"\nWrite-Output \"key=$env:ANTHROPIC_API_KEY\"\nWrite-Output \"token=$env:ANTHROPIC_AUTH_TOKEN\"\n",
            hook.display()
        ),
        _ => format!(
            ". '{}'\nexport ANTHROPIC_AUTH_TOKEN=foreign-token ANTHROPIC_API_KEY=foreign-key\naisw use claude work\nresult=$?\nprintf 'result=%s\\nkey=%s\\ntoken=%s\\n' \"$result\" \"$ANTHROPIC_API_KEY\" \"$ANTHROPIC_AUTH_TOKEN\"\n",
            hook.display()
        ),
    };
    let Some(output) = env.run_shell_script(shell, &script) else {
        assert!(
            !cfg!(windows) || shell != "pwsh",
            "Windows requires PowerShell"
        );
        return;
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stdout.contains("result=1"),
        "{shell}: stdout={stdout}\nstderr={stderr}"
    );
    assert!(stdout.contains("key=foreign-key"));
    assert!(stdout.contains("token=foreign-token"));
    assert_eq!(stderr.matches("ANTHROPIC_AUTH_TOKEN overrides").count(), 1);
    let recovery = match shell {
        "fish" => "set -e ANTHROPIC_AUTH_TOKEN",
        "pwsh" => "Remove-Item Env:ANTHROPIC_AUTH_TOKEN",
        _ => "unset ANTHROPIC_AUTH_TOKEN",
    };
    assert!(stderr.contains(recovery), "{shell}: {stderr}");
    assert!(!stderr.contains("foreign-token"));
    assert!(!stderr.contains("foreign-key"));
    assert!(!stdout.contains("sk-ant-synthetic-recovery"));
    assert_eq!(env.read_home_file("config.json"), before);
}

#[test]
fn shell_hook_bash_preserves_conflicting_claude_credentials() {
    assert_claude_conflict_preserves_shell("bash");
}

#[test]
fn shell_hook_zsh_preserves_conflicting_claude_credentials() {
    assert_claude_conflict_preserves_shell("zsh");
}

#[test]
fn shell_hook_fish_preserves_conflicting_claude_credentials() {
    assert_claude_conflict_preserves_shell("fish");
}

#[test]
fn shell_hook_pwsh_preserves_conflicting_claude_credentials() {
    assert_claude_conflict_preserves_shell("pwsh");
}

fn assert_explicit_hook_output(shell: &str) {
    for (mode, expected_status) in [("--emit-env", 0), ("--json", 0), ("--progress-json", 2)] {
        let env = TestEnv::new();
        add_codex_profile(&env, "work", VALID_CODEX_KEY);
        let hook = env.dir.path().join("hook");
        fs::write(&hook, hook_output(shell)).unwrap();
        let destination = env.dir.path().join("output");
        let script = match shell {
            "fish" => format!(
                "source '{}'\nset -gx CODEX_HOME '{}'\naisw use codex work {mode} > '{}'\nset result $status\nprintf 'result=%s\\nparent=%s\\n' $result $CODEX_HOME\n",
                hook.display(), env.fake_home.join("original").display(), destination.display()
            ),
            "pwsh" => format!(
                "Get-Content -Raw '{}' | Invoke-Expression\n$env:CODEX_HOME = '{}'\naisw use codex work {mode} | Set-Content '{}'\n$result = $LASTEXITCODE\nWrite-Output \"result=$result\"\nWrite-Output \"parent=$env:CODEX_HOME\"\n",
                hook.display(), env.fake_home.join("original").display(), destination.display()
            ),
            _ => format!(
                ". '{}'\nexport CODEX_HOME='{}'\naisw use codex work {mode} > '{}'\nresult=$?\nprintf 'result=%s\\nparent=%s\\n' \"$result\" \"$CODEX_HOME\"\n",
                hook.display(), env.fake_home.join("original").display(), destination.display()
            ),
        };
        let Some(output) = env.run_shell_script(shell, &script) else {
            assert!(
                !cfg!(windows) || shell != "pwsh",
                "Windows requires PowerShell"
            );
            continue;
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stdout.contains(&format!("result={expected_status}")),
            "{shell}/{mode}: {stdout}\n{stderr}"
        );
        assert!(stdout.contains(&format!(
            "parent={}",
            env.fake_home.join("original").display()
        )));
        let emitted = fs::read_to_string(destination).unwrap();
        if mode != "--emit-env" {
            let json: serde_json::Value = serde_json::from_str(&emitted).unwrap();
            assert_eq!(json["ok"], expected_status == 0);
        } else {
            assert!(emitted.contains("CODEX_HOME"), "{shell}: {emitted}");
        }
    }
}

#[test]
fn shell_hook_bash_preserves_explicit_output() {
    assert_explicit_hook_output("bash");
}

#[test]
fn shell_hook_zsh_preserves_explicit_output() {
    assert_explicit_hook_output("zsh");
}

#[test]
fn shell_hook_fish_preserves_explicit_output() {
    assert_explicit_hook_output("fish");
}

#[test]
fn shell_hook_pwsh_preserves_explicit_output() {
    assert_explicit_hook_output("pwsh");
}
