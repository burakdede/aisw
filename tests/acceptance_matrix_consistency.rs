use std::path::PathBuf;

fn extract_backtick_spans(markdown: &str) -> Vec<String> {
    let mut spans = Vec::new();
    let mut in_code = false;
    let mut current = String::new();

    for ch in markdown.chars() {
        if ch == '`' {
            if in_code {
                spans.push(current.clone());
                current.clear();
                in_code = false;
            } else {
                in_code = true;
            }
            continue;
        }

        if in_code {
            current.push(ch);
        }
    }

    spans
}

fn referenced_rs_path(span: &str) -> Option<&str> {
    let trimmed = span.trim();
    if !(trimmed.starts_with("tests/") || trimmed.starts_with("src/")) {
        return None;
    }
    if !trimmed.ends_with(".rs") {
        return None;
    }
    Some(trimmed)
}

fn referenced_test_symbol(span: &str) -> Option<(&str, &str)> {
    let trimmed = span.trim();
    if !trimmed.starts_with("tests/") {
        return None;
    }

    let (path, symbol) = trimmed.split_once("::")?;
    if !path.ends_with(".rs") || symbol.is_empty() {
        return None;
    }
    Some((path, symbol))
}

#[test]
fn acceptance_matrix_references_existing_files_and_tests() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let matrix_path = repo_root.join("docs").join("acceptance-matrix.md");
    let matrix = std::fs::read_to_string(&matrix_path)
        .expect("acceptance-matrix.md should be readable in repo");

    let spans = extract_backtick_spans(&matrix);
    assert!(
        !spans.is_empty(),
        "expected at least one backtick span in {}",
        matrix_path.display()
    );

    for span in spans {
        if let Some(path) = referenced_rs_path(&span) {
            let absolute = repo_root.join(path);
            assert!(
                absolute.exists(),
                "referenced Rust file does not exist in docs/acceptance-matrix.md: {}",
                path
            );
        }

        if let Some((path, symbol)) = referenced_test_symbol(&span) {
            let absolute = repo_root.join(path);
            assert!(
                absolute.exists(),
                "referenced test file does not exist in docs/acceptance-matrix.md: {}",
                path
            );

            let file_contents = std::fs::read_to_string(&absolute).unwrap_or_else(|_| {
                panic!(
                    "referenced test file should be readable: {}",
                    absolute.display()
                )
            });
            let needle = format!("fn {}(", symbol);
            assert!(
                file_contents.contains(&needle),
                "referenced test symbol is missing from {}: {}",
                path,
                symbol
            );
        }
    }
}

#[test]
fn acceptance_matrix_records_current_versioned_agent_baseline() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let matrix_path = repo_root.join("docs").join("acceptance-matrix.md");
    let matrix = std::fs::read_to_string(&matrix_path)
        .expect("acceptance-matrix.md should be readable in repo");

    assert!(
        matrix.contains("## Versioned compatibility baseline"),
        "acceptance matrix should include a versioned compatibility section"
    );
    assert!(
        matrix.contains("verified on 2026-12-11"),
        "versioned compatibility baseline should record its verification date"
    );
    assert!(
        matrix.contains("against the v0.3.12 candidate at commit `4a018c1`"),
        "versioned compatibility baseline should identify the aisw baseline"
    );

    for expected in [
        ("Claude Code", "v2.1.346"),
        ("Codex CLI", "rust-v0.177.1"),
        ("Gemini CLI", "v0.73.0"),
        ("Antigravity CLI", "1.5.29"),
    ] {
        let row_marker = format!("| {} | `{}` |", expected.0, expected.1);
        assert!(
            matrix.contains(&row_marker),
            "versioned compatibility baseline is missing {} {}",
            expected.0,
            expected.1
        );
    }
}

#[test]
fn website_command_docs_preserve_compatibility_warning() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let canonical = std::fs::read_to_string(repo_root.join("docs/commands.md"))
        .expect("canonical command docs should be readable");
    let website = std::fs::read_to_string(repo_root.join("website/src/content/docs/commands.md"))
        .expect("website command docs should be readable");
    let warning = "Prerelease and build-metadata suffixes are treated as unparseable so an\nunaudited build cannot be mistaken for the pinned stable release.";

    assert!(canonical.contains(warning));
    assert!(
        website.contains(warning),
        "website command docs must preserve the compatibility warning"
    );
}

#[test]
fn website_security_docs_preserve_recovery_failure_guarantees() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let canonical = std::fs::read_to_string(repo_root.join("docs/security.md"))
        .expect("canonical security docs should be readable");
    let website = std::fs::read_to_string(repo_root.join("website/src/content/docs/security.md"))
        .expect("website security docs should be readable");

    for guarantee in [
        "If the commit and its automatic rollback both fail, `aisw` reports both errors",
        "Staged\nfile cleanup failures are reported alongside the operation error as well.",
    ] {
        assert!(canonical.contains(guarantee));
        assert!(
            website.contains(guarantee),
            "website security docs must preserve recovery guarantee: {guarantee}"
        );
    }
}

#[test]
fn credential_store_canary_is_bounded_and_fail_closed() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workflow_path = repo_root
        .join(".github")
        .join("workflows")
        .join("credential-store-canary.yml");
    let workflow = std::fs::read_to_string(&workflow_path)
        .expect("credential-store-canary.yml should be readable");

    assert!(
        workflow.contains("timeout-minutes: 10"),
        "credential-store canary must have a bounded per-platform runtime"
    );
    assert!(
        workflow.contains("--ignored --nocapture"),
        "credential-store canary must execute the ignored test instead of only listing it"
    );
    assert!(
        !workflow.contains("continue-on-error"),
        "credential-store canary failures must remain release-visible"
    );
}

#[test]
fn linux_ci_dependency_install_ignores_unrelated_apt_sources() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let script_path = repo_root
        .join(".github")
        .join("scripts")
        .join("install-linux-dependencies.sh");
    let script = std::fs::read_to_string(&script_path)
        .expect("Linux dependency installer should be readable");
    let ci = std::fs::read_to_string(repo_root.join(".github/workflows/ci.yml"))
        .expect("CI workflow should be readable");
    let canary =
        std::fs::read_to_string(repo_root.join(".github/workflows/credential-store-canary.yml"))
            .expect("credential-store canary workflow should be readable");

    assert!(
        script.contains("Dir::Etc::sourceparts=-"),
        "Linux dependency installation must ignore third-party APT source parts"
    );
    assert_eq!(
        ci.matches("bash .github/scripts/install-linux-dependencies.sh")
            .count(),
        3,
        "every Ubuntu CI job should use the scoped dependency installer"
    );
    assert!(
        canary.contains("bash .github/scripts/install-linux-dependencies.sh"),
        "the Linux credential-store canary should use the scoped dependency installer"
    );
}

#[test]
fn ci_cargo_invocations_use_the_committed_lockfile() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let ci = std::fs::read_to_string(repo_root.join(".github/workflows/ci.yml"))
        .expect("CI workflow should be readable");

    for line in ci.lines().filter(|line| {
        let trimmed = line.trim_start();
        (trimmed.starts_with("run: cargo") && !trimmed.contains("cargo fmt"))
            || trimmed.starts_with("cargo +nightly llvm-cov")
    }) {
        assert!(
            line.contains("--locked"),
            "CI Cargo invocation must use the committed lockfile: {line}"
        );
    }
}

#[test]
fn optional_docs_deploy_notification_skips_without_token() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workflow_path = repo_root
        .join(".github")
        .join("workflows")
        .join("notify-aiswitcher-dev.yml");
    let workflow = std::fs::read_to_string(&workflow_path)
        .expect("docs deploy notification workflow should be readable");

    assert!(
        workflow.contains("AISWITCHER_DEV_DISPATCH_TOKEN secret is not set. Skipping.")
            && workflow.contains("exit 0"),
        "missing optional dispatch token must skip successfully"
    );
}
