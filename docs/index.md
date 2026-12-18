---
title: aisw  -  AI coding agent account manager
description: aisw manages named profiles for Claude Code, Codex CLI, Antigravity CLI, Gemini CLI and DeepSeek Harness. Switch between multiple work, personal, and client accounts with one command. Supports macOS, Linux, and Windows.
---

# aisw

Switch coding-agent accounts without copying credential files or logging in again every time.

`aisw` is a local profile and context manager for Claude Code, Codex CLI, Antigravity CLI, Gemini CLI and DeepSeek Harness. Save the accounts you already use, activate one tool or an entire work mode with a single command, and add repo-aware guardrails when the wrong account would be costly.

The [DeepSeek Harness integration](supported-tools.md) adds separate browser accounts and API-key profiles. Check `aisw add --help` for `deepseek` before using the [setup guide](adding-profiles.md).

It is useful when you:

- keep separate work, personal, or client accounts;
- use several coding agents whose profile names do not line up; or
- want each repository to declare which account context it expects.

The core model is deliberately small:

- **Profiles** save one tool's account state.
- **Contexts** map one work mode to profiles across tools.
- **Workspace guardrails** warn or block launches when the active context is wrong.

aisw applies native credential state locally, takes a rollback snapshot before a switch, and reports whether live state still matches the profile you selected. It does not proxy model traffic, run a daemon, or send credentials to a service.

## Install

```sh
brew tap burakdede/tap && brew install aisw
```

Other installers:

```sh
# Shell installer (Linux/macOS)
curl -fsSL https://raw.githubusercontent.com/burakdede/aisw/main/install.sh | sh

# Cargo
cargo install aisw
```

## First run

```sh
aisw init
```

`init` creates `~/.aisw/`, configures the optional shell hook, and offers to import any currently logged-in tool accounts so you start with zero manual re-authentication.

If you want the guided path, continue with [Quickstart](quickstart.md). If you are evaluating whether aisw fits a more complex setup, start with [Common switching situations](common-situations.md).

## Core workflow

```sh
# Store profiles
aisw add claude work --api-key "$ANTHROPIC_API_KEY"
aisw add claude personal              # launches interactive OAuth
aisw add codex work --api-key "$OPENAI_API_KEY"
aisw add antigravity work --from-live  # already signed in with agy
aisw add antigravity api --api-key "$GEMINI_API_KEY"

# Activate a profile
aisw use claude work
aisw use antigravity work

# Group existing profiles into a context
aisw context create acme --claude work --codex work --antigravity work
aisw context use acme
agy  # launch Antigravity with the selected account

# Inspect state
aisw status
aisw status --context
aisw list
```

For the mechanics behind profiles, contexts, and rollback, see [How aisw works](how-it-works.md). For provider-specific auth behavior and platform limits, see [Supported tools](supported-tools.md).

## See the workflow

These demos show excerpts from real `aisw` commands run with sample profiles.

**Switch accounts**

![The active Claude Code profile moves from personal to work after aisw use claude work](https://raw.githubusercontent.com/burakdede/aisw/main/website/public/demos/aisw-switch-accounts.gif)

[Follow the Quickstart](quickstart.md) for the shortest path, or read [Adding profiles](adding-profiles.md) when you need to choose between OAuth, API keys, environment variables, and live imports.

**Switch every agent at once**

![aisw activates the work context across four agents and reports an exact match](https://raw.githubusercontent.com/burakdede/aisw/main/website/public/demos/aisw-switch-contexts.gif)

[Learn about contexts](common-situations.md) when one work mode spans multiple providers.

**Guard a repository**

![aisw refuses to start Claude Code in a repository bound to the work context until it is active](https://raw.githubusercontent.com/burakdede/aisw/main/website/public/demos/aisw-guard-repository.gif)

[Set up workspace guardrails](workspace.md) when the account associated with a repository matters as much as the code itself.

## Common situations

### Work and personal accounts for the same tool

Store both once, then switch by name:

```sh
aisw add claude work --api-key "$ANTHROPIC_API_KEY"
aisw add claude personal
aisw use claude work
```

See [Adding profiles](adding-profiles.md) for API keys, OAuth, live imports, and duplicate-account behavior.

### Mixed client setup across Claude, Codex, and Antigravity

Use a context when each tool needs a different profile name:

```sh
aisw context create client-acme \
  --claude acme-claude \
  --codex client-a-openai \
  --antigravity acme-agy

aisw context use client-acme
```

A context only needs the tools you actually use  -  map one, or all four.

See [Common switching situations](common-situations.md) for the profile-versus-context decision and [Configuration](config.md) for the files and schemas involved.

### Wrong-account protection per repo

Use workspace guardrails when the repo itself should enforce the right work mode:

```sh
aisw workspace bind . --context client-acme
aisw workspace guard --mode strict
```

See [Workspace guardrails](workspace.md) for resolution order, remote patterns, path rules, and shell-hook behavior.

## Start here

| If you want to... | Start here | Then go deeper |
| --- | --- | --- |
| Install and switch your first account | [Quickstart](quickstart.md) | [Adding profiles](adding-profiles.md) |
| Choose between profiles, contexts, and guardrails | [Common switching situations](common-situations.md) | [Workspace guardrails](workspace.md) |
| Integrate aisw with a GUI, script, or CI job | [Automation and scripting](automation.md) | [Commands](commands.md) |
| Build an editor integration | [IDE integrations](ide-integrations.md) | [Automation and scripting](automation.md) |
| Understand storage, rollback, and platform behavior | [How aisw works](how-it-works.md) | [Security](security.md) |
| Check support before installing | [Supported tools](supported-tools.md) | [Acceptance matrix](acceptance-matrix.md) |
| Diagnose a mismatch or failed switch | [Troubleshooting](troubleshooting.md) | [Configuration](config.md) |

For direct answers to common searches such as “how do I switch between two Claude Code accounts?” or “can I manage multiple Codex CLI accounts?”, see [Frequently Asked Questions](faq.md).

## Additional reference

- [Adding profiles](adding-profiles.md)
- [Shell integration](shell-integration.md)
- [Workspace guardrails](workspace.md)
- [Why aisw](why-aisw.md)
- [Supported tools](supported-tools.md)
- [Configuration](config.md)
- [IDE integrations](ide-integrations.md)
- [Changelog](https://github.com/burakdede/aisw/releases)
