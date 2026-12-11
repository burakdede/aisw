# Testing Strategy

This project treats test pass/fail as a release-quality signal.

## Layers

- Unit tests (`src/**`): validate pure logic and edge cases.
- Integration tests (`tests/**`): validate command behavior, profile lifecycle, and end-to-end flows in sandboxed environments.
- Shell smoke test (`tests/completions_smoke.sh`): validates completion scripts and CLI wiring.
- Coverage gate (CI): enforces minimum line coverage on Linux.

## Platform Coverage

- Linux + macOS run full build and test suites.
- Windows runs build + library/unit tests to keep platform compatibility visible.
- Unix-only behavior must be guarded with `#[cfg(unix)]` (or narrower target cfgs).

## Reliability Rules

- No dependency on developer machine state (`HOME`, real keychain, real tool binaries).
- Use isolated temp directories and explicit env vars for every test case.
- Avoid wall-clock sleeps in tests when deterministic assertions are possible.
- For tests that mutate global process state (env vars, child-process signaling), serialize with shared test locks.

## Local Validation

Run before opening a PR:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
bash tests/completions_smoke.sh
node --test .github/scripts/*.test.mjs
```

Optional full signal:

```bash
cargo llvm-cov --summary-only --fail-under-lines 85
```

## Codex storage experiment

Before changing secure runtime storage, test the documented upstream
[`codex login --with-api-key` interface](https://learn.chatgpt.com/docs/auth)
against exact official binaries. This opt-in experiment checks upstream
capabilities; it does not certify an AISW native-store adapter or a real
provider session.

```bash
gh workflow run credential-store-canary.yml --ref <task-branch> \
  -f run_canary=false -f codex_storage_probe=true
```

For focused diagnosis, add `-f codex_probe_os=macos-15-intel` (or
`ubuntu-latest` / `windows-latest`). The default `all` supplies release evidence.

The registered workflow can run a task branch before its changes merge.
It resolves Codex 0.153.4 and 0.177.1 from official GitHub release metadata,
verifies each artifact digest, and exercises file and native storage on
Linux, Intel macOS and Windows. Each candidate checks separate profile
selection, repeated key replacement, preservation of the other profile,
file permissions or plaintext absence, and logout. It never promotes a
compatibility baseline automatically.

Run native probes only on disposable hosted runners. Linux uses a temporary
D-Bus secret service and network/mount namespaces; macOS uses a disposable
default/search-list Keychain and a sandbox that permits the ephemeral runner's
Keychain and preference paths; Windows uses a protected private
root and executable firewall rules. Positive and negative controls check
network isolation before Codex runs. The child environment excludes ambient
provider/GitHub credentials and AISW's simulated keyring transport. The local
Node tests use fixtures and never open the native credential store. macOS also
checks a synthetic Keychain write/read independently of Codex and verifies
user-domain default-Keychain lookup from each isolated home. Runtime aliases
are permitted only when they point to the acquired executable and its digest
remains unchanged; links to other targets fail the audit.

Artifacts contain only `artifacts.json` (exact versions, official source URLs,
integrity and downloaded SHA-256) and `storage.json` (AISW commit, platform,
coverage, individual check results and controlled failure reasons). A bounded
credential-operation error may be included after fixture-key and path redaction;
unrelated output is excluded. Failed isolation controls also produce a report. Native
stores, auth roots, key values and raw provider logs are excluded. Experiment
artifacts are retained for 14 days. A failed acquisition or incomplete audit
is a failed experiment, not evidence that native authentication is broken.
Inspect the individual checks and distinguish upstream storage capability
from AISW integration and provider acceptance, which remain separate gates.
