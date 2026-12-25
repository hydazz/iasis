//! The `iasis` command: a client of the local agent.

mod actions;
mod cli;
mod hub;
mod images;
mod jobs;
mod output;
mod port;
mod presets;
mod progress;
mod report;
mod settings;
mod status;
mod target;
#[cfg(test)]
mod tests;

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

fn run(cli: Cli) -> Result<bool> {
    let mut client = Client::connect(&Home::locate()?)?;
    let client = &mut client;
    match cli
        .command
        .unwrap_or(Command::Status(cli::Status::default()))
    {
        Command::Status(args) => status::run(client, args)?,
        Command::Jobs { command, list } => return jobs::run(client, command, list),
        Command::Restore(args) => return actions::restore(client, args),
        Command::Revive(args) => return actions::revive(client, args),
        Command::AdvanceSetup(args) => return actions::advance_setup(client, args),
        Command::Dfu(args) => actions::dfu(client, args)?,
        Command::Restart(args) => actions::restart(client, args)?,
        Command::Port(command) => return port::run(client, command),
        Command::Hub { command, list } => hub::run(client, command, list)?,
        Command::Presets { command, hub, json } => presets::run(client, command, hub, json)?,
        Command::Images { command, list } => images::run(client, command, list)?,
        Command::Settings(args) => settings::run(client, args)?,
        Command::Supervision { command } => settings::supervision(client, command)?,
        Command::Report { file } => report::save(client, file)?,
    }
    Ok(true)
}
