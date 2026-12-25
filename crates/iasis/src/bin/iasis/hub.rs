//! Hubs: the list, their details, and changing a hub.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use iasis::{
    agent::Client,
    text::{self, Section, words},
};
use iasis_api::{Diagnostics, HubView, Reply, Request, State};
use serde::Serialize;

use crate::{
    cli::{self, HubCommand},
    output::{self, Feed, Grid, Screen, Watch},
    progress, target,
};

pub fn run(client: &mut Client, command: Option<HubCommand>, list: cli::Json) -> Result<()> {
    match command.unwrap_or(HubCommand::List(list)) {
        HubCommand::List(json) => {
            let state = client.state()?;
            if json.json {
                return output::json(&state.hubs);
            }
            print!("{}", self::list(&state, &Screen::current()));
        }
        HubCommand::Show { hub, verbose, view } => {
            show(client, hub.as_deref(), verbose.verbose, view)?;
        }
        HubCommand::Rename {
            new_name: name,
            hub,
        } => {
            let state = client.state()?;
            let hub = target::hub(&state, hub.as_deref())?;
            client.request(&Request::Rename {
                hub: hub.serial.clone(),
                name: name.clone(),
            })?;
            if name.is_empty() {
                println!("{}: name cleared", hub.title);
            } else {
                println!("{}: renamed {name:?}", hub.title);
            }
        }
        HubCommand::Brightness { percent, hub } => {
            let state = client.state()?;
            let hub = target::hub(&state, hub.as_deref())?;
            client.request(&Request::Brightness {
                hub: hub.serial.clone(),
                percent,
            })?;
            println!("{}: brightness {percent}%", hub.title);
        }
        HubCommand::Update { file, hub } => {
            let state = client.state()?;
            let (serial, session) = target::update(&state, hub.as_deref())?;
            let title = state
                .hubs
                .iter()
                .find(|view| view.serial == serial)
                .map_or_else(|| serial.clone(), |view| view.title.clone());
            install(client, serial, title, session, file.as_deref())?;
        }
    }
    Ok(())
}

pub fn list(state: &State, screen: &Screen) -> String {
    if state.hubs.is_empty() && state.updating_hubs.is_empty() {
        return "No hubs are connected.\n".into();
    }
    let mut grid = Grid::new(["HUB", "SERIAL", "IASISOS", "POWER", "RESERVED"]).flexible([0]);
    let mut notices = String::new();
    for hub in &state.hubs {
        let readable = !hub.ports.is_empty();
        grid.row([
            hub.title.clone(),
            hub.serial.clone(),
            hub.firmware.clone(),
            if readable { words::supply(hub) } else { "" }.into(),
            hub.pool.map(words::reserved).unwrap_or_default(),
        ]);
        // A notice can include a command or URL that must survive a narrow terminal.
        let lines = text::notices(state, hub);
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

/// A hub as `--json` prints it: the agent's view, with the diagnostics under `-v`.
#[derive(Serialize)]
pub struct Shown {
    #[serde(flatten)]
    pub hub: HubView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<Diagnostics>,
}

/// The hubs a read covers, with their diagnostics under `-v`. A watch keeps going when a hub
/// leaves between reads.
pub fn read(
    client: &mut Client,
    state: &State,
    named: Option<&str>,
    verbose: bool,
    watching: bool,
) -> Result<Vec<Shown>> {
    if watching && named.is_none() && state.hubs.is_empty() {
        return Ok(Vec::new());
    }
    let mut shown = Vec::new();
    for hub in target::hubs(state, named)? {
        let diagnostics = if verbose && !hub.ports.is_empty() {
            match client.ask(&Request::Diagnostics {
                hub: hub.serial.clone(),
            })? {
                Reply::Diagnostics(diagnostics) => Some(*diagnostics),
                Reply::Error(_) if watching => None,
                Reply::Error(error) => bail!(error),
                _ => bail!("The agent sent no diagnostics."),
            }
        } else {
            None
        };
        let mut hub = hub.clone();
        if let Some(reading) = &diagnostics {
            iasis::view::sample_power(&mut hub, &reading.status);
        }
        shown.push(Shown { hub, diagnostics });
    }
    Ok(shown)
}

fn show(client: &mut Client, named: Option<&str>, verbose: bool, view: cli::View) -> Result<()> {
    if !view.watch {
        let state = client.state()?;
        let shown = read(client, &state, named, verbose, false)?;
        if view.json.json {
            return output::json(&shown);
        }
        print!("{}", render(&sections(&state, &shown)));
        return Ok(());
    }
    let mut watch = Watch::new(view.json.json);
    watch.start()?;
    let mut feed = Feed::new(verbose);
    loop {
        let state = feed.next(client)?;
        let shown = read(client, &state, named, verbose, true)?;
        let sections = sections(&state, &shown);
        watch.show(&shown, |_| render(&sections), |_| events(&sections))?;
    }
}

fn sections(state: &State, shown: &[Shown]) -> Vec<Section> {
    let cx = Screen::current().context(state);
    shown
        .iter()
        .flat_map(|shown| match &shown.diagnostics {
            Some(diagnostics) => text::hub_verbose(cx, &shown.hub, diagnostics),
            None => vec![text::hub(cx, &shown.hub, None)],
        })
        .collect()
}

pub fn render(sections: &[Section]) -> String {
    if sections.is_empty() {
        return "No hubs are connected.\n".into();
    }
    text::render(sections)
}

pub fn events(sections: &[Section]) -> Vec<(String, String)> {
    sections.iter().flat_map(Section::events).collect()
}

/// Write IasisOS, then wait for the agent to reach the hub's new session.
fn install(
    client: &mut Client,
    serial: String,
    title: String,
    session: Option<u32>,
    file: Option<&Path>,
) -> Result<()> {
    let request = |bytes| Request::Update {
        hub: serial.clone(),
        bytes,
    };
    if session.is_some() {
        output::warning(&format!(
            "Updating {title} will disconnect all devices and reset each port's power settings."
        ));
    }
    let writing = progress::waiting("Updating IasisOS");
    if let Some(path) = file {
        // The agent may run as another user, so the file goes over the socket.
        let mut image = std::fs::File::open(path).with_context(|| path.display().to_string())?;
        let bytes = image.metadata()?.len();
        client.upload(&request(Some(bytes)), &mut image)?;
    } else {
        match client.ask(&request(None))? {
            Reply::FirmwareCurrent => {
                writing.finish_and_clear();
                println!("{title}: IasisOS is already current");
                return Ok(());
            }
            Reply::Ok => {}
            Reply::Error(error) => bail!(error),
            _ => bail!("Unexpected reply from the agent."),
        }
    }
    writing.finish_and_clear();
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
    println!("IasisOS is written. The agent hasn't reconnected to {title} yet.");
    Ok(())
}
