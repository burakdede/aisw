use std::fs::{self, File};
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use semver::Version;

use crate::cli::{Cli, Command as Action, ContextCommand, WorkspaceCommand};
use crate::config::ConfigStore;
use crate::live_apply::validate_live_path;

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "https://github.com/burakdede/aisw/releases/latest";
const DAY: Duration = Duration::from_secs(86_400);

pub(crate) fn for_command(cli: &Cli) {
    if cli.quiet || cli.non_interactive || crate::runtime::is_machine_mode() {
        return;
    }
    match &cli.command {
        Action::Version(_)
        | Action::Capabilities(_)
        | Action::ShellHook(_)
        | Action::Uninstall(_) => return,
        Action::Use(args) if args.emit_env => return,
        Action::Context(args) if matches!(&args.command, ContextCommand::Use(selection) if selection.emit_env) => {
            return
        }
        Action::Workspace(args) if matches!(args.command, WorkspaceCommand::Check(_)) => return,
        _ => {}
    }
    show();
}

pub(crate) fn show() {
    if !io::stdin().is_terminal()
        || !io::stdout().is_terminal()
        || !io::stderr().is_terminal()
        || std::env::var_os("CI").is_some()
        || std::env::var("AISW_NO_HINTS").as_deref() == Ok("1")
    {
        return;
    }
    let Ok(home) = ConfigStore::aisw_home() else {
        return;
    };
    let check = std::env::var("AISW_NO_UPDATE_CHECK").as_deref() != Ok("1");
    if let Ok(Some(message)) = notice(&home, check) {
        let _ = writeln!(io::stderr(), "{message}");
    }
}

fn notice(home: &Path, check: bool) -> anyhow::Result<Option<String>> {
    let dir = home.join("notices");
    validate_live_path(home, &dir)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(&dir)?;
    let lock = dir.join("lock");
    validate_live_path(&dir, &lock)?;
    let guard = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock)?;
    fs2::FileExt::try_lock_exclusive(&guard)?;

    if check {
        let cache = dir.join("latest");
        validate_live_path(&dir, &cache)?;
        let latest = cached_upgrade(&cache);
        if let Some(output) = claim(&cache, DAY)? {
            refresh(output);
        }
        if let Some(version) = latest {
            return Ok(claim(&dir.join("reminder"), DAY)?.map(|_| {
                let exe = std::env::current_exe().ok();
                let home = crate::runtime::user_home();
                let cargo = std::env::var_os("CARGO_HOME")
                    .map(std::path::PathBuf::from)
                    .or_else(|| home.as_ref().map(|dir| dir.join(".cargo")));
                let action = update_action(exe.as_deref(), home.as_deref(), cargo.as_deref());
                format!("aisw {version} available · {action}")
            }));
        }
    }

    const FEATURE_RELEASE: &str = "0.3.14";
    let seen = dir.join(format!("feature-{FEATURE_RELEASE}"));
    Ok(File::create_new(seen).ok().map(|_| {
        format!("New in aisw {FEATURE_RELEASE} · Try DeepSeek with aisw add deepseek work")
    }))
}

fn update_action(exe: Option<&Path>, home: Option<&Path>, cargo: Option<&Path>) -> &'static str {
    if let Some(bin) = exe.and_then(Path::parent) {
        if bin.file_name().is_some_and(|name| name == "bin")
            && bin
                .parent()
                .and_then(Path::parent)
                .is_some_and(|dir| dir.ends_with("Cellar/aisw"))
        {
            return "Run brew upgrade aisw";
        }
        if cargo.is_some_and(|dir| bin == dir.join("bin")) {
            return "Run cargo install aisw --locked";
        }
        if cfg!(unix) && home.is_some_and(|dir| bin == dir.join(".local/bin")) {
            return "Run curl -fsSL https://raw.githubusercontent.com/burakdede/aisw/main/install.sh | sh";
        }
    }
    "Download from https://github.com/burakdede/aisw/releases/latest"
}

fn claim(path: &Path, interval: Duration) -> io::Result<Option<File>> {
    if let Ok(meta) = path.symlink_metadata() {
        if !meta.is_file() || meta.modified()?.elapsed().is_ok_and(|age| age < interval) {
            return Ok(None);
        }
        fs::remove_file(path)?;
    }
    File::create_new(path).map(Some)
}

fn cached_upgrade(path: &Path) -> Option<Version> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 160 || meta.modified().ok()?.elapsed().ok()? > DAY * 2 {
        return None;
    }
    newer_release(&fs::read_to_string(path).ok()?, CURRENT)
}

fn newer_release(url: &str, installed: &str) -> Option<Version> {
    let tag = url.strip_prefix("https://github.com/burakdede/aisw/releases/tag/v")?;
    let latest = Version::parse(tag).ok()?;
    let current = Version::parse(installed).ok()?;
    (latest.pre.is_empty() && latest.build.is_empty() && latest > current).then_some(latest)
}

fn refresh(output: File) {
    // Capture only GitHub's redirect target. No shell, user curl settings,
    // inherited credentials, response body or redirect following.
    #[cfg(windows)]
    let (curl, sink) = (
        std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default())
            .join("System32/curl.exe"),
        "NUL",
    );
    #[cfg(not(windows))]
    let (curl, sink) = (std::path::PathBuf::from("/usr/bin/curl"), "/dev/null");
    if !curl.is_absolute() {
        return;
    }
    let mut cmd = Command::new(curl);
    cmd.env_clear()
        .args([
            "-q",
            "--silent",
            "--fail",
            "--head",
            "--max-time",
            "5",
            "--output",
            sink,
            "--write-out",
            "%{redirect_url}",
            LATEST,
        ])
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // A short-lived terminal may close as soon as aisw exits.
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    if let Ok(mut child) = cmd.spawn() {
        let _ = std::thread::Builder::new().spawn(move || {
            let _ = child.wait();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_newer_stable_project_release_can_reach_the_terminal() {
        let root = "https://github.com/burakdede/aisw/releases/tag/v";
        let parse = |s: &str| newer_release(&format!("{root}{s}"), "0.9.9");
        assert_eq!(parse("0.10.0"), Some(Version::new(0, 10, 0)));
        for invalid in [
            "0.9.8",
            "0.9.9",
            "1.0.0-beta.1",
            "1.0.0+build",
            "1.0.0\nInjected",
            "1.0.0\x1b[2J",
            "1.2.3/extra",
        ] {
            assert_eq!(parse(invalid), None);
        }
        assert_eq!(
            newer_release("https://example.org/releases/tag/v9.0.0", "0.9.9"),
            None
        );
    }

    #[test]
    fn upgrade_command_matches_the_running_executable_location() {
        let action = |path: &str| {
            update_action(
                Some(Path::new(path)),
                Some(Path::new("/home/dev")),
                Some(Path::new("/custom/cargo")),
            )
        };
        assert_eq!(
            action("/opt/homebrew/Cellar/aisw/0.3.14/bin/aisw"),
            "Run brew upgrade aisw"
        );
        assert_eq!(
            action("/custom/cargo/bin/aisw"),
            "Run cargo install aisw --locked"
        );
        assert!(action("/other/Cellar/example/0.1/bin/aisw").starts_with("Download from"));
        if cfg!(unix) {
            assert!(action("/home/dev/.local/bin/aisw").ends_with("/install.sh | sh"));
        }
    }
}
