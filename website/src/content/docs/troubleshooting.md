---
title: Troubleshooting
description: Diagnosing and fixing common aisw failures  -  missing tools, hook problems, keyring issues, permission errors, and OAuth failures.
editUrl: https://github.com/burakdede/aisw/edit/main/docs/troubleshooting.md
head:
  - tag: meta
    attrs:
      name: robots
      content: index,follow,max-image-preview:large,max-snippet:-1,max-video-preview:-1
  - tag: meta
    attrs:
      name: keywords
      content: aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, troubleshooting, reference
  - tag: meta
    attrs:
      property: article:section
      content: reference
  - tag: script
    attrs:
      type: application/ld+json
    content: >-
      {"@context":"https://schema.org","@graph":[{"@type":"TechArticle","name":"Troubleshooting","headline":"Troubleshooting","description":"Diagnosing and fixing common aisw failures  -  missing tools, hook problems, keyring issues, permission errors, and OAuth failures.","url":"https://burakdede.github.io/aisw/troubleshooting/","inLanguage":"en","keywords":"aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, troubleshooting, reference","image":"https://burakdede.github.io/aisw/aisw-512.png","isPartOf":{"@type":"WebSite","name":"aisw Documentation","url":"https://burakdede.github.io/aisw/"},"about":{"@type":"SoftwareApplication","name":"aisw","applicationCategory":"DeveloperApplication","operatingSystem":"macOS, Linux, Windows","softwareVersion":"0.3.14","url":"https://github.com/burakdede/aisw","image":"https://burakdede.github.io/aisw/aisw-512.png"}},{"@type":"BreadcrumbList","itemListElement":[{"@type":"ListItem","position":1,"name":"Documentation","item":"https://burakdede.github.io/aisw/"},{"@type":"ListItem","position":2,"name":"Troubleshooting","item":"https://burakdede.github.io/aisw/troubleshooting/"}]}]}
---

## Quick diagnostics

Run these first when something is wrong:

```sh
aisw doctor
aisw status --json
aisw verify --json
aisw repair --json --dry-run
```

`doctor` checks binary detection, compatibility drift, `~/.aisw/` permissions,
shell hook status, keyring availability, and config schema support. `status
--json` shows the full state of every tool including live-match status and any
credential warnings. `verify --json` combines both into a pass/warn/fail
verdict with remediation hints. `repair --json --dry-run` previews safe local
fixes for missing aisw state or broad permissions.

If `status --json` reports `credential_state: "unknown"`, the profile contains
files but not a credential layout recognized for its tool and auth method. Do
not overwrite it with `aisw use` until the upstream layout is reviewed; check
the installed agent version against the [compatibility baseline](/aisw/acceptance-matrix/).

If `doctor` reports an unsupported config schema, upgrade `aisw` before editing
profiles. Older binaries deliberately refuse to rewrite newer config files so
saved context and profile data cannot be silently discarded.

---

## DeepSeek Harness

- **Sign-in refreshes or fails after browser approval.** Harness expects JSON when starting login (`auth_init`) and exchanging approval (`auth_exchange`). HTTP 202 with invalid JSON can indicate a [security challenge](https://github.com/deepseek-ai/deepseek-harness/discussions/13300). Pause retries and check the DeepSeek platform for unused Harness keys. Browser approval can create a key even if the local login fails. Never share session URLs or logs containing tokens.
- **Signed in but account details unavailable.** We reproduced this in standalone Harness 0.3.0-rc.4 before importing a profile into aisw. The native profile request received an HTTP 202 HTML security challenge instead of JSON. A successful browser login can therefore leave a fresh session unable to show the account. A saved grant cannot prove account identity. If Account settings cannot load the profile, stop before sending prompts. Report the Harness version, failing stage and HTTP status to DeepSeek. An [API key](adding-profiles.md#api-keys) uses separate billing and cannot verify the browser account.
- **Local match but verification warns.** A matching credential proves which local login or key Harness will read. For API billing, confirm the key owner and billing on the DeepSeek Platform. For browser billing, check Account in a fresh Harness session.
- **Unexpected account.** Stop the previous server. Reload the hook, run `aisw use deepseek work`, check `aisw status --tool deepseek` and launch `dsh web --port 0`. Local checks compare the credential fingerprint and path. Confirm identity and billing in Harness. Do not send a prompt if they disagree.
- **Conflicting source.** Check `DEEPSEEK_API_KEY`, `DEEPSEEK_BASE_URL`, `DSH_WEB_URL` and project or home `.env` files. Use a stock home without credential patches. The default model must use `deepseek-account` for browser login or `deepseek-official` for API keys. Do not mix browser and API billing in one home.
- **Changed login or revoked key.** Confirm the intended home, sign in again or replace the key in Harness, then relink with `--from-live` after removing the stale binding. Switch away and update dependent contexts before removing a profile. Backups cannot recover a revoked credential.
- **Return to your original setup.** Start a clean shell or restore the previous `DSH_HOME` value. If it was unset, use `unset DSH_HOME` in Bash or Zsh. Use `command dsh web --port 0` for a deliberate unmanaged launch outside the hook.

## Tool reported as not installed

**Symptom:** `aisw status` shows a tool as missing, or `aisw use <tool>` fails with "tool not installed".

**Check:**

```sh
which claude
which codex
which gemini
```

**Fix:**
- Install the missing tool (see the vendor's installation instructions).
- Ensure the binary is on your `PATH`.
- Refresh shell binary cache: `hash -r` (bash), `rehash` (zsh).
- If the binary is in a non-standard location, add it to `PATH` before running `aisw`.

---

## Shell hook not active

**Symptom:** `aisw use` applies credentials but environment variables are not updated in the current shell session.

**Check:**

```sh
echo "$AISW_SHELL_HOOK"
# Should print: 1
```

**Fix:**

Reload your shell config:

```sh
source ~/.zshrc    # zsh
source ~/.bashrc   # bash
```

If the hook is not installed, add it:

```sh
aisw shell-hook zsh >> ~/.zshrc && source ~/.zshrc
aisw shell-hook bash >> ~/.bashrc && source ~/.bashrc
```

Note: `aisw use` always writes live credential files regardless of whether the shell hook is active. The hook is only required for shell-level environment variable exports (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`).

---

## Live credentials do not match active profile

**Symptom:** `aisw status` shows "live mismatch" for a tool.

**Causes:**
- You authenticated directly in the tool (not through `aisw`) after the last `aisw use`.
- Another process changed the tool's credential files.
- The profile was stored but never activated with `aisw use`.

**Fix:**

Re-apply the profile:

```sh
aisw use claude work
```

Or capture the current live account as a new profile:

```sh
aisw add claude current --from-live --set-active
```

For Codex ChatGPT-managed auth, prefer re-applying the isolated profile and re-authenticating inside that profile-owned `CODEX_HOME` if needed. Imported `--from-live` Codex sessions are bootstrap-only.

For Claude OAuth, a mismatch after trying isolated mode usually means the installed Claude build is still using its shared live Keychain credential. Re-apply with shared mode instead:

```sh
aisw use claude work --state-mode shared
```

---

## OAuth flow fails or times out

**Symptom:** `aisw add <tool> <name>` (interactive OAuth) exits with a timeout or credential-not-found error.

**Causes and fixes:**

*Browser did not open or login was not completed:*
- Complete the browser-based login before the timeout.
- If the browser did not open, check that a default browser is configured.

*Tool stores credentials in an unexpected location:*
- Run `aisw doctor` to check for known detection issues.
- File a GitHub issue with the tool version and platform.

*For Codex  -  login succeeds but later refreshes log you out or switch accounts:*
- Use isolated mode only for ChatGPT-managed Codex profiles.
- If the profile came from `aisw add codex <name> --from-live`, re-login directly into that profile instead of treating the imported session as durable.

*For Gemini  -  scratch directory error:*
- This should not occur in normal usage. If it does, check that `/tmp` is writable.

*For Claude  -  credentials captured but profile creation fails:*
- Check available disk space under `~/.aisw/`.
- Check permissions on `~/.aisw/profiles/`.

*For Claude  -  isolated mode is rejected:*
- This is expected when Claude OAuth is backed by the legacy shared live Keychain credential.
- `CLAUDE_CONFIG_DIR` isolates config/history, not the upstream Keychain auth owner.
- Use `aisw use claude <name> --state-mode shared`, or switch that workflow to API key / long-lived token auth if you need repeatable per-profile isolation semantics.

---

## Keyring not available (Linux)

**Symptom:** `aisw` reports that the system keyring is unavailable, or keyring-backed operations fail on Linux.

**Cause:** The Secret Service daemon (GNOME Keyring or KWallet) is not running, which is common on headless servers and minimal desktop environments.

**Fix (headless/CI):**

Use `--api-key` or `--from-env` for profiles on Linux servers:

```sh
aisw --non-interactive add codex ci --api-key "$OPENAI_API_KEY"
```

`aisw` automatically falls back to `0600` file-backed storage when the keyring is not available. Run `aisw doctor` to confirm which backend is active.

**Fix (desktop):**

Start the keyring daemon:

```sh
# GNOME
gnome-keyring-daemon --start

# Or ensure the keyring unlocks at login via your desktop environment settings
```

---

## Permission errors

**Symptom:** Read or write failures under `~/.aisw/` or tool config directories.

**Check:**

```sh
ls -ld ~/.aisw ~/.aisw/profiles
find ~/.aisw -type f -maxdepth 3 | xargs ls -l
```

**Fix:**
- Confirm your user owns the files: `ls -la ~/.aisw/`
- Fix ownership if needed: `chown -R $(whoami) ~/.aisw/`
- Fix permissions: `chmod -R u=rwX,go= ~/.aisw/`
- Re-run `aisw doctor` to verify.

---

## Backup restore did not switch the active profile

**Expected behavior:** `aisw backup restore` restores profile files into storage only. It does not activate the profile.

Failed validation does not register a new profile, and file-application errors
roll back the file transaction. Resolve the reported filesystem or
credential-store error and retry the same backup.

**Fix:** After restoring, explicitly activate the profile:

```sh
aisw backup restore 2026-03-25T11-45-02.123Z-0000 --yes
aisw use claude work
```

---

## Non-interactive mode fails in CI

**Symptom:** `aisw` exits with a prompt-related error in a CI environment.

**Cause:** The command requires user input (OAuth flow, overwrite confirmation) but `--non-interactive` is set.

**Fix:**

For API key profiles:

```sh
aisw --non-interactive add claude ci --api-key "$ANTHROPIC_API_KEY"
```

For removals and restores:

```sh
aisw --non-interactive remove codex ci --yes
aisw --non-interactive backup restore <id> --yes
```

Interactive OAuth is not available in `--non-interactive` mode by design. Use API keys or `--from-env` for CI.

---

## `aisw remove` refuses: profile is referenced by a context

**Cause:** A saved context still maps that tool to the profile. Removing it would leave the context pointing at something that no longer exists, so `aisw` refuses before touching any credential.

**Fix:** Drop the mapping, or remove the context, then retry:

```sh
# If the context maps other tools too, drop just this tool's mapping
aisw context unset <context> --claude

# If this was the context's only mapping, unset would leave it empty,
# so remove the context instead
aisw context remove <context> --yes

aisw remove claude work --yes
```

A context must keep at least one mapping, so `unset` refuses when it would empty the context and tells you to use `context remove`.

The error names every blocking context. Nothing is deleted when the removal is refused  -  credentials and profile files are left intact.

---

## `aisw add` refuses: key or account already exists

**Cause:** `aisw` will not store the same account under two names. For API keys it compares the key itself; for OAuth it compares the resolved account identity.

**Fix:** Use the profile it names, or supply a different account. To re-point an existing profile at new credentials, remove it first and re-add.

---

## `aisw add` refuses: API key contains a control character

**Cause:** The key has an embedded newline, carriage return, or tab  -  usually from copy/paste, or from piping a file that ends in a newline.

**Fix:** Strip the trailing newline. `printf` does not add one:

```sh
printf '%s' "$ANTHROPIC_API_KEY" | aisw add claude work --api-key-stdin
```

Keys must be a single line, because a Gemini key is written into a `.env` file the CLI sources, where an embedded newline would define an unrelated variable.

---

## `aisw use --all` exits non-zero

**Cause:** At least one tool that has a profile with that name failed to switch. Tools with no profile of that name are skipped and do not cause a failure.

**Fix:** The error lists each failing tool and its reason. Run `aisw status` to see which tools are affected, then fix or switch those individually.

---

## `aisw use gemini ... --state-mode shared` fails

**Cause:** Gemini does not support `shared` state mode. aisw currently uses file-backed switching under `~/.gemini/` and excludes Antigravity-owned subtrees; it does not implement a separate shared mode.

**Fix:** Remove `--state-mode` when using Gemini. Gemini profiles are always isolated.

---

## `aisw use codex ... --state-mode shared` fails for ChatGPT auth

**Cause:** Codex refreshes ChatGPT-managed auth in place. Refresh tokens and related session state are not safely shareable across multiple live owners, so `aisw` blocks shared-mode switching for those profiles. This is an expected upstream limitation, not an `aisw` corruption bug.

**Fix:**

```sh
aisw use codex work --state-mode isolated
```

If the profile was imported with `aisw add codex work --from-live`, treat it as a bootstrap session and re-login directly inside that isolated profile for the durable path.

Common symptoms of the upstream limitation:
- "refresh token already used"
- Codex suddenly appears logged out
- Codex refreshes into another account after you copied or reused state

If a desktop app, remote sidecar, or long-lived shell already had the old account state loaded, restart that connection after changing accounts so it re-reads the active profile.

---

## Config lock timeout

**Symptom:** `aisw` reports a lock timeout error.

**Cause:** Another `aisw` command is running concurrently and holds the exclusive config lock.

**Fix:**
- Wait for the other command to complete.
- If no `aisw` process is running, retry the command. Lock files under `~/.aisw/` may remain after a process exits; their presence alone does not indicate a held lock, and deleting one while another process holds it can defeat coordination.

The same guidance applies to live-switch lock timeouts: wait for the active switch to finish, then retry. The lock is released automatically when its process exits.

---

## Workspace guard blocked an agent launch

**Symptom:** Running `claude`, `codex`, `agy`, or `gemini` fails with "workspace guard refused to launch".

**Cause:** The shell hook is active, the current directory has a workspace binding, and the active context does not match the expected one.

**Fix (switch to the right context):**

```sh
aisw workspace status          # see what is expected and what is active
aisw context use client-acme   # switch to the expected context
claude                         # now launches normally
```

**Fix (if the mismatch is intentional):**

Change guard mode to `warn` so the agent launches with a warning instead of blocking:

```sh
aisw workspace guard --mode warn
```

**Fix (if no workspace binding should apply here):**

Remove the binding:

```sh
# Remove the repo-local binding for the current repo
aisw workspace unbind .

# Remove a user-level path rule
aisw workspace unbind ~/clients/acme-api

# Remove a user-level remote rule
aisw workspace unbind --git-remote "github.com/acme/*"

# Clear the default fallback context
aisw workspace unbind --default
```

Check what rule matched and why:

```sh
aisw workspace status --json
aisw workspace doctor --json
```

---

## Still blocked?

Run these and include the output when opening an issue:

```sh
aisw doctor --json
aisw status --json
aisw list --json
```

Open an issue at: [github.com/burakdede/aisw/issues](https://github.com/burakdede/aisw/issues)

Include the command you ran, the exact error output, your OS and shell, and the diagnostic output above.


## Codex is signed in, but `--from-live` finds no credentials

Codex can keep its login in its native keyring or in process-local ephemeral storage. AISW currently imports a readable `auth.json` snapshot, not those stores. Run `aisw add codex <name>` to authenticate inside a profile, or configure Codex file storage and sign in again before importing. Merely changing `cli_auth_credentials_store` does not export an existing keyring login. An old file can be a stale snapshot; check that it represents the session you intend to import.

New API-key profiles use Codex's `OPENAI_API_KEY` JSON field. Legacy AISW `token` profiles remain readable and are converted when preparing file-profile execution or applying live API-key credentials. Conversion keeps the key and unrelated credential metadata. Existing backups keep their original representation. If a previously imported API-key profile was labeled OAuth, re-import the readable file with `aisw add codex <name> --from-live --yes` to correct its metadata.

See the [official Codex authentication and credential-storage documentation](https://learn.chatgpt.com/docs/auth) and the [schema audited at rust-v0.177.1](https://github.com/openai/codex/blob/rust-v0.177.1/codex-rs/login/src/auth/storage.rs).
