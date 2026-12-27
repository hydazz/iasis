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
            // Switching ports can cancel a voltage subscription before it writes a request.
            if BufReader::new(&stream).read_line(&mut line).unwrap() == 0 {
                continue;
            }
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
    state.hubs[0].presets.clone_from(&contract.hubs[0].presets);
    state.hubs[0].update.clone_from(&contract.hubs[0].update);
    let hub = contract
        .hubs
        .into_iter()
        .find(|hub| hub.serial == "A0000000A5150012")
        .unwrap();
    state.hubs.push(hub);
    state.hubs[1].ports[1].power_cycle = true;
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

    // A transient error retries the inline reader without another state change.
    let (timeline, stream) = next();
    let hub = "A0000000A5150012";
    assert_eq!(
        timeline,
        json!({"op":"timeline", "hub":hub, "port":2, "samples":false})
    );
    reply(&stream, json!({"error":"Temporary failure"}));
    let (retry, live) = next();
    assert_eq!(retry, timeline);
    reply(&live, json!({"timeline":{"average_mv":11210,"samples":[]}}));
    wait(|| {
        find(window, &|row: &adw::ActionRow| {
            row.subtitle().as_deref() == Some("11.21 V")
        })
    });

    mode.set_active(1);
    let voltage = find(window, &|row: &adw::SpinRow| row.title() == "Voltage (V)").unwrap();
    let button = |title: &str| find(window, &|row: &adw::ButtonRow| row.title() == title).unwrap();
    let power_button = |title: &str| {
        find(window, &|button: &gtk::Button| {
            button.is_visible() && button.label().as_deref() == Some(title)
        })
    };
    power_button("Cycle Power").unwrap().emit_clicked();
    let (cycle, stream) = next();
    assert_eq!(
        cycle,
        json!({"op":"power_cycle","hubs":[{
            "hub":hub, "session":1, "targets":[{"port":2,"generation":7}]
        }]})
    );
    reply(&stream, json!("ok"));
    assert_eq!(voltage.value(), 12.0);
    assert_eq!(voltage.adjustment().step_increment(), 0.1);
    voltage.set_value(20.0);
    let mut reading = state.clone();
    reading.hubs[1].ports[1].measured_mw = Some(8100);
    app.receive(Event::State(Box::new(reading)));
    assert_eq!(voltage.value(), 20.0);
    button("Apply").emit_activate();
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
    assert_eq!(voltage.value(), 12.0);
    failure.force_close();
    wait(|| alert().is_none().then_some(()));

    app.window.window.close();
    assert!(!app.window.window.is_visible());
    let off = &mut state.hubs[1].ports[1];
    off.enabled = false;
    off.power_cycle = false;
    off.feed = Supply::Off;
    off.occupied = false;
    off.status = PortStatus::Off;
    off.power = None;
    off.reserved_mw = 0;
    reply(&watch, json!({"state":state}));
    let turn_on = wait(|| power_button("Turn Power On"));
    assert!(power_button("Cycle Power").is_none());
    voltage.set_value(19.0);
    button("Apply").emit_activate();
    let (edit, stream) = next();
    assert_eq!(
        edit,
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
    turn_on.emit_clicked();
    let (on, stream) = next();
    assert_eq!(
        on,
        json!({
            "op":"power", "hub":hub, "port":2,"on":true,
            "supply":{"millivolts":19000,"milliamps":1500}
        })
    );
    reply(&stream, json!("ok"));
    voltage.set_value(15.0);
    second.open_device(&list[3].id());
    assert!(!voltage.is_visible());
    let policy = find(window, &|row: &adw::ComboRow| row.title() == "Policy").unwrap();
    policy.set_selected(3);
    assert_eq!(voltage.value(), 5.0);
    voltage.set_text("5.03");
    assert!(!button("Apply").is_sensitive());
    voltage.set_text("5.02");
    assert!(button("Apply").is_sensitive());
    button("Apply").emit_activate();
    let confirm = wait(alert);
    let mut reconnected = state.clone();
    reconnected.hubs[0].session = Some(78);
    app.receive(Event::State(Box::new(reconnected)));
    assert_ne!(policy.selected(), 3);
    assert_eq!(voltage.text().replace(',', "."), "5.00");
    // Even accepting the old dialog must leave the next request to the next command.
    find(&confirm, &|button: &gtk::Button| {
        button.label().as_deref() == Some("_Apply")
    })
    .unwrap()
    .emit_clicked();
    wait(|| alert().is_none().then_some(()));
    app.receive(Event::State(Box::new(state.clone())));
    mode.set_active(0);
    window.lookup_action("edit-label").unwrap().activate(None);
    let label = wait(alert);
    assert!(label.heading().unwrap().ends_with('4'));
    label.force_close();
    wait(|| alert().is_none().then_some(()));
    assert!(!app.window.window.is_visible());

    second.open_device(&list[1].id());
    let rows = find(window, &|list: &gtk::ListBox| {
        list.has_css_class("navigation-sidebar")
    })
    .unwrap();
    // Port 1 is empty. Port 2 is already in DFU but can still be restarted.
    rows.select_row(Some(&rows.row_at_index(0).unwrap()));
    rows.select_row(Some(&rows.row_at_index(3).unwrap()));
    for (name, targets) in [
        (
            "dfu",
            json!([{"port":4,"generation":4,"ecid":"00020000a5150009"}]),
        ),
        (
            "restart",
            json!([
                {"port":2,"generation":2,"ecid":"00100000a5150007"},
                {"port":4,"generation":4,"ecid":"00020000a5150009"}
            ]),
        ),
    ] {
        window.lookup_action(name).unwrap().activate(None);
        let (request, stream) = next();
        assert_eq!(
            request,
            json!({"op":name,"hubs":[{
                "hub":"80000000A515000F", "session":77, "targets":targets
            }]})
        );
        reply(&stream, json!("ok"));
    }

    // The selection stays put as a Mac leaves USB and returns. Commands
    // follow the current generation even if their counts haven't changed.
    let summary = find(window, &|label: &gtk::Label| {
        label.label() == "3 Ports Selected"
    })
    .unwrap();
    let mut restarting = state.clone();
    restarting.hubs[0].ports[1].occupied = false;
    restarting.hubs[0].ports[1].status = PortStatus::Restarting;
    app.receive(Event::State(Box::new(restarting)));
    assert!(summary.is_mapped());
    assert_eq!(rows.selected_rows().len(), 3);
    assert!(!window.lookup_action("restart").unwrap().is_enabled());
    let mut returned = state.clone();
    returned.hubs[0].ports[1].generation = 9;
    returned.hubs[0].session = Some(78);
    app.receive(Event::State(Box::new(returned)));
    assert!(summary.is_mapped());
    assert_eq!(rows.selected_rows().len(), 3);
    window.lookup_action("restart").unwrap().activate(None);
    let (request, stream) = next();
    assert_eq!(request["hubs"][0]["session"], 78);
    assert_eq!(request["hubs"][0]["targets"][0]["generation"], 9);
    reply(&stream, json!("ok"));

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
    let replies: Vec<Value> =
        serde_json::from_str(include_str!("../../../../crates/api/fixtures/replies.json")).unwrap();
    let plan = replies
        .into_iter()
        .find(|reply| reply.get("plan").is_some())
        .unwrap();
    reply(&stream, plan);
    let software = wait(|| alert().filter(|dialog| dialog != &preparing));
    assert!(software.has_response("local"));
    assert!(!software.has_response("restore"));
    find(&software, &|button: &gtk::Button| {
        button.label().as_deref() == Some("Prefer Latest")
    })
    .unwrap()
    .emit_clicked();
    let confirmation = wait(|| alert().filter(|dialog| dialog != &software));
    assert!(confirmation.heading().unwrap().contains("2 devices"));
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

    // The hub header only reveals details. Confirm the exact offer in the originating window.
    find(window, &|b: &gtk::Button| {
        b.tooltip_text().as_deref() == Some("Hub Details")
    })
    .unwrap()
    .emit_clicked();
    assert!(second.selected().is_empty());
    assert!(alert().is_none());
    let update = |dialog: &adw::AlertDialog| {
        find(dialog, &|b: &gtk::Button| {
            b.label().as_deref() == Some("Update")
        })
        .unwrap()
        .emit_clicked();
    };
    button("Update IasisOS…").emit_activate();
    let first = wait(alert);
    assert!(first.heading().unwrap().contains("0.2.0"));
    state.hubs[0].update.as_mut().unwrap().version = "0.3.0".into();
    app.receive(Event::State(Box::new(state.clone())));
    update(&first);
    wait(|| alert().filter(|dialog| dialog != &first)).force_close();
    wait(|| alert().is_none().then_some(()));
    assert!(rx.try_recv().is_err());
    button("Update IasisOS…").emit_activate();
    let second_offer = wait(alert);
    update(&second_offer);
    let (request, stream) = next();
    assert_eq!(
        request,
        json!({"op":"update","hub":"80000000A515000F","bytes":null})
    );
    reply(&stream, json!("ok"));

    // A new reading and a change to the applied preset don't end a rename.
    let name = find(window, &|name: &gtk::EditableLabel| {
        name.text() == "Restore"
    })
    .unwrap();
    name.start_editing();
    name.set_text("Workshop");
    state.hubs[0].ports[0].measured_mw = Some(2800);
    state.hubs[0].presets[1].active = false;
    app.receive(Event::State(Box::new(state.clone())));
    assert!(name.is_editing() && name.root().is_some());
    assert_eq!(name.text(), "Workshop");
    name.stop_editing(false);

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

    app.open_images();
    let images = app.images.borrow().upgrade().unwrap();
    let add = find(&images.dialog, &|_: &gtk::MenuButton| true).unwrap();
    gtk::prelude::WidgetExt::activate_action(&add, "images.download", None).unwrap();
    let (request, stream) = next();
    assert_eq!(request, json!({"op":"catalog"}));
    reply(
        &stream,
        json!({"catalog":[
            {"ambiguous":false,"name":"iPad","identifier":"iPad14,3"},
            {"ambiguous":false,"name":"MacBook Air","identifier":"Mac14,2"}
        ]}),
    );
    let picker = images
        .dialog
        .root()
        .unwrap()
        .property::<adw::Dialog>("visible-dialog");
    let first = wait(|| find(&picker, &|row: &adw::ActionRow| row.title() == "iPad"));
    let mac = find(&picker, &|row: &adw::ActionRow| {
        row.title() == "MacBook Air"
    })
    .unwrap();
    let search = find(&picker, &|_: &gtk::SearchEntry| true).unwrap();
    search.set_text("mac14");
    wait(|| (!first.is_child_visible()).then_some(()));
    assert!(first.root().is_some() && mac.is_child_visible());
    gtk::prelude::WidgetExt::activate(&mac);
    let (request, _) = next();
    assert_eq!(request, json!({"op":"releases", "model":"Mac14,2"}));
}
