//! The `cokuyo` command: works with a server through the Rust SDK, as the person
//! who logged in or as a program.

mod ask;
mod commands;
mod connect;
mod contexts;
mod error;
mod output;
mod sessions;

use std::process::ExitCode;

use clap::Parser;

use commands::Arguments;
use error::Failure;
use output::Output;

/// What a shell expects of a command that Ctrl+C ended.
const INTERRUPTED: i32 = 130;

fn main() -> ExitCode {
    let arguments = Arguments::parse();
    let output = Output::new(arguments.output);
    let done = tokio::runtime::Runtime::new()
        .map_err(Failure::from)
        .and_then(|runtime| {
            runtime.spawn(end_on_interrupt());
            runtime.block_on(commands::run(arguments, &output))
        });
    match done {
        Ok(()) => ExitCode::SUCCESS,
        // Whoever read the output, such as `head`, has enough.
        Err(failure) if failure.is_closed_pipe() => ExitCode::SUCCESS,
        Err(failure) => {
            output::note(format_args!("error: {failure}"));
            failure.exit_code()
        }
    }
}

/// Ends the command on Ctrl+C, but not in the middle of changing the session: the
/// next one would be lost, and the person would have to log in again.
async fn end_on_interrupt() {
    if tokio::signal::ctrl_c().await.is_ok() {
        sessions::wait_until_kept().await;
        std::process::exit(INTERRUPTED);
    }
}
