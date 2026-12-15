//! Snapshot representative layouts. Check content and selection rules independently.

use chrono::DateTime;
use iasis_api::{Reply, RestoreOptions, State};

use crate::{actions, diagnostics, hub, images, jobs, output::Screen, port, settings, status};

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
fn jobs_list_the_prompt_and_keep_the_instruction_in_details() {
    let mut state = state();
    state.jobs[2].run.steps[0].state = iasis_api::StepState::Pending;
    state.jobs[2].run.steps[0].progress = None;
    state.hubs[0].ports[0].status = iasis_api::PortStatus::Working {
        kind: iasis_api::JobKind::Restore,
        percent: None,
        finish_at: None,
    };
    state.jobs[2].run.steps[0].prompt = Some(iasis_api::PairingPrompt::Trust);
    state.jobs[2].operations = state.jobs[2].run.operations();
    state.hubs[0].ports[0].operations = state.jobs[2].operations.clone();
    let job = &state.jobs[2];
    let prompt = &job.operations[0];
    let instruction = prompt.detail.as_deref().unwrap();
    let list = jobs::list(&state, &screen(148));
    assert!(list.contains(&prompt.status));
    assert!(!list.contains(instruction));
    assert!(jobs::detail(&state, job, &screen(148)).contains(instruction));
}

#[test]
fn a_confirmed_erase_is_independent_of_an_interrupted_installation() {
    let mut state = state();
    let job = &mut state.jobs[0];
    let step = &mut job.run.steps[0];
    step.state = iasis_api::StepState::Unconfirmed;
    step.error = Some("The Iasis agent stopped during the restore.".into());
    job.run.steps.truncate(1);
    job.operations = job.run.operations();
    let details = jobs::detail(&state, &state.jobs[0], &screen(80));
    assert!(details.contains("The Iasis agent stopped during the restore."));
    assert!(details.contains("Erase confirmed"));
}

#[test]
fn an_installation_can_succeed_even_when_erasure_fails() {
    let state = state();
    let job = state.jobs.iter().find(|job| job.id == 5).unwrap();
    let details = jobs::detail(&state, job, &screen(100));
    assert!(details.contains("Installation complete"));
    assert!(details.contains("Erase failed"));
}

#[test]
fn overview() {
    insta::assert_snapshot!(status::view(&two_hubs(), &screen(80)));
}

#[test]
fn overview_and_jobs_fit_common_terminal_widths() {
    let state = two_hubs();
    for width in [80, 100, 120] {
        let screen = screen(width);
        let jobs = jobs::list(&state, &screen);
        let overview = status::view(&state, &screen);
        assert!(
            jobs.lines().count()
                > state
                    .jobs
                    .iter()
                    .map(|job| job.operations.len())
                    .sum::<usize>()
        );
        assert_eq!(jobs.matches("1000)").count(), 3);
        assert!(!jobs.contains("Restored ·"));
        for line in jobs.lines().chain(overview.lines()) {
            assert!(console::measure_text_width(line) <= width.into(), "{line}");
        }
    }
}

#[test]
fn piped_progress_changes_in_tens_without_counting_down() {
    let state = state();
    let line = &status::rows(&state)[0].1;
    assert!(line.contains("40%") && !line.contains("min"));
}

#[test]
fn jobs() {
    let state = state();
    insta::assert_snapshot!(jobs::list(&state, &screen(120)));
    insta::assert_snapshot!(
        "job_detail",
        jobs::detail(&state, &state.jobs[0], &screen(100))
    );
}

#[test]
fn port_detail() {
    let state = state();
    let hub = &state.hubs[0];
    insta::assert_snapshot!(port::show(&state, hub, &hub.ports[0], &screen(100)));
}

#[test]
fn identification_instructions_only_appear_in_port_details() {
    let state = state();
    let screen = screen(120);
    let overview = status::view(&state, &screen);
    let action = "Turn on or unlock the device so it can be identified.";
    assert!(!overview.contains(action));
    for (hub, label, connection) in [
        (&state.hubs[0], "Waiting for USB", None),
        (
            &state.hubs[2],
            "Waiting for device",
            Some("USB 2 (480 Mb/s) · Debug USB"),
        ),
    ] {
        let port = &hub.ports[3];
        assert!(overview.contains(label));
        assert_eq!(status::event(port), label);
        let detail = port::show(&state, hub, port, &screen);
        assert!(detail.contains(&port.hint.as_ref().unwrap().detail));
        let usb = detail
            .lines()
            .find_map(|line| line.trim_start().strip_prefix("USB "));
        assert_eq!(usb.map(str::trim_start), connection);
    }
}

#[test]
fn inactive_sharing_is_only_shown_in_details_for_a_supported_port() {
    let mut state = state();
    let hub = &state.hubs[3];
    let port = &hub.ports[0];
    let screen = screen(100);
    let details = |state: &State| port::show(state, hub, port, &screen);
    assert!(!details(&state).contains("Internet Sharing"));
    let shared = &mut state.sharing.as_mut().unwrap().ports[0];
    shared.hub.clone_from(&hub.serial);
    shared.port = port.number;
    shared.problem = None;
    shared.active = false;
    assert!(details(&state).contains("Inactive"));
    assert!(!status::view(&state, &screen).contains("Inactive"));
}

#[test]
fn status_retains_the_outcome_and_the_specific_reason() {
    let state = state();
    let hub = &state.hubs[0];
    let keyboard = &hub.ports[1];
    let details = |port| port::show(&state, hub, port, &screen(100));
    assert!(!details(keyboard).contains("Revive"));
    assert!(details(&hub.ports[4]).contains("Off · Overcurrent"));
    let job = &state.jobs[0];
    let mut restored = hub.ports[0].clone();
    restored.mode = Some(iasis_api::DeviceMode::Booted);
    restored.job = Some(job.id);
    restored.status = iasis_api::PortStatus::Finished {
        kind: iasis_api::JobKind::AdvanceSetup,
    };
    restored.operations = job.run.operations();
    let text = details(&restored);
    assert!(text.contains("Advance Setup"));
    assert_eq!(
        text.matches("The device does not support the requested region")
            .count(),
        1
    );
    let hub = &state.hubs[1];
    let prompt = port::show(&state, hub, &hub.ports[4], &screen(100));
    assert_eq!(
        prompt
            .matches("Invalid Profile (MCProfileErrorDomain 1000)")
            .count(),
        1
    );
}

#[test]
fn a_fault_does_not_hide_the_job_or_its_internet_connection() {
    let mut state = state();
    let hub = &mut state.hubs[0];
    let port = &mut hub.ports[0];
    port.status = iasis_api::PortStatus::Fault;
    port.fault = Some("Overcurrent".into());
    let sharing = &mut state.sharing.as_mut().unwrap().ports[0];
    sharing.hub.clone_from(&hub.serial);
    sharing.port = port.number;
    sharing.problem = None;
    let hub = &state.hubs[0];
    let details = port::show(&state, hub, &hub.ports[0], &screen(100));
    assert!(details.contains("Overcurrent") && details.contains("iasis jobs 3"));
    assert!(details.contains("Sharing"));
    let job = state.jobs.iter().find(|job| job.id == 3).unwrap();
    let details = jobs::detail(&state, job, &screen(100));
    assert!(details.contains("Overcurrent") && details.contains("Uploading image 42%"));
}

#[test]
fn narrow_hub_lists_preserve_the_update_command() {
    let state = state();
    let list = hub::list(&state, &screen(80));
    assert!(list.contains(r#"iasis hub update "Bench A""#));
}

#[test]
fn a_matching_ipados_build_is_not_proof_the_image_is_stored() {
    let mut images = state().images;
    let ipad = &mut images.images[1];
    ipad.ready = true;
    ipad.error = None;
    images.fetch = None;
    let id = ipad.id.clone();
    let mut releases = [iasis_api::Release {
        image: Some("a".repeat(64)),
        os: ipad.os.clone(),
        version: ipad.version.clone(),
        build: ipad.build.clone(),
        bytes: ipad.bytes,
    }];
    assert!(!images::releases_view(&releases, &images, &screen(100)).contains("Ready"));
    releases[0].image = Some(id);
    assert!(images::releases_view(&releases, &images, &screen(100)).contains("Ready"));
}

#[test]
fn image_details_track_the_download() {
    let images = state().images;
    let fetch = images.fetch.as_ref().unwrap();
    let image = images
        .images
        .iter()
        .find(|image| image.id == fetch.id)
        .unwrap();
    let details = images::show(&images, image, &screen(100));
    assert!(details.contains("12%") && details.contains("1.0 GB") && details.contains("8.0 GB"));
}

#[test]
fn supervision_shows_the_fingerprint_without_dumping_the_certificate() {
    let identity = state().supervision;
    let text = settings::view_supervision(&identity);
    assert!(text.contains(identity.fingerprint.as_deref().unwrap()));
    assert!(!text.contains(identity.certificate.as_deref().unwrap()));
}

#[test]
fn restore_plan() {
    let state = state();
    let mut plan = fixture::<Vec<Reply>>("replies.json")
        .into_iter()
        .find_map(|reply| match reply {
            Reply::Plan(plan) => Some(plan),
            _ => None,
        })
        .unwrap();
    let mut options = actions::resolve(&state.restore_settings, RestoreOptions::default());
    let stored = actions::plan(&state, &plan, &options, false);
    let latest = actions::plan(&state, &plan, &options, true);
    assert!(stored.starts_with("Skipped port 5. The device disconnected.\nRestore will erase:"));
    assert!(stored.contains("26A100") && stored.contains("--latest"));
    assert!(latest.contains("26B131") && !latest.contains("26A100"));
    assert!(!stored.contains("en-AU") && !latest.contains("en-AU"));

    options.shutdown_macs = Some(true);
    let mut mobile = plan.devices[0].clone();
    let offer = mobile.offer.as_mut().unwrap();
    offer.held.as_mut().unwrap().os = "iPadOS".into();
    let first = plan.devices.remove(0);
    plan.devices = vec![mobile];
    plan.skipped.clear();
    let text = actions::plan(&state, &plan, &options, false);
    assert!(text.starts_with("Restore will erase:"));
    assert!(text.contains("en-AU"));
    assert!(!text.contains("shut down"));
    plan.devices.push(first);
    let text = actions::plan(&state, &plan, &options, false);
    assert!(text.contains("shut down") && text.contains("en-AU"));
}

#[test]
fn diagnostics_include_usb_paths_and_identity() {
    let state = state();
    let Reply::Diagnostics(diagnostics) = fixture::<Reply>("diagnostics.json") else {
        panic!("diagnostics");
    };
    let text = diagnostics::view(&state.hubs[0], &diagnostics);
    assert!(text.contains("05ac:1227") && text.contains("00100000a5150007"));
    assert!(text.contains("1-2.1") && text.contains("1-3.1"));
}
