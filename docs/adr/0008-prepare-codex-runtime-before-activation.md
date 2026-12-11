# Prepare Codex runtime before activation

## Status

Accepted.

## Context

An AISW-managed keyring snapshot is separate from Codex's native credential store, as established in ADR 0005. Isolated activation previously exported a profile directory without preparing runtime credentials from that snapshot. Codex could not authenticate, and an activation failure could leave shell exports or partial runtime changes behind.

## Decision

Keep the existing upstream file-storage contract. Before exporting an isolated `CODEX_HOME`, prepare that selected profile's runtime credentials and root-level `cli_auth_credentials_store` setting. Preserve OAuth bytes and unrelated configuration, and canonicalize API-key credentials. Buffer all exports until activation metadata commits and restore the selected runtime files on failure. Capture the actual inherited Codex root when rolling back normal live activation.

Keyring-backed backups snapshot the managed secret and exclude the runtime `auth.json`. Native Codex keyring integration remains outside this repair; it requires separate platform-specific import, access-control and upgrade guarantees.

## Consequences

Existing file profiles and isolated managed keyring profiles use the same upstream runtime contract. The private runtime `auth.json` contains plaintext credentials and can persist after Codex exits. Managed keyring storage does not eliminate that runtime exposure. This repairs authentication without introducing a new credential backend or changing the normal live activation target.

Provider reference, checked 2026-12-11: [Codex credential storage](https://learn.chatgpt.com/docs/auth#credential-storage).
