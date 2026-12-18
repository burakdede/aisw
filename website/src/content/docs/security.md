---
title: Security
description: How aisw stores and protects credentials  -  local-only storage, OS keyring integration, file permissions, transactional writes, and OAuth flow safety.
editUrl: https://github.com/burakdede/aisw/edit/main/docs/security.md
head:
  - tag: meta
    attrs:
      name: robots
      content: index,follow,max-image-preview:large,max-snippet:-1,max-video-preview:-1
  - tag: meta
    attrs:
      name: keywords
      content: aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, security, reference
  - tag: meta
    attrs:
      property: article:section
      content: reference
  - tag: script
    attrs:
      type: application/ld+json
    content: >-
      {"@context":"https://schema.org","@graph":[{"@type":"TechArticle","name":"Security","headline":"Security","description":"How aisw stores and protects credentials  -  local-only storage, OS keyring integration, file permissions, transactional writes, and OAuth flow safety.","url":"https://burakdede.github.io/aisw/security/","inLanguage":"en","keywords":"aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, security, reference","image":"https://burakdede.github.io/aisw/aisw-512.png","isPartOf":{"@type":"WebSite","name":"aisw Documentation","url":"https://burakdede.github.io/aisw/"},"about":{"@type":"SoftwareApplication","name":"aisw","applicationCategory":"DeveloperApplication","operatingSystem":"macOS, Linux, Windows","softwareVersion":"0.3.14","url":"https://github.com/burakdede/aisw","image":"https://burakdede.github.io/aisw/aisw-512.png"}},{"@type":"BreadcrumbList","itemListElement":[{"@type":"ListItem","position":1,"name":"Documentation","item":"https://burakdede.github.io/aisw/"},{"@type":"ListItem","position":2,"name":"Security","item":"https://burakdede.github.io/aisw/security/"}]}]}
---

`aisw` manages authentication credentials for Claude Code, Codex CLI, Gemini CLI, Antigravity CLI and DeepSeek Harness. This page documents the security model, storage design, and the boundaries of what `aisw` does and does not do with those credentials.

## Summary

- Credentials are stored locally only  -  no remote service, no telemetry, no sync.
- Sensitive files are written with `0600` permissions (owner read/write only).
- OS keyring integration uses the platform-native API (macOS Keychain, Linux Secret Service, Windows Credential Manager).
- Switching is transactional: a failed write rolls back to the previous state.
- Backups are created before destructive operations.
- `aisw` never reads, logs, or transmits the content of your prompts, conversations, or API responses.

## Credential storage

### What is stored and where

File-backed profiles normally store credentials under `~/.aisw/profiles/<tool>/<name>/`. The central config file `~/.aisw/config.json` contains only profile metadata (name, auth method, timestamps, labels). It does not contain credential material. DeepSeek credentials remain in the native Harness home. The aisw profile stores its path and a credential fingerprint.

The shell installer refuses to write through a symlinked install directory or
binary destination. This prevents a stale `aisw` link from redirecting an
upgrade outside the directory selected by `AISW_INSTALL_DIR`.

For keyring-backed profiles, AISW's managed credential snapshot lives in the OS keyring. Tool metadata and configuration can remain in the profile directory. An upstream tool may still require a live credential file when launched; for example, Codex file storage uses `auth.json` under its `CODEX_HOME`. Managed storage and the upstream runtime store are separate boundaries.

Activating an isolated Codex profile prepares a private `auth.json` in that profile's directory before emitting `CODEX_HOME`. This runtime copy is plaintext and can remain after Codex exits, including for AISW keyring-backed profiles. The managed keyring snapshot remains authoritative; keyring-backed backups capture that snapshot and exclude the runtime `auth.json`. If activation fails, AISW restores the previous runtime files and emits no shell changes. A managed keyring backend therefore does not promise disk-free Codex authentication.

When `add --from-live --yes --credential-backend system-keyring` replaces a file-backed profile, AISW reads back the new managed keyring value before committing metadata. After activation succeeds, it removes known obsolete managed credential files for Claude, Codex and Antigravity, including an old Antigravity API-key file when importing OAuth. Gemini profiles are file-backed and do not have this migration path.

Failed replacement preserves the previous managed profile. If final file cleanup fails, the replacement stays active and the command reports the residual plaintext instead of success; resolve the reported file error and repeat the import. Cleanup does not follow symlinks, remove unrelated settings, delete upstream live credentials (including Antigravity's fallback token file), or rewrite historical backups/exports. Existing file-backed backups still contain their original secrets; a new keyring-backed backup snapshots the managed keyring entry. Restoring a keyring-backed backup removes known managed plaintext from the destination, with rollback if the restore fails. File removal does not guarantee forensic erasure.

Provider storage references, checked 2026-12-11: [Claude credential management](https://code.claude.com/docs/en/authentication#credential-management), [Codex credential storage](https://learn.chatgpt.com/docs/auth#credential-storage), [Antigravity authentication](https://antigravity.google/docs/install/?tab=cli). These describe upstream stores, not AISW's migration transaction.

Claude API-key activation exports `ANTHROPIC_API_KEY` through the shell hook or evaluated `--emit-env`, without copying managed keyring secrets into another credential file or settings. Export output contains the key and child processes inherit it; do not log or publish it. AISW tracks an export's SHA-256 digest so an OAuth switch clears only an unmodified AISW-owned value. External keys and higher-priority token/provider variables are preserved and diagnosed.

### File permissions

All files written to `~/.aisw/profiles/` are created with `0600` permissions: readable and writable only by the owning user. This applies to API keys, OAuth tokens, and any captured tool state files.

`aisw status` reports a warning if any credential file under `~/.aisw/` has permissions broader than `0600`.

Status, doctor and verify share the profile file classification below. On Unix, potential credential files must be `0600`. Unknown and nested files remain checked conservatively, including secondary secrets. Windows does not provide a POSIX mode check; doctor reports that limitation.

| Tool/auth | Required root file for a file-backed profile |
|---|---|
| Claude | `.credentials.json` |
| Codex | `auth.json` |
| Gemini API key / OAuth | `.env` / `oauth_creds.json` |
| Antigravity API key / OAuth | `api-key.json` / `keyring-secret.json` |

Only Codex's known helper locks are excluded from credential mode checks: `tmp/arg0/codex-arg0*/.lock` and the corresponding `arg0-macos`, `arg0-linux`, and `arg0-windows` roots. Actual upstream releases create these runtime locks as `0644`; AISW neither changes nor deletes them. A `.lock` elsewhere remains checked. This exception does not exclude other files in those directories.

A missing primary file cannot be made healthy by a runtime lock or an unknown private file. Unknown layouts remain diagnosed, directory/stat failures fail closed, and symlinks are not followed or counted as credential files. Profile path validation still rejects linked directory components. Native managed-secret health is checked separately; any regular files left in a keyring-backed profile still receive the same permission checks.

Directories under `~/.aisw/` are created with `0700`.

### OS keyring integration

`aisw` stores managed secure profiles through the native `keyring` crate:

| Platform | Backend |
|---|---|
| macOS | macOS Keychain via `security-framework` |
| Linux | Secret Service protocol (GNOME Keyring, KWallet) with vendored libdbus  -  no system dbus development package required |
| Windows | Windows Credential Manager via WinCred API |

The repository also runs a real credential-store canary across the supported
macOS, Linux, and Windows runners. It creates uniquely named temporary entries,
exercises profile switching and removal, and restores any pre-existing entry it
touches. The canary runs weekly or can be started manually from GitHub Actions;
it has a ten-minute per-platform timeout, and it is intentionally fail-closed
when a runner cannot initialize its native credential store.

Live Antigravity credentials follow Go's upstream storage contract: macOS
writes through `/usr/bin/security -i`, Linux selects Go's Secret Service
collection, and Windows uses Go's target and raw UTF-8 bytes. macOS secrets are
sent through validated, quoted stdin rather than command arguments. Subprocess
error text is suppressed because it may include credentials. Native Keychain
access remains subject to the operating system's authorization policy.

On Linux, if the Secret Service daemon is not running (common on headless servers), `aisw` detects this at runtime, emits a diagnostic, and falls back to `0600` file storage rather than silently using a less-secure path.

### Network boundary

`aisw` is a local tool. It does not:

- Send credentials to any server.
- Call any `aisw`-operated API.
- Include telemetry, analytics, or crash reporting.

Starting with v0.3.14, interactive launches can make a daily background HTTPS
HEAD request to [GitHub Releases](https://github.com/burakdede/aisw/releases/latest).
The system curl client reads the redirect target without following it. GitHub
sees your connection IP address and curl user agent. The request excludes your
installed version, profile data and credentials. Only a newer stable aisw
version can trigger a reminder. Update instructions come from the installed
CLI. Nothing from the response is executed.

Set `AISW_NO_UPDATE_CHECK=1` before launch to disable the check.
[Release notices](config.md#release-notices) explains all controls.
Provider tools still need their own connections for sign-in and model use.

## Switching safety

### Transactional writes

Profile activation uses a snapshot-and-apply model. Before writing any live credential file, the current live state is captured. If any file write fails partway through, the snapshot is restored atomically. You never end up with a partially applied profile.

If the commit and its automatic rollback both fail, `aisw` reports both errors
so the operator knows that live state needs inspection before retrying. Staged
file cleanup failures are reported alongside the operation error as well.

This is particularly important for Claude Code, which stores credentials across multiple locations (the credentials file and OAuth account metadata in `~/.claude.json`). A failed write to either location triggers a full rollback.

### Backups before destructive operations

Before any remove or rename operation, `aisw` creates a timestamped backup under `~/.aisw/backups/`. Backups can be listed and restored:

```sh
aisw backup list
aisw backup restore <backup_id> --yes
```

Restore snapshots the affected profile files, secure credentials, and config
metadata before applying a backup. If a later entry fails, it restores every
affected entry and reports any recovery failure instead of leaving file,
keyring, and config state silently divergent.

Backups are also created before profile switching when `backup_on_switch` is enabled in config (the default).

### Config locking

All commands that modify `~/.aisw/config.json` take an exclusive lock on the file before writing. If two `aisw` commands run concurrently, the second will wait briefly and then fail with a clear error rather than producing a partial write. This prevents config corruption in parallel CI environments.

Initialization, repair apply, context mutations, workspace policy mutations,
live profile switches,
backup restores, and profile lifecycle mutations take the same operation lock
for their storage changes. This prevents concurrent `init`, `context create`,
`context set`, `context unset`, `context remove`, `context rename`,
`workspace bind`, `workspace unbind`, `workspace guard`, `use`, `context use`,
`backup restore`, `rename`, `remove`, and `repair --apply`
commands from interleaving credential-file, keyring, shell-hook, permission,
workspace-policy, and active-profile metadata updates.
Machine-readable initialization holds the lock while creating or loading AISW
state, then performs read-only detection outside it. Repair dry runs remain
read-only and do not acquire the operation lock; workspace status, doctor, and
check are likewise read-only.

Profile additions and live imports use the same lock because OAuth capture and
credential writes can also change the live credential owner. An interactive
login may therefore make a concurrent switch wait or fail with the normal lock
timeout rather than allowing two commands to compete for live state.

### Input validation

Profile names are restricted to `a-z`, `A-Z`, `0-9`, `-`, and `_`, and every read and write resolves inside the profile directory, so a name can never reach a path outside `~/.aisw/profiles/`. `aisw` refuses to read or write through a symlink at a credential path. Permission repair also refuses a symlinked `AISW_HOME` root, so it cannot traverse an alias into an unrelated directory.

API keys must be a single line. Keys containing control characters are rejected, because stored credentials are later materialized into formats where such characters change meaning rather than being escaped  -  a Gemini API key is written to a `.env` file the CLI sources, so an embedded newline would otherwise inject additional environment variables.

### Deletion

`aisw uninstall --remove-data` deletes `~/.aisw/` **and** the OS keyring entries `aisw` created for profiles and backups, so no managed secret outlives the data directory. It refuses to run when `AISW_HOME` points at your home directory. Applying uninstall takes the shared operation lock for hook removal, secret purge, and data deletion, so it cannot interleave with a profile operation. If managed metadata cannot be read or a keyring entry cannot be removed, uninstall fails before deleting `AISW_HOME`, leaving the data available for retry.

## OAuth flows

During interactive OAuth, `aisw` spawns the upstream tool's native auth binary (`claude auth login`, `codex`, `gemini`, or `agy`) and waits for credentials to appear in the expected locations. It does not intercept or proxy the authentication request. The token is issued directly by the provider to the tool. If the capture fails or times out, the spawned login process is terminated rather than left running.

For Gemini, `aisw` sets `GEMINI_CLI_HOME` to a temporary scratch directory so the OAuth cache is written there rather than to `~/.gemini/`. This prevents the OAuth flow from polluting the live account. The scratch directory is deleted after the flow completes, regardless of whether it succeeds or fails.

For Claude Code, `aisw` uses the most reliable auth target the installed Claude build supports. When Claude scopes auth by `CLAUDE_CONFIG_DIR`, `aisw` runs OAuth capture inside the profile-owned directory. When Claude still uses a shared live Keychain credential, `aisw` leaves login pointed at Claude's live state and detects completion by polling the live credential file and OS keychain for changes.

## Scope of access

`aisw` reads and writes only:

1. Files under `~/.aisw/` (profiles, backups, config).
2. The tool's live credential locations (`~/.claude/`, `~/.codex/`, `~/.gemini/`  -  which also holds Antigravity's provider settings  -  and their respective keychain entries).
3. Shell config files (`~/.bashrc`, `~/.zshrc`, `~/.config/fish/config.fish`)  -  only when you explicitly run `aisw shell-hook` and redirect its output there yourself, or when `aisw uninstall` removes managed hook blocks you previously added.

It does not access any other files or system resources.

For both managed profiles and live agent state, `aisw` refuses to traverse a
symlinked directory or intermediate parent. This keeps credential reads and
writes inside the documented storage boundary; symlink-based layouts must be
replaced with real directories before switching or restoring state.

## Reporting a vulnerability

To report a security issue, open a private advisory at [github.com/burakdede/aisw/security/advisories](https://github.com/burakdede/aisw/security/advisories) or email the repository owner directly.

Do not open a public GitHub issue for security vulnerabilities.
