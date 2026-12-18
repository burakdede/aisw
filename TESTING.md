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

The separate `codex_owned_runtime_probe=true` input, with
`codex_probe_os=macos-15-intel`, initializes an absent, disposable scoped
entry with creator-default trust removed and trust limited to the exact
Codex/test executables. Its test-only direct native reader disables UI and
restores the previous state; the system security helper is not trusted.
It then runs the native transport round trip, including
upstream replacements and AISW corruption/restore. Reports distinguish
`aisw-initialized-owned-entry` from `upstream-created-entry`. Synthetic content
goes over stdin; no update/allow-all option is used. This test-only experiment
does not alter production storage or existing Keychain access lists and does
not establish native import support.
Reports label `prototype-direct-native-api` separately from the unchanged
production reader. The earlier successful prototype at commit `5206940`
used the existing reader and trusted the system helper as well; its result
does not prove the smaller trust boundary.

The transport experiment also pairs the two acquired versions against one
native entry: the other binary must read A, replace it with B that the first
binary reads, and read A again after AISW restores the snapshot. Windows
snapshots include the encrypted auth file before any replacement. A separate
completion marker and unchanged digests for both executables are required;
an optional branch that did not execute cannot count as upgrade coverage.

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

The experiment also builds AISW's actual unit-test executable and runs only
the ignored `native_store_interoperability_probe` test inside those same
disposable environments. The test refuses to run without hosted-runner flags,
an explicit native-store opt-in, a marker and contained fixture paths. A local
invocation must fail at the guard before touching credentials.

For each exact Codex version, Codex writes A and B through stdin; AISW reads
the actual native entry, alters it to prove Codex consumes AISW writes, then
restores snapshot A. Windows snapshots the opaque encrypted auth file plus
its native passphrase; macOS/Linux round-trip the direct native auth entry.
Only newly-created fixture entries are removed. Runtime plaintext and changed
executables fail the audit. Reports retain bounded stage names, never raw
native values or test output. This proves transport/snapshot interoperability
only: production activation, rename, removal, backup and OAuth refresh still
need their own verification before choosing a storage design.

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

## Historical Antigravity artifacts

Google's updater serves only the current release. For 1.5.29 we use the
[passing release run](https://github.com/burakdede/aisw/actions/runs/48887626251)
to retain each target's updater URL, download URL and SHA-512. Every download
still has to match that digest.

When promoting Antigravity, take the five entries from the passing run's
`release-report.antigravity-pins.json` and add them to
`.github/scripts/fixtures/antigravity_artifact_pins.json` alongside the Rust
baseline change. The offline test requires a pin for each shipped target.
Review the source run and hashes before committing. The workflow never writes
to the repository.

The same fixture records the historical 1.1.28 baseline
for all five release targets. The mutable updater manifest no longer serves
that version. Official GCS object metadata confirms each artifact's exact
name, generation, size and CRC32C. Initial downloads selected that generation,
matched its size/CRC32C, then computed the recorded SHA-256/SHA-512. Future
downloads must match the pinned SHA-512; the resolver reports the historical
GCS source/generation instead of attributing it to today's updater manifest.

CRC32C detects corruption; it is not a vendor signature. These pins preserve
the observed official HTTPS artifacts and do not claim a recovered signed
SHA-512 manifest. Both macOS binaries also passed an Apple-anchored signature
requirement for Google's team `EQHXZ8M8AV`; ARM64 reports 1.1.28. Windows
Authenticode, the other targets' execution and credential switching still
need their platform probes. Artifact recovery alone never promotes a baseline.
See Google's [object metadata](https://cloud.google.com/storage/docs/metadata)
and the [official CLI installation](https://antigravity.google/docs/cli/tutorial).

## Claude signed acquisition

`claude_signature.mjs` verifies the exact manifest bytes with GPG before
downloading an executable. The sole primary key must match Anthropic's
documented fingerprint `31DDDE24DDFAB679F42D7BD2BAA929FF1A7ECACE`. Verification
uses a disposable, exclusive public keyring with agent startup and automatic
key retrieval disabled. The signed version/platform/checksum must match the
frozen artifact descriptor; its binary SHA-256 is checked during download.
Reports retain manifest/signature/key hashes. No user GPG configuration,
private keys or trust database is used. GPG is required for these Node tests.

The public fixtures under `.github/scripts/fixtures/claude/` come from the
official `downloads.claude.ai/keys/claude-code.asc` and the `2.1.266` release's
manifest/signature. Tests run real GPG, including tampered bytes, a mismatched
artifact and an invalid key. See the [official signature instructions](https://code.claude.com/docs/en/setup#verify-the-manifest-signature).
Signature verification establishes artifact provenance; credential behavior
still requires the separate offline switching probe.

## Gemini released-reader harness

`gemini_package.mjs` acquires the frozen official npm archive and generates a
lock using an exact package version in a credential-free npm environment.
Before `npm ci`, the root URL/integrity must match the frozen release and every
dependency must have registry provenance and SHA-512 integrity. Separate empty
user/global npm configs prevent inherited registry credentials or settings.
Lifecycle scripts and optional native add-ons are disabled. The report retains
the archive SHA-256, dependency provenance, Node version and lock SHA-256; the
temporary npm cache is removed. Dependencies are frozen for each run, so a new
run can resolve different transitive versions and must record its own lock.

`gemini_reader.mjs` discovers the actual settings and credential modules from
the verified npm package's runtime entrypoint. It rejects missing/ambiguous
bindings, oversized source and paths escaping the package. A temporary copy
adds one export for the released private credential-cache reader; its function
body is unchanged. Original/instrumented hashes are recorded and original
modules are checked again during cleanup.

The inspection helper requires an explicit offline executor. It uses Gemini's
own folder-trust API for an empty fixture workspace, then calls the released
settings/environment and credential readers. Output is bounded and reduced
to validated booleans. Actual 0.59.0 and 0.73.0 packages have passed API-key and
OAuth-cache selection checks in isolated homes. The switching runner also
checks AISW API-key/OAuth A/B/A and mixed-mode activation, status/verify,
captured Gemini state, preservation of excluded Antigravity roots, and both
API-key/OAuth rollback after a failed config save. Its incompatible-fixture
mode must fail the released-reader, status and verify checks for the injected
wrong key. Both exact versions pass the normal macOS probes; these remain
offline configuration evidence, not paid provider acceptance.

Optional native npm add-ons were omitted, and encrypted Gemini storage remains
outside AISW's file-backed auth contract. Windows release builds resolve home
through the OS known-folder API and ignore AISW's test-only home override.
The Windows adapter therefore requires a GitHub-hosted disposable VM, refuses
pre-existing provider state and reserves only `.gemini` in the actual OS
profile. Its ACL permits only the current user, and cleanup verifies a unique
lease, runner/run identity and ownership marker. This deliberately uses the
ephemeral VM's real profile; HOME/USERPROFILE alone cannot isolate a release
binary. A separate preflight exercises acquisition/cleanup and rejection of
pre-existing provider state before downloading packages or building Rust.
It uses the recorded hosted PowerShell 7 executable, its bundled modules and
private application-data caches, with profiles/telemetry/update checks off.
The adapter's Windows execution must pass before claiming support.

The opt-in `gemini_file_probe=true` input on `credential-store-canary.yml`
builds the actual release CLI and runs both exact versions on Linux, Intel
macOS and Windows. `codex_probe_os` can focus one OS; `incompatible_fixture=true`
must produce a failed job with the three initial API-selection failures in its
sanitized JSON. The experiment retains reports for 90 days. Linux uses mount
and network namespaces, macOS denies networking and real-home access, and
Windows uses executable firewall rules plus a positive/negative network
control. This opt-in experiment does not yet replace the full daily/reusable
release gate, architecture matrix or drift reporter required by #293.

## Frozen upstream compatibility gate

`upstream-compatibility.yml` runs daily at 05:20 UTC, supports manual dispatch,
and exposes `workflow_call` for release validation. It freezes the shipped
Rust baselines and official latest stable artifacts before executing providers.
The matrix matches all five shipped targets: Linux x64/ARM64, macOS Intel/ARM64
and Windows x64. Matching baseline/latest versions execute once with both roles.
Resolution errors, missing reports, changed digests and reader failures fail the
gate. A resolution failure leaves other providers available for probing.
Missing and duplicate reports are evidence gaps. They fail the gate without
opening provider drift issues. An unresolved release is reported separately
from a failed credential or artifact check.

The suite uses actual AISW release binaries and pinned provider artifacts.
Codex exercises file credential selection and A/B/A rollback; Gemini uses the
released package's credential readers and API/OAuth switching; Claude and
Antigravity complete synthetic loopback conversations and verify the selected
request key, status/verify, sentinels and failed metadata saves. Release builds
intentionally ignore fake-store overrides. Managed-keyring simulations use the
Rust regression suite; real native stores use the separate opt-in canary.
Synthetic sessions do not certify paid provider accounts or Antigravity's
native OAuth runtime.

Linux probes hide real homes in mount namespaces and use private networking;
only fixture loopback is enabled for model conversations. macOS denies real-home
and securityd access and permits only fixture outbound connections. Windows
uses per-executable firewall rules and leased provider directories in a fresh
hosted VM, with private ACLs, pre-existing-state refusal and ownership-checked
cleanup. Its profile adapter now leases `.gemini`, `.codex` or `.claude` for the
provider being tested; Claude's initially absent sidecar is also cleaned up.

Local harness checks:

```sh
node --test .github/scripts/*.test.mjs
actionlint .github/workflows/upstream-compatibility.yml
shellcheck .github/scripts/offline-linux.sh
shfmt -d .github/scripts/offline-linux.sh
```

Run the complete normal suite on a pushed branch:

```sh
gh workflow run credential-store-canary.yml --ref <branch> \
  -f run_canary=false -f upstream_suite=true -f incompatible_fixture=false
```

Repeat with `incompatible_fixture=true` for a controlled red run. It must retain
failed reader/status/verify checks in the reports. `codex_probe_os=windows-latest`
can focus a diagnostic run; omitted targets remain missing evidence, so a
focused result cannot certify the release. Once the new workflow is on main,
its direct manual entry point accepts `ref`, `runner`, `report_drift` and
`incompatible_fixture` inputs.

The sanitized schema records candidate/fixture commits, timestamp, run URL,
OS/architecture, provider version/roles, official source and integrity,
artifact SHA-256, checks and explicit coverage limitations. Reports and readable
job summaries are retained for 90 days. The combined
`upstream-compatibility-report` artifact supplies `release-report.json` and
`release-report.md` for release attachment. A narrow reporter, separate from
read-only execution jobs, updates one `compatibility-drift` issue and evidence
comment per tool/version. Controlled tests disable issue creation. A reviewed
baseline promotion must link the exact passing report and artifact provenance.

## DeepSeek Harness

Run the sandbox tests and the upstream parser probe with a supported Node version
and a fresh, disposable npm directory outside the checkout.

```sh
cargo test --locked --test auth_switching_audit deepseek
cargo build --locked
probe_dir=$(mktemp -d)
npm install --prefix "$probe_dir" --ignore-scripts @deepseek-ai/dsh@0.3.0-rc.4 @deepseek-ai/dsh-credentials-local@0.3.0-rc.4
node .github/scripts/deepseek_probe.mjs target/debug/aisw "$probe_dir"
```

On Unix, install Bash, Zsh, Fish and PowerShell to exercise all four hooks.
The sandbox launches a fresh fake Harness for browser → key → browser. A second
scenario forces Antigravity readback to fail after a live write and checks the
original native credential, active profiles and shell home survive together.

The probe launches fresh Node processes with synthetic browser and API credentials.
Remove the disposable npm installation after the run. Keep online trials out of CI.
On a machine with two authorized accounts, use the [setup guide](docs/adding-profiles.md#deepseek-harness).
Confirm the account in new Harness tabs A → B → A, then repeat in a fresh shell.
Check the official API route separately. Record versions, OS and redacted results.
Never include access URLs, grants, keys or account identifiers in evidence.
