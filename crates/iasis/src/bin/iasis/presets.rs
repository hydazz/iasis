//! Hub presets: every port's power policy under a name.

use std::iter;

use anyhow::{Context, Result};
use iasis::{agent::Client, text::words};
use iasis_api::{Hazard, HubView, Preset, Request, State};
use serde::Serialize;

use crate::{
    cli::{self, PresetsCommand},
    output::{self, Grid, Screen},
    target,
};

/// A hub's presets as `--json` prints them.
#[derive(Serialize)]
struct Shown<'a> {
    hub: &'a str,
    presets: &'a [Preset],
}

pub fn run(
    client: &mut Client,
    command: Option<PresetsCommand>,
    hub: cli::HubArg,
    json: cli::Json,
) -> Result<()> {
    let state = client.state()?;
    let one = |hub: &cli::HubArg| target::hub(&state, hub.hub.as_deref());
    match command.unwrap_or(PresetsCommand::List { hub, json }) {
        PresetsCommand::List { hub, json } => {
            let hubs = target::hubs(&state, hub.hub.as_deref())?;
            if json.json {
                let shown = hubs.iter().map(|hub| Shown {
                    hub: &hub.serial,
                    presets: &hub.presets,
                });
                return output::json(&shown.collect::<Vec<_>>());
            }
            print!("{}", list(&hubs, &Screen::current()));
        }
        PresetsCommand::Save { name, hub, yes } => {
            let hub = one(&hub)?;
            let supplies = hub
                .ports
                .iter()
                .any(|port| port.power_policy.setpoint().is_some());
            let boots = hub
                .presets
                .iter()
                .any(|preset| preset.boot && preset.name == name);
            if supplies && boots {
                let question = format!("Boot with these settings as {name:?}?");
                if !output::confirm_hazard(client, &state, Hazard::BootPreset, &question, yes.yes)?
                {
                    return unchanged();
                }
            }
            client.request(&Request::SavePreset {
                hub: hub.serial.clone(),
                name: name.clone(),
            })?;
            println!("{}: preset {name:?} saved", hub.title);
        }
        PresetsCommand::Rename { name, to, hub } => {
            let hub = one(&hub)?;
            client.request(&Request::RenamePreset {
                hub: hub.serial.clone(),
                name: name.clone(),
                to: to.clone(),
            })?;
            println!("{}: preset {name:?} renamed {to:?}", hub.title);
        }
        PresetsCommand::Apply { name, hub, yes } => {
            let hub = one(&hub)?;
            if preset(hub, &name)?.supplies() {
                let question = format!("Apply {name:?}?");
                if !output::confirm_hazard(client, &state, Hazard::PowerSupply, &question, yes.yes)?
                {
                    return unchanged();
                }
            }
            client.request(&Request::ApplyPreset {
                hub: hub.serial.clone(),
                name: name.clone(),
            })?;
            println!("{}: preset {name:?} applied", hub.title);
        }
        PresetsCommand::Boot { name, hub, yes, .. } => {
            let hub = one(&hub)?;
            if let Some(name) = &name
                && preset(hub, name)?.supplies()
            {
                let question = format!("Boot with {name:?}?");
                if !output::confirm_hazard(client, &state, Hazard::BootPreset, &question, yes.yes)?
                {
                    return unchanged();
                }
            }
            client.request(&Request::SetBootPreset {
                hub: hub.serial.clone(),
                name: name.clone(),
            })?;
            match name {
                Some(name) => println!("{}: boots with preset {name:?}", hub.title),
                None => println!("{}: boots with every port on Automatic", hub.title),
            }
        }
        PresetsCommand::Remove { name, hub } => {
            let hub = one(&hub)?;
            client.request(&Request::RemovePreset {
                hub: hub.serial.clone(),
                name: name.clone(),
            })?;
            println!("{}: preset {name:?} removed", hub.title);
        }
    }
    Ok(())
}

fn unchanged() -> Result<()> {
    eprintln!("Nothing changed.");
    Ok(())
}

fn preset<'a>(hub: &'a HubView, name: &str) -> Result<&'a Preset> {
    let found = hub.presets.iter().find(|preset| preset.name == name);
    found.with_context(|| format!("This hub has no preset named {name}"))
}

pub fn list(hubs: &[&HubView], screen: &Screen) -> String {
    let mut text = String::new();
    for hub in hubs {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("{}\n", hub.title));
        if hub.presets.is_empty() {
            text.push_str("  No presets\n");
            continue;
        }
        let mut grid = Grid::new([
            "PRESET", "PORT 1", "PORT 2", "PORT 3", "PORT 4", "PORT 5", "",
        ]);
        for preset in &hub.presets {
            let marks = [(preset.active, "active"), (preset.boot, "boot")];
            let marks = marks
                .into_iter()
                .filter_map(|(set, mark)| set.then_some(mark));
            let policies = preset.policies.iter().map(|&policy| words::policy(policy));
            grid.row(
                iter::once(preset.name.clone())
                    .chain(policies)
                    .chain([marks.collect::<Vec<_>>().join(", ")]),
            );
        }
        text.push_str(&grid.render(2, &grid.widths(), screen.width));
    }
    text
}

/// The settings lines for what the CLI and apps ask first.
pub fn confirmations(state: &State) -> [(&'static str, bool); 2] {
    [
        ("confirm-supply", state.confirmations.power_supply.ask),
        ("confirm-boot-preset", state.confirmations.boot_preset.ask),
    ]
}
