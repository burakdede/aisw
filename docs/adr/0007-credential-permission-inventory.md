# Classify runtime files before credential permission checks

## Status

Accepted

## Context

Codex creates helper locks with mode 0644 inside isolated profiles. Status and doctor independently treated every regular file as a credential, so a real upstream launch made a private auth.json profile appear exposed. A blanket runtime-tree or dotfile exclusion could hide secondary secrets.

## Decision

Use one tool/auth-aware file inventory for root credential recognition and mode checks. Exclude only the verified Codex helper-lock paths, covering legacy and OS-specific namespaces. Keep every other regular file in the conservative permission check, including unknown and nested files. Keep directory traversal and symlink handling unchanged. Missing/unrecognized file-backed credential layouts cannot pass merely because filtering leaves no checked files. Check residual files in managed-keyring profiles independently of native-secret presence.

## Consequences

Real Codex runtime locks no longer trigger credential exposure warnings or get modified. Unknown future runtime files may still need classification after upstream evidence; extending exclusions requires review. Broad primary/secondary credentials and filesystem failures remain diagnosed. Windows retains an explicit lack of POSIX mode verification. This changes diagnostics, not credential content, activation, or native storage policy.
