# Remove obsolete managed plaintext after keyring replacement

## Status

Accepted

## Context

Live-import overwrites can switch an existing profile from file storage to the system keyring. Writing the replacement alone retains the previous credential file. Deleting it in a low-level writer is too early: metadata save or required activation can still fail, and rollback needs the original usable profile.

## Decision

Read back managed keyring writes and reject a missing or different value. Keep the existing overwrite snapshot through persistence, metadata update and activation. Remove only known managed plaintext credential paths after those steps succeed, before emitting any success result. Apply this boundary to Claude, Codex and Antigravity live imports; Gemini remains file-only. Cleanup is idempotent and uses validated profile paths without following symlinks.

A replacement failure restores the original profile. A cleanup failure after commit preserves the working keyring replacement and returns an actionable error. Repeating the import can complete cleanup. Do not delete upstream runtime credentials, unrelated profile files, historical backups or exports.

## Consequences

A successful migration no longer retains the old managed plaintext. Keyring writes incur a read-back operation. Cleanup can fail after activation, so the error must describe that committed state instead of claiming rollback or success. Backup restoration also removes known plaintext after restoring the secure value; its existing transaction snapshots recover the original data if cleanup or metadata update fails. Existing backups keep their original backend/secret; new keyring-backed snapshots use the existing secure backup mechanism. Runtime file materialization required by an upstream tool remains separate from managed storage.
