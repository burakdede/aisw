<p align="center">
  <img src="https://raw.githubusercontent.com/burakdede/aisw/main/assets/brand/png/aisw-mark-256.png" alt="aisw logo" width="96" height="96" />
</p>

<h1 align="center">aisw</h1>

<p align="center"><strong>Switch between work and personal accounts without signing out.</strong></p>

<p align="center">
  <a href="https://crates.io/crates/aisw"><img src="https://img.shields.io/crates/v/aisw?style=flat-square" alt="Crates.io version" /></a>
  <a href="https://github.com/burakdede/aisw/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/burakdede/aisw/ci.yml?branch=main&style=flat-square&label=CI" alt="CI status" /></a>
  <a href="https://github.com/burakdede/aisw/releases"><img src="https://img.shields.io/github/v/release/burakdede/aisw?style=flat-square&label=release" alt="Latest release" /></a>
  <a href="https://aiswitcher.dev/docs/"><img src="https://img.shields.io/badge/docs-aiswitcher.dev-7c8cff?style=flat-square" alt="Documentation" /></a>
</p>

<p align="center">
  <a href="docs/supported-tools.md#claude-code" title="Claude Code"><img src="assets/providers/claude.svg" alt="Claude Code" width="34" height="34" /></a>&nbsp;&nbsp;
  <a href="docs/supported-tools.md#codex-cli" title="Codex CLI"><img src="assets/providers/codex.svg" alt="Codex CLI" width="34" height="34" /></a>&nbsp;&nbsp;
  <a href="docs/supported-tools.md#gemini-cli" title="Gemini CLI"><img src="assets/providers/gemini.svg" alt="Gemini CLI" width="34" height="34" /></a>&nbsp;&nbsp;
  <a href="docs/supported-tools.md#antigravity-cli" title="Antigravity CLI"><img src="assets/providers/antigravity.png" alt="Antigravity CLI" width="34" height="34" /></a>&nbsp;&nbsp;
  <a href="docs/adding-profiles.md#deepseek-harness" title="DeepSeek Harness"><img src="assets/providers/deepseek.svg" alt="DeepSeek Harness" width="34" height="34" /></a>
</p>

`aisw` saves named profiles for **Claude Code**, **Codex CLI**, **Antigravity CLI**
(`agy`), **Gemini CLI** and [DeepSeek Harness](#deepseek-harness).
Switch one agent or group profiles in a context. `aisw` stores
profiles locally and runs without a proxy or telemetry.

[Install](#install) · [Quick start](#quick-start) · [Switch multiple agents](#switch-multiple-agents) · [Set up the guard](#guard-a-repository)

## Catch the wrong account before launch

You open a client repository while your personal account is active. With the
shell hook and strict mode enabled, `aisw` blocks the launch and shows you how
to switch to the work accounts this repository expects.

<p align="center">
  <img src="website/public/demos/aisw-guard-repository.gif" width="380" alt="The guard blocks Claude Code under personal. After aisw context use work, aisw workspace status reports a match." />
</p>

## DeepSeek Harness

Since v0.3.14, browser accounts and API keys use separate Harness homes.
Check that `aisw add --help` lists `deepseek`, then enable the [shell hook](docs/shell-integration.md).

```bash
aisw add deepseek personal
aisw add deepseek work
aisw use deepseek work
aisw status --tool deepseek
dsh web --port 0
```

<p align="center">
  <img src="website/public/demos/aisw-deepseek.gif" width="380" alt="The sandbox starts on personal. Switching to work sets DSH_HOME to ~/.dsh-aisw/work for the next launch." />
</p>

**Check the account and billing source before sending a prompt.** DeepSeek can challenge the account lookup even after sign-in. If the new tab cannot show account details, [pause and troubleshoot](docs/troubleshooting.md#deepseek-harness). A local match alone cannot verify the account.

For a separate API profile, pipe your key to `aisw add deepseek billing --api-key-stdin`.
[Setup, key storage and recovery](docs/adding-profiles.md#deepseek-harness)

## Install

With Homebrew on macOS or Linux

```sh
brew install burakdede/tap/aisw
```

Or use the shell installer on macOS or Linux

```sh
curl -fsSL https://raw.githubusercontent.com/burakdede/aisw/main/install.sh | sh
```

With Cargo on any platform

```sh
cargo install aisw
```

Windows binaries and checksums are on the [releases page](https://github.com/burakdede/aisw/releases).
[AI Switcher Desktop](https://aiswitcher.dev/desktop/) and the
[VS Code and Cursor extension](https://marketplace.visualstudio.com/items?itemName=aisw.aisw-vscode)
use the same profiles.

### Updating

Run `brew upgrade aisw` for Homebrew or `cargo install aisw --locked` for Cargo.
For a shell installation, rerun the installer above. Check `aisw --version` and
open a new terminal to reload the hook.

Interactive launches check GitHub for updates in the background once a day.
Set `AISW_NO_UPDATE_CHECK=1` for offline use or `AISW_NO_HINTS=1` to also hide
the one-time feature hint. [Details](docs/config.md#release-notices)

## Quick start

If you're signed in to Claude Code with your personal account, run the setup
wizard. Import that login as `personal` and accept the shell hook.

```sh
aisw init
```

Open a new terminal. Sign in with your work account when prompted, then switch
profiles. Look for `[active]` next to `work` before starting a new Claude session.

```sh
aisw add claude work
aisw list claude
aisw use claude work
aisw list claude
```

<p align="center">
  <img src="website/public/demos/aisw-switch-accounts.gif" width="380" alt="The active Claude Code profile moves from personal to work after aisw use claude work." />
</p>

To switch back, run `aisw use claude personal`. Running agents keep their
original account. The demos show excerpts of terminal output with sample
profiles. The demo uses a work [API key](https://aiswitcher.dev/docs/adding-profiles/),
which requires the shell hook or evaluating `--emit-env` to set `ANTHROPIC_API_KEY`.

**Using Antigravity?** Save your current `agy` login with
`aisw add antigravity work --from-live`. Switch with `aisw use antigravity work`,
then start a fresh `agy`. See [legacy and unified sessions](docs/supported-tools.md#antigravity-cli).

## Switch multiple agents

A **context** groups saved profiles under one name. Create it once, using
your own profile names and omitting any tools you don't use.

```sh
aisw context create work \
  --claude work \
  --codex work-api-key \
  --antigravity work \
  --gemini work
```

Switch the group with one command. An `exact` match means every profile in
the context is active.

```sh
aisw context use work
aisw status --context
```

<p align="center">
  <img src="website/public/demos/aisw-switch-contexts.gif" width="380" alt="aisw activates the work profiles for all four agents. aisw status --context reports an exact match." />
</p>

## Guard a repository

From the repository root, bind the project to your `work` context. With the
shell hook installed, a mismatch triggers a warning by default.

```sh
aisw workspace bind . --context work
aisw workspace status
```

To block mismatched launches as shown above, enable strict mode. This changes
the default for **all bound workspaces**.

```sh
aisw workspace guard --mode strict
```

If a launch is blocked, run `aisw context use work` in this repository and
check `aisw workspace status` for `match`. See [workspace guardrails](https://aiswitcher.dev/docs/workspace/)
for folder, remote and organization rules.

## Supported tools

| Account switching guide | Binary | Auth | Platforms |
| --- | --- | --- | --- |
| [Claude Code](https://aiswitcher.dev/guides/claude-code/switch-accounts/) | `claude` | OAuth, API key | macOS, Linux, Windows |
| [Codex CLI](https://aiswitcher.dev/guides/codex-cli/switch-accounts/) | `codex` | ChatGPT sign-in, API key | macOS, Linux, Windows |
| [Antigravity CLI](https://aiswitcher.dev/guides/antigravity/switch-accounts/) | `agy` | OAuth, API key | macOS, Linux, Windows |
| [Gemini CLI](https://aiswitcher.dev/guides/gemini-cli/switch-accounts/) | `gemini` | Enterprise Google sign-in, Vertex AI, API key | macOS, Linux, Windows |
| [DeepSeek Harness](https://aiswitcher.dev/guides/deepseek-harness/switch-accounts/) | `dsh` | Browser account or first-party API key | Local credential checks on macOS |

Per-tool storage, state modes and limits are in
[Supported tools](https://aiswitcher.dev/docs/supported-tools/).

## How it works

- Profiles live under `~/.aisw/`, with secrets in the OS keyring (Keychain, Secret
  Service, Credential Manager) or `0600` files.
- A switch writes the credentials to where each agent already reads them, after a
  backup, as one transaction. [How it works →](https://aiswitcher.dev/docs/how-it-works/)
- Every command takes `--json` and uses stable exit codes, so `aisw verify` works as a
  CI gate. [Automation →](https://aiswitcher.dev/docs/automation/)
- Review [how credentials and backups are protected](https://aiswitcher.dev/docs/security/).

## Documentation

[Docs](https://aiswitcher.dev/docs/) ·
[Commands](https://aiswitcher.dev/docs/commands/) ·
[Guides](https://aiswitcher.dev/guides/) ·
[FAQ](https://aiswitcher.dev/docs/faq/) ·
[Troubleshooting](https://aiswitcher.dev/docs/troubleshooting/)

## Community projects

- [aipets](https://github.com/Kakoedlinnoeslovo/aipets): a macOS menu-bar widget (SwiftBar) that shows every aisw profile's Claude Code / Codex quota as a tamagotchi-style pet, with one-click switching and add/remove.

## License

MIT.
