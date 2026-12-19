//! Hubs: the list, one hub's details, and changing a hub.

use std::{
    fs::File,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use iasis::{agent::Client, update};
use iasis_api::{HubView, Reply, Request, State};

use crate::{
    cli::HubCommand,
    output::{self, Details, Grid, Screen},
    progress, status, target, words,
};

pub fn run(client: &mut Client, command: HubCommand) -> Result<()> {
    let state = client.state()?;
    match command {
        HubCommand::List { json } => {
            if json {
                return output::json(&state.hubs);
            }
            print!("{}", list(&state, &Screen::current()));
        }
        HubCommand::Show { hub, json } => {
            let hub = target::hub(&state, hub.as_deref())?;
            if json {
                return output::json(hub);
            }
            print!("{}", show(&state, hub));
        }
        HubCommand::Rename {
            new_name: name,
            hub,
        } => {
            let hub = target::hub(&state, hub.as_deref())?;
            client.request(&Request::Rename {
                hub: hub.serial.clone(),
                name: name.clone(),
            })?;
            if name.is_empty() {
                println!("Cleared the name of {}", hub.serial);
            } else {
                println!("Named {} {name:?}", hub.serial);
            }
        }
        HubCommand::Brightness { percent, hub } => {
            let hub = target::hub(&state, hub.as_deref())?;
            client.request(&Request::Brightness {
                hub: hub.serial.clone(),
                percent,
            })?;
            println!("{}: brightness {percent}%", hub.title);
        }
        HubCommand::Update { file, hub } => {
            let (serial, session) = target::update(&state, hub.as_deref())?;
            install(client, serial, session, file.as_deref())?;
        }
    }
    Ok(())
}

pub fn list(state: &State, screen: &Screen) -> String {
    if state.hubs.is_empty() && state.updating_hubs.is_empty() {
        return "No Iasis hubs are connected.\n".into();
    }
    let mut grid = Grid::new(["HUB", "SERIAL", "IASISOS", "POWER", "ALLOCATED"]).flexible(0);
    let mut notices = String::new();
    for hub in &state.hubs {
        let power = if hub.ports.is_empty() {
            String::new()
        } else {
            words::source(hub)
        };
        let allocation = hub.pool.map(|pool| {
            format!(
                "{}/{}W",
                words::whole_watts(pool.allocated_mw),
                words::whole_watts(pool.budget_mw)
            )
        });
        grid.row([
            hub.title.clone(),
            hub.serial.clone(),
            hub.firmware.clone(),
            power,
            allocation.unwrap_or_default(),
        ]);
        // A notice can include a command or URL that must survive a narrow terminal.
        let lines = status::notices(state, hub);
        if !lines.is_empty() {
            notices.push_str(&format!("\n{}\n  {}\n", hub.title, lines.join("\n  ")));
        }
    }
    for serial in &state.updating_hubs {
        grid.row([
            String::new(),
            serial.clone(),
            "Updating…".into(),
            String::new(),
            String::new(),
        ]);
    }
    grid.render(0, &grid.widths(), screen.width) + &notices
}

pub fn show(state: &State, hub: &HubView) -> String {
    let mut details = Details::default();
    if hub.name != hub.title {
        details.add_some("Name", (!hub.name.is_empty()).then(|| hub.name.clone()));
    }
    details.add("Serial", hub.serial.clone());
    details.add_some("Hardware", hub.hardware.as_deref());
    details.add("IasisOS", &hub.firmware);
    if !hub.ports.is_empty() {
        details.add("Power", words::supply(hub));
        details.add_some("Upstream", hub.upstream_mbps.map(words::rate));
        details.add(
            "Host",
            if hub.host {
                "Connected to this computer"
            } else {
                "Not connected"
            },
        );
        details.add("Button restores", words::switch(hub.restores));
        details.add("Brightness", format!("{}%", hub.brightness));
        let used = hub.ports.iter().filter(|port| port.occupied).count();
        details.add("Ports", format!("{used} of {} in use", hub.ports.len()));
    }
    for (index, notice) in status::notices(state, hub).into_iter().enumerate() {
        details.add(if index == 0 { "Notice" } else { "" }, notice);
    }
    format!("{}\n{}", hub.title, details.render(2))
}

/// Write IasisOS, then wait for the agent to reach the hub's new session.
fn install(
    client: &mut Client,
    serial: String,
    session: Option<u32>,
    file: Option<&Path>,
) -> Result<()> {
    match file {
        Some(file) => {
            let bytes = std::fs::read(file).with_context(|| file.display().to_string())?;
            update::Image::parse(&bytes)?;
        }
        None => {
            update::bundled().context("This build has no bundled IasisOS. Name a UF2 file.")?;
        }
    }
    let writing = progress::waiting("Writing IasisOS");
    let written = match file {
        // The agent may run as another user, so the file goes over the socket.
        Some(file) => {
            let mut image = File::open(file)?;
            let bytes = image.metadata()?.len();
            client.upload(
                &Request::Update {
                    hub: serial.clone(),
                    bytes: Some(bytes),
                },
                &mut image,
            )
        }
        None => client.request(&Request::Update {
            hub: serial.clone(),
            bytes: None,
        }),
    };
    writing.finish_and_clear();
    written?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut reply = Some(client.ask(&Request::Watch)?);
    while let Some(Reply::State(state)) = reply {
        if let Some(view) = state
            .hubs
            .iter()
            .find(|view| view.serial == serial && !view.ports.is_empty() && view.session != session)
        {
            println!("{}: IasisOS {} is running", view.title, view.firmware);
            return Ok(());
        }
        reply = client.receive_by(deadline)?;
    }
    println!("IasisOS is written. The agent hasn't reconnected to {serial} yet.");
    Ok(())
}
