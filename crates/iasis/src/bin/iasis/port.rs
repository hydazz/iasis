//! Port details and switches.

use anyhow::Result;
use iasis::agent::Client;
use iasis_api::{Charging, HubView, PortStatus, PortView, Request, SetupAction, State, Usb};

use crate::{
    cli::{self, PortCommand},
    output::{self, Details, Screen},
    status, target, words,
};

pub fn run(client: &mut Client, command: PortCommand) -> Result<()> {
    match command {
        PortCommand::Show { ports, hub, json } => {
            let state = client.state()?;
            let hub = target::hub(&state, hub.hub.as_deref())?;
            let rows: Vec<_> = hub
                .ports
                .iter()
                .filter(|row| ports.is_empty() || ports.contains(&row.number))
                .collect();
            if json {
                return output::json(&rows);
            }
            let screen = Screen::current();
            let views: Vec<_> = rows
                .iter()
                .map(|row| show(&state, hub, row, &screen))
                .collect();
            print!("{}", views.join("\n"));
            Ok(())
        }
        PortCommand::Power { state, act } => switch(client, &act, |hub, port| {
            let request = Request::Power {
                hub,
                port,
                on: state.on(),
            };
            (
                request,
                format!("Port {}: {}", port.number(), words::switch(state.on())),
            )
        }),
        PortCommand::Reconnect(act) => {
            let state = client.state()?;
            let hub = target::hub(&state, act.hub.hub.as_deref())?;
            let hubs = vec![target::selection(hub, &act.ports)?];
            client.request(&Request::Reconnect { hubs })?;
            for port in act.ports {
                println!("Port {}: power reconnected", port.number());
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
                (Charging::Priority(w), format!("priority {w} W"))
            } else if let Some(w) = limit {
                (Charging::Limit(w), format!("limit {w} W"))
            } else {
                (Charging::Automatic, "automatic".into())
            };
            switch(client, &act, |hub, port| {
                (
                    Request::Charge {
                        hub,
                        port,
                        charging,
                    },
                    format!("Port {}: {setting}", port.number()),
                )
            })
        }
        PortCommand::DebugUsb { state, act } => switch(client, &act, |hub, port| {
            let request = Request::DebugUsb {
                hub,
                port,
                on: state.on(),
            };
            let done = if state.on() { "mapped" } else { "unmapped" };
            (
                request,
                format!("Port {}: Apple Debug USB {done}", port.number()),
            )
        }),
    }
}

fn switch(
    client: &mut Client,
    act: &cli::Act,
    request: impl Fn(String, iasis_api::Port) -> (Request, String),
) -> Result<()> {
    let state = client.state()?;
    let hub = target::hub(&state, act.hub.hub.as_deref())?;
    for &port in &act.ports {
        let (request, done) = request(hub.serial.clone(), port);
        client.request(&request)?;
        println!("{done}");
    }
    Ok(())
}

pub fn show(state: &State, hub: &HubView, port: &PortView, screen: &Screen) -> String {
    let mut details = Details::default();
    details.add_some("Device", port.device.as_deref());
    details.add_some("Model", port.model.as_deref());
    details.add_some("Serial", port.serial.clone());
    details.add_some("ECID", port.ecid.clone());
    details.add_some("System", port.system.as_ref().map(words::system));
    details.add_some("Mode", port.mode.map(words::mode));
    details.add_some("USB", words::usb(port));
    match port.usb {
        Some(Usb::InterfaceUnavailable) => details.add("Interface", "Unavailable"),
        Some(Usb::Ambiguous) => details.add("Devices", "Several USB devices"),
        Some(Usb::Other) if port.device.is_none() => details.add("Device", "USB device"),
        Some(Usb::Apple) if port.device.is_none() => details.add("Device", "Apple device"),
        _ => {}
    }
    details.add_some(
        "Power",
        port.power
            .map(|power| format!("{} ({})", words::power(power), words::watts(power))),
    );
    if let Some(w) = port.priority_w {
        details.add("Priority", format!("{w} W"));
    }
    if let Some(w) = port.limit_w {
        details.add("Limit", format!("{w} W"));
    }
    if port.allocated_mw > 0 {
        details.add(
            "Allocated",
            format!("{} W", words::milli(port.allocated_mw)),
        );
    }
    let summary = status::status(state, port, screen);
    if !matches!(port.status, PortStatus::Finished { .. })
        && port.intervention().is_none()
        && !summary.is_empty()
        && port.mode.map(words::mode) != Some(summary.as_str())
    {
        details.add("Status", summary);
    }
    details.add_some("Action", port.hint.as_ref().map(|hint| &hint.detail));
    for op in &port.operations {
        if op.state != iasis_api::OperationState::Running {
            details.add(
                words::job_kind(op.kind),
                words::with_detail(op.status.clone(), op),
            );
        }
    }
    details.add_some("Job", port.job.map(|id| format!("{id} (iasis jobs {id})")));
    if let Some(shared) = status::sharing(state, hub, port) {
        let activity = if shared.active { "Active" } else { "Inactive" };
        details.add(
            "Internet Sharing",
            shared.problem.as_deref().unwrap_or(activity),
        );
    }
    if let Some(needs) = &port.needs {
        let missing = state.missing.iter().find(|missing| &missing.id == needs);
        details.add(
            "Needs",
            missing.map_or(needs.clone(), |missing| missing.name.clone()),
        );
    }
    let mut actions = Vec::new();
    if port.restore {
        actions.extend(["restore".to_owned(), "revive".to_owned()]);
    }
    if port.dfu {
        actions.push("dfu".into());
    }
    if port.reboot {
        actions.push("reboot".into());
    }
    if matches!(
        port.advance_setup,
        Some(SetupAction::Check | SetupAction::Advance)
    ) {
        actions.push("advance-setup".into());
    }
    details.add("Commands", actions.join(", "));
    format!(
        "{} · Port {}\n{}",
        hub.title,
        port.number.number(),
        details.render(2)
    )
}
