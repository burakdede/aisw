# v0.3.12 release notes

This patch repairs credential activation and makes compatibility diagnostics
clearer while preserving existing saved profiles and machine contracts.

- Codex API-key profiles use the supported upstream field. Legacy profiles
  remain readable, OAuth bytes are preserved, and isolated runtime credentials
  are prepared before shell activation. Failed activation restores prior state.
- Claude API-key profiles now reach Claude through `ANTHROPIC_API_KEY`. Use the
  AISW shell hook or evaluate `--emit-env`; a child process cannot update its
  parent shell. External auth variables are preserved and diagnosed.
- Secure-profile replacement verifies its keyring snapshot before removing
  obsolete managed plaintext. Historical backups and unrelated live files stay intact.
- Interactive shell-hook opt-out, generated remediation commands and Codex
  runtime-lock permission diagnostics now follow their documented contracts.
- Shell hooks preserve failed activation status, keep foreign credentials intact
  and show shell-specific recovery commands. Fish uses native syntax and keeps
  multiline exports separate. Reload the hook or open a new terminal after upgrading.
- Successful imports and adds show completion separately from compatibility
  advice. Version inequality alone does not establish incompatibility.

The upstream gate freezes official baseline/latest artifacts and exercises real
credential readers, A/B/A switching, rollback and synthetic model conversations
on all five shipped OS/architecture targets. Reports include exact candidate,
source, versions, digests and per-case results. Native-store canaries and paid
provider-account acceptance remain separate from this offline evidence.

The managed keyring and an upstream runtime are distinct security boundaries.
Codex's private runtime `auth.json` is plaintext and can persist after exit;
keyring-backed backups exclude it. Claude exports are sensitive and inherited
by child processes, but the repair creates no extra persistent plaintext copy
for keyring-backed API profiles.

Release evidence and publication instructions are recorded in
[the readiness issue](https://github.com/burakdede/aisw/issues/294).
