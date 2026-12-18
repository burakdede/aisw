use std::path::PathBuf;

fn read_repo_file(path: &str) -> String {
    std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path))
        .unwrap_or_else(|error| panic!("could not read {path}: {error}"))
}

#[test]
fn automation_docs_publish_the_machine_interface_contract() {
    let docs = read_repo_file("docs/automation.md");
    let website = read_repo_file("website/src/content/docs/automation.md");

    for content in [&docs, &website] {
        for expected in [
            "### Machine interface versions",
            "`cli_api_version`",
            "`json_schema_version`",
            "`progress_schema_version`",
            "The current value for each is `1`.",
            "ignore unknown fields",
            "Treat an unknown version as unsupported",
            "top-level `command` identifies the parsed operation",
            "Backup ids sort lexicographically, newest first.",
            "sort_by(.backup_id) | first | .backup_id",
        ] {
            assert!(content.contains(expected), "missing {expected}");
        }
    }
}

#[test]
fn profile_onboarding_lists_every_supported_tool() {
    let names = aisw::types::Tool::ALL.map(|tool| format!("`{}`", tool.cli_name()));
    let expected = format!("`<tool>` is one of: {}.", names.join(", "));
    for path in [
        "docs/adding-profiles.md",
        "website/src/content/docs/adding-profiles.md",
    ] {
        let content = read_repo_file(path);
        assert!(
            content.contains(&expected),
            "profile onboarding is missing a supported tool: {path}"
        );
    }
}

#[test]
fn onboarding_documents_list_antigravity_api_key_auth() {
    for path in ["docs/index.md", "website/src/content/docs/index.md"] {
        let content = read_repo_file(path);
        assert!(
            content.contains("aisw add antigravity api --api-key \"$GEMINI_API_KEY\""),
            "Antigravity API-key onboarding is missing: {path}"
        );
        assert!(
            !content.contains("OAuth only") && !content.contains("no API-key auth upstream"),
            "Antigravity onboarding still contradicts supported API-key auth: {path}"
        );
    }
}
