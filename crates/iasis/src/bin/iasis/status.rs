//! The overview of hubs and ports.

use std::fmt::Write as _;

use anyhow::{Result, bail};
use iasis::agent::Client;
use iasis_api::{HubView, PortStatus, PortView, Reply, Request, SharingPort, State};

use crate::{
    cli,
    output::{self, Grid, Screen, Watch},
    target, words,
};

pub fn run(client: &mut Client, args: cli::Status) -> Result<()> {
    if !args.watch {
        let state = client.state()?;
        return match (&args.hub, args.json) {
            (Some(hub), true) => output::json(target::hub(&state, Some(hub))?),
            (None, true) => output::json(&state),
            (hub, false) => {
                let shown = only(state, hub.as_deref())?;
                print!("{}", view(&shown, &Screen::current()));
                Ok(())
            }
        };
    }
    let mut watch = Watch::new(args.json);
    watch.start()?;
    let mut reply = client.ask(&Request::Watch)?;
    loop {
        let state = match reply {
            Reply::State(state) => only(*state, args.hub.as_deref())?,
            Reply::Error(error) => bail!(error),
            _ => bail!("The agent sent no state"),
        };
        if args.json && args.hub.is_some() {
            output::json_line(&state.hubs[0])?;
        } else {
            watch.show(&state, |state| view(state, &Screen::current()), rows)?;
        }
        reply = client.receive()?;
    }
}

/// The state with only the named hub, if one is named.
fn only(mut state: State, hub: Option<&str>) -> Result<State> {
    if let Some(hub) = hub {
        let serial = target::hub(&state, Some(hub))?.serial.clone();
        state.hubs.retain(|view| view.serial == serial);
        state.updating_hubs.clear();
    }
    Ok(state)
}

pub fn view(state: &State, screen: &Screen) -> String {
    let mut text = String::new();
    if state.hubs.is_empty() && state.updating_hubs.is_empty() {
        text.push_str("No Iasis hubs are connected.\n");
    }
    let grids: Vec<_> = state
        .hubs
        .iter()
        .map(|hub| grid(state, hub, screen))
        .collect();
    // Columns line up across hubs, so a glance down the page compares like with like.
    let mut widths: Vec<usize> = Vec::new();
    for grid in &grids {
        for (index, width) in grid.widths().into_iter().enumerate() {
            if index < widths.len() {
                widths[index] = widths[index].max(width);
            } else {
                widths.push(width);
            }
        }
    }
    for (hub, grid) in state.hubs.iter().zip(&grids) {
        if !text.is_empty() {
            text.push('\n');
        }
        header(&mut text, state, hub);
        if !hub.ports.is_empty() {
            text.push('\n');
            text.push_str(&grid.render(2, &widths, screen.width));
        }
    }
    for serial in &state.updating_hubs {
        if !text.is_empty() {
            text.push('\n');
        }
        writeln!(text, "{serial}\n  Updating IasisOS…").unwrap();
    }
    if let Some(fetch) = &state.images.fetch {
        let percent = fetch.done * 100 / fetch.bytes.max(1);
        let image = state
            .images
            .images
            .iter()
            .find(|image| image.id == fetch.id);
        let os = image.map_or("", |image| image.os.as_str());
        let system = format!("{os} {} ({})", fetch.version, fetch.build);
        write!(text, "\nDownloading {}: {percent}%", system.trim_start()).unwrap();
        if let Some(left) = fetch
            .estimated_completion_at
            .and_then(|at| words::remaining(at, screen.now))
        {
            write!(text, " — {left}").unwrap();
        }
        text.push('\n');
    }
    text
}

fn header(text: &mut String, state: &State, hub: &HubView) {
    writeln!(text, "{}  {}", hub.title, hub.serial).unwrap();
    if !hub.ports.is_empty() {
        let mut line = words::supply(hub);
        if let Some(mbps) = hub.upstream_mbps {
            line.push_str(&format!(" · upstream {}", words::rate(mbps)));
        }
        writeln!(text, "  {line}").unwrap();
    }
    for notice in notices(state, hub) {
        writeln!(text, "  {notice}").unwrap();
    }
}

/// What needs doing on this hub, in the order it should be done.
pub fn notices(state: &State, hub: &HubView) -> Vec<String> {
    let mut notices = Vec::new();
    if let Some(update) = &hub.update {
        let run = format!("Run `iasis hub update {}`.", target::argument(hub));
        notices.push(if update.required {
            format!(
                "IasisOS {} doesn't work with this version of Iasis. {run}",
                hub.firmware
            )
        } else {
            format!("IasisOS {} is available. {run}", update.version)
        });
    }
    notices.extend(hub.notice.clone());
    for missing in &state.missing {
        if hub
            .ports
            .iter()
            .any(|port| port.needs.as_ref() == Some(&missing.id))
        {
            notices.push(match &missing.url {
                Some(url) => format!("{} Get it from {url}", missing.reason),
                None => missing.reason.clone(),
            });
        }
    }
    notices
}

fn grid(state: &State, hub: &HubView, screen: &Screen) -> Grid {
    let mut grid = Grid::new(["PORT", "DEVICE", "LINK", "POWER", "STATUS"]).flexible(1);
    for port in &hub.ports {
        let measurement = |value: Option<String>| {
            if port.enabled && port.occupied {
                value.unwrap_or_else(|| "—".into())
            } else {
                String::new()
            }
        };
        grid.row([
            port.number.number().to_string(),
            port.device.clone().unwrap_or_default(),
            measurement(words::link(port)),
            measurement(port.power.map(words::power)),
            overview_status(state, hub, port, screen),
        ]);
    }
    grid
}

/// The status cell, with what the overview knows beyond the port: a download it waits on, and
/// internet sharing on an otherwise quiet port.
fn overview_status(state: &State, hub: &HubView, port: &PortView, screen: &Screen) -> String {
    if port.status != PortStatus::Idle {
        return status(state, port, screen);
    }
    sharing_status(state, hub, port).unwrap_or_default()
}

fn sharing_status(state: &State, hub: &HubView, port: &PortView) -> Option<String> {
    let shared = sharing(state, hub, port)?;
    match &shared.problem {
        Some(problem) => Some(format!("Internet sharing: {problem}")),
        None => shared.active.then(|| "Sharing internet".into()),
    }
}

pub fn status(state: &State, port: &PortView, screen: &Screen) -> String {
    if port.status == PortStatus::WaitingForImage
        && let Some(fetch) = &state.images.fetch
        && port.awaiting.as_ref() == Some(&fetch.id)
    {
        let percent = fetch.done * 100 / fetch.bytes.max(1);
        let mut text = format!("Downloading image {percent}%");
        if let Some(left) = fetch
            .estimated_completion_at
            .and_then(|at| words::remaining(at, screen.now))
        {
            text.push_str(&format!(" — {left}"));
        }
        return text;
    }
    words::status(port, screen.now)
}

pub fn sharing<'a>(state: &'a State, hub: &HubView, port: &PortView) -> Option<&'a SharingPort> {
    state
        .sharing
        .as_ref()?
        .ports
        .iter()
        .find(|shared| shared.hub == hub.serial && shared.port == port.number)
}

/// Pipes report meaningful changes, without an event for every tick of an estimate.
pub fn event(port: &PortView) -> String {
    match port.status {
        PortStatus::Working { step, percent, .. }
            if port.run.as_ref().and_then(|run| run.prompt()).is_none() =>
        {
            words::progress_event(step, percent)
        }
        _ => words::status(port, chrono::Utc::now()),
    }
}

pub fn rows(state: &State) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for hub in &state.hubs {
        for port in &hub.ports {
            let mut words = event(port);
            if words.is_empty() {
                words = sharing_status(state, hub, port).unwrap_or_else(|| "Connected".into());
            }
            let device = port.device.as_deref().map(|device| format!("  {device}"));
            rows.push((
                format!("{}/{}", hub.serial, port.number.number()),
                format!(
                    "{} port {}{}  {words}",
                    hub.title,
                    port.number.number(),
                    device.unwrap_or_default()
                ),
            ));
        }
        for notice in notices(state, hub) {
            rows.push((
                format!("{}/{notice}", hub.serial),
                format!("{}  {notice}", hub.title),
            ));
        }
    }
    rows
}
