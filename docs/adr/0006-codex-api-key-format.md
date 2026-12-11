# Use Codex's API-key field at credential boundaries

## Status

Accepted

## Context

AISW wrote `token` into Codex API-key profiles, but the upstream schema uses `OPENAI_API_KEY`. A real Codex 0.177.1 probe classified the old payload as ChatGPT auth while AISW's own byte comparison reported a live match. Existing saved profiles and backups can contain the old representation. The same field assumption affected live import and init detection.

## Decision

Write new API-key profiles with `OPENAI_API_KEY`. Use one validated reader for the current field and the legacy AISW `token` field; reject conflicting values without printing them. Convert legacy API-key data when preparing a file profile for execution or writing live API-key auth, preserving the key and unrelated metadata. Match live API-key state against the canonical upstream representation, not a byte-for-byte copy of an unusable legacy field. Keep OAuth payloads on their existing byte-preserving path.

Live import and init share the validated reader. Imports remain file snapshots and do not imply support for Codex-native keyring or ephemeral stores. Secure isolated runtime storage is a separate decision and is not changed by this field conversion.

## Consequences

Existing legacy API-key profiles remain readable; new imports are classified correctly. File-profile preparation can update an old credential file atomically with owner-only permissions. Existing backups are not rewritten. Downgrading AISW does not add support for the new field to an older binary; preserve backups when testing a downgrade. A passing offline configuration probe proves reader selection, not provider acceptance or token validity.
