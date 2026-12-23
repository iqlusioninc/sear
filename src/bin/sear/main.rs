//! Create, list, and read encrypted sear archives.

#![forbid(unsafe_code)]

mod command;
mod input;

use clap::Parser;
use command::SearCmd;
use std::process::ExitCode;

fn main() -> ExitCode {
    let command = match SearCmd::try_parse() {
        Ok(command) => command,
        Err(error) => {
            let _ = error.print();
            return if error.use_stderr() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            };
        }
    };

    match command.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("sear: {error}");
            ExitCode::FAILURE
        }
    }
}
