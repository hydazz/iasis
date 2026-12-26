//! Check the output that operators act on: erase results, the erase confirmation and piped
//! status.

use chrono::DateTime;
use iasis_api::{Reply, State};

use crate::{actions, jobs, output::Screen, presets, status};

fn fixture<T: serde::de::DeserializeOwned>(name: &str) -> T {
    let path = format!("{}/../api/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn state() -> State {
    fixture("state.json")
}

fn screen(width: u16) -> Screen {
    Screen {
        // Seven minutes before the fixture's restore estimate.
        now: DateTime::from_timestamp_secs(1_800_000_000 - 7 * 60).unwrap(),
        local: |at| at.naive_utc(),
        width,
    }
}

pub(super) fn two_hubs() -> State {
    let mut state = state();
    state.hubs.truncate(2);
    state.updating_hubs.clear();
    state.missing.clear();
    state.hubs[0].notice = None;
    state.hubs[0].update = None;
    state.images.fetch = None;
    state
}

#[test]
fn an_erase_verdict_is_reported_whatever_the_installation_outcome() {
    let mut state = state();
    let job = &mut state.jobs[0];
    let step = &mut job.run.steps[0];
    step.state = iasis_api::StepState::Unconfirmed;
    step.error = Some("The agent stopped during the restore.".into());
    job.run.steps.truncate(1);
    job.operations = job.run.operations();
    let interrupted = jobs::detail(&state, &state.jobs[0], &screen(80));
    assert!(interrupted.contains("Erase confirmed"));

    let job = state.jobs.iter().find(|job| job.id == 5).unwrap();
    let installed = jobs::detail(&state, job, &screen(100));
    assert!(installed.contains("Installation complete") && installed.contains("Erase failed"));
}

#[test]
fn the_erase_confirmation_names_each_device_and_the_build_it_installs() {
    let state = state();
    let plan = fixture::<Vec<Reply>>("replies.json")
        .into_iter()
        .find_map(|reply| match reply {
            Reply::Plan(plan) => Some(plan),
            _ => None,
        })
        .unwrap();
    let stored = actions::plan(&state, &plan, false);
    let latest = actions::plan(&state, &plan, true);
    for device in &plan.devices {
        let ecid = iasis::text::words::ecid(&device.ecid);
        assert!(stored.contains(&ecid) && latest.contains(&ecid));
    }
    assert!(stored.contains("26A100"));
    assert!(stored.contains("Use --latest to install macOS 27.2.1 (26B131) instead."));
    assert!(!latest.contains("--latest"));
    assert!(latest.contains("26B131") && !latest.contains("26A100"));
}

#[test]
fn a_pipe_reports_an_empty_port() {
    let events = status::events(&state());
    let (_, event) = events
        .iter()
        .find(|(key, _)| key == "A0000000A5150011/1")
        .unwrap();
    assert_eq!(event, "Bench · 0011 port 1  No device");
}

#[test]
fn a_usb_device_with_no_power_feed_keeps_its_rate_in_status() {
    let mut state = two_hubs();
    let port = &mut state.hubs[0].ports[1];
    port.occupied = false;
    port.orientation = None;
    port.feed = iasis_api::Supply::Off;
    port.power = None;
    port.link = Some(iasis_api::UsbLink::Usb2);
    port.link_mbps = Some(12);
    port.measured_mw = None;
    for enabled in [true, false] {
        state.hubs[0].ports[1].enabled = enabled;
        let view = status::view(&state, &screen(120));
        let row = view.lines().find(|s| s.contains("USB Hub")).unwrap();
        let (_, power) = row.split_once("12Mb/s").unwrap();
        assert!(power.trim_start().starts_with('—'), "{view}");
    }
}

#[test]
fn a_narrow_terminal_keeps_the_status_of_a_labelled_port() {
    let mut state = two_hubs();
    let port = &mut state.hubs[0].ports[0];
    port.label = Some("Loading dock, left cradle".into());
    port.power_policy = iasis_api::PowerPolicy::Priority(100);
    let view = status::view(&state, &screen(80));
    let row = view.lines().find(|line| line.contains("Priority 100W"));
    let (_, status) = row.unwrap().split_once("Priority 100W").unwrap();
    assert!(status.trim().chars().count() >= 8, "{view}");
    // Measured power gives way first. The hub's total stays in its header.
    assert!(!view.contains("USED") && view.contains("Used"), "{view}");
    assert!(status::view(&state, &screen(120)).contains("USED"));
}

#[test]
fn presets_list_what_each_sets_and_which_is_active_or_boots() {
    let state = two_hubs();
    let hubs: Vec<_> = state.hubs.iter().collect();
    assert_eq!(
        presets::list(&hubs, &screen(100)),
        "Bench A\n  \
           PRESET    PORT 1     PORT 2     PORT 3         PORT 4         PORT 5\n  \
           Charging  Automatic  Automatic  Automatic      Automatic      Automatic\n  \
           Restore   Automatic  Limit 10W  Automatic      Priority 30W   Automatic  active, boot\n  \
           Meters    Automatic  Automatic  Supply 12V 2A  Supply 12V 2A  Limit 15W\n\
         \n\
         Bench B\n  \
           No presets\n"
    );
}
