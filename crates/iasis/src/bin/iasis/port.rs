//! Port details and switches.

use anyhow::Result;
use iasis::{
    agent::Client,
    text::{self, Section, words},
};
use iasis_api::{Hazard, Port, PowerPolicy, Request, Setpoint, State};

use crate::{
    cli::{self, PortCommand},
    hub::{self, Shown},
    output::{self, Feed, Screen, Watch},
    target,
};

pub fn run(client: &mut Client, command: PortCommand) -> Result<bool> {
    match command {
        PortCommand::Show {
            ports,
            hub,
            verbose,
            view,
        } => return show(client, &ports, hub.hub.as_deref(), verbose.verbose, view),
        PortCommand::Label { port, label, hub } => {
            let state = client.state()?;
            let hub = target::hub(&state, hub.hub.as_deref())?;
            client.request(&Request::SetPortLabel {
                hub: hub.serial.clone(),
                port,
                label: label.clone(),
            })?;
            let result = if label.is_empty() {
                "label cleared".into()
            } else {
                format!("label {label:?}")
            };
            done(&hub.title, &[port], &result)
        }
        PortCommand::Cycle(act) => {
            let state = client.state()?;
            let hub = target::hub(&state, act.hub.hub.as_deref())?;
            let hubs = vec![target::selection(hub, &act.ports)?];
            client.request(&Request::PowerCycle { hubs })?;
            done(&hub.title, &act.ports, "power cycled")
        }
        PortCommand::On(act) => power(client, &act, true),
        PortCommand::Off(act) => power(client, &act, false),
        PortCommand::Policy {
            limit,
            priority,
            supply,
            yes,
            act,
            ..
        } => {
            let policy = match (limit, priority, supply.as_deref()) {
                (Some(watts), ..) => PowerPolicy::Limit(watts),
                (_, Some(watts), _) => PowerPolicy::Priority(watts),
                (_, _, Some(&[millivolts, milliamps])) => PowerPolicy::Supply(Setpoint {
                    millivolts,
                    milliamps,
                }),
                _ => PowerPolicy::Automatic,
            };
            let state = client.state()?;
            let hub = target::hub(&state, act.hub.hub.as_deref())?;
            let supplying = |port: &Port| {
                let port = hub.ports.get(port.index());
                port.is_some_and(|port| port.power_policy.setpoint().is_some())
            };
            if policy.setpoint().is_some() && !act.ports.iter().all(supplying) {
                let ports: Vec<_> = act
                    .ports
                    .iter()
                    .map(|port| port.number().to_string())
                    .collect();
                let ports = match ports.as_slice() {
                    [port] => format!("port {port}"),
                    ports => format!("ports {}", ports.join(", ")),
                };
                let question = format!("Switch {ports} to {}?", words::policy(policy));
                if !output::confirm_hazard(client, &state, Hazard::PowerSupply, &question, yes.yes)?
                {
                    eprintln!("Nothing changed.");
                    return Ok(true);
                }
            }
            client.request(&Request::SetPowerPolicy {
                hub: hub.serial.clone(),
                ports: act.ports.clone(),
                policy,
            })?;
            done(
                &hub.title,
                &act.ports,
                &format!("configured {}", words::policy(policy)),
            )
        }
        PortCommand::DebugUsb { state, act } => switch(client, &act, |hub, port, _| {
            let request = Request::DebugUsb {
                hub,
                port,
                on: state.on(),
            };
            let done = if state.on() { "mapped" } else { "unmapped" };
            (request, format!("Debug USB {done}"))
        }),
    }?;
    Ok(true)
}

fn power(client: &mut Client, act: &cli::Act, on: bool) -> Result<()> {
    switch(client, act, |hub, port, policy| {
        let supply = policy.setpoint().filter(|_| on);
        let done = if supply.is_some() {
            format!("enabled {}", words::policy(policy))
        } else if on {
            "enabled".into()
        } else {
            "off".into()
        };
        (
            Request::Power {
                hub,
                port,
                on,
                supply,
            },
            done,
        )
    })
}

fn done(hub: &str, ports: &[Port], result: &str) -> Result<()> {
    for port in ports {
        println!("{hub} port {}: {result}", port.number());
    }
    Ok(())
}

/// Send each port its request, and confirm each one as it finishes.
fn switch(
    client: &mut Client,
    act: &cli::Act,
    request: impl Fn(String, Port, PowerPolicy) -> (Request, String),
) -> Result<()> {
    let state = client.state()?;
    let hub = target::hub(&state, act.hub.hub.as_deref())?;
    for &port in &act.ports {
        let policy = hub
            .ports
            .get(port.index())
            .ok_or_else(|| anyhow::anyhow!("Port {} isn't available", port.number()))?
            .power_policy;
        let (request, done) = request(hub.serial.clone(), port, policy);
        client.request(&request)?;
        self::done(&hub.title, &[port], &done)?;
    }
    Ok(())
}

fn show(
    client: &mut Client,
    ports: &[Port],
    named: Option<&str>,
    verbose: bool,
    view: cli::View,
) -> Result<bool> {
    let selected = |mut shown: Vec<Shown>| {
        for shown in &mut shown {
            shown
                .hub
                .ports
                .retain(|row| ports.is_empty() || ports.contains(&row.number));
        }
        shown
    };
    if !view.watch {
        let state = client.state()?;
        let shown = selected(hub::read(client, &state, named, verbose, false)?);
        if view.json.json {
            output::json(&shown)?;
        } else {
            print!("{}", hub::render(&sections(&state, &shown)));
        }
        return Ok(named.is_none() || shown.iter().any(|item| !item.hub.ports.is_empty()));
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
    let mut sections = Vec::new();
    for Shown { hub, diagnostics } in shown {
        if hub.ports.is_empty() {
            sections.push(text::hub(cx, hub, None));
        }
        for row in &hub.ports {
            sections.push(text::port(cx, hub, row, diagnostics.as_ref()));
        }
    }
    sections
}
