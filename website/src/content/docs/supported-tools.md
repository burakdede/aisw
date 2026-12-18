---
title: Supported Tools
description: Claude Code, Codex CLI, Antigravity CLI, Gemini CLI and DeepSeek Harness support matrix  -  auth methods, credential locations, OS keyring support, and state mode behavior per platform.
editUrl: https://github.com/burakdede/aisw/edit/main/docs/supported-tools.md
head:
  - tag: meta
    attrs:
      name: robots
      content: index,follow,max-image-preview:large,max-snippet:-1,max-video-preview:-1
  - tag: meta
    attrs:
      name: keywords
      content: aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, supported tools, reference
  - tag: meta
    attrs:
      property: article:section
      content: reference
  - tag: script
    attrs:
      type: application/ld+json
    content: >-
      {"@context":"https://schema.org","@graph":[{"@type":"TechArticle","name":"Supported Tools","headline":"Supported Tools","description":"Claude Code, Codex CLI, Antigravity CLI, Gemini CLI and DeepSeek Harness support matrix  -  auth methods, credential locations, OS keyring support, and state mode behavior per platform.","url":"https://burakdede.github.io/aisw/supported-tools/","inLanguage":"en","keywords":"aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, supported tools, reference","image":"https://burakdede.github.io/aisw/aisw-512.png","isPartOf":{"@type":"WebSite","name":"aisw Documentation","url":"https://burakdede.github.io/aisw/"},"about":{"@type":"SoftwareApplication","name":"aisw","applicationCategory":"DeveloperApplication","operatingSystem":"macOS, Linux, Windows","softwareVersion":"0.3.14","url":"https://github.com/burakdede/aisw","image":"https://burakdede.github.io/aisw/aisw-512.png"}},{"@type":"BreadcrumbList","itemListElement":[{"@type":"ListItem","position":1,"name":"Documentation","item":"https://burakdede.github.io/aisw/"},{"@type":"ListItem","position":2,"name":"Supported Tools","item":"https://burakdede.github.io/aisw/supported-tools/"}]}]}
---

The CLI supports five tools as of v0.3.14. DeepSeek checks cover local credential selection. Remote identity verification depends on Harness.

| Tool | Binary | Auth methods | macOS | Linux | Windows |
|---|---|---|---|---|---|
| <a href="https://claude.com/product/claude-code"><img class="tool-logo" src="https://raw.githubusercontent.com/burakdede/aisw/main/assets/providers/claude.svg" alt="" width="18" height="18"> Claude Code</a> | `claude` | OAuth, API key | Full | Full | Full |
| <a href="https://github.com/openai/codex"><img class="tool-logo" src="https://raw.githubusercontent.com/burakdede/aisw/main/assets/providers/codex.svg" alt="" width="18" height="18"> Codex CLI</a> | `codex` | OAuth, API key | Full | Full | Full |
| <a href="https://antigravity.google/"><img class="tool-logo" src="https://raw.githubusercontent.com/burakdede/aisw/main/assets/providers/antigravity.png" alt="" width="18" height="18"> Antigravity CLI</a> | `agy` | OAuth, API key | Full | Full | Full |
| <a href="https://github.com/google-gemini/gemini-cli"><img class="tool-logo" src="https://raw.githubusercontent.com/burakdede/aisw/main/assets/providers/gemini.svg" alt="" width="18" height="18"> Gemini CLI</a> | `gemini` | Enterprise auth, Vertex AI, API key | Full* | Full* | Full* |
| <a href="https://github.com/deepseek-ai/deepseek-harness"><img class="tool-logo" src="https://raw.githubusercontent.com/burakdede/aisw/main/assets/providers/deepseek.svg" alt="" width="18" height="18"> DeepSeek Harness</a> | `dsh` | Browser or API key in separate homes | Local probe | Pending | Pending |

The colored marks identify the upstream products; the links point to their
official product or project pages.

`aisw status` reports whether the detected release matches the audited
compatibility baseline. An unverified release gets a labeled advisory;
successful credential operations still report their actual completion.
Version drift alone does not establish incompatibility or block a command.
Review [the versioned acceptance baseline](/aisw/acceptance-matrix/)
before relying on changed upstream auth/storage behavior.

The refreshed baselines are Claude `v2.1.346`, Codex `rust-v0.177.1`,
Gemini `v0.73.0` and Antigravity `1.5.29`. All passed real credential-reader
and isolated switching probes on the five shipped targets. See the
[versioned source and digest evidence](https://github.com/burakdede/aisw/blob/main/docs/compatibility/v0.3.12.json)
and [complete baseline/latest report](https://github.com/burakdede/aisw/actions/runs/48864642261).
Offline synthetic requests do not certify paid accounts or native-store access.

## Binary detection

`aisw` resolves each tool from `PATH` and confirms it is present by running `<binary> --version`. If a binary is not found, `aisw status` reports it as missing and `aisw use` for that tool is blocked with an error.

## State mode

| Tool | `isolated` (default) | `shared` |
|---|---|---|
| Claude Code | `CLAUDE_CONFIG_DIR` set to profile directory when the install supports profile-owned auth | `CLAUDE_CONFIG_DIR` unset |
| Codex CLI | `CODEX_HOME` set to profile directory | `CODEX_HOME` unset for API-key profiles only |
| Antigravity CLI | Not supported | Shared live credentials and provider selection restored transactionally |
| Gemini CLI | Profile files applied to `~/.gemini/` | Not supported |

In `isolated` mode, the tool reads config, history, and extensions from the profile-specific directory. In `shared` mode, the tool reads its standard config directory. Credentials are applied to the live location in both modes; state mode only controls which config directory the tool reads.

For Codex ChatGPT-managed auth, shared mode is intentionally unsupported. Use one isolated `CODEX_HOME` per profile and authenticate each profile independently.

For Claude OAuth, isolated mode is intentionally blocked only when Claude is using its legacy shared live Keychain credential. `CLAUDE_CONFIG_DIR` still isolates config/history in that case, but not the underlying OAuth credential owner. Use shared mode for that profile, or prefer API key / long-lived token flows for repeatable switching.

Gemini does not support `shared` mode because its auth state and broader local state (settings, session history, MCP configs) are tightly coupled under `~/.gemini/`. aisw retains the existing file-backed switching model, with Antigravity-owned subtrees excluded.

Antigravity does not currently expose a documented per-profile auth/data root like `CODEX_HOME` or `CLAUDE_CONFIG_DIR`. `aisw` therefore supports Antigravity through shared live switching: it restores the active OAuth credential and removes `modelProvider` from `~/.gemini/antigravity-cli/settings.json` for OAuth. Other settings and the global config/runtime trees remain shared.

## Credential storage by tool and platform

### Claude Code

| Platform | Live credential location | Keyring |
|---|---|---|
| macOS | `~/.claude/.credentials.json` or macOS Keychain | Supported  -  preferred for OAuth-based accounts |
| Linux | `~/.claude/.credentials.json` | Supported via Secret Service |
| Windows | `~/.claude/.credentials.json` | Supported via Windows Credential Manager |

OAuth account metadata (display name, organization) is stored in `~/.claude.json` under the `oauthAccount` key. `aisw` captures and restores this alongside credentials.

Claude Code also stores MCP OAuth tokens in the credentials payload. `aisw` preserves the full credential payload including `mcpOAuth` keys when writing to any backend.

Supported Claude auth models in `aisw`:
- Durable: API-key profiles through the shell hook or evaluated `--emit-env`, which supplies `ANTHROPIC_API_KEY`. Direct use alone cannot change the parent shell. This applies to file and managed-keyring profiles in both state modes.
- Durable: file-backed OAuth where the live credential file follows `CLAUDE_CONFIG_DIR`.
- Durable: OAuth installs whose keychain credential is scoped by `CLAUDE_CONFIG_DIR`.
- Supported but not isolated: OAuth profiles backed by Claude's legacy shared live Keychain credential.
- Caution: if Claude's keychain behavior cannot be determined, `aisw` warns that isolated switching may not be durable on that install.

Claude does not consume AISW's saved `apiKey` field as file authentication. AISW keeps that managed format for existing profiles and exports the supported environment variable instead of creating another plaintext credential file. Exports contain secrets and reach child processes. API-to-OAuth switching clears an unmodified AISW-owned export; externally supplied keys and overriding auth/provider variables must be removed explicitly. Managed settings, API-key helpers and interactive key approval remain upstream controls.

### Codex CLI

| Platform | Live credential location | Keyring |
|---|---|---|
| macOS | `~/.codex/auth.json` or OS keyring | Supported |
| Linux | `~/.codex/auth.json` or OS keyring | Supported via Secret Service |
| Windows | `~/.codex/auth.json` or OS keyring | Supported via Windows Credential Manager |

Codex uses `CODEX_HOME` to override its root directory. `aisw` sets this variable when applying profiles in isolated mode, which causes Codex to read its complete state (auth, config, history) from the profile directory.

Supported Codex auth models in `aisw`:
- Durable: API-key profiles.
- Durable: ChatGPT-managed profiles authenticated directly inside their own isolated `CODEX_HOME`.
- Durable when already live upstream: personal access token sessions imported with `aisw add codex <name> --from-live` after `codex login --with-access-token`.
- Bootstrap only: ChatGPT-managed profiles imported with `aisw add codex <name> --from-live`.
- Unsupported for import: `ephemeral` credentials are process-local and cannot produce a durable aisw profile.
- Unsupported: shared-mode ChatGPT auth switching for ChatGPT-managed refresh-token auth.

Codex supports native `file`, `keyring`, `auto`, and `ephemeral` storage. aisw imports readable `auth.json` and uses upstream file storage for its supported profiles. A managed aisw profile may keep its own secret in the system keyring, but that is separate from Codex's native keyring. Native keyring-only and ephemeral sessions are not imported; `auto` is importable only when it has produced the file fallback.

Isolated activation prepares the selected profile's private runtime `auth.json` before exporting `CODEX_HOME`, including for managed keyring profiles. This plaintext runtime copy can persist after Codex exits. Keyring-backed backups retain the managed keyring snapshot rather than copying the runtime credential file.

### Gemini CLI

| Platform | Live credential location | Keyring |
|---|---|---|
| macOS | `~/.gemini/` (oauth_creds.json, settings.json, and other state files) | Not supported |
| Linux | `~/.gemini/` | Not supported |
| Windows | `~/.gemini/` | Not supported |

Gemini stores all auth and local state under `~/.gemini/`. `aisw` captures and restores Gemini-owned regular files, excluding Antigravity's `antigravity-cli/`, `antigravity/`, `antigravity-ide/`, and `config/` trees and its `antigravity-unified-session` marker. It removes stale live files from the previously active Gemini profile. This includes OAuth tokens, settings, and any MCP OAuth token files stored as regular files under the Gemini state root.

Gemini CLI stopped serving Google AI Pro, Ultra, and free-tier individual accounts on June 18, 2026; those users should migrate to Antigravity. Gemini CLI enterprise and API-key / Vertex AI paths remain supported. See the [upstream announcement](https://github.com/google-gemini/gemini-cli/discussions/28017). `aisw` can manage:

- API-key-backed Gemini profiles (`GEMINI_API_KEY`)
- Vertex AI-backed Gemini profiles
- Enterprise Google-account / Code Assist-style flows that may require `GOOGLE_CLOUD_PROJECT`

For interactive Google-account / OAuth-style capture, `aisw` uses `GEMINI_CLI_HOME` to redirect Gemini's config root to a scratch directory during the login flow, then copies the resulting files into the profile. This was introduced in Gemini CLI as the clean way to redirect config storage without overriding `HOME`.

API key profiles store a `.env` file containing `GEMINI_API_KEY=<key>`. Switching also selects `security.auth.selectedType: gemini-api-key` in `~/.gemini/settings.json`; writing a key alone does not override a saved OAuth provider. Imported Vertex key profiles retain the Vertex provider choice. OAuth switching selects `oauth-personal`. Verification checks credentials and provider selection while ignoring mutable runtime files.

### Antigravity CLI

Use `antigravity` as the tool name in aisw. The executable is `agy`.
If you are signed in, save that account before adding another one.

```sh
aisw add antigravity work --from-live
aisw add antigravity personal
aisw use antigravity personal
agy
```

Antigravity can keep two OAuth sessions on the same machine. Run `aisw` and
`agy` with the same PATH and `AGY_UNIFIED_LOGIN` setting. An inactive session
can belong to a different account, so aisw never uses it as a fallback.

| Session | Keyring account under `gemini` | File under `~/.gemini/antigravity-cli/` |
|---|---|---|
| Legacy | `antigravity` | `antigravity-oauth-token` |
| Unified | `antigravity-unified` | `antigravity-oauth-token-unified` |

Without `~/.gemini/antigravity-unified-session`, agy uses legacy storage.
With that marker, agy 1.5.27–1.5.29 uses unified storage when
`AGY_UNIFIED_LOGIN` is `true`, `1` or `on`. Starting with 1.5.30, unified
storage is the default with the marker. An explicit `false` selects legacy.
These are observed behaviors, not a public storage API. If the marker exists
and aisw cannot identify the version, check `agy --version` before retrying.

- Import and verification read the selected keyring entry first, then its token file if the entry is absent or the keyring is unavailable. Import leaves live credentials untouched.
- Switching uses the current session even for profiles captured before an upgrade. It updates an existing matching fallback file without creating one and checks the effective credential before activation. A failed replacement of a readable keyring entry stops the switch.
- Native transport uses macOS Go envelopes, Windows `gemini:<account>` with raw UTF-8, and Linux Secret Service with service/username attributes. Managed profiles use separate storage.
- Provider selection: `modelProvider` in `~/.gemini/antigravity-cli/settings.json`; other config/runtime files remain shared.
- Interactive OAuth: launches `agy`, captures the resulting OAuth session, and restores the prior live state unless `--set-active` is requested.
- API-key path: `GEMINI_API_KEY` with `modelProvider: gemini` in `~/.gemini/antigravity-cli/settings.json`; use the shell hook or `--emit-env` so the key reaches `agy`.
- No `--state-mode` support because upstream does not currently document an isolated per-profile auth or data root.

### DeepSeek Harness

**Since v0.3.14.** Each new browser or API-key profile gets a private Harness home.
Use the shell hook to switch, then start a fresh process.

```sh
aisw use deepseek work
aisw status --tool deepseek
dsh web --port 0
```

The hook sets `DSH_HOME`. Harness keeps settings, history and the plaintext
`.credentials.yaml` in that directory. Removing a profile keeps the native home.
Local status can confirm a matching credential. Confirm the account and billing
source in Harness before sending a prompt. See [setup and API keys](/aisw/adding-profiles/)
and [sign-in recovery](/aisw/troubleshooting/).

## Auth backend support matrix

| Tool | Backend | `aisw init` import | `aisw use` | Notes |
|---|---|---|---|---|
| Claude Code | File credentials | Supported | Supported | Standard on Linux/Windows |
| Claude Code | System keyring | Supported | Supported | Standard on macOS |
| Codex CLI | File `auth.json` | Supported | Supported | Available on all platforms |
| Codex CLI | aisw-managed system-keyring secret | Not imported from native keyring | Supported | Applies the managed credential through Codex file storage |
| Codex CLI | Native keyring-only or ephemeral session | Not supported | Not imported | No readable `auth.json` to capture |
| Gemini CLI | File-backed `~/.gemini/` state | Supported | Supported | Gemini-owned file capture and restore; preserves Antigravity subtrees |
| Antigravity CLI | File-backed managed profile + live OS keyring apply | Supported | Supported | Stores captured secret in the profile, then restores it into the live keyring on switch |
| Gemini CLI | System keyring | Not supported | Not supported | aisw supports file credentials; upstream encrypted credential storage is not imported |
| Antigravity CLI | System keyring-backed managed profile | Supported | Supported | Stores the captured live keyring secret in `aisw`'s managed keyring backend |
| Antigravity CLI | API-key profile via `GEMINI_API_KEY` | Supported | Supported with `--emit-env` or shell hook | Stores the key using the selected profile backend and selects the Gemini API-key provider |
| DeepSeek Harness | Native grant or API key in a private home | Link with `aisw add deepseek work --from-live` | Shell hook or `--emit-env` | Backups contain the link and fingerprint only |

**Fail-closed** means `aisw` refuses the operation rather than guessing. For example, Codex keyring-only or ephemeral auth is diagnosed rather than synthesized into an importable profile.

## Automated upstream evidence

The upstream compatibility workflow freezes the audited baseline and official
latest stable artifacts, then runs the actual AISW release binary against their
credential readers on Linux x64/ARM64, macOS Intel/ARM64 and Windows x64. Reports
include source revisions, artifact integrity/SHA-256, exact candidate commit,
per-case checks and explicit limitations. Missing evidence fails validation;
passing `--version` alone cannot promote a baseline.

The daily, manual and reusable release gate retains sanitized evidence for 90
days and reports drift without changing baseline constants. Synthetic offline
and loopback tests establish credential selection, switching and rollback;
paid provider accounts and real native-store canaries remain separate. See
[the testing strategy](https://github.com/burakdede/aisw/blob/main/TESTING.md#frozen-upstream-compatibility-gate)
for reproduction and report details.

`aisw add --credential-backend ...` sets the managed profile backend only. It does not force the upstream CLI's live auth backend.

## References

- [Auth Storage Matrix](https://github.com/burakdede/aisw/blob/main/AUTH_STORAGE_MATRIX.md)  -  detailed research on credential file locations and storage models per tool and platform
- [How it works](/aisw/how-it-works/)  -  implementation details and design decisions
- [Security](/aisw/security/)  -  keyring integration, file permissions, and storage safety

Gemini's `GEMINI_FORCE_ENCRYPTED_FILE_STORAGE=true` mode bypasses the OAuth
credential file in current upstream code. aisw does not manage that mode; use
the supported file-auth path or an API-key profile. It does not decrypt or
import upstream encrypted storage.
