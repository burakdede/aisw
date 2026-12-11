use anyhow::{Context, Result};

use crate::cli::{Cli, Command};
use crate::config::ConfigStore;

pub mod add;
pub mod backup;
pub mod capabilities;
pub mod context;
pub mod doctor;
pub mod init;
pub mod list;
pub mod project_bindings;
pub mod remove;
pub mod rename;
pub mod repair;
pub mod shell_hook;
pub mod status;
pub mod uninstall;
pub mod use_;
pub mod verify;
pub mod version;
pub mod workspace;

pub fn dispatch(cli: Cli) -> Result<()> {
    let home = ConfigStore::aisw_home()?;
    match cli.command {
        Command::Version(args) => version::run(args)?,
        Command::Capabilities(args) => capabilities::run(args)?,
        Command::Add(args) => add::run(args, &home)?,
        Command::Context(args) => context::run(args, &home)?,
        Command::Use(args) => use_::run(args, &home)?,
        Command::List(args) => list::run(args, &home)?,
        Command::Remove(args) => remove::run(args, &home)?,
        Command::Rename(args) => rename::run(args, &home)?,
        Command::Status(args) => status::run(args, &home)?,
        Command::Init(args) => {
            let user_home =
                crate::runtime::user_home().context("could not determine home directory")?;
            let shell_env = std::env::var("SHELL").ok().or_else(|| {
                std::env::var("PSModulePath")
                    .ok()
                    .map(|_| "pwsh".to_owned())
            });
            if args.json {
                init::run_machine(&home, &user_home, shell_env.as_deref(), &args)?;
                return Ok(());
            }
            if crate::runtime::is_non_interactive() && !args.yes {
                anyhow::bail!(
                    "init requires confirmation and prompt input.\n  \
                     Re-run with --yes, or omit --non-interactive."
                );
            }
            init::run_inner(
                &home,
                &user_home,
                shell_env.as_deref(),
                args.yes,
                args.no_shell_hook,
            )?;
        }
        Command::Uninstall(args) => {
            let user_home =
                crate::runtime::user_home().context("could not determine home directory")?;
            uninstall::run(args, &home, &user_home)?;
        }
        Command::ShellHook(args) => shell_hook::run(args)?,
        Command::Backup(args) => backup::run(args.command, &home)?,
        Command::Doctor(args) => {
            let passed = doctor::run(args, &home)?;
            if !passed {
                std::process::exit(1);
            }
        }
        Command::Verify(args) => {
            let passed = verify::run(args, &home)?;
            if !passed {
                std::process::exit(1);
            }
        }
        Command::Repair(args) => repair::run(args, &home)?,
        Command::ProjectBindings(args) => project_bindings::run(args, &home)?,
        Command::Workspace(args) => workspace::run(args, &home)?,
    }
    Ok(())
}
