//! Exercise the actual window callbacks against a private agent socket.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use super::*;
use crate::{fixtures, model};
use iasis_api::{PortStatus, Supply};
use serde_json::{Value, json};

fn wait<T>(mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for GTK");
        glib::MainContext::default().iteration(false);
        thread::sleep(Duration::from_millis(2));
    }
}

fn find<T: IsA<gtk::Widget>>(
    root: &impl IsA<gtk::Widget>,
    matches: &impl Fn(&T) -> bool,
) -> Option<T> {
    let mut next = root.first_child();
    while let Some(child) = next {
        if let Some(widget) = child.clone().downcast::<T>().ok().filter(matches) {
            return Some(widget);
        }
        if let Some(widget) = find(&child, matches) {
            return Some(widget);
        }
        next = child.next_sibling();
    }
    None
}

fn reply(mut stream: &UnixStream, reply: Value) {
    writeln!(stream, "{reply}").unwrap();
}

#[test]
fn actions_use_their_own_window() {
    // Give this GTK instance its own agent and tray without mutating the test runner's environment.
    if std::env::var_os("IASIS_TEST_WINDOW").is_none() {
        let home = tempfile::tempdir().unwrap();
        let status = Command::new("dbus-run-session")
            .arg("--")
            .arg(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(thread::current().name().unwrap())
            .env("IASIS_HOME", home.path())
            .env("IASIS_TEST_WINDOW", "1")
            .env("G_DEBUG", "fatal-warnings")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }

    let home = PathBuf::from(std::env::var_os("IASIS_HOME").unwrap());
    let listener = UnixListener::bind(home.join("agent.sock")).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            tx.send((request, stream)).unwrap();
        }
    });
    let next = || wait(|| rx.try_recv().ok());
    let application = adw::Application::builder()
        .application_id(crate::APP_ID)
        .build();
    application.register(gio::Cancellable::NONE).unwrap();
    gtk::Settings::default()
        .unwrap()
        .set_gtk_enable_animations(false);
    let app = App::new(&application);
    crate::add_actions(&app);
    let (request, watch) = next();
    assert_eq!(request, json!({"op":"watch"}));
    let mut state = fixtures::state();
    state.hubs[0].serial = "80000000A515000F".into();
    for job in &mut state.jobs {
        job.hub.clone_from(&state.hubs[0].serial);
    }
    let contract: State =
        serde_json::from_str(include_str!("../../../../crates/api/fixtures/state.json")).unwrap();
    let hub = contract
        .hubs
        .into_iter()
        .find(|hub| hub.serial == "A0000000A5150012")
        .unwrap();
    state.hubs.push(hub);
    let list = model::devices(&state);
    reply(&watch, json!({"state":state}));
    wait(|| app.state().as_ref().map(|_| ()));
    app.window.present();
    app.window.open_device(&list[0].id());
    app.new_window();
    let second = app.additional.borrow()[0].clone();
    let window = &second.window;
    second.open_device(&list[6].id());
    let mode = find(window, &|_: &adw::ToggleGroup| true).unwrap();
    mode.set_active(1);

    // A transient error retries the inline reader without another state change.
    let (timeline, stream) = next();
    let hub = "A0000000A5150012";
    assert_eq!(timeline, json!({"op":"timeline", "hub":hub, "port":2}));
    reply(&stream, json!({"error":"Temporary failure"}));
    let (retry, live) = next();
    assert_eq!(retry, timeline);
    reply(&live, json!({"timeline":{"average_mv":11210,"samples":[]}}));
    wait(|| {
        find(window, &|row: &adw::ActionRow| {
            row.subtitle().as_deref() == Some("11.21 V")
        })
    });

    let voltage = find(window, &|row: &adw::EntryRow| row.title() == "Voltage (V)").unwrap();
    let button = |title: &str| find(window, &|row: &adw::ButtonRow| row.title() == title).unwrap();
    assert_eq!(voltage.text(), "12");
    voltage.set_text("20");
    button("Apply 20 V to Port 2").emit_activate();
    let (edit, stream) = next();
    assert_eq!(
        edit,
        json!({
            "op":"set_power_policy", "hub":hub, "ports":[2],
            "policy":{"mode":"supply","millivolts":20000,"milliamps":1500}
        })
    );
    reply(&stream, json!({"error":"Rejected"}));
    let alert = || window.visible_dialog().and_downcast::<adw::AlertDialog>();
    let failure = wait(alert);
    assert!(app.window.window.visible_dialog().is_none());
    assert_eq!(voltage.text(), "12");
    failure.force_close();
    wait(|| alert().is_none().then_some(()));

    app.window.window.close();
    assert!(!app.window.window.is_visible());
    let off = &mut state.hubs[1].ports[1];
    off.enabled = false;
    off.feed = Supply::Off;
    off.occupied = false;
    off.status = PortStatus::Off;
    off.power = None;
    off.reserved_mw = 0;
    reply(&watch, json!({"state":state}));
    wait(|| {
        find(window, &|row: &adw::ButtonRow| {
            row.title() == "Turn Power On (12 V)"
        })
    });
    voltage.set_text("19");
    button("Save 19 V for Port 2").emit_activate();
    let (save, stream) = next();
    assert_eq!(
        save,
        json!({
            "op":"set_power_policy", "hub":hub, "ports":[2],
            "policy":{"mode":"supply","millivolts":19000,"milliamps":1500}
        })
    );
    reply(&stream, json!("ok"));
    state.hubs[1].ports[1].power_policy = iasis_api::PowerPolicy::Supply(iasis_api::Setpoint {
        millivolts: 19000,
        milliamps: 1500,
    });
    app.receive(Event::State(Box::new(state.clone())));
    button("Turn Power On (19 V)").emit_activate();
    let (on, stream) = next();
    assert_eq!(
        on,
        json!({
            "op":"power", "hub":hub, "port":2,"on":true,
            "supply":{"millivolts":19000,"milliamps":1500}
        })
    );
    reply(&stream, json!("ok"));
    voltage.set_text("15");
    second.open_device(&list[3].id());
    assert!(voltage.text().is_empty());
    mode.set_active(0);
    window.lookup_action("edit-label").unwrap().activate(None);
    let label = wait(alert);
    assert_eq!(label.heading().as_deref(), Some("Label for Port 4"));
    label.force_close();
    wait(|| alert().is_none().then_some(()));
    assert!(!app.window.window.is_visible());

    // Match the 2 ports and device identities in the agent's example plan.
    let ports = &mut state.hubs[0].ports;
    ports[1].restore = true;
    ports[1].ecid = Some("00020000a5150009".into());
    ports[2].restore = true;
    ports[2].ecid = Some("00100000a5150007".into());
    ports[2].job = None;
    ports[2].operations.clear();
    ports[2].status = PortStatus::Idle;
    app.receive(Event::State(Box::new(state.clone())));
    second.open_device(&list[1].id());
    let rows = find(window, &|list: &gtk::ListBox| {
        list.has_css_class("navigation-sidebar")
    })
    .unwrap();
    rows.select_row(Some(&rows.row_at_index(2).unwrap()));
    window.lookup_action("restore").unwrap().activate(None);
    let (request, stream) = next();
    assert_eq!(request["op"], "plan");
    assert_eq!(request["operation"], "restore");
    assert!(request.get("options").is_none());
    let targets = &request["hubs"][0]["targets"];
    assert_eq!(targets[0]["port"], 2);
    assert_eq!(targets[1]["port"], 3);
    reply(&stream, json!({"preparing":"Preparing a device"}));
    let preparing = wait(alert);
    assert_eq!(preparing.heading().as_deref(), Some("Preparing Devices…"));
    let replies: Vec<Value> =
        serde_json::from_str(include_str!("../../../../crates/api/fixtures/replies.json")).unwrap();
    let plan = replies
        .into_iter()
        .find(|reply| reply.get("plan").is_some())
        .unwrap();
    reply(&stream, plan);
    let software = wait(|| alert().filter(|dialog| dialog != &preparing));
    assert!(software.heading().unwrap().contains("software"));
    assert!(software.has_response("local"));
    assert!(!software.has_response("restore"));
    find(&software, &|button: &gtk::Button| {
        button.label().as_deref() == Some("Prefer Latest")
    })
    .unwrap()
    .emit_clicked();
    let confirmation = wait(|| alert().filter(|dialog| dialog != &software));
    assert!(confirmation.heading().unwrap().contains("2 devices"));
    assert_eq!(confirmation.body(), RestoreConfirmation::MESSAGE);
    assert!(confirmation.extra_child().is_none());
    assert!(!app.window.window.is_visible());
    find(&confirmation, &|button: &gtk::Button| {
        button.label().as_deref() == Some("Restore")
    })
    .unwrap()
    .emit_clicked();
    let (actual, stream) = next();
    let requests: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../crates/api/fixtures/requests.json"
    ))
    .unwrap();
    let expected = requests
        .into_iter()
        .find(|request| request["op"] == "restore")
        .unwrap();
    assert_eq!(actual, expected);
    reply(&stream, json!({"submission":{"jobs":{},"skipped":{}}}));

    // The agent can withdraw permission before anything else in the run changes.
    state.jobs[0].can_cancel = true;
    state.jobs[0].operations[0].status = "Waiting for Image".into();
    state.jobs[0].run.steps[0].state = iasis_api::StepState::Pending;
    state.jobs[0].run.steps[0].progress = None;
    app.receive(Event::State(Box::new(state.clone())));
    app.show_activity(Some(1));
    let activity = app.activity.borrow().upgrade().unwrap();
    let cancel = find(&activity.window, &|b: &gtk::Button| {
        b.label().as_deref() == Some("Cancel Job")
    })
    .unwrap();
    assert!(cancel.get_visible());
    cancel.emit_clicked();
    let (action, stream) = next();
    assert_eq!(action, json!({"op":"cancel_job", "id":1}));
    reply(&stream, json!("ok"));
    state.jobs[0].can_cancel = false;
    app.receive(Event::State(Box::new(state)));
    assert!(!cancel.get_visible());
}
