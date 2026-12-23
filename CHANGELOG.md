# Changelog

## Unreleased

### Fixed

- `aisw use <tool>` without a profile opens the picker when the shell hook is
  loaded. Reload the shell hook after upgrading.

## 0.3.14 - 2026-12-18

### Added

- Switch DeepSeek Harness browser accounts and first-party API keys in isolated homes.
  Reload the shell hook after upgrading. See the [release notes](docs/release-notes-v0.3.14.md).

- Interactive launches show a one-time feature hint or a cached upgrade command.
  Set `AISW_NO_UPDATE_CHECK=1` to disable the daily GitHub request.

### Known limitation

- DeepSeek can challenge the native account lookup after successful sign-in, including
  in standalone Harness. A local credential match cannot confirm remote identity.
  If account details are unavailable, stop before sending prompts ([findings](https://github.com/burakdede/aisw/issues/336#issuecomment-7838154964)).

### Fixed

- A failed multi-tool switch preserves the previous shell environment and active profiles.
- Codex configuration merges accept implicit parent tables ([#329](https://github.com/burakdede/aisw/pull/329)).

## 0.3.13 - 2026-12-13

### Fixed

- Antigravity import, switching and verification now follow the legacy or
  unified session selected by `agy`. A switch checks the effective credential
  before marking the profile active ([#316](https://github.com/burakdede/aisw/issues/316)).
- Interactive Antigravity login restores both sessions on failure. Gemini CLI
  switching leaves Antigravity's session marker intact ([#317](https://github.com/burakdede/aisw/pull/317)).
- Upstream compatibility reports distinguish missing evidence from confirmed
  provider changes ([#318](https://github.com/burakdede/aisw/pull/318)).

### Documentation

- The [README](https://github.com/burakdede/aisw#readme) shows how to catch
  a wrong account before launch, switch profiles and activate a work context.
- The [Antigravity guide](https://aiswitcher.dev/docs/supported-tools/#antigravity-cli)
  explains session selection and how to verify a switch.

## 0.3.12 - 2026-12-11

### Added

- Daily, manual and reusable upstream compatibility validation across Linux
  x64/ARM64, macOS Intel/ARM64 and Windows x64, with frozen baseline/latest
  artifacts, real credential readers, synthetic model conversations and
  retained evidence. Drift reports do not promote baselines automatically.

- `aisw status` and `aisw doctor` now identify agent releases outside the
  audited compatibility baseline without exposing credentials or blocking
  solely on version drift.
- Added a versioned agent compatibility baseline covering the current Claude,
  Codex, Gemini, and Antigravity releases and the verification scope for each.
- `aisw status` now reports the detected agent binary path and version in
  human and JSON output, giving compatibility checks a trustworthy view of
  which upstream executable is active without exposing credentials.

### Security

- Secure-profile overwrite verifies the new keyring snapshot before activation
  and removes obsolete managed plaintext afterward, preserving unrelated live
  state and historical backups. Cleanup failures report residual plaintext.
- Keyring-backed Codex backups exclude the private plaintext runtime cache and
  snapshot the authoritative managed secret instead. Runtime `auth.json` can
  persist after Codex exits; managed storage does not imply disk-free runtime auth.

- Rejected API keys containing control characters. Gemini stores keys as `GEMINI_API_KEY=<key>` in a `.env` file the CLI sources, so a key containing a newline injected additional environment variables (for example `GOOGLE_CLOUD_PROJECT`) into that file. The same rule now applies to Claude and Codex.
- Hardened profile file handling against path traversal, and switched the symlink guard to `symlink_metadata` so a dangling symlink can no longer redirect a credential write to its target.
- `uninstall --remove-data` now purges the system-keyring secrets it created instead of stranding them, and refuses to run when `AISW_HOME` is the user's home directory.
- Unit tests no longer resolve tool binaries from the developer's real `PATH`. Detection spawns whatever it finds to read `--version`, and running the real `claude`/`codex`/`gemini` CLIs from the test suite could rotate and invalidate live OAuth tokens.

### Fixed

- Shell hooks preserve activation failures and show authentication conflicts
  without evaluating failed exports or masking exit status with prompt checks.
  Conflict diagnostics include a recovery command for the active shell.
- Fish switching uses native export/unset syntax, preserves multiline exports
  and safely handles variables that are already absent. Reload the hook after
  upgrading to update existing terminal sessions.

- Successful add/import output separates completion from labeled compatibility
  advice. Unverified or unavailable versions remain advisory; failed operations
  retain their failures. JSON/progress field names and status spellings are unchanged.
- Interactive `init --no-shell-hook` now honors the requested opt-out while
  retaining credential import and normal default/idempotent installation.
- Remediation commands use accepted AISW tool names, including `antigravity`;
  the installed executable and machine identifier remain `agy`.
- Codex API profiles use `OPENAI_API_KEY` at the upstream file boundary while
  preserving legacy `token` profiles and OAuth bytes. Isolated activation
  prepares runtime credentials before exporting the selected `CODEX_HOME`.
- Failed single, bulk and context activation emits no shell changes and restores
  runtime files, including inherited/external Codex roots.
- Claude API profiles supply the documented `ANTHROPIC_API_KEY` through the shell
  hook or evaluated exports instead of an ignored live credential field. Status
  checks the inherited environment. OAuth switching clears only an unchanged
  AISW-owned export and preserves external credentials with a diagnostic.
- Permission checks exempt only known Codex helper locks; credentials remain
  private and unknown layouts remain explicit. Codex import docs now describe
  readable file snapshots rather than claiming native-keyring import.

- Antigravity `--from-live`, `init`, `status`, and `use` now work on hosts
  where `agy` falls back to `~/.gemini/antigravity-cli/antigravity-oauth-token`
  because the Go keyring is unreachable (for example headless Linux without a
  default Secret Service collection or without `DBUS_SESSION_BUS_ADDRESS`).
  Previously capture failed with "could not find Go keyring's default
  collection" or a DBus autolaunch error. When no credential is found, the
  error now includes the keyring failure.
- `status` now distinguishes present, missing, and unrecognized credential
  layouts instead of treating any regular profile file as a credential.
- Backup restore now commits profile metadata only after its files and secure
  credentials have been restored successfully, and applies file writes as one
  rollback-capable transaction.
- Failed profile switches now restore live agent state before returning, and
  retain both the original switch error and any rollback failure details.
- Failed backup snapshots now clean up partial files and secure-store backup
  entries instead of leaving incomplete recovery artifacts behind.
- `aisw doctor` now fails clearly when `config.json` uses a schema newer than
  the installed binary supports, instead of reporting the file as valid.
- **Behavior change:** `aisw use --all` now exits non-zero when a tool switch fails. It previously exited `0` and reported success, contradicting the documented contract that a zero exit means success. On partial failure the `--json` output is now the standard failure envelope (`{"ok": false, "error": {...}}`) instead of `{"ok": true, ..., "warnings": [...]}`.
- `aisw use --all` now honors `--emit-env` and `--state-mode`. `--emit-env` previously fell through to the human-readable summary, which a shell hook would then `eval`.
- `aisw remove` no longer deletes credentials and profile files before checking whether a context still references the profile — the removal was rejected afterwards, leaving the data already destroyed.
- Removing the active profile now clears `active` in the same locked config mutation, so config can no longer name a profile that does not exist.
- `aisw status` no longer panics (`no entry found for key`) when `active` names a profile missing from the config; it reports the inconsistency instead.
- Workspace configuration mutations now serialize their read-modify-write cycle, so concurrent `bind`, `unbind`, and `guard` commands cannot silently overwrite each other's changes.
- `aisw status` now spells out when a Claude profile is stored in `~/.aisw` but the live upstream auth still comes from the macOS Keychain, avoiding the misleading "file-backed Claude" reading that surfaced in the OAuth switching bug report.
- `aisw init --json` no longer aborts on a shell it has no hook for (for example `/bin/sh`, the default in many containers).
- `aisw doctor` no longer reports a false `credentials file missing` failure for every Gemini profile. It now checks the files a profile actually stores rather than one hardcoded name per tool, which also stopped `aisw verify` from inheriting the failure.
- Antigravity is now guarded by the generated shell hooks and included in `workspace status --json` and `status --context --json`.
- OAuth capture no longer leaves an orphaned interactive login process when a step inside the polling loop fails.
- Profile rename failures now report when a compensating directory or keyring rollback is incomplete.
- Failed `aisw init` imports now remove newly copied Claude, Codex, and Gemini credentials when profile registration fails.
- Failed Gemini API-key and OAuth registrations now remove the newly created profile when the config write fails.
- Failed profile removals now attempt to restore the fresh backup and report when automatic recovery is incomplete.

### Performance

- `aisw workspace check`, which the shell hook runs on every directory change, no longer probes tool binaries, credential files, and the OS keyring. It reads the active profiles from config instead.

## 0.3.11 - 2026-10-19

### Fixed

- macOS: Claude Code no longer reports "Not logged in" after `aisw use` or
  `aisw add claude --from-live`; a trailing newline was being written into
  its Keychain item. Affected profiles repair on the next switch.
- Antigravity: Keychain writes, encoded OAuth captures, refreshed tokens,
  provider selection and Windows/Linux credential stores now match the
  upstream CLI, and switching keeps shared preferences intact.
- Gemini: activation selects the correct auth provider, refuses file OAuth
  when encrypted storage is on, and no longer touches Antigravity files
  under the shared `~/.gemini` directory.
- Credential JSON is normalized before native Keychain writes, and Claude
  refresh sync reads each profile's own account metadata.

### Security

- Token sync for Claude and Codex enforces organization/workspace
  boundaries; a matching email (or none) no longer allows overwriting
  another workspace's credentials.

## 0.3.6 - 2026-06-11

### Fixed

- Fixed Codex OAuth duplicate detection so profiles with the same email can coexist when they belong to different Codex account IDs.
- Fixed shared identity test helpers so the Codex multi-account change does not break Claude, Gemini, Windows, or coverage test runs.

## 0.3.5 - 2026-05-27

### Added

- Added explicit `aisw add --credential-backend file|system-keyring` selection for managed Claude and Codex profile credentials.

### Fixed

- Hardened explicit credential-backend adds so failed config writes clean up newly written system-keyring secrets.
- Hardened `--from-live --yes` overwrites so failed captures restore the previous profile config, active profile state, and managed credential secret.
- Prevented config-only duplicate profiles from writing orphaned credential data.

## 0.3.4 - 2026-05-15

### Fixed

- Fixed Claude OAuth duplicate detection for multi-org accounts so the same email can be stored under separate profiles when the underlying org/workspace differs.
- Fixed the same Claude multi-org duplicate-account behavior in `aisw init`, which could previously misclassify a different-org login as already managed.

## 0.3.3 - 2026-04-24

### Added

- Added `aisw add --from-live` to capture currently active live credentials into a named profile without re-authentication (`b4905f5`, PR #7, contributed by external contributor Julio de Alba, `@juliojair`).
- Added `aisw doctor` diagnostic command for binary detection, keyring availability, shell-hook checks, and permissions health (`9a4af7e`).
- Added `--all --profile <name>` switching so one command can activate same-named profiles across tools (`96e9634`).
- Added TTY-only interactive pickers for missing profile/id arguments in `use`, `remove`, `rename`, and `backup restore` (`858bc83`, `469d7fe`).
- Added filter/sort support for `list`, `status`, and `backup list` (with hardened JSON contracts for script-mode consumers) (`2d6f595`, `c8268e5`).
- Added token-expiry warnings for OAuth-backed profiles in `status` and `use` (`f91df00`).
- Added profile typo suggestions for mistyped names (`82f99c2`).

### Changed

- Gemini OAuth isolation now uses `GEMINI_CLI_HOME` instead of overriding `HOME`, reducing side effects and improving compatibility (`fa2109b`).
- Post-switch output now includes clearer tool/profile/account identity context (`8456def`).
- Claude auth module was split into focused submodules to reduce complexity and improve maintainability (`16aced0`).
- Error handling now uses typed `AiswError` variants with explicit exit-code taxonomy (`d4c1653`).

### Fixed

- Fixed Claude OAuth behavior to preserve live state unless `--set-active`, tolerate capture-dir-ignore behavior, and avoid config-dir override regressions during login (`bb1df80`, `2802581`, `2118be9`).
- Fixed `init` duplicate-import/idempotency issues for Claude OAuth and interactive import paths (`4231f97`, `04b3896`).
- Fixed Gemini OAuth process lifecycle issues (TTY restoration, process-group termination, child cleanup, scratch-dir leak cleanup) (`b477501`, `063f68e`, `fec3a22`, `10b3729`).
- Fixed Claude Keychain apply path to preserve `mcpOAuth` tokens and correctly apply keyring-backed profiles to file-based live auth targets (`d5d63eb`, `e542c00`).
- Fixed Codex config merge to fail safely on malformed TOML (`dd9015b`).

### CI and Quality

- Added native Windows CI coverage (build/unit/integration smoke and secure-backend parity checks) (`6649041`, `c0c89b4`, `50a43b4`, `7f943df`).
- Added coverage quality gates (including branch and critical-path thresholds) and supporting contract/matrix test suites (`22cc674`, `781952b`, `ccf088e`, `dcc1f58`).
- Added Homebrew release automation with checksum mapping hardening on published releases (`fca15c1`, `63b2081`).

## 0.3.2 - 2026-04-01

### Fixed

- Fixed repeated `init` imports and live-account matching for Claude OAuth profiles, including macOS Keychain-backed accounts.
- Clarified `init` output and docs to distinguish live upstream credentials from `aisw`'s recorded active profile state.
- Hardened Linux system-keyring behavior with clearer diagnostics and file-backed fallback when the runtime keyring is unavailable.
- Improved Claude OAuth messaging around browser account selection and duplicate-session confusion.
- Fixed Gemini OAuth capture so it waits for real auth completion, avoids trust-folder setup friction, and reduces terminal corruption after successful login.
- Added terminal restoration so failed or interrupted interactive auth flows do not leave the shell in a broken state.

## 0.3.1 - 2026-03-31

### Fixed

- Fixed Claude Keychain import on macOS so `aisw init` correctly detects and imports live logged-in Claude credentials.
- Refined platform-specific auth import policy, including preferring Keychain before file-based Claude credentials on macOS.
- Tightened macOS-sensitive Claude auth tests so they remain deterministic and do not depend on ambient local login state.

## 0.3.0 - 2026-03-31

### Added

- System keyring-backed credential storage support for Claude Code and Codex profiles, including backup, rename, remove, restore, status, and switching coverage.
- First-run `init` import support for Claude Code and Codex credentials discovered in the system keyring.
- End-to-end secure-backend integration tests covering managed keyring profile lifecycles.

### Changed

- Claude and Codex auth capture flows now detect the active storage backend and persist managed credentials using either files or the system keyring as appropriate.
- `list` and `status` now surface credential backend details so file-backed and secure-backend profiles are distinguishable.
- Documentation and acceptance coverage now reflect the secure storage matrix and platform-specific backend behavior.

### Fixed

- Claude Code onboarding on macOS now handles keychain-backed auth instead of assuming a file-backed `.credentials.json` flow.
- Codex Linux and macOS onboarding now imports and reapplies keyring-backed auth instead of failing closed when file-backed credentials are absent.
- OAuth failure cleanup is hardened so interrupted secure-backend flows do not leave stale partially managed profile state behind.

## 0.2.0 - 2026-03-30

### Added

- Configurable `shared` versus `isolated` local state mode for Codex and Claude profile switching.
- `aisw uninstall` with `--dry-run`, `--remove-data`, and `--yes` for safe shell-hook and data cleanup.
- Real sourced-shell integration coverage for `bash`, `zsh`, and `fish`.

### Changed

- Gemini is now explicitly documented and enforced as `isolated`-only because its native state mixes credentials with broader local machine state.
- `init` prompts now use `dialoguer` in interactive terminals while preserving non-TTY scripted behavior.
- Tool configuration and tool detection internals were simplified to reduce duplication and keep future changes lower risk.
- Small glue modules were consolidated into clearer ownership boundaries in `output` and `commands::status`.

### Fixed

- Expanded transactional rollback and live-activation coverage for switching flows.
- Added command-level OAuth integration tests for all supported tools.
- Tightened local pre-commit checks to mirror the main CI quality gates more closely.
