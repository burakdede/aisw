pub mod auth;
pub mod backup;
pub mod cli;
pub mod commands;
pub mod compatibility;
pub mod config;
pub mod error;
pub mod live_apply;
pub mod machine;
mod notices;
pub mod output;
pub mod profile;
pub mod runtime;
pub mod terminal;
pub mod tool_detection;
pub mod types;
pub mod util;
pub mod workspace;

/// Serializes child-process spawning across all unit tests.
///
/// On Linux, `fork()` copies the parent's entire file-descriptor table into the
/// child before `execve()` replaces the process image.  If another test thread
/// has a file open with `O_WRONLY` at that instant, the forked child inherits
/// that write fd.  The kernel then sees the target executable "open for writing"
/// and returns `ETXTBSY` — even though the write fd belongs to a completely
/// different file in a different test.
///
/// Holding this lock for the duration of any test that (a) writes an executable
/// file and immediately (b) spawns or (c) execs it prevents the race.
#[cfg(test)]
pub(crate) static SPAWN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

use anyhow::Result;

pub fn run() -> Result<()> {
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let bare_launch = argv.len() == 1;
    let clap_no_color = cli::preparse_no_color(&argv);
    let output_mode = match cli::preparse_output_mode(&argv) {
        cli::PreparsedOutputMode::Human => runtime::OutputMode::Human,
        cli::PreparsedOutputMode::Json => runtime::OutputMode::Json,
        cli::PreparsedOutputMode::ProgressJson => runtime::OutputMode::ProgressJson,
    };
    let cli = match cli::parse_from(argv, clap_no_color) {
        Ok(cli) => cli,
        Err(err) => {
            if !matches!(output_mode, runtime::OutputMode::Human) {
                let failure = machine::parse_error(None, &err);
                println!(
                    "{}",
                    machine::serialize_json(&failure)
                        .unwrap_or_else(|_| "{\"ok\":false}".to_owned())
                );
                std::process::exit(err.exit_code());
            }
            if bare_launch {
                let _ = err.print();
                notices::show();
                std::process::exit(err.exit_code());
            }
            err.exit()
        }
    };
    runtime::configure(cli.non_interactive, cli.quiet, output_mode);
    runtime::set_command(cli.command.machine_name());
    output::configure(cli.no_color, cli.quiet);
    notices::for_command(&cli);
    commands::dispatch(cli)
}
