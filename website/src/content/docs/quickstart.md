---
title: Quickstart
description: Install aisw, store your first profiles, and switch between Claude Code, Codex CLI, Antigravity CLI, Gemini CLI and DeepSeek Harness accounts in under five minutes.
editUrl: https://github.com/burakdede/aisw/edit/main/docs/quickstart.md
head:
  - tag: meta
    attrs:
      name: robots
      content: index,follow,max-image-preview:large,max-snippet:-1,max-video-preview:-1
  - tag: meta
    attrs:
      name: keywords
      content: aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, quickstart, getting-started
  - tag: meta
    attrs:
      property: article:section
      content: getting-started
  - tag: script
    attrs:
      type: application/ld+json
    content: >-
      {"@context":"https://schema.org","@graph":[{"@type":"TechArticle","name":"Quickstart","headline":"Quickstart","description":"Install aisw, store your first profiles, and switch between Claude Code, Codex CLI, Antigravity CLI, Gemini CLI and DeepSeek Harness accounts in under five minutes.","url":"https://burakdede.github.io/aisw/quickstart/","inLanguage":"en","keywords":"aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, quickstart, getting-started","image":"https://burakdede.github.io/aisw/aisw-512.png","isPartOf":{"@type":"WebSite","name":"aisw Documentation","url":"https://burakdede.github.io/aisw/"},"about":{"@type":"SoftwareApplication","name":"aisw","applicationCategory":"DeveloperApplication","operatingSystem":"macOS, Linux, Windows","softwareVersion":"0.3.14","url":"https://github.com/burakdede/aisw","image":"https://burakdede.github.io/aisw/aisw-512.png"}},{"@type":"BreadcrumbList","itemListElement":[{"@type":"ListItem","position":1,"name":"Documentation","item":"https://burakdede.github.io/aisw/"},{"@type":"ListItem","position":2,"name":"Quickstart","item":"https://burakdede.github.io/aisw/quickstart/"}]}]}
---

From install to switching accounts in five minutes.

This guide gets one account under management and proves the basic switch. For a decision-oriented tour of real setups, see [Common switching situations](/aisw/common-situations/). For provider-specific limitations, read [Supported tools](/aisw/supported-tools/) before automating a workflow.

## 1. Install

```sh
# Homebrew (macOS and Linux)
# If Homebrew asks you to trust the tap first
brew trust burakdede/tap
brew tap burakdede/tap
brew install aisw

# Shell installer (Linux/macOS)
curl -fsSL https://raw.githubusercontent.com/burakdede/aisw/main/install.sh | sh

# Cargo
cargo install aisw
```

Verify:

```sh
aisw --version
```

## 2. Bootstrap

```sh
aisw init
```

This creates `~/.aisw/`, offers to install the optional shell hook (recommended), and detects any accounts you are already logged into. If you are already signed into Claude Code, Codex, or Gemini, `init` will offer to import those credentials as named profiles so you start without re-authenticating. Antigravity live state is reported during `init --detect-live`; importing it still starts with an explicit `add` flow rather than automatic import.

For GUI or other machine-driven onboarding, use the non-prompting bootstrap path instead:

```sh
aisw init --json --no-shell-hook --detect-live
```

## 3. Add profiles

Choose the authentication source that matches how the account is managed. Direct login is usually the best choice for a second interactive account; `--from-live` captures state that is already active; API keys and `--from-env` are the automation-friendly paths.

**API key:**

```sh
aisw add claude work --api-key "$ANTHROPIC_API_KEY"
aisw add codex work --api-key "$OPENAI_API_KEY"
```

**API key from stdin** (safer for GUIs and subprocess clients):

```sh
printf '%s' "$ANTHROPIC_API_KEY" | aisw add claude work --api-key-stdin --json
```

**From the current environment variable** (useful in CI or when the key is already exported):

```sh
aisw add codex ci --from-env
aisw add antigravity api --from-env  # reads GEMINI_API_KEY
```

**Interactive OAuth** (opens your browser):

```sh
aisw add claude personal
aisw add codex personal
aisw add antigravity personal
```

Use `antigravity` in aisw commands and `agy` to launch Antigravity. For API keys, `--from-env` reads `GEMINI_API_KEY`. Install the shell hook or evaluate the output of `aisw use antigravity api --emit-env` before starting `agy`.

**Capture whatever is logged in right now** (no login flow is launched):

```sh
aisw add antigravity work --from-live
```

For Codex ChatGPT-managed auth, interactive login with `aisw add codex personal` is the durable setup because login happens inside the profile-owned isolated `CODEX_HOME`.

For Antigravity, `--from-live` saves the OAuth session selected by `agy`. It leaves your credentials in place and marks the profile active. See [Antigravity session selection](supported-tools.md#antigravity-cli) or [Gemini CLI enterprise sign-in](supported-tools.md#gemini-cli).

For complete flag behavior, duplicate-account rules, and storage details, see [Adding profiles](/aisw/adding-profiles/).

If you want machine-readable OAuth progress for a GUI:

```sh
aisw add claude personal --progress-json
```

**Capture the currently logged-in account** (no re-login):

```sh
aisw add claude work --from-live
```

Useful flags:

| Flag | Effect |
|---|---|
| `--label "..."` | Human-readable description shown in `list` and `status` |
| `--set-active` | Activates the profile immediately after adding |

## 4. Switch accounts

Switch a single tool:

```sh
aisw use claude work
aisw use codex personal
aisw use antigravity personal
agy
```

Switch all tools to the same profile name in one command:

```sh
aisw use --all --profile work
```

When the names stop lining up across tools, save a context instead of forcing fake symmetry:

```sh
aisw context create acme \
  --claude acme-claude \
  --codex acme-codex \
  --antigravity acme-agy

aisw context use acme
```

Rule of thumb:

- `aisw use --all --profile work` is for the simple case where every tool uses the same profile name.
- `aisw context use acme` is for the real case where each tool may need a different account.

**State mode** (Claude Code and Codex CLI only):

```sh
# Isolated: tool reads from a profile-specific config dir (no shared history)
aisw use claude work --state-mode isolated

# Shared: tool reads from its standard config dir (shared history, settings)
aisw use claude work --state-mode shared
```

The default is `isolated`. Use `shared` when you want the tool to behave as if it was never redirected  -  useful for quick one-off usage or when you rely on existing settings or CLAUDE.md files.

For Codex, shared mode is for API-key profiles only. ChatGPT-managed Codex profiles stay in isolated mode because upstream refreshes that auth in place.

Switching changes the credentials that a new agent process will read. Start a fresh `claude`, `codex`, `agy`, or `gemini` process after the switch; do not rely on a resumable session from the previous account. The [How aisw works](/aisw/how-it-works/) guide explains the transaction and rollback model.

## 5. Inspect state

```sh
# Human-readable summary per tool: installed, active profile, backend, live-match status
aisw status
aisw status --context

# Machine-readable (for scripts)
aisw status --json
aisw status --context --json
aisw verify --json
aisw repair --json --dry-run

# List all stored profiles
aisw list
aisw list claude
aisw list --json

# List saved contexts
aisw context list
aisw context list --json
```

Use `status` for a human check, `verify` for a pass/warn/fail decision, and `repair --dry-run` when you want to preview safe local repairs. The stable JSON contract is documented in [Automation and scripting](/aisw/automation/).

## 6. Maintain profiles

```sh
# Rename
aisw rename claude default work

# Remove a profile (a backup is created automatically)
aisw remove codex old --yes

# List backups
aisw backup list

# Restore a backup, then re-activate
aisw backup restore 2026-03-25T11-45-02.123Z-0000 --yes
aisw use claude work
```

## 7. Shell hook (optional but recommended)

The shell hook lets `aisw use` and `aisw context use` apply environment variable exports to the current shell session in addition to writing live config files. It also enforces workspace guardrails before each `claude`, `codex`, `agy`, or `gemini` launch.

```sh
# Zsh
echo 'eval "$(aisw shell-hook zsh)"' >> ~/.zshrc
source ~/.zshrc

# Bash
echo 'eval "$(aisw shell-hook bash)"' >> ~/.bashrc
source ~/.bashrc

# Fish
echo 'aisw shell-hook fish | source' >> ~/.config/fish/config.fish

# PowerShell
Add-Content $PROFILE "`naisw shell-hook pwsh | Out-String | Invoke-Expression"
. $PROFILE
```

## 8. Workspace guardrails (optional, for multi-repo or multi-client work)

If you work on repos that each require a different account, bind them to the right context so you get a warning when the wrong account is active before launching an agent:

```sh
# Bind a repo to the context it should use
cd ~/clients/acme-api
aisw workspace bind . --context client-acme

# Set a fallback for everything else
aisw workspace bind --default --context personal

# Warn on mismatch (default) or block entirely
aisw workspace guard --mode warn
aisw workspace guard --mode strict

# Check what the current directory resolves to
aisw workspace status
```

See [Workspace guardrails](/aisw/workspace/) for the full setup guide.

## Next steps

- [Commands](/aisw/commands/)  -  full syntax for every command
- [Workspace guardrails](/aisw/workspace/)  -  protect repos from wrong-account launches
- [Automation and scripting](/aisw/automation/)  -  CI and non-interactive patterns
- [How it works](/aisw/how-it-works/)  -  credential storage, platform details, design decisions
