//! The `iasis` command: a client of the local agent.

mod actions;
mod cli;
mod diagnostics;
mod hub;
mod images;
mod jobs;
mod output;
mod port;
mod progress;
mod settings;
mod status;
mod target;
#[cfg(test)]
mod tests;
mod words;

use std::process::ExitCode;

use anyhow::Result;
use clap::{CommandFactory, FromArgMatches};
use console::style;
use iasis::{agent::Client, home::Home};

use cli::{Cli, Command};

fn main() -> ExitCode {
    iasis::logging::terminal();
    let version = format!("{} ({})", env!("CARGO_PKG_VERSION"), env!("IASIS_COMMIT"));
    let long_version = format!("{version}\n{}", iasis::update::versions());
    let matches = Cli::command()
        .version(version)
        .long_version(long_version)
        .get_matches();
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(error) => error.exit(),
    };
    match run(cli) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{} {error:#}", style("error:").red().bold().for_stderr());
            ExitCode::FAILURE
        }
    }
}

/// Returns `false` when a followed job didn't succeed.
fn run(cli: Cli) -> Result<bool> {
    let mut client = Client::connect(&Home::locate()?)?;
    let client = &mut client;
    let command = cli.command.unwrap_or(Command::Status(cli::Status {
        hub: None,
        watch: false,
        json: false,
    }));
    match command {
        Command::Status(args) => status::run(client, args)?,
        Command::Jobs(args) => return jobs::run(client, args),
        Command::Restore(args) => return actions::restore(client, args),
        Command::Revive(args) => return actions::revive(client, args),
        Command::AdvanceSetup(args) => return actions::advance_setup(client, args),
        Command::Dfu(args) => actions::dfu(client, args)?,
        Command::Reboot(args) => actions::reboot(client, args)?,
        Command::Port(command) => port::run(client, command)?,
        Command::Hub(command) => hub::run(client, command)?,
        Command::Images { command } => images::run(client, command)?,
        Command::Settings(args) => settings::run(client, args)?,
        Command::Supervision { command } => settings::supervision(client, command)?,
        Command::Diagnostics(args) => diagnostics::run(client, args)?,
        Command::Report { file } => diagnostics::report(client, file)?,
    }
    Ok(true)
}
