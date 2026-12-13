If `aisw` reported a successful switch but `agy` still opened the previous
account, upgrade to **0.3.13** and start a fresh `agy` session. Existing
profiles need no migration.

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

[Full comparison](https://github.com/burakdede/aisw/compare/v0.3.12...v0.3.13)
