//! Port details and switches.

use anyhow::Result;
use iasis::{
    agent::Client,
    text::{self, Section},
};
use iasis_api::{Charging, Port, Request, State};

use crate::{
    cli::{self, PortCommand},
    hub::{self, Shown},
    output::{self, Feed, Screen, Watch},
    target,
};

pub fn run(client: &mut Client, command: PortCommand) -> Result<()> {
    match command {
        PortCommand::Show {
            ports,
            hub,
            verbose,
            view,
        } => show(client, &ports, hub.hub.as_deref(), verbose.verbose, view),
        PortCommand::Power { state, act } => switch(client, &act, |hub, port| {
            let request = Request::Power {
                hub,
                port,
                on: state.on(),
            };
            (request, if state.on() { "on" } else { "off" }.into())
        }),
        PortCommand::Reconnect(act) => {
            let state = client.state()?;
            let hub = target::hub(&state, act.hub.hub.as_deref())?;
            let hubs = vec![target::selection(hub, &act.ports)?];
            client.request(&Request::Reconnect { hubs })?;
            for port in act.ports {
                println!("{} port {}: reconnected", hub.title, port.number());
            }
            Ok(())
        }
        PortCommand::Charge {
            priority,
            limit,
            act,
            ..
        } => {
            let (charging, setting) = if let Some(w) = priority {
                (Charging::Priority(w), format!("charging priority {w}W"))
            } else if let Some(w) = limit {
                (Charging::Limit(w), format!("charging limit {w}W"))
            } else {
                (Charging::Automatic, "automatic charging".into())
            };
            switch(client, &act, |hub, port| {
                let request = Request::Charge {
                    hub,
                    port,
                    charging,
                };
                (request, setting.clone())
            })
        }
        PortCommand::DebugUsb { state, act } => switch(client, &act, |hub, port| {
            let request = Request::DebugUsb {
                hub,
                port,
                on: state.on(),
            };
            let done = if state.on() { "mapped" } else { "unmapped" };
            (request, format!("Debug USB {done}"))
        }),
    }
}

/// Send each port its request, and confirm each as `{hub} port {n}: {result}`.
fn switch(
    client: &mut Client,
    act: &cli::Act,
    request: impl Fn(String, Port) -> (Request, String),
) -> Result<()> {
    let state = client.state()?;
    let hub = target::hub(&state, act.hub.hub.as_deref())?;
    for &port in &act.ports {
        let (request, done) = request(hub.serial.clone(), port);
        client.request(&request)?;
        println!("{} port {}: {done}", hub.title, port.number());
    }
    Ok(())
}

fn show(
    client: &mut Client,
    ports: &[Port],
    named: Option<&str>,
    verbose: bool,
    view: cli::View,
) -> Result<()> {
    let selected = |mut shown: Vec<Shown>| {
        for shown in &mut shown {
            shown
                .hub
                .ports
                .retain(|row| ports.is_empty() || ports.contains(&row.number));
        }
        shown.retain(|shown| !shown.hub.ports.is_empty());
        shown
    };
    if !view.watch {
        let state = client.state()?;
        let shown = selected(hub::read(client, &state, named, verbose, false)?);
        if view.json.json {
            return output::json(&shown);
        }
        print!("{}", hub::render(&sections(&state, &shown)));
        return Ok(());
    }
    let mut watch = Watch::new(view.json.json);
    watch.start()?;
    let mut feed = Feed::new(verbose);
    loop {
        let state = feed.next(client)?;
        let shown = selected(hub::read(client, &state, named, verbose, true)?);
        let sections = sections(&state, &shown);
        watch.show(
            &shown,
            |_| hub::render(&sections),
            |_| hub::events(&sections),
        )?;
    }
}

fn sections(state: &State, shown: &[Shown]) -> Vec<Section> {
    let cx = Screen::current().context(state);
    shown
        .iter()
        .flat_map(|shown| {
            shown
                .hub
                .ports
                .iter()
                .map(|row| text::port(cx, &shown.hub, row, shown.diagnostics.as_ref()))
        })
        .collect()
}
