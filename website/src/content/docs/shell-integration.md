---
title: Shell Integration
description: Install and configure the aisw shell hook for bash, zsh, fish, and PowerShell. Understand what the hook does, how workspace guardrails work, and how shell completions work.
editUrl: https://github.com/burakdede/aisw/edit/main/docs/shell-integration.md
head:
  - tag: meta
    attrs:
      name: robots
      content: index,follow,max-image-preview:large,max-snippet:-1,max-video-preview:-1
  - tag: meta
    attrs:
      name: keywords
      content: aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, shell integration, reference
  - tag: meta
    attrs:
      property: article:section
      content: reference
  - tag: script
    attrs:
      type: application/ld+json
    content: >-
      {"@context":"https://schema.org","@graph":[{"@type":"TechArticle","name":"Shell Integration","headline":"Shell Integration","description":"Install and configure the aisw shell hook for bash, zsh, fish, and PowerShell. Understand what the hook does, how workspace guardrails work, and how shell completions work.","url":"https://burakdede.github.io/aisw/shell-integration/","inLanguage":"en","keywords":"aisw, claude code, codex cli, antigravity cli, agy, gemini cli, account switching, profile manager, credential switching, multiple accounts, work personal accounts, ai coding agent, coding agent account switcher, coding agent profile switch, work personal client profiles, repo account guardrails, anthropic account manager, openai codex account, google antigravity cli account, cli tooling, developer tool, shell integration, reference","image":"https://burakdede.github.io/aisw/aisw-512.png","isPartOf":{"@type":"WebSite","name":"aisw Documentation","url":"https://burakdede.github.io/aisw/"},"about":{"@type":"SoftwareApplication","name":"aisw","applicationCategory":"DeveloperApplication","operatingSystem":"macOS, Linux, Windows","softwareVersion":"0.3.13","url":"https://github.com/burakdede/aisw","image":"https://burakdede.github.io/aisw/aisw-512.png"}},{"@type":"BreadcrumbList","itemListElement":[{"@type":"ListItem","position":1,"name":"Documentation","item":"https://burakdede.github.io/aisw/"},{"@type":"ListItem","position":2,"name":"Shell Integration","item":"https://burakdede.github.io/aisw/shell-integration/"}]}]}
---

The shell hook applies profile changes to the current shell. Without it,
`aisw use` and `aisw context use` record selections and apply supported live
credential files, but cannot update the parent shell. Environment-based auth,
including Claude API keys, requires the hook or evaluated `--emit-env` output.
The hook adds two capabilities:

1. Applying environment variable exports (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`) into the current shell session when you run `aisw use` or `aisw context use`.
2. Wrapping `claude`, `codex`, `agy`, `dsh` (DeepSeek Harness, unreleased), and `gemini` so that [workspace guardrails](/aisw/workspace/) are enforced before each launch.

## Install

Run `aisw init` to install the hook for your detected shell, or use the manual instructions below. To initialize profiles without creating or changing shell files, run `aisw init --yes --no-shell-hook`. This preserves any existing hook; it does not uninstall it.

### Zsh

Add to `~/.zshrc`:

```zsh
eval "$(aisw shell-hook zsh)"
```

Then reload:

```sh
source ~/.zshrc
```

### Bash

Add to `~/.bashrc` (interactive shells) or `~/.bash_profile`:

```bash
eval "$(aisw shell-hook bash)"
```

Then reload:

```sh
source ~/.bashrc
```

### Fish

Add to `~/.config/fish/config.fish`:

```fish
aisw shell-hook fish | source
```

Or as a standalone file:

```sh
aisw shell-hook fish > ~/.config/fish/conf.d/aisw.fish
```

### PowerShell

Add to your PowerShell profile (`$PROFILE`):

```powershell
aisw shell-hook pwsh | Out-String | Invoke-Expression
```

To find or create your profile file:

```powershell
# Check if a profile exists
Test-Path $PROFILE

# Create one if it does not exist
New-Item -ItemType File -Force $PROFILE

# Append the hook
Add-Content $PROFILE "`naisw shell-hook pwsh | Out-String | Invoke-Expression"
```

Reload the profile:

```powershell
. $PROFILE
```

`AISW_SHELL` is set to `pwsh` automatically by the hook so `aisw` emits PowerShell-compatible `$env:VAR = '...'` syntax instead of POSIX `export`.

## Verify

```sh
echo "$AISW_SHELL_HOOK"
# Expected: 1
```

## What the hook does

The hook installs two sets of wrappers in your shell.

### Profile switching wrappers

The `aisw` shell function intercepts `aisw use ...` and `aisw context use ...`:

Explicit `--emit-env`, `--json` and `--progress-json` calls pass directly to the
binary. The hook preserves their output and exit status without evaluating it.
For ordinary interactive switching, it:

1. Runs the command with `--emit-env` to calculate the selected state and print shell exports to stdout.
2. Evals those exports so `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, and `GEMINI_API_KEY` are set immediately in the current session.
3. Runs the command again so credentials are applied to the root the agent will read, then passes all other subcommands through to the binary unchanged.

If activation fails while generating exports, the hook shows the error, returns
failure and leaves the previous shell environment intact. It does not evaluate
failed output or retry the failed activation. A later activation failure also
remains a failure; the workspace prompt check cannot overwrite its exit status.

Conflicting external authentication is preserved. The error names the variable
and shows the command for your shell to clear it. If you want the selected AISW
profile to take precedence, run that command in the same shell and retry the
switch. Credential values are not included in the diagnostic.

After upgrading, reload the hook using the installation command for your shell
above, or open a new terminal, so existing sessions receive the updated functions.

For isolated Claude and Codex profiles, the second invocation honors the
active `CLAUDE_CONFIG_DIR` or `CODEX_HOME`. Without shell integration, it
continues to apply credentials to each tool's standard home directory.

Without the hook, you can do this manually:

```sh
eval "$(aisw use claude work --emit-env)"
eval "$(aisw context use acme --emit-env)"
```

`context use` defaults to `isolated` state mode. Pass `--state-mode shared` when you want Claude Code or Codex CLI to use their standard config directories instead of the profile-specific ones.

### Workspace guard wrappers

The hook also wraps `claude`, `codex`, `agy`, `dsh` (DeepSeek Harness, unreleased), and `gemini`. Before each launch, it runs `aisw workspace check --tool <tool>`. If a workspace binding is set for the current directory and the active context does not match:

- In `warn` mode: a warning is printed to stderr. The agent launches anyway.
- In `strict` mode: the launch is blocked with an error and a remediation command.

The hook also runs a directory-change check (`chpwd` in zsh, `PROMPT_COMMAND` in bash, `--on-variable PWD` in fish). When you `cd` into a bound repo, you see the workspace mismatch warning at the prompt before you even type a command.

See [Workspace guardrails](/aisw/workspace/) for setup and full details.

## Remove

Remove the hook line from your shell config and open a new shell. For bash, zsh, and fish, `aisw uninstall` can do this automatically:

```sh
aisw uninstall --dry-run    # preview
aisw uninstall --yes        # apply
```

For PowerShell, remove the `Invoke-Expression` line from `$PROFILE` manually and reload.

## Shell completions

`aisw` ships completion scripts for bash, zsh, and fish. They are installed automatically by the Homebrew formula and shell installer.

### Installed locations

| Shell | Path |
|---|---|
| bash | `~/.local/share/bash-completion/completions/aisw` |
| zsh | Writable `fpath` entry, or `~/.zsh/completions/_aisw` |
| fish | `~/.config/fish/completions/aisw.fish` |

### Manual install from source

```sh
cargo build --release

install -Dm644 completions/aisw.bash \
  ~/.local/share/bash-completion/completions/aisw

install -Dm644 completions/_aisw \
  ~/.zsh/completions/_aisw

install -Dm644 completions/aisw.fish \
  ~/.config/fish/completions/aisw.fish
```

For zsh, ensure the completion directory is in your `fpath`:

```zsh
fpath=(~/.zsh/completions $fpath)
autoload -U compinit && compinit
```
