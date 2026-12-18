#![cfg(unix)]

mod common;

use common::TestEnv;
use std::fs;

#[test]
fn bare_launch_preserves_help_and_shows_the_feature_only_once() {
    let env = TestEnv::new();
    let first = env.run_in_pty(&[], "");
    assert_eq!(first.exit_code, 2);
    assert!(first.output.contains("Usage: aisw"));
    assert!(
        first.output.contains("aisw add deepseek work"),
        "{}",
        first.output
    );
    let next = env.run_in_pty(&["list"], "");
    assert_eq!(next.exit_code, 0);
    assert!(!next.output.contains("New in"));
    assert!(!env.aisw_home.join("notices/latest").exists());
}

#[test]
fn cached_upgrade_has_priority_and_respects_opt_out_and_throttling() {
    let env = TestEnv::new();
    let dir = env.aisw_home.join("notices");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("latest"),
        "https://github.com/burakdede/aisw/releases/tag/v10.0.1",
    )
    .unwrap();
    let run = || env.run_in_pty_with_env(&["list"], "", &[("AISW_NO_UPDATE_CHECK", "0")]);
    let first = run();
    assert_eq!(first.exit_code, 0);
    assert!(
        first.output.contains("10.0.1 available"),
        "{}",
        first.output
    );
    assert!(!first.output.contains("New in"));
    assert!(!run().output.contains("available"));
    let reminder = fs::File::options()
        .write(true)
        .open(dir.join("reminder"))
        .unwrap();
    reminder
        .set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    assert!(run().output.contains("10.0.1 available"));
}

#[test]
fn automation_does_not_consume_or_request_notices() {
    let env = TestEnv::new();
    for args in [
        &["list", "--json"][..],
        &["--quiet", "list"],
        &["--non-interactive", "list"],
        &["shell-hook", "bash"],
        &["workspace", "check", "--prompt"],
        &["use", "claude", "missing", "--emit-env"],
        &["context", "use", "missing", "--emit-env"],
        &["--version"],
        &["version"],
        &["--help"],
    ] {
        let out = env.run_in_pty(args, "");
        assert!(!out.output.contains("New in"), "{args:?}");
    }
    for vars in [&[("CI", "1")][..], &[("AISW_NO_HINTS", "1")]] {
        assert!(!env
            .run_in_pty_with_env(&["list"], "", vars)
            .output
            .contains("New in"));
    }
    assert!(env.output(&["list"]).status.success());
    assert!(!env.aisw_home.join("notices").exists());
    assert!(env.run_in_pty(&["list"], "").output.contains("New in"));
}

#[test]
fn offline_and_disabled_checks_do_not_retry_or_display_cached_updates() {
    let env = TestEnv::new();
    let dir = env.aisw_home.join("notices");
    fs::create_dir(&dir).unwrap();
    let cache = dir.join("latest");
    fs::write(
        &cache,
        "https://github.com/burakdede/aisw/releases/tag/v10.0.1",
    )
    .unwrap();
    let disabled = env.run_in_pty(&["list"], "");
    assert!(disabled.output.contains("New in"));
    assert!(!disabled.output.contains("available"));
    assert!(!dir.join("reminder").exists());

    fs::write(&cache, "").unwrap();
    let failed_at = cache.metadata().unwrap().modified().unwrap();
    let next = env.run_in_pty_with_env(&["list"], "", &[("AISW_NO_UPDATE_CHECK", "0")]);
    assert_eq!(next.exit_code, 0);
    assert!(!next.output.contains("available"));
    assert_eq!(cache.metadata().unwrap().modified().unwrap(), failed_at);
}

#[test]
fn symlinked_notice_directory_cannot_redirect_the_background_write() {
    let env = TestEnv::new();
    let target = env.fake_home.join("other");
    fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, env.aisw_home.join("notices")).unwrap();
    let out = env.run_in_pty_with_env(&["list"], "", &[("AISW_NO_UPDATE_CHECK", "0")]);
    assert_eq!(out.exit_code, 0);
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
}
