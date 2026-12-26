use anyhow::Result;

use crate::cli::{Shell, ShellHookArgs};

const BASH_ZSH_HOOK: &str = "\
# Added by aisw - do not edit manually
export AISW_SHELL_HOOK=1
if [ -n \"${ZSH_VERSION-}\" ]; then
  export AISW_SHELL=zsh
else
  export AISW_SHELL=bash
fi
__aisw_prompt_check() {
  if [ \"${PWD-}\" != \"${AISW_LAST_PWD-}\" ]; then
    AISW_LAST_PWD=\"$PWD\"
    command aisw workspace check --prompt
  fi
}
__aisw_install_prompt_hook() {
  if [ -n \"${ZSH_VERSION-}\" ]; then
    typeset -ga precmd_functions chpwd_functions
    case \" ${precmd_functions[*]} \" in
      *\" __aisw_prompt_check \"*) ;;
      *) precmd_functions+=(__aisw_prompt_check) ;;
    esac
    case \" ${chpwd_functions[*]} \" in
      *\" __aisw_prompt_check \"*) ;;
      *) chpwd_functions+=(__aisw_prompt_check) ;;
    esac
  else
    case \";${PROMPT_COMMAND-};\" in
      *\";__aisw_prompt_check;\"*) ;;
      *) PROMPT_COMMAND=\"__aisw_prompt_check${PROMPT_COMMAND:+;$PROMPT_COMMAND}\" ;;
    esac
  fi
}
aisw() {
  local __aisw_arg
  for __aisw_arg in \"$@\"; do
    case \"$__aisw_arg\" in
      --emit-env|--json|--progress-json) command aisw \"$@\"; return $? ;;
    esac
  done
  if [ \"$1\" = \"use\" ] || { [ \"$1\" = \"context\" ] && [ \"$2\" = \"use\" ]; }; then
    local __aisw_env __aisw_picked=''
    __aisw_env=$(AISW_SHELL_HOOK=preview AISW_SHELL_PICK=1 command aisw \"$@\" --emit-env) || return $?
    (eval \"$__aisw_env\" && command aisw \"$@\" ${__aisw_picked:+\"$__aisw_picked\"}) || return $?
    eval \"$__aisw_env\" || return $?
    __aisw_prompt_check || true
    return 0
  else
    command aisw \"$@\"
  fi
}
claude() {
  command aisw workspace check --tool claude || return $?
  command claude \"$@\"
}
codex() {
  command aisw workspace check --tool codex || return $?
  command codex \"$@\"
}
gemini() {
  command aisw workspace check --tool gemini || return $?
  command gemini \"$@\"
}
agy() {
  command aisw workspace check --tool antigravity || return $?
  command agy \"$@\"
}
dsh() {
  local __aisw_arg __aisw_route=''
  for __aisw_arg in \"$@\"; do
    case \"$__aisw_arg\" in
      --patch|--patch=*|--public-url|--public-url=*) __aisw_route=--dsh-override ;;
    esac
  done
  command aisw workspace check --tool deepseek ${__aisw_route:+$__aisw_route} || return $?
  command dsh \"$@\"
}
__aisw_install_prompt_hook
";

// Fish cannot eval POSIX `export KEY=VALUE`. aisw detects Fish via FISH_VERSION
// and emits native `set -gx` / `set -e` lines, so the hook just evals them directly.
const FISH_HOOK: &str = "\
# Added by aisw - do not edit manually
set -gx AISW_SHELL_HOOK 1
set -gx AISW_SHELL fish
set -g AISW_LAST_PWD ''

function __aisw_prompt_check --on-variable PWD
  if test \"$PWD\" != \"$AISW_LAST_PWD\"
    set -g AISW_LAST_PWD \"$PWD\"
    command aisw workspace check --prompt
  end
end

function aisw
  if contains -- --emit-env $argv; or contains -- --json $argv; or contains -- --progress-json $argv
    command aisw $argv
    return $status
  end
  if test \"$argv[1]\" = \"use\"; or begin; test \"$argv[1]\" = \"context\"; and test \"$argv[2]\" = \"use\"; end
    set -l __aisw_picked
    set -l env_script (AISW_SHELL_HOOK=preview AISW_SHELL_PICK=1 command aisw $argv --emit-env | string collect)
    set -l result $pipestatus[1]
    if test $result -ne 0
      return $result
    end
    set -l keys DSH_HOME CLAUDE_CONFIG_DIR CODEX_HOME ANTHROPIC_API_KEY AISW_CLAUDE_API_KEY_SHA256 GEMINI_API_KEY
    set -l present
    for key in $keys
      if set -q $key
        set -a present $key
        set -f saved_$key $$key
      end
    end
    eval $env_script
    and command aisw $argv $__aisw_picked
    set result $status
    if test $result -ne 0
      for key in $keys
        set -l saved saved_$key
        if contains -- $key $present
          set -gx $key $$saved
        else
          set -eg $key
        end
      end
      return $result
    end
    __aisw_prompt_check
    return 0
  else
    command aisw $argv
  end
end

function claude
  command aisw workspace check --tool claude
  or return $status
  command claude $argv
end

function codex
  command aisw workspace check --tool codex
  or return $status
  command codex $argv
end

function gemini
  command aisw workspace check --tool gemini
  or return $status
  command gemini $argv
end

function agy
  command aisw workspace check --tool antigravity
  or return $status
  command agy $argv
end
function dsh
  set -l route
  if string match -qr -- '^--(patch|public-url)(=|$)' $argv
    set route --dsh-override
  end
  command aisw workspace check --tool deepseek $route
  or return $status
  command dsh $argv
end
";

const POWERSHELL_HOOK: &str = r#"
# Added by aisw - do not edit manually
$env:AISW_SHELL_HOOK = '1'
$env:AISW_SHELL = 'pwsh'
function global:__aisw_get_command_path([string]$Name) {
  $cmd = Get-Command $Name -All | Where-Object { $_.CommandType -eq 'Application' } | Select-Object -First 1
  if ($null -eq $cmd) {
    throw "Could not find application '$Name' on PATH."
  }
  $cmd.Source
}
function global:__aisw_bin {
  __aisw_get_command_path 'aisw'
}
function global:__aisw_prompt_check {
  $cwd = $PWD.Path
  if ($global:AISW_LAST_PWD -ne $cwd) {
    $global:AISW_LAST_PWD = $cwd
    & (__aisw_bin) workspace check --prompt
  }
}
if (-not (Test-Path Function:\global:__aisw_original_prompt)) {
  if (Test-Path Function:\prompt) {
    Copy-Item Function:\prompt Function:\global:__aisw_original_prompt
  }
}
function global:prompt {
  __aisw_prompt_check
  if (Test-Path Function:\global:__aisw_original_prompt) {
    & $function:__aisw_original_prompt
  } else {
    "PS $($executionContext.SessionState.Path.CurrentLocation)$('>' * ($nestedPromptLevel + 1)) "
  }
}
function global:aisw {
  param([Parameter(ValueFromRemainingArguments = $true)][string[]]$ArgsRest)
  $aiswBin = __aisw_bin
  if ($ArgsRest -contains '--emit-env' -or $ArgsRest -contains '--json' -or $ArgsRest -contains '--progress-json') {
    & $aiswBin @ArgsRest
    return
  }
  if ($ArgsRest.Length -gt 0 -and ($ArgsRest[0] -eq 'use' -or ($ArgsRest.Length -gt 1 -and $ArgsRest[0] -eq 'context' -and $ArgsRest[1] -eq 'use'))) {
    try {
      $env:AISW_SHELL_HOOK = 'preview'
      $env:AISW_SHELL_PICK = '1'
      $envScript = & $aiswBin @ArgsRest --emit-env | Out-String
      $activationExit = $LASTEXITCODE
    } finally {
      $env:AISW_SHELL_HOOK = '1'
      Remove-Item Env:AISW_SHELL_PICK -ErrorAction SilentlyContinue
    }
    if ($activationExit -ne 0) {
      $global:LASTEXITCODE = $activationExit
      return
    }
    $saved = @{}
    foreach ($key in 'DSH_HOME', 'CLAUDE_CONFIG_DIR', 'CODEX_HOME', 'ANTHROPIC_API_KEY', 'AISW_CLAUDE_API_KEY_SHA256', 'GEMINI_API_KEY') {
      $saved[$key] = [Environment]::GetEnvironmentVariable($key)
    }
    $activationExit = 1
    $__aisw_picked = $null
    try {
      if (-not [string]::IsNullOrWhiteSpace($envScript)) {
        Invoke-Expression $envScript -ErrorAction Stop
      }
      $picked = @($__aisw_picked | Where-Object { $_ })
      & $aiswBin @ArgsRest @picked
      $activationExit = $LASTEXITCODE
    } catch {
      Write-Error 'Could not apply the AISW shell environment.' -ErrorAction Continue
    } finally {
      if ($activationExit -ne 0) {
        foreach ($key in $saved.Keys) {
          [Environment]::SetEnvironmentVariable($key, $saved[$key])
        }
      }
    }
    if ($activationExit -ne 0) {
      $global:LASTEXITCODE = $activationExit
      return
    }
    __aisw_prompt_check
    $global:LASTEXITCODE = 0
  } else {
    & $aiswBin @ArgsRest
  }
}
function global:claude {
  param([Parameter(ValueFromRemainingArguments = $true)][string[]]$ArgsRest)
  & (__aisw_bin) workspace check --tool claude
  if ($LASTEXITCODE -ne 0) { return }
  & (__aisw_get_command_path 'claude') @ArgsRest
}
function global:codex {
  param([Parameter(ValueFromRemainingArguments = $true)][string[]]$ArgsRest)
  & (__aisw_bin) workspace check --tool codex
  if ($LASTEXITCODE -ne 0) { return }
  & (__aisw_get_command_path 'codex') @ArgsRest
}
function global:gemini {
  param([Parameter(ValueFromRemainingArguments = $true)][string[]]$ArgsRest)
  & (__aisw_bin) workspace check --tool gemini
  if ($LASTEXITCODE -ne 0) { return }
  & (__aisw_get_command_path 'gemini') @ArgsRest
}
function global:agy {
  param([Parameter(ValueFromRemainingArguments = $true)][string[]]$ArgsRest)
  & (__aisw_bin) workspace check --tool antigravity
  if ($LASTEXITCODE -ne 0) { return }
  & (__aisw_get_command_path 'agy') @ArgsRest
}
function global:dsh {
  param([Parameter(ValueFromRemainingArguments = $true)][string[]]$ArgsRest)
  $route = @()
  if ($ArgsRest -match '^--(patch|public-url)(=|$)') { $route = @('--dsh-override') }
  & (__aisw_bin) workspace check --tool deepseek @route
  if ($LASTEXITCODE -ne 0) { return }
  & (__aisw_get_command_path 'dsh') @ArgsRest
}
"#;

pub fn run(args: ShellHookArgs) -> Result<()> {
    match args.shell {
        Shell::Bash | Shell::Zsh => print!("{}", BASH_ZSH_HOOK),
        Shell::Fish => print!("{}", FISH_HOOK),
        Shell::Pwsh => print!("{}", POWERSHELL_HOOK),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Shell, ShellHookArgs};

    fn hook_args(shell: Shell) -> ShellHookArgs {
        ShellHookArgs { shell }
    }

    #[test]
    fn bash_hook_returns_ok() {
        assert!(run(hook_args(Shell::Bash)).is_ok());
    }

    #[test]
    fn zsh_hook_returns_ok() {
        assert!(run(hook_args(Shell::Zsh)).is_ok());
    }

    #[test]
    fn hook_contains_required_strings() {
        assert!(BASH_ZSH_HOOK.contains("AISW_SHELL_HOOK=1"));
        assert!(BASH_ZSH_HOOK.contains("aisw()"));
        assert!(BASH_ZSH_HOOK.contains("--emit-env"));
        assert!(BASH_ZSH_HOOK.contains("export AISW_SHELL_HOOK=1"));
        assert!(BASH_ZSH_HOOK.contains("workspace check --tool claude"));
    }

    #[test]
    fn hook_intercepts_use_subcommand() {
        assert!(BASH_ZSH_HOOK.contains("\"use\""));
        assert!(BASH_ZSH_HOOK.contains("\"context\""));
        assert!(BASH_ZSH_HOOK.contains("--emit-env"));
    }

    /// Every tool aisw manages must be wrapped, or its workspace guard is
    /// silently unenforceable for that tool.
    #[test]
    fn every_tool_binary_is_guarded_in_all_hooks() {
        for tool in crate::types::Tool::ALL {
            let check = format!("workspace check --tool {}", tool.context_flag());
            for (shell, hook) in [
                ("bash/zsh", BASH_ZSH_HOOK),
                ("fish", FISH_HOOK),
                ("pwsh", POWERSHELL_HOOK),
            ] {
                assert!(
                    hook.contains(&check),
                    "{shell} hook is missing a guard for {}",
                    tool.binary_name()
                );
                assert!(
                    hook.contains(tool.binary_name()),
                    "{shell} hook does not wrap the {} binary",
                    tool.binary_name()
                );
            }
        }
    }

    #[test]
    fn fish_hook_returns_ok() {
        assert!(run(hook_args(Shell::Fish)).is_ok());
    }

    #[test]
    fn pwsh_hook_returns_ok() {
        assert!(run(hook_args(Shell::Pwsh)).is_ok());
    }

    #[test]
    fn fish_hook_contains_required_strings() {
        assert!(FISH_HOOK.contains("AISW_SHELL_HOOK"));
        assert!(FISH_HOOK.contains("set -gx AISW_SHELL_HOOK 1"));
        assert!(FISH_HOOK.contains("function aisw"));
        assert!(FISH_HOOK.contains("--emit-env"));
        assert!(FISH_HOOK.contains("set -gx"));
        assert!(FISH_HOOK.contains("workspace check --tool claude"));
    }

    #[test]
    fn fish_hook_intercepts_use_subcommand() {
        assert!(FISH_HOOK.contains("\"use\""));
        assert!(FISH_HOOK.contains("\"context\""));
        assert!(FISH_HOOK.contains("--emit-env"));
    }

    #[test]
    fn fish_hook_evals_native_fish_output() {
        // The hook should use eval directly — aisw emits native `set -gx` / `set -e`
        // when FISH_VERSION is set, so no POSIX line-by-line parsing is needed.
        assert!(FISH_HOOK.contains("eval"));
        assert!(!FISH_HOOK.contains("string replace"));
        assert!(!FISH_HOOK.contains("string split"));
        assert!(!FISH_HOOK.contains("string unescape"));
    }

    #[test]
    fn pwsh_hook_contains_required_strings() {
        assert!(POWERSHELL_HOOK.contains("$env:AISW_SHELL = 'pwsh'"));
        assert!(POWERSHELL_HOOK.contains("function global:aisw"));
        assert!(POWERSHELL_HOOK.contains("--emit-env"));
        assert!(POWERSHELL_HOOK.contains("workspace check --tool claude"));
    }
}
