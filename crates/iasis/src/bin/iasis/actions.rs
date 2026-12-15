//! Actions on devices: restore, revive, Advance Setup, DFU and restart.

use std::{
    io::{self, IsTerminal},
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use iasis::agent::Client;
use iasis_api::{
    Confirmed, DeviceKind, DeviceMode, HubView, Offer, Planned, PortStatus, PortView, Reply,
    Request, RestoreOptions, RestorePlan, RestoreSettings, Selection, SetupChoices, Shortage,
    State, Target,
};

use crate::{
    cli,
    output::{self, Screen},
    progress, target, words,
};

/// Returns whether every job succeeded, or `true` when not following them.
pub fn restore(client: &mut Client, args: cli::Restore) -> Result<bool> {
    ensure!(
        args.yes || (io::stdin().is_terminal() && io::stderr().is_terminal()),
        "Confirming an erase needs a terminal. Use --yes to restore without asking."
    );
    let state = client.state()?;
    let hub = target::hub(&state, args.act.hub.hub.as_deref())?;
    let selection = target::selection(hub, &args.act.ports)?;
    if hub.shortage == Some(Shortage::Limit) {
        output::warning(&format!("{}: power limit reached", hub.title));
    }
    let identifying = progress::waiting("Identifying devices");
    let reply = client.ask(&Request::Plan {
        hubs: vec![selection],
    });
    identifying.finish_and_clear();
    let restore_plan = match reply? {
        Reply::Plan(plan) => plan,
        Reply::Error(error) => bail!(error),
        _ => bail!("The agent identified no devices"),
    };
    let planned = &restore_plan.devices;
    ensure!(
        !planned.is_empty(),
        "None of those ports has a device to restore"
    );
    // Resolve every setting now, so the agent erases with exactly what was shown.
    let options = resolve(&state.restore_settings, args.options.into());
    eprint!("{}", plan(&state, &restore_plan, &options, args.latest));
    if !args.yes {
        let question = match planned.len() {
            1 => "Erase and restore this device?".to_owned(),
            count => format!("Erase and restore these {count} devices?"),
        };
        if !output::confirm(&question)? {
            eprintln!("Nothing was erased.");
            return Ok(true);
        }
    }
    submit(
        client,
        &Request::Restore {
            devices: planned
                .iter()
                .map(|device| Confirmed {
                    ecid: device.ecid.clone(),
                    build: device
                        .offer
                        .as_ref()
                        .and_then(|offer| offer.chosen(args.latest))
                        .map(|release| release.build.clone()),
                })
                .collect(),
            latest: args.latest,
            options,
        },
        &args.follow,
    )
}

/// The restore settings with the command's overrides, every field filled in. Setup choices
/// apply only when setup is advanced.
pub fn resolve(settings: &RestoreSettings, overrides: RestoreOptions) -> RestoreOptions {
    let advance_setup = overrides.advance_setup.unwrap_or(settings.advance_setup);
    let setup = &settings.setup;
    RestoreOptions {
        shutdown_macs: Some(overrides.shutdown_macs.unwrap_or(settings.shutdown_macs)),
        advance_setup: Some(advance_setup),
        setup: if advance_setup {
            SetupChoices {
                language: Some(
                    overrides
                        .setup
                        .language
                        .unwrap_or_else(|| setup.region.language.clone()),
                ),
                locale: Some(
                    overrides
                        .setup
                        .locale
                        .unwrap_or_else(|| setup.region.locale.clone()),
                ),
                enroll: Some(overrides.setup.enroll.unwrap_or(setup.enroll)),
            }
        } else {
            SetupChoices::default()
        },
    }
}

/// What a restore will erase and install, and what follows.
pub fn plan(state: &State, plan: &RestorePlan, options: &RestoreOptions, latest: bool) -> String {
    let mut text = String::new();
    for reason in &plan.skipped {
        text.push_str(reason);
        text.push('\n');
    }
    text.push_str("Restore will erase:\n");
    let mut newer = Vec::new();
    let mut mac = false;
    let mut mobile = false;
    let rows: Vec<_> = plan
        .devices
        .iter()
        .map(|device| {
            let row = port(state, device);
            // Identification can finish after the initial snapshot. Prefer the planned image.
            match device.offer.as_ref().and_then(|offer| offer.chosen(latest)) {
                Some(release) => {
                    mac |= release.os == "macOS";
                    mobile |= matches!(release.os.as_str(), "iOS" | "iPadOS");
                }
                None => {
                    let kind = row.and_then(|port| port.kind);
                    mac |= kind.is_none_or(DeviceKind::is_mac);
                    mobile |= matches!(
                        kind,
                        None | Some(DeviceKind::IPhone | DeviceKind::IPad | DeviceKind::IPod)
                    );
                }
            }
            let name = device
                .device
                .clone()
                .or_else(|| row.and_then(|row| row.device.clone()))
                .unwrap_or_else(|| "Unknown device".into());
            if let Some(offer) = device.offer.as_ref().filter(|offer| offer.newer && !latest)
                && let Some(release) = &offer.latest
            {
                newer.push(format!(
                    "{} {} ({})",
                    release.os, release.version, release.build
                ));
            }
            [
                format!("Port {}", device.port.number()),
                name,
                device.ecid.clone(),
                image(device.offer.as_ref(), latest),
            ]
        })
        .collect();
    let widths: Vec<_> = (0..3)
        .map(|column| {
            rows.iter()
                .map(|row| row[column].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    for row in rows {
        text.push_str(&format!(
            "  {:w0$}  {:w1$}  {:w2$}  {}\n",
            row[0],
            row[1],
            row[2],
            row[3],
            w0 = widths[0],
            w1 = widths[1],
            w2 = widths[2]
        ));
    }
    newer.sort();
    newer.dedup();
    if !newer.is_empty() {
        text.push_str(&format!(
            "Apple signs a newer release: {}. Add --latest to download it.\n",
            words::list(&newer)
        ));
    }
    let mut then = Vec::new();
    if mac && options.shutdown_macs == Some(true) {
        then.push("shut down Macs".to_owned());
    }
    if mobile && options.advance_setup == Some(true) {
        let setup = &options.setup;
        then.push(format!(
            "advance iPhone and iPad setup ({}, {})",
            setup.language.as_deref().unwrap_or_default(),
            setup.locale.as_deref().unwrap_or_default()
        ));
        if setup.enroll == Some(true) {
            then.push("request enrollment".into());
        }
    }
    if !then.is_empty() {
        text.push_str(&format!("Then: {}\n", words::list(&then)));
    }
    text
}

fn port<'a>(state: &'a State, device: &Planned) -> Option<&'a PortView> {
    let hub = state.hubs.iter().find(|hub| hub.serial == device.hub)?;
    hub.ports.get(device.port.index())
}

/// The image a device will get, as the confirmation shows it.
fn image(offer: Option<&Offer>, latest: bool) -> String {
    let Some(offer) = offer else {
        return "image chosen once the model is known".into();
    };
    let Some(release) = offer.chosen(latest) else {
        return offer
            .problem
            .clone()
            .unwrap_or_else(|| "no signed release found".into());
    };
    let name = format!("{} {} ({})", release.os, release.version, release.build);
    if offer.held.as_ref() == Some(release) {
        format!("{name}, stored")
    } else {
        format!("{name}, {} download", words::size(release.bytes))
    }
}

pub fn revive(client: &mut Client, args: cli::Revive) -> Result<bool> {
    let state = client.state()?;
    let hub = target::hub(&state, args.act.hub.hub.as_deref())?;
    if hub.shortage == Some(Shortage::Limit) {
        output::warning(&format!("{}: power limit reached", hub.title));
    }
    let request = Request::Revive {
        hubs: vec![target::selection(hub, &args.act.ports)?],
        latest: args.latest,
    };
    submit(client, &request, &args.follow)
}

pub fn advance_setup(client: &mut Client, args: cli::AdvanceSetup) -> Result<bool> {
    let state = client.state()?;
    let hub = target::hub(&state, args.act.hub.hub.as_deref())?;
    let request = Request::AdvanceSetup {
        hubs: vec![target::selection(hub, &args.act.ports)?],
        setup: args.setup.into(),
    };
    submit(client, &request, &args.follow)
}

fn submit(client: &mut Client, request: &Request, follow: &cli::Follow) -> Result<bool> {
    let (ids, complete) = match (request, client.ask(request)?) {
        (Request::Restore { devices, .. }, Reply::Submission(result)) => {
            let complete = result.skipped.is_empty()
                && result.jobs.len() == devices.len()
                && devices
                    .iter()
                    .all(|device| result.jobs.contains_key(&device.ecid));
            if !result.skipped.is_empty() {
                output::warning(&result.warnings());
            } else if !complete {
                output::warning("The agent did not account for every confirmed device.");
            }
            (result.jobs.into_values().collect(), complete)
        }
        (Request::Revive { .. } | Request::AdvanceSetup { .. }, Reply::Jobs(ids)) => (ids, true),
        (_, Reply::Error(error)) => bail!(error),
        _ => bail!("Unexpected job submission reply"),
    };
    ensure!(!ids.is_empty(), "The agent started no jobs");
    if follow.detach {
        if follow.json {
            output::json(&ids)?;
        } else {
            for id in &ids {
                println!("{id}");
            }
        }
        return Ok(complete);
    }
    let numbers: Vec<_> = ids.iter().map(u64::to_string).collect();
    let started = match numbers.as_slice() {
        [one] => format!("job {one}"),
        many => format!("jobs {}", words::list(many)),
    };
    eprintln!(
        "Started {started}. To follow from elsewhere: iasis jobs {} --watch",
        numbers.join(",")
    );
    Ok(crate::jobs::follow(client, &ids)? && complete)
}

pub fn reboot(client: &mut Client, args: cli::Act) -> Result<()> {
    let state = client.state()?;
    let hub = target::hub(&state, args.hub.hub.as_deref())?;
    client.request(&Request::Reboot {
        hubs: vec![target::selection(hub, &args.ports)?],
    })?;
    for port in args.ports {
        println!("Port {}: asked the device to restart", port.number());
    }
    Ok(())
}

fn in_dfu(row: &PortView) -> bool {
    row.mode == Some(DeviceMode::Dfu)
}

/// Signal DFU, then wait until the host sees each device in DFU. A device can reappear on
/// another port, so a known ECID is followed across hubs.
pub fn dfu(client: &mut Client, args: cli::Act) -> Result<()> {
    let state = client.state()?;
    let hub = target::hub(&state, args.hub.hub.as_deref())?;
    let selection = target::selection(hub, &args.ports)?;
    let mut pending = Vec::new();
    let mut signal = Vec::new();
    for target in &selection.targets {
        let row = &hub.ports[target.port.index()];
        if in_dfu(row) {
            println!("Port {}: already in DFU", target.port.number());
            continue;
        }
        if row.mode != Some(DeviceMode::PortDfu) {
            signal.push(*target);
        }
        pending.push(*target);
    }
    if pending.is_empty() {
        return Ok(());
    }
    if !signal.is_empty() {
        client.request(&Request::Dfu {
            hubs: vec![Selection {
                targets: signal,
                ..selection.clone()
            }],
        })?;
    }
    let waiting = progress::waiting("Waiting for DFU");
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut failed = Vec::new();
    let mut reply = Some(client.ask(&Request::Watch)?);
    while let Some(update) = reply {
        let state = match update {
            Reply::State(state) => state,
            Reply::Error(error) => bail!(error),
            _ => bail!("The agent sent no state"),
        };
        pending.retain(|target| {
            let Some((hub, row)) = find(&state, &selection, target) else {
                return true;
            };
            if in_dfu(row) {
                waiting.suspend(|| {
                    println!("{} port {}: in DFU", hub.title, row.number.number());
                });
                return false;
            }
            if matches!(row.status, PortStatus::Fault | PortStatus::DfuUnconfirmed) {
                failed.push(format!(
                    "{} port {}: {}",
                    hub.title,
                    row.number.number(),
                    words::status(row, Screen::current().now)
                ));
                return false;
            }
            true
        });
        if pending.is_empty() {
            break;
        }
        reply = client.receive_by(deadline)?;
    }
    waiting.finish_and_clear();
    for target in pending {
        failed.push(format!(
            "Port {}: the device didn't appear in DFU within 30 seconds",
            target.port.number()
        ));
    }
    ensure!(failed.is_empty(), "{}", failed.join("\n"));
    Ok(())
}

fn find<'a>(
    state: &'a State,
    selected: &Selection,
    target: &Target,
) -> Option<(&'a HubView, &'a PortView)> {
    if let Some(expected) = target.ecid {
        let expected = format!("{expected:016x}");
        let mut matches = state.hubs.iter().flat_map(|hub| {
            hub.ports
                .iter()
                .filter(|row| {
                    row.mode.is_some_and(|mode| mode != DeviceMode::PortDfu)
                        && row.ecid.as_ref() == Some(&expected)
                })
                .map(move |row| (hub, row))
        });
        let found = matches.next()?;
        return matches.next().is_none().then_some(found);
    }
    let hub = state
        .hubs
        .iter()
        .find(|hub| hub.serial == selected.hub && hub.session == Some(selected.session))?;
    let row = hub.ports.get(target.port.index())?;
    (row.generation == target.generation).then_some((hub, row))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_is_resolved_and_setup_only_when_it_is_advanced() {
        let settings = RestoreSettings::default();
        let options = resolve(
            &settings,
            RestoreOptions {
                advance_setup: Some(true),
                setup: SetupChoices {
                    language: Some("fr-CA".into()),
                    ..SetupChoices::default()
                },
                ..RestoreOptions::default()
            },
        );
        assert_eq!(options.shutdown_macs, Some(false));
        assert_eq!(options.setup.language.as_deref(), Some("fr-CA"));
        assert_eq!(options.setup.locale.as_deref(), Some("en_US"));
        assert_eq!(options.setup.enroll, Some(false));
        let options = resolve(&settings, RestoreOptions::default());
        assert_eq!(options.advance_setup, Some(false));
        assert!(options.setup.is_empty());
    }
}
