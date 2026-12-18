---
title: Adding Profiles
description: How to add and capture named profiles in aisw using API keys, OAuth, environment variables, and live credential import.
editUrl: https://github.com/burakdede/aisw/edit/main/docs/adding-profiles.md
head:
  - tag: meta
    attrs:
      name: robots
      content: index,follow,max-image-preview:large,max-snippet:-1,max-video-preview:-1
  - tag: meta
    attrs:
      name: keywords
      content: aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, adding profiles, reference
  - tag: meta
    attrs:
      property: article:section
      content: reference
  - tag: script
    attrs:
      type: application/ld+json
    content: >-
      {"@context":"https://schema.org","@graph":[{"@type":"TechArticle","name":"Adding Profiles","headline":"Adding Profiles","description":"How to add and capture named profiles in aisw using API keys, OAuth, environment variables, and live credential import.","url":"https://burakdede.github.io/aisw/adding-profiles/","inLanguage":"en","keywords":"aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, adding profiles, reference","image":"https://burakdede.github.io/aisw/aisw-512.png","isPartOf":{"@type":"WebSite","name":"aisw Documentation","url":"https://burakdede.github.io/aisw/"},"about":{"@type":"SoftwareApplication","name":"aisw","applicationCategory":"DeveloperApplication","operatingSystem":"macOS, Linux, Windows","softwareVersion":"0.3.14","url":"https://github.com/burakdede/aisw","image":"https://burakdede.github.io/aisw/aisw-512.png"}},{"@type":"BreadcrumbList","itemListElement":[{"@type":"ListItem","position":1,"name":"Documentation","item":"https://burakdede.github.io/aisw/"},{"@type":"ListItem","position":2,"name":"Adding Profiles","item":"https://burakdede.github.io/aisw/adding-profiles/"}]}]}
---

```text
aisw add <tool> <profile> [--api-key KEY] [--from-env] [--from-live] [--label TEXT] [--credential-backend file|system-keyring] [--set-active]
```

`<tool>` is one of: `claude`, `codex`, `gemini`, `antigravity`, `deepseek`.
`<profile>` is any identifier you choose: `work`, `personal`, `client-acme`, `ci`.

## DeepSeek Harness

**Requires aisw v0.3.14 or later.** Check that `aisw add --help` includes `deepseek`. Install the [official Harness CLI](https://github.com/deepseek-ai/deepseek-harness) on your PATH, then enable the [shell hook](/aisw/shell-integration/). Reload the hook after upgrading. The storage probe targets `@deepseek-ai/dsh@0.3.0-rc.4`.

### Browser accounts

Run these commands separately. Complete each login in the browser and check which account you are authorizing. The local sign-in server stops when the grant is saved.

```sh
aisw add deepseek personal
aisw add deepseek work
aisw use deepseek work
aisw status --tool deepseek
dsh web --port 0
```

Check the account and billing route in the new tab before submitting work. If the account details are unavailable, [pause before sending prompts](troubleshooting.md#deepseek-harness). Exit that server, run `aisw use deepseek personal`, then start `dsh web --port 0` again. To group accounts, use `aisw context create office --deepseek work` and `aisw context use office`. Open tabs keep their original accounts.

### API keys

Keep each key in its own home. Prefer stdin over `--api-key`, which can expose a key in process lists and command history. In a POSIX shell with a key already in the environment, run

```sh
aisw add deepseek billing --from-env
unset DEEPSEEK_API_KEY
aisw use deepseek billing
dsh web --port 0
```

Alternatively, pipe the output of a secret manager to `aisw add deepseek billing --api-key-stdin`. Select the official DeepSeek API route in Harness. API usage can incur charges. A browser grant and an API key must never share a managed home.

### Existing logins and retention

`aisw add deepseek work --from-live` links the current `DSH_HOME` (default `~/.dsh`) and records it as active. New logins and keys use `~/.dsh-aisw/<original-name>`. Credentials are in the native plaintext `.credentials.yaml` (mode 600 on Unix). Protect that directory. Settings and history follow the home. A renamed profile keeps the same directory.

Removal unlinks the profile. It leaves the native credentials and history in place. Sign out or revoke unused keys separately. Backups restore the link and fingerprint only. See [DeepSeek troubleshooting](troubleshooting.md#deepseek-harness) and the [account switching guide](https://aiswitcher.dev/guides/deepseek-harness/switch-accounts/).

## Choose an input path

Use the path that matches where the account currently exists:

| Situation | Command shape | Result |
| --- | --- | --- |
| You want aisw to run a new interactive login | `aisw add <tool> <name>` | Captures a new OAuth session using the tool's native flow |
| The account is already logged in upstream | `aisw add <tool> <name> --from-live` | Imports the current live state without opening a login flow |
| A secret is available to the shell or CI | `aisw add <tool> <name> --from-env` | Reads the tool's standard environment variable |
| A caller has a secret but should not expose it in argv | `... --api-key-stdin` | Reads the key from stdin and supports structured JSON output |
| You are entering a key in a terminal | `aisw add <tool> <name> --api-key "$KEY"` | Stores the key as a managed API-key profile |

Adding a profile does not normally change the live account. The exception is `--from-live`, because the imported state is already live and is recorded as active. Pass `--set-active` when a directly supplied API key or OAuth profile should become active immediately.

## API key

```sh
aisw add claude work --api-key "$ANTHROPIC_API_KEY"
aisw add codex work --api-key "$OPENAI_API_KEY"
aisw add antigravity work --api-key "$GEMINI_API_KEY"
```

## From environment variable

Reads the key from the tool's standard environment variable:

| Tool | Variable |
|---|---|
| Claude | `ANTHROPIC_API_KEY` |
| Codex | `OPENAI_API_KEY` |
| Antigravity and Gemini CLI | `GEMINI_API_KEY` |

```sh
aisw add codex ci --from-env
aisw add antigravity ci --from-env
```

Useful in CI where the key is already exported in the environment.

## Interactive OAuth

Without `--api-key`, `--from-env`, or `--from-live`, `add` launches the tool's native OAuth flow:

```sh
aisw add claude personal
aisw add codex personal
aisw add antigravity personal
```

- Claude: spawns `claude auth login`. When the installed Claude build supports profile-scoped auth, `aisw` runs login inside the profile-owned `CLAUDE_CONFIG_DIR`, waits for a non-empty credential payload, and captures account metadata from that directory; otherwise it monitors the live credential file and Keychain for changes and captures the result there.
- Codex: sets `CODEX_HOME` to the profile directory and spawns `codex`. The device-auth flow writes credentials directly into that profile-owned isolated state. This is the durable ChatGPT-managed Codex path.
- Gemini: sets `GEMINI_CLI_HOME` to a scratch directory, spawns `gemini`, then copies the resulting auth/state files into the profile. The scratch directory is removed after the flow regardless of outcome.
- Antigravity: spawns `agy`, captures the resulting OAuth session, then restores the prior live state unless `--set-active` is requested.

Claude OAuth support depends on how the installed Claude build scopes auth:
- File-backed or profile-scoped keychain auth: the interactive login is a durable isolated profile path.
- Legacy shared-Keychain auth: the profile is captured successfully, but `aisw use claude <name> --state-mode shared` is the supported runtime path because `CLAUDE_CONFIG_DIR` does not own the live OAuth credential.
- Unknown keychain behavior: `aisw` will warn that isolated switching may not be durable until the profile is validated on that install.

Interactive OAuth requires a terminal and browser access. It is not available in `--non-interactive` mode.

Important Gemini note: Gemini CLI stopped serving Google AI Pro, Ultra, and free-tier individual accounts on June 18, 2026; those users should migrate to Antigravity. Enterprise Google-account flows and API-key / Vertex AI use remain supported. Some enterprise setups still require `GOOGLE_CLOUD_PROJECT`. For headless or automation use, prefer `GEMINI_API_KEY` or Vertex AI. See the [upstream announcement](https://github.com/google-gemini/gemini-cli/discussions/28017).

## Capture current live credentials

Import what the tool is currently using, without launching a browser:

```sh
aisw add claude work --from-live
aisw add codex work --from-live
aisw add antigravity work --from-live
```

This is the fastest path if you are already logged in. The captured profile is automatically set as active because those credentials are already live.

Codex `--from-live` imports the readable `auth.json` snapshot; it does not read Codex-native keyring-only or ephemeral sessions. If the live login is in the keyring, prefer interactive `aisw add codex <name>`, or configure upstream file storage and sign in again before importing. A storage setting change alone does not export existing credentials. API-key imports recognize the current `OPENAI_API_KEY` field and the legacy AISW `token` field. AISW's managed `system-keyring` backend is a separate choice from the upstream login store.

For Codex ChatGPT-managed auth, `--from-live` is compatibility/bootstrap only. It captures the current live session, but the durable setup is to re-login directly into the profile with interactive `aisw add codex <name>` so future upstream refreshes stay tied to that profile's own `CODEX_HOME`.

For Codex personal access token sessions, `--from-live` is the current `aisw` path: authenticate upstream with `codex login --with-access-token`, then import that live session. `aisw` treats those profiles separately from ChatGPT-managed refresh-token auth, so the shared-mode ChatGPT block does not apply to them.

For Claude OAuth, `--from-live` captures whatever Claude is currently using, but it does not upgrade a shared live session into an independently isolated auth owner. If the install still uses Claude's legacy shared Keychain credential, treat the imported profile as a captured shared-live session rather than as a durable isolated OAuth bundle.

For Antigravity OAuth, `--from-live` imports the [session selected by agy](/aisw/supported-tools/) without changing its credentials. If you imported a stale account before upgrading aisw, check the signed-in account in `agy` and repeat `aisw add antigravity <name> --from-live --yes` to replace that profile.

If a profile with that name already exists, use `--yes` to overwrite it:

```sh
aisw add codex work --from-live --yes
```

## Useful flags

| Flag | Effect |
|---|---|
| `--label TEXT` | Description shown in `aisw list` and `aisw status` |
| `--credential-backend file|system-keyring` | Override where `aisw` stores the managed profile secret |
| `--set-active` | Activates the profile immediately after adding (not needed with `--from-live`, which always activates) |

```sh
aisw add claude work --api-key "$ANTHROPIC_API_KEY" --label "Work account" --set-active
```

## Profile storage

Profiles are stored under:

```text
~/.aisw/profiles/<tool>/<name>/
```

All credential files are written with `0600` permissions. The profile name is recorded in `~/.aisw/config.json` along with the auth method, storage backend, creation timestamp, and label.

`--credential-backend` controls the managed `aisw` profile storage backend, not the upstream CLI's live auth backend.

- `file`: portable and backup-friendly
- `system-keyring`: stronger local secret storage for Claude and Codex where the OS keyring is usable. Stored config and status output use `system_keyring`.
- Gemini remains file-managed because its auth is coupled to broader `~/.gemini/` state
- Antigravity supports `file` and `system-keyring` for the managed profile, independently of whether `agy` reads the live token from its keyring or fallback file.

## Duplicate account detection

When OAuth identity can be resolved from the captured credentials (via JWT claim or OAuth metadata), `aisw` checks whether the same underlying account is already stored under a different profile name. If it is, the `add` command is rejected with an error identifying the existing profile.

This prevents accidentally storing duplicate entries for the same account and having to track which name is the "real" one.

If identity cannot be resolved, aisw does not claim that two profiles are different. Review the profile's auth source and use `aisw status` before replacing or deleting either profile. For provider-specific identity and storage behavior, see [Supported tools](/aisw/supported-tools/) and [How aisw works](/aisw/how-it-works/).

## Related

- [Quickstart](/aisw/quickstart/)
- [Commands](/aisw/commands/)
- [Supported tools](/aisw/supported-tools/)  -  credential locations and backend details per tool

## Antigravity captures made before this fix

On use, recognizable trailing-newline and macOS CLI hex wrapping are repaired
without changing the upstream credential envelope. A malformed encoded payload
is rejected rather than written to the live keyring. If the saved credential is
expired or revoked, sign in with `agy` and recapture it; serialization repair
cannot renew a provider session. Legacy `app/` and `shared/` snapshots remain in
existing profiles/backups but are no longer applied to shared runtime state.

To capture OAuth, Antigravity must be using its account provider. Remove
`modelProvider` from its settings and sign in first; an API-key session can leave
a stale account credential in the keyring and must not be captured as OAuth.
