---
title: Acceptance Matrix
description: Versioned compatibility and acceptance baseline for aisw-supported Claude Code, Codex CLI, Antigravity CLI, Gemini CLI and DeepSeek Harness auth paths.
editUrl: https://github.com/burakdede/aisw/edit/main/docs/acceptance-matrix.md
head:
  - tag: meta
    attrs:
      name: robots
      content: index,follow,max-image-preview:large,max-snippet:-1,max-video-preview:-1
  - tag: meta
    attrs:
      name: keywords
      content: aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, acceptance matrix, reference
  - tag: meta
    attrs:
      property: article:section
      content: reference
  - tag: script
    attrs:
      type: application/ld+json
    content: >-
      {"@context":"https://schema.org","@graph":[{"@type":"TechArticle","name":"Acceptance Matrix","headline":"Acceptance Matrix","description":"Versioned compatibility and acceptance baseline for aisw-supported Claude Code, Codex CLI, Antigravity CLI, Gemini CLI and DeepSeek Harness auth paths.","url":"https://burakdede.github.io/aisw/acceptance-matrix/","inLanguage":"en","keywords":"aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, acceptance matrix, reference","image":"https://burakdede.github.io/aisw/aisw-512.png","isPartOf":{"@type":"WebSite","name":"aisw Documentation","url":"https://burakdede.github.io/aisw/"},"about":{"@type":"SoftwareApplication","name":"aisw","applicationCategory":"DeveloperApplication","operatingSystem":"macOS, Linux, Windows","softwareVersion":"0.3.14","url":"https://github.com/burakdede/aisw","image":"https://burakdede.github.io/aisw/aisw-512.png"}},{"@type":"BreadcrumbList","itemListElement":[{"@type":"ListItem","position":1,"name":"Documentation","item":"https://burakdede.github.io/aisw/"},{"@type":"ListItem","position":2,"name":"Acceptance Matrix","item":"https://burakdede.github.io/aisw/acceptance-matrix/"}]}]}
---

This matrix records the current end-to-end acceptance status for supported `aisw` auth backends. It is intentionally narrower than the vendor storage inventory in [AUTH_STORAGE_MATRIX.md](../AUTH_STORAGE_MATRIX.md): this document tracks what `aisw` actually supports, how it behaves, and how that behavior is verified.

## Versioned compatibility baseline

The baseline below records the upstream releases checked against the v0.3.12 candidate at commit `4a018c1`, verified on 2026-12-11. The release pins make the audit reproducible; they are not a guarantee that a future upstream release preserves the same storage contracts. The [complete upstream run](https://github.com/burakdede/aisw/actions/runs/48864642261) executed official baseline/latest provider binaries on Linux x64/ARM64, macOS Intel/ARM64 and Windows x64, passing 1,560 checks. [Versioned source and digest evidence](https://github.com/burakdede/aisw/blob/main/docs/compatibility/v0.3.12.json) records the promoted releases. These offline probes cover real credential readers and synthetic model requests; paid-account acceptance and native-store access remain separate from this evidence. The broader backend rows below describe Rust regression coverage and documented support boundaries.

| Agent | Upstream release | OS coverage | Compatibility basis | Result | Sources |
| --- | --- | --- | --- | --- | --- |
| Claude Code | `v2.1.346` | macOS, Linux, Windows | `cargo test --locked`; file credentials and system-keyring paths in the status above | Pass for `aisw`-supported paths; macOS Keychain behavior remains acceptance-matrix-limited | [release](https://github.com/anthropics/claude-code/releases/tag/v2.1.346), [CLI usage](https://docs.anthropic.com/en/docs/claude-code/cli-usage) |
| Codex CLI | `rust-v0.177.1` | macOS, Linux, Windows | `cargo test --locked`; isolated ChatGPT auth, file API keys, and shared-mode guard | Pass for `aisw`-supported paths | [release](https://github.com/openai/codex/releases/tag/rust-v0.177.1) |
| Gemini CLI | `v0.73.0` | macOS, Linux, Windows | `cargo test --locked`; file/API-key/Vertex paths and the documented individual-tier sunset | Pass for supported paths; Google AI Pro, Ultra, and free-tier individual accounts are upstream-sunset | [release](https://github.com/google-gemini/gemini-cli/releases/tag/v0.73.0), [sunset announcement](https://github.com/google-gemini/gemini-cli/discussions/28017) |
| Antigravity CLI | `1.5.29` | macOS, Linux, Windows | `cargo test --locked`; shared OAuth keyring, Gemini API-key environment path, and documented config-root paths | Pass for `aisw`-supported OAuth and API-key paths; API-key switching requires `--emit-env` or shell integration | [release](https://github.com/google-antigravity/antigravity-cli/releases/tag/1.5.29), [authentication docs](https://antigravity.google/docs/cli/install) |

## DeepSeek Harness

The macOS ARM64 probe uses the official `@deepseek-ai/dsh-credentials-local@0.3.0-rc.4` resolver and parser with synthetic credentials. It covers browser A, browser B, an API key and a return to A. Two fresh shells also resolved the expected local grants for two signed-in accounts in A → B → A order. A security challenge blocked remote identity checks after restart in standalone Harness. Live billing and other platforms remain unverified. See [local verification](../TESTING.md#deepseek-harness).

## Status

| Tool | Live auth/storage situation | `init` import | `use` switch | Expected behavior | Verification |
| --- | --- | --- | --- | --- | --- |
| Claude Code | File-backed credentials | Supported | Supported | Imports `.credentials.json`, stores managed profile metadata/files, applies live credentials file | `tests/init_cmd.rs`, `tests/use_cmd.rs`, full `cargo test` |
| Claude Code | System keyring with readable live entry | Supported | Supported | Imports into managed secure storage, keeps managed secret in system keyring, reapplies live keyring secret on switch | `tests/secure_backend_cmd.rs` integration coverage, full `cargo test` |
| Claude Code | Local state without importable auth | Supported diagnostic | Not applicable | Reports that local Claude state exists but no importable auth was found | `tests/init_cmd.rs`, full `cargo test` |
| Codex CLI | File-backed API key credentials | Supported | Supported | Imports `auth.json`, keeps `config.toml` aligned to `file`, reapplies live file-backed auth on switch | `tests/init_cmd.rs`, `tests/use_cmd.rs`, full `cargo test` |
| Codex CLI | ChatGPT-managed auth added directly in isolated profile | Supported | Supported in isolated mode only | Uses one independently authenticated `CODEX_HOME` per profile; shared mode is blocked before live mutation | `tests/use_cmd.rs`, `tests/gui_contract.rs`, full `cargo test` |
| Codex CLI | ChatGPT-managed auth imported with `--from-live` | Supported bootstrap import | Supported in isolated mode only | Preserved for compatibility, but treated as bootstrap-only; user should re-login directly into the isolated profile for durable refresh behavior | `src/commands/add.rs` unit coverage, `tests/use_cmd.rs`, full `cargo test` |
| Codex CLI | Managed profile secret stored in system keyring | Not imported from live keyring | Supported | `use` reads the managed Codex profile secret from the system keyring, writes `~/.codex/auth.json`, and keeps `config.toml` aligned to file-backed live auth | `tests/secure_backend_cmd.rs::codex_secure_backend_lifecycle_supports_backup_restore_end_to_end`, `src/commands/status.rs` unit coverage, full `cargo test` |
| Codex CLI | Local state configured for keyring without importable `auth.json` | Supported diagnostic | Not applicable | `init` reports that Codex appears keyring-backed but no importable credential file is available | `tests/init_cmd.rs`, `src/auth/codex.rs` unit coverage, full `cargo test` |
| Gemini CLI | Enterprise/API-key/Vertex AI file-managed auth and local state | Supported | Supported | Imports managed Gemini files, preserves required local state files, reapplies live state under `~/.gemini` on switch | `tests/init_cmd.rs`, `tests/use_cmd.rs`, full `cargo test` |
| Gemini CLI | Google AI Pro, Ultra, or free-tier individual account | Upstream sunset | Not supported by upstream | Gemini CLI stopped serving these individual-account tiers on June 18, 2026; migrate to Antigravity | [upstream announcement](https://github.com/google-gemini/gemini-cli/discussions/28017) |
| Gemini CLI | System keyring | Not supported | Not supported | aisw supports file-managed Gemini credentials; upstream encrypted-store credentials are not imported | Product policy; see [supported-tools.md](/aisw/supported-tools/) |
| Antigravity CLI | Shared live OAuth keyring auth and provider selection | Supported via `add` / `--from-live` | Supported | Restores the shared live OS keyring session and selects the account provider; preserves global configuration and runtime files | `src/auth/antigravity.rs`, `src/commands/add.rs`, `src/commands/use_.rs`, full `cargo test` |
| Antigravity CLI | Gemini API-key environment auth | Supported via `--api-key` / `--from-env` | Supported with `--emit-env` or shell integration | Stores the key in the selected managed backend, selects `modelProvider: gemini`, and exports `GEMINI_API_KEY` for `agy` | `src/auth/antigravity.rs`, `src/commands/add.rs`, full `cargo test` |

## Notes

- `Supported diagnostic` means `aisw` can detect and explain the situation without treating it as importable credentials.
- `Fail-closed` means `aisw` intentionally refuses to guess or synthesize a live secure-store identity when doing so could write an unusable or misleading credential entry.
- For secure-backed profiles, `aisw` stores the managed secret in the system keyring rather than downgrading it into `AISW_HOME`.
- The real credential-store canary runs the secure-profile lifecycle for Claude, Codex, and Antigravity on macOS, Linux, and Windows. It runs weekly and can be launched manually, with a ten-minute timeout per platform; its Antigravity coverage also preserves and restores the shared `gemini` / `antigravity` live keyring entry. The workflow deliberately fails when a native credential store cannot be initialized or the canary times out rather than treating that platform as a pass.

## Antigravity real-account acceptance

On 2026-10-14, Antigravity `1.3.5` on macOS 27.0.1/Apple Silicon passed a real
Google-account A → B → A cycle for both file-backed and Keychain-backed profiles
with the authentication audit candidate. Every step verified the upstream
account header, healthy aisw status and a successful provider response. The
other integrations' checked auth/settings files stayed unchanged during the
cycles. Native Keychain-only switching also passed with stale file copies
removed. A real legacy newline/hex-damaged capture also restored without login
and passed provider response, status and Antigravity verification checks.
This supplements the historical baseline above; it does not claim
real provider-session acceptance for the other tools or every operating system.
See [the audit](auth-switching-audit.md) for workflow evidence and the separate
pre-existing secure-overwrite retention issue #287.
