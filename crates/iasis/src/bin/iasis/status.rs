//! The overview of hubs and ports.

use std::fmt::Write as _;

use anyhow::Result;
use iasis::{
    agent::Client,
    text::{self, Details, words},
};
use iasis_api::{HubView, PortStatus, PortView, State};

use crate::{
    cli,
    output::{self, Feed, Grid, Screen, Watch},
    target,
};

pub fn run(client: &mut Client, args: cli::Status) -> Result<()> {
    let named = args.hub.hub.as_deref();
    if !args.view.watch {
        let state = only(client.state()?, named)?;
        if args.view.json.json {
            return output::json(&state);
        }
        print!("{}", view(&state, &Screen::current()));
        return Ok(());
    }
    let mut watch = Watch::new(args.view.json.json);
    watch.start()?;
    let mut feed = Feed::new(false);
    loop {
        let state = only(feed.next(client)?, named)?;
        watch.show(&state, |state| view(state, &Screen::current()), events)?;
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
        text.push_str("No hubs are connected.\n");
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
        text.push_str(&header(state, hub));
        if !hub.ports.is_empty() {
            text.push('\n');
            text.push_str(&grid.render(2, &widths, screen.width));
        }
    }
    for serial in &state.updating_hubs {
        if !text.is_empty() {
            text.push('\n');
        }
        writeln!(text, "{serial}\n  Status  Updating IasisOS…").unwrap();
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

/// The hub's title with its power, link and notices, as `hub show` words them.
fn header(state: &State, hub: &HubView) -> String {
    let mut details = Details::default();
    if !hub.ports.is_empty() {
        details.add("Power source", words::supply(hub));
        // A measurement replaces the reservation it would sit beside.
        match hub.measured_output_mw {
            Some(used) => details.add("Used", words::used(used, hub.pool)),
            None => details.add_some("Reserved", hub.pool.map(words::reserved)),
        }
        details.add_some("Upstream", hub.upstream_mbps.map(words::rate));
    }
    details.add_all("Notice", text::notices(state, hub));
    format!("{}\n{}", hub.title, details.render(2))
}

fn grid(state: &State, hub: &HubView, screen: &Screen) -> Grid {
    // Labels, policies and measurements take a column only once a port has one.
    let any = |has: fn(&PortView) -> bool| state.hubs.iter().flat_map(|hub| &hub.ports).any(has);
    let labels = any(|port| port.label.is_some());
    let policies = any(|port| words::separate_policy(port).is_some());
    let measured = state.hubs.iter().any(|hub| hub.has_power_monitors);
    let columns = [true, labels, true, true, true, measured, policies, true];
    let shown = |cells: [String; 8]| {
        cells
            .into_iter()
            .zip(columns)
            .filter_map(|(cell, shown)| shown.then_some(cell))
    };
    let header = [
        "PORT", "LABEL", "DEVICE", "LINK", "POWER", "USED", "POLICY", "STATUS",
    ];
    let header = header.into_iter().zip(columns);
    let device = 1 + usize::from(labels);
    let mut grid = Grid::new(header.filter_map(|(name, shown)| shown.then_some(name)))
        .flexible((1..=device).rev())
        .optional(measured.then_some(device + 3));
    for port in &hub.ports {
        let measurement = |value: Option<String>| {
            if port.enabled && port.occupied || port.has_usb() {
                value.unwrap_or_else(|| "—".into())
            } else {
                String::new()
            }
        };
        grid.row(shown([
            port.number.number().to_string(),
            port.label.clone().unwrap_or_default(),
            words::device(port).unwrap_or_default(),
            measurement(words::link(port)),
            match port.feed {
                iasis_api::Supply::Host => "Host 5V shared".into(),
                _ => measurement(port.power.map(|power| words::power(power, measured))),
            },
            port.measured_mw
                .filter(|_| port.enabled)
                .map(words::draw)
                .unwrap_or_default(),
            words::separate_policy(port)
                .map(words::policy)
                .unwrap_or_default(),
            overview_status(state, hub, port, screen),
        ]));
    }
    grid
}

/// The status cell. A port with nothing to report stays blank, so what needs attention stands
/// out. Internet sharing shows on an otherwise quiet port.
fn overview_status(state: &State, hub: &HubView, port: &PortView, screen: &Screen) -> String {
    match port.status {
        PortStatus::Empty => String::new(),
        PortStatus::Idle if port.hint.is_none() => {
            sharing_status(state, hub, port).unwrap_or_default()
        }
        _ => text::status(screen.context(state), port),
    }
}

fn sharing_status(state: &State, hub: &HubView, port: &PortView) -> Option<String> {
    let shared = text::sharing(state, hub, port)?;
    match &shared.problem {
        Some(problem) => Some(format!("Internet sharing: {problem}")),
        None => shared.active.then(|| "Sharing internet".into()),
    }
}

/// Pipes report meaningful changes, without an event for every tick of an estimate.
pub fn event(port: &PortView) -> String {
    match port.status {
        PortStatus::Working { kind, percent, .. } if port.intervention().is_none() => {
            words::progress_event(kind, percent)
        }
        _ => words::status(port, chrono::Utc::now()),
    }
}

/// Each port and notice as a pipe shows it, including a device leaving its port.
pub fn events(state: &State) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for hub in &state.hubs {
        for port in &hub.ports {
            let mut words = event(port);
            if words.is_empty() {
                words = sharing_status(state, hub, port).unwrap_or_else(|| "Connected".into());
            }
            let device = words::device(port).map(|device| format!("  {device}"));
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
        for notice in text::notices(state, hub) {
            rows.push((
                format!("{}/{notice}", hub.serial),
                format!("{}  {notice}", hub.title),
            ));
        }
    }
    rows
}
