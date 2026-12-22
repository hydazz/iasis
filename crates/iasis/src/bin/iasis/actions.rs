//! Actions on devices: restore, revive, Advance Setup, DFU and restart.

use std::{
    io::{self, IsTerminal},
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use iasis::{agent::Client, text::words};
use iasis_api::{
    Confirmed, DeviceKind, DeviceMode, HubView, Offer, Operation, Planned, PortStatus, PortView,
    Reply, Request, RestoreOptions, RestorePlan, RestoreSettings, Selection, SetupChoices,
    Shortage, State, Target,
};

use crate::{
    cli,
    output::{self, Screen},
    progress, target,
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
        output::warning(&format!("{}: host power limit reached", hub.title));
    }
    let Reply::Plan(restore_plan) = prepare(selection, Operation::Restore)? else {
        bail!("The agent returned no restore plan");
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
    text.push_str("Restore will erase:\n");
    let mut alternatives = Vec::new();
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
                alternatives.push(format!(
                    "{} {} ({})",
                    release.os, release.version, release.build
                ));
            }
            [
                place(state, &device.hub, device.port),
                name,
                words::ecid(&device.ecid),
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
    alternatives.sort();
    alternatives.dedup();
    if !alternatives.is_empty() {
        text.push_str(&format!(
            "Use --latest to install {} instead.\n",
            words::list(&alternatives)
        ));
    }
    let mut then = Vec::new();
    if mac && options.shutdown_macs == Some(true) {
        then.push("shut down Macs".to_owned());
    }
    if mobile && options.advance_setup == Some(true) {
        let setup = &options.setup;
        then.push(format!(
            "advance setup ({}, {})",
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

/// A port as a sentence names it, by its hub's title while the hub is connected.
fn place(state: &State, hub: &str, port: iasis_api::Port) -> String {
    let title = state.hubs.iter().find(|view| view.serial == hub);
    let title = title.map_or(hub, |view| view.title.as_str());
    format!("{title} port {}", port.number())
}

fn port<'a>(state: &'a State, device: &Planned) -> Option<&'a PortView> {
    let hub = state.hubs.iter().find(|hub| hub.serial == device.hub)?;
    hub.ports.get(device.port.index())
}

/// The image a device will get, as the confirmation shows it.
fn image(offer: Option<&Offer>, latest: bool) -> String {
    let Some(offer) = offer else {
        return "Image chosen once the model is known".into();
    };
    let Some(release) = offer.chosen(latest) else {
        return offer
            .problem
            .clone()
            .unwrap_or_else(|| "No signed release found".into());
    };
    let name = format!("{} {} ({})", release.os, release.version, release.build);
    if offer.held.as_ref() == Some(release) {
        format!("{name}, stored")
    } else {
        format!("{name}, {} download", words::size(release.bytes))
    }
}

fn prepare(selection: Selection, operation: Operation) -> Result<Reply> {
    let mut client = Client::connect(&iasis::home::Home::locate()?)?;
    let waiting = progress::waiting("Preparing devices");
    let mut reply = client.ask(&Request::Plan {
        hubs: vec![selection],
        operation,
    })?;
    while let Reply::Preparing(message) = reply {
        if waiting.is_hidden() && !message.is_empty() {
            eprintln!("{message}");
        }
        waiting.set_message(if message.is_empty() {
            "Preparing devices".to_owned()
        } else {
            message
        });
        reply = client.receive()?;
    }
    waiting.finish_and_clear();
    if let Reply::Error(error) = reply {
        bail!(error);
    }
    Ok(reply)
}

pub fn revive(client: &mut Client, args: cli::Revive) -> Result<bool> {
    let state = client.state()?;
    let hub = target::hub(&state, args.act.hub.hub.as_deref())?;
    if hub.shortage == Some(Shortage::Limit) {
        output::warning(&format!("{}: host power limit reached", hub.title));
    }
    let selection = target::selection(hub, &args.act.ports)?;
    let Reply::Prepared(hubs) = prepare(selection, Operation::Revive)? else {
        bail!("The agent returned no devices to revive");
    };
    let request = Request::Revive {
        hubs,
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
    let (started, them) = match numbers.as_slice() {
        [one] => (format!("job {one}"), "it"),
        many => (format!("jobs {}", words::list(many)), "them"),
    };
    eprintln!(
        "Started {started}. Run `iasis jobs follow {}` to follow {them} from elsewhere.",
        numbers.join(",")
    );
    Ok(crate::jobs::follow(client, &ids)? && complete)
}

pub fn restart(client: &mut Client, args: cli::Act) -> Result<()> {
    let state = client.state()?;
    let hub = target::hub(&state, args.hub.hub.as_deref())?;
    client.request(&Request::Reboot {
        hubs: vec![target::selection(hub, &args.ports)?],
    })?;
    for port in args.ports {
        println!("{} port {}: restart requested", hub.title, port.number());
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
            println!(
                "{} port {}: already in DFU",
                hub.title,
                target.port.number()
            );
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
    let timeout = Duration::from_secs(30);
    let deadline = Instant::now() + timeout;
    let mut failed = Vec::new();
    let mut reply = Some(client.ask(&Request::Watch)?);
    while let Some(update) = reply {
        let state = match update {
            Reply::State(state) => state,
            Reply::Error(error) => bail!(error),
            _ => bail!("The agent sent no state"),
        };
        pending.retain(|target| {
            match dfu_result(&state, &selection, target) {
                Ok(None) => return true,
                Ok(Some(message)) => waiting.suspend(|| println!("{message}")),
                Err(error) => failed.push(error.to_string()),
            }
            false
        });
        if pending.is_empty() {
            break;
        }
        reply = client.receive_by(deadline)?;
    }
    waiting.finish_and_clear();
    for target in pending {
        let reason = match target.ecid {
            Some(ecid) => format!("couldn't confirm DFU for ECID {ecid:#X}"),
            None => "the device didn't appear in DFU".into(),
        };
        failed.push(format!(
            "{} port {}: {reason} within {} seconds",
            hub.title,
            target.port.number(),
            timeout.as_secs()
        ));
    }
    ensure!(failed.is_empty(), "{}", failed.join("\n"));
    Ok(())
}

/// Return a message for a confirmed device, an error for a failed check or None to keep watching.
fn dfu_result(state: &State, selected: &Selection, target: &Target) -> Result<Option<String>> {
    let (hub, row) = if let Some(ecid) = target.ecid {
        let Some(found) = find_ecid(state, ecid) else {
            return Ok(None);
        };
        found
    } else {
        let port = target.port.number();
        let Some(hub) = state
            .hubs
            .iter()
            .find(|hub| hub.serial == selected.hub && hub.session == Some(selected.session))
        else {
            bail!(
                "{}: lost the hub session before DFU could be confirmed",
                place(state, &selected.hub, target.port)
            );
        };
        let Some(row) = hub.ports.get(target.port.index()) else {
            return Ok(None);
        };
        // A restart and a replacement can both start a new attachment.
        if row.generation != target.generation {
            if !in_dfu(row) {
                return Ok(None);
            }
            let id = row
                .ecid
                .as_deref()
                .map(|id| format!(" (ECID {})", words::ecid(id)))
                .unwrap_or_default();
            bail!(
                "{} port {port}: a device appeared in DFU{id} after the connection changed, so \
                 Iasis can't confirm it's the same device",
                hub.title
            );
        }
        (hub, row)
    };
    if in_dfu(row) {
        return Ok(Some(format!(
            "{} port {}: in DFU",
            hub.title,
            row.number.number()
        )));
    }
    if matches!(row.status, PortStatus::Fault | PortStatus::DfuUnconfirmed) {
        bail!(
            "{} port {}: {}",
            hub.title,
            row.number.number(),
            words::phrase(&words::status(row, Screen::current().now))
        );
    }
    Ok(None)
}

fn find_ecid(state: &State, ecid: u64) -> Option<(&HubView, &PortView)> {
    let expected = format!("{ecid:016x}");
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
    matches.next().is_none().then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn select_for_dfu(ecid: Option<u64>) -> (State, Selection) {
        let mut state = crate::tests::two_hubs();
        let row = &mut state.hubs[0].ports[0];
        row.status = PortStatus::WaitingForUsb;
        row.mode = None;
        row.ecid = ecid.map(|id| format!("{id:016x}"));
        let port = row.number;
        let selection = target::selection(&state.hubs[0], &[port]).unwrap();
        (state, selection)
    }

    #[test]
    fn dfu_after_reattachment_cannot_identify_an_unknown_device() {
        let (mut state, selection) = select_for_dfu(None);
        let result = |state: &State| dfu_result(state, &selection, &selection.targets[0]);
        assert_eq!(result(&state).unwrap(), None);

        let row = &mut state.hubs[0].ports[0];
        row.generation += 2;
        row.status = PortStatus::EnteringDfu;
        row.debug_usb = true;
        assert_eq!(result(&state).unwrap(), None);
        state.hubs[0].ports[0].mode = Some(DeviceMode::PortDfu);
        assert_eq!(result(&state).unwrap(), None);

        let row = &mut state.hubs[0].ports[0];
        row.mode = Some(DeviceMode::Dfu);
        row.ecid = Some("000000000000002a".into());
        let error = result(&state).unwrap_err().to_string();
        assert!(error.contains("appeared in DFU (ECID 0x2A)"));
        assert!(error.contains("can't confirm it's the same device"));
    }

    #[test]
    fn an_unknown_device_needs_the_original_attachment_and_hub_session() {
        let (mut state, selection) = select_for_dfu(None);
        let result = |state: &State| dfu_result(state, &selection, &selection.targets[0]);
        state.hubs[0].ports[0].mode = Some(DeviceMode::Dfu);
        assert_eq!(
            result(&state).unwrap().as_deref(),
            Some("Bench A port 1: in DFU")
        );
        for session in [None, Some(selection.session + 1)] {
            state.hubs[0].session = session;
            assert!(
                result(&state)
                    .unwrap_err()
                    .to_string()
                    .contains("Bench A port 1: lost the hub session")
            );
        }
    }

    #[test]
    fn dfu_follows_a_unique_known_ecid_even_when_another_device_takes_its_port() {
        let (mut state, selection) = select_for_dfu(Some(42));
        let result = |state: &State| dfu_result(state, &selection, &selection.targets[0]);
        let row = &mut state.hubs[0].ports[0];
        row.generation += 2;
        row.mode = Some(DeviceMode::Dfu);
        row.ecid = Some("000000000000002b".into());
        assert_eq!(result(&state).unwrap(), None);

        let moved = &mut state.hubs[1].ports[1];
        moved.mode = Some(DeviceMode::Dfu);
        moved.ecid = Some("000000000000002a".into());
        assert_eq!(
            result(&state).unwrap().as_deref(),
            Some("Bench B port 2: in DFU")
        );
        state.hubs[0].ports[0].ecid = Some("000000000000002a".into());
        assert_eq!(result(&state).unwrap(), None);
    }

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
