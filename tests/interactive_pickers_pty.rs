mod common;

#[cfg(unix)]
mod unix {
    use std::fs;
    use std::io::{Read, Write};

    use portable_pty::{native_pty_system, CommandBuilder, PtySize};

    use super::common::TestEnv;

    const VALID_CLAUDE_KEY: &str = "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    const VALID_CLAUDE_KEY_ALT: &str = "sk-ant-api03-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";

    fn add_claude(env: &TestEnv, name: &str, key: &str) {
        env.add_fake_tool("claude", "claude 2.3.0");
        env.cmd()
            .args(["add", "claude", name, "--api-key", key])
            .assert()
            .success();
    }

    #[test]
    fn remove_without_profile_uses_tty_picker() {
        let env = TestEnv::new();
        add_claude(&env, "default", VALID_CLAUDE_KEY);
        add_claude(&env, "work", VALID_CLAUDE_KEY_ALT);

        // Sorted picker order is default,work; Enter chooses default.
        let result = env.run_in_pty(&["remove", "claude", "--yes", "--force"], "\n");
        assert_eq!(
            result.exit_code, 0,
            "remove picker should succeed, output:\n{}",
            result.output
        );

        let default_dir = env.home_file("profiles/claude/default");
        let work_dir = env.home_file("profiles/claude/work");
        assert!(!default_dir.exists(), "default should be removed");
        assert!(work_dir.exists(), "work should remain");
    }

    #[test]
    fn rename_without_old_name_uses_tty_picker() {
        let env = TestEnv::new();
        add_claude(&env, "default", VALID_CLAUDE_KEY);
        add_claude(&env, "work", VALID_CLAUDE_KEY_ALT);
        env.cmd().args(["use", "claude", "work"]).assert().success();

        // Active profile defaults in picker; Enter picks "work".
        let result = env.run_in_pty(&["rename", "claude", "renamed"], "\n");
        assert_eq!(
            result.exit_code, 0,
            "rename picker should succeed, output:\n{}",
            result.output
        );

        let renamed_dir = env.home_file("profiles/claude/renamed");
        let work_dir = env.home_file("profiles/claude/work");
        assert!(renamed_dir.exists(), "selected profile should be renamed");
        assert!(!work_dir.exists(), "old profile dir should be gone");

        let config: serde_json::Value =
            serde_json::from_str(&env.read_home_file("config.json")).unwrap();
        assert_eq!(config["active"]["claude"], "renamed");
    }

    #[test]
    fn backup_restore_without_id_uses_tty_picker() {
        let env = TestEnv::new();
        add_claude(&env, "work", VALID_CLAUDE_KEY);
        env.cmd().args(["use", "claude", "work"]).assert().success();

        let cred_path = env.home_file("profiles/claude/work/.credentials.json");
        let original = fs::read(&cred_path).expect("expected credentials file");
        fs::write(&cred_path, b"{\"apiKey\":\"tampered\"}").expect("failed to tamper file");

        // Enter chooses first backup id in picker.
        let result = env.run_in_pty(&["backup", "restore", "--yes"], "\n");
        assert_eq!(
            result.exit_code, 0,
            "backup restore picker should succeed, output:\n{}",
            result.output
        );

        let restored = fs::read(&cred_path).expect("expected restored credentials file");
        assert_eq!(
            restored, original,
            "credentials should be restored from backup"
        );
    }

    #[test]
    fn use_without_profile_uses_tty_picker() {
        let env = TestEnv::new();
        add_claude(&env, "default", VALID_CLAUDE_KEY);
        add_claude(&env, "work", VALID_CLAUDE_KEY_ALT);
        env.cmd().args(["use", "claude", "work"]).assert().success();

        // Active profile is pre-selected in picker; Enter selects "work".
        let result = env.run_in_pty(&["use", "claude"], "\n");
        assert_eq!(
            result.exit_code, 0,
            "use picker should succeed, output:\n{}",
            result.output
        );

        let config: serde_json::Value =
            serde_json::from_str(&env.read_home_file("config.json")).unwrap();
        assert_eq!(config["active"]["claude"], "work");
    }

    const DOWN_TWICE_ENTER: &str = "\x1b[B\x1b[B\n";

    /// Source the hook in a real shell on a PTY, run `command`, answer the
    /// picker once it is drawn, and return everything the terminal showed.
    fn run_hooked_shell(env: &TestEnv, shell: &str, command: &str, keys: &str) -> Option<String> {
        let binary = which::which(shell).ok()?;
        let hook = env.dir.path().join("hook");
        fs::write(&hook, env.output(&["shell-hook", shell]).stdout).unwrap();
        let hook = hook.display();
        let (args, script) = match shell {
            "fish" => (
                vec!["--no-config", "-c"],
                format!("source '{hook}'\n{command}\necho result=$status\necho \"config_dir=$CLAUDE_CONFIG_DIR\"\n"),
            ),
            "pwsh" => (
                vec!["-NoProfile", "-Command"],
                format!("Get-Content -Raw '{hook}' | Invoke-Expression\n{command}\nWrite-Output \"result=$LASTEXITCODE\"\nWrite-Output \"config_dir=$env:CLAUDE_CONFIG_DIR\"\n"),
            ),
            _ => (
                if shell == "zsh" {
                    vec!["-f", "-c"]
                } else {
                    vec!["--noprofile", "--norc", "-c"]
                },
                format!(". '{hook}'\n{command}\necho result=$?\necho \"config_dir=$CLAUDE_CONFIG_DIR\"\n"),
            ),
        };

        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 250,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let mut cmd = CommandBuilder::new(binary);
        cmd.args(args);
        cmd.arg(script);
        cmd.env("AISW_HOME", &env.aisw_home);
        cmd.env("HOME", &env.fake_home);
        cmd.env("AISW_TEST_USER_HOME", &env.fake_home);
        cmd.env("AISW_KEYRING_TEST_DIR", env.fake_home.join("keychain"));
        cmd.env("AISW_NO_UPDATE_CHECK", "1");
        cmd.env("AISW_NO_HINTS", "1");
        cmd.env("PATH", env.shell_path());
        for key in ["CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME"] {
            cmd.env_remove(key);
        }
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);

        let mut writer = pair.master.take_writer().unwrap();
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut output = Vec::new();
        let mut answered = false;
        let mut buffer = [0_u8; 1024];
        while let Ok(read @ 1..) = reader.read(&mut buffer) {
            output.extend_from_slice(&buffer[..read]);
            if !answered && String::from_utf8_lossy(&output).contains("Set filter") {
                writer.write_all(keys.as_bytes()).unwrap();
                answered = true;
            }
        }
        child.wait().unwrap();
        Some(String::from_utf8_lossy(&output).into_owned())
    }

    fn two_claude_profiles() -> TestEnv {
        let env = TestEnv::new();
        add_claude(&env, "default", VALID_CLAUDE_KEY);
        add_claude(&env, "work", VALID_CLAUDE_KEY_ALT);
        env
    }

    fn assert_hooked_picker_switches(shell: &str) {
        let env = two_claude_profiles();
        let Some(output) = run_hooked_shell(&env, shell, "aisw use claude", DOWN_TWICE_ENTER)
        else {
            return;
        };
        let work_dir = env.home_file("profiles/claude/work");

        assert!(output.contains("result=0"), "{shell}: {output}");
        assert!(
            output.contains(&format!("config_dir={}", work_dir.display())),
            "{shell}: {output}"
        );
        assert!(!output.contains("__aisw_picked"), "{shell}: {output}");
        assert!(!output.contains(VALID_CLAUDE_KEY_ALT), "{shell}: {output}");
        let config: serde_json::Value =
            serde_json::from_str(&env.read_home_file("config.json")).unwrap();
        assert_eq!(config["active"]["claude"], "work", "{shell}: {output}");
    }

    #[test]
    fn bash_hook_without_profile_uses_tty_picker() {
        assert_hooked_picker_switches("bash");
    }

    #[test]
    fn zsh_hook_without_profile_uses_tty_picker() {
        assert_hooked_picker_switches("zsh");
    }

    #[test]
    fn fish_hook_without_profile_uses_tty_picker() {
        assert_hooked_picker_switches("fish");
    }

    #[test]
    fn pwsh_hook_without_profile_uses_tty_picker() {
        assert_hooked_picker_switches("pwsh");
    }

    #[test]
    fn hooked_picker_cancel_and_noninteractive_calls_change_nothing() {
        for shell in ["bash", "zsh", "fish", "pwsh"] {
            let env = two_claude_profiles();
            let before = env.read_home_file("config.json");

            // Ctrl-C at the picker.
            let Some(output) = run_hooked_shell(&env, shell, "aisw use claude", "\x03") else {
                continue;
            };
            assert!(output.contains("Set filter"), "{shell}: {output}");
            assert_eq!(env.read_home_file("config.json"), before, "{shell}");

            let null = if shell == "pwsh" { "$null |" } else { "" };
            let redirect = if shell == "pwsh" { "" } else { "</dev/null" };
            for command in [
                format!("{null} aisw use claude {redirect} --non-interactive"),
                "aisw use claude --emit-env".to_owned(),
            ] {
                let output = run_hooked_shell(&env, shell, &command, "").unwrap();
                assert!(output.contains("result=1"), "{shell}: {output}");
                assert!(!output.contains("Set filter"), "{shell}: {output}");
                assert!(output.contains("config_dir=\r\n"), "{shell}: {output}");
                assert_eq!(env.read_home_file("config.json"), before, "{shell}");
            }
        }
    }

    #[test]
    fn hooked_picker_failed_switch_changes_nothing() {
        for shell in ["bash", "zsh", "fish", "pwsh"] {
            let env = two_claude_profiles();
            fs::remove_dir_all(env.home_file("profiles/claude/work")).unwrap();
            let before = env.read_home_file("config.json");

            let Some(output) = run_hooked_shell(&env, shell, "aisw use claude", DOWN_TWICE_ENTER)
            else {
                continue;
            };
            assert!(output.contains("Set filter"), "{shell}: {output}");
            assert!(output.contains("result=1"), "{shell}: {output}");
            assert!(output.contains("config_dir=\r\n"), "{shell}: {output}");
            assert_eq!(env.read_home_file("config.json"), before, "{shell}");
        }
    }

    #[test]
    fn hook_preview_without_opt_in_still_requires_a_profile_name() {
        // A hook loaded before the upgrade cannot forward a picked name.
        let env = two_claude_profiles();
        let result = env.run_in_pty_with_env(
            &["use", "claude", "--emit-env"],
            "",
            &[("AISW_SHELL_HOOK", "preview")],
        );
        assert_ne!(result.exit_code, 0, "{}", result.output);
        assert!(
            result.output.contains("requires an explicit profile name"),
            "{}",
            result.output
        );
    }
}

#[cfg(not(unix))]
#[test]
fn interactive_picker_pty_placeholder_non_unix() {
    // PTY integration coverage is Unix-gated. Windows behavior is covered by
    // non-interactive deterministic tests.
}
