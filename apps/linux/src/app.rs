//! What the windows and the tray share: the agent's state and the flows that ask before
//! acting.

use std::{
    cell::{Cell, Ref, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
};

use adw::prelude::*;
use gtk::{gio, glib};
use iasis_api::{Hazard, Operation, Reply, Request, Selection, State};

use crate::{
    activity::Activity,
    agent::{self, Event, Failure},
    images::Images,
    lights,
    model::{Device, RestoreConfirmation, hub_devices},
    preferences::Preferences,
    row::limit_to_hub_text,
    tray::{self, Command},
    window::Window,
};

pub fn add_action(group: &gio::SimpleActionGroup, name: &str, run: impl Fn() + 'static) {
    let action = gio::SimpleAction::new(name, None);
    action.connect_activate(move |_, _| run());
    group.add_action(&action);
}

/// An image on its way into the agent's store.
#[derive(Clone, Debug, PartialEq)]
pub struct Importing {
    pub name: String,
    pub bytes: u64,
    pub sent: u64,
}

pub struct App {
    pub application: adw::Application,
    pub window: Rc<Window>,
    additional: RefCell<Vec<Rc<Window>>>,
    state: RefCell<Option<State>>,
    problem: RefCell<Option<String>>,
    importing: RefCell<Option<Importing>>,
    /// A restore prompt is open, or its plan is on the way.
    prompting: Cell<bool>,
    tray: Option<tray::Indicator>,
    preferences: RefCell<Weak<Preferences>>,
    images: RefCell<Weak<Images>>,
    activity: RefCell<Weak<Activity>>,
    /// Whether Activity shows its details pane, kept while the window is closed.
    pub activity_details: Cell<bool>,
    lights: glib::WeakRef<adw::Window>,
    /// Start the replaced program once this one has quit, in the background when its window
    /// was not showing.
    pub restart: Cell<Option<bool>>,
}

impl App {
    pub fn new(application: &adw::Application) -> Rc<Self> {
        let (sender, commands) = async_channel::unbounded();
        let tray = tray::spawn(sender);
        let this = Rc::new_cyclic(|owner: &Weak<Self>| Self {
            application: application.clone(),
            window: Window::new(application, owner.clone()),
            additional: RefCell::default(),
            state: RefCell::default(),
            problem: RefCell::default(),
            importing: RefCell::default(),
            prompting: Cell::new(false),
            tray,
            preferences: RefCell::default(),
            images: RefCell::default(),
            activity: RefCell::default(),
            activity_details: Cell::new(true),
            lights: glib::WeakRef::new(),
            restart: Cell::new(None),
        });
        // Closing the window leaves Iasis in the tray while the desktop runs one, and otherwise
        // quits.
        let weak = Rc::downgrade(&this);
        this.window.window.connect_close_request(move |window| {
            window.set_visible(false);
            if let Some(this) = weak.upgrade()
                && !this.in_tray()
                && this.additional.borrow().is_empty()
            {
                this.application.quit();
            }
            glib::Propagation::Stop
        });
        this.refresh(None);

        let events = agent::follow();
        let weak = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            while let Ok(event) = events.recv().await {
                let Some(this) = weak.upgrade() else { break };
                this.receive(event);
            }
        });
        let weak = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            while let Ok(command) = commands.recv().await {
                let Some(this) = weak.upgrade() else { break };
                this.command(command);
            }
        });
        let weak = Rc::downgrade(&this);
        glib::timeout_add_seconds_local(1, move || {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if this.window.window.is_visible() {
                this.window.tick();
            }
            for window in this.additional.borrow().iter() {
                window.tick();
            }
            if let Some(images) = this.images.borrow().upgrade() {
                images.tick();
            }
            glib::ControlFlow::Continue
        });
        this
    }

    fn in_tray(&self) -> bool {
        self.tray.is_some()
            && self
                .application
                .dbus_connection()
                .is_some_and(|bus| tray::watcher_running(&bus))
    }

    pub fn state(&self) -> Ref<'_, Option<State>> {
        self.state.borrow()
    }

    pub fn problem(&self) -> Option<String> {
        self.problem.borrow().clone()
    }

    fn receive(&self, event: Event) {
        // A package upgrade replaced this program. The agent it restarts may already speak a
        // contract this one can't read, so any word from the agent hands over to the new one.
        if crate::replaced() {
            self.restart.set(Some(!self.window.window.is_visible()));
            self.application.quit();
            return;
        }
        let previous = match event {
            Event::State(state) => {
                self.problem.take();
                self.state.replace(Some(*state))
            }
            // The agent thread retries each second while the agent is away.
            Event::Problem(problem) if self.problem.borrow().as_ref() == Some(&problem) => return,
            Event::Problem(problem) => {
                *self.problem.borrow_mut() = Some(problem);
                self.state.take()
            }
        };
        self.refresh(previous.as_ref());
    }

    pub fn new_window(self: &Rc<Self>) {
        let window = Window::new(&self.application, Rc::downgrade(self));
        let owner = Rc::downgrade(self);
        window.window.connect_close_request(move |closing| {
            if let Some(app) = owner.upgrade() {
                app.additional.borrow_mut().retain(|w| w.window != *closing);
                if !app.in_tray()
                    && !app.window.window.is_visible()
                    && app.additional.borrow().is_empty()
                {
                    app.application.quit();
                }
            }
            glib::Propagation::Proceed
        });
        window.show(&self.state().as_ref().map(hub_devices).unwrap_or_default());
        window.present();
        self.additional.borrow_mut().push(window);
    }

    // Reconnects and rejected edits force the controls back to the agent's values.
    fn refresh(&self, previous: Option<&State>) {
        let state = self.state();
        let groups = state.as_ref().map(hub_devices).unwrap_or_default();
        self.window.show(&groups);
        for window in self.additional.borrow().iter() {
            window.show(&groups);
        }
        let before = previous.zip(state.as_ref());
        if let Some(preferences) = self.preferences.borrow().upgrade()
            && before.is_none_or(|(a, b)| {
                a.restore_settings != b.restore_settings
                    || a.sharing != b.sharing
                    || a.supervision != b.supervision
            })
        {
            preferences.show();
        }
        if before.is_none_or(|(a, b)| a.images != b.images) {
            self.refresh_images();
        }
        if let Some(activity) = self.activity.borrow().upgrade()
            && before.is_none_or(|(a, b)| {
                a.jobs != b.jobs
                    || a.hubs
                        .iter()
                        .map(|h| (&h.serial, &h.title))
                        .ne(b.hubs.iter().map(|h| (&h.serial, &h.title)))
            })
        {
            activity.show();
        }
        if let Some(tray) = &self.tray {
            tray.show(state.as_ref(), &groups);
        }
    }

    fn refresh_images(&self) {
        if let Some(images) = self.images.borrow().upgrade() {
            images.show();
        }
    }

    /// App-wide actions use the active window. A window action supplies its own parent.
    fn parent(&self) -> gtk::Window {
        self.application
            .active_window()
            .filter(|window| window.is_visible())
            .unwrap_or_else(|| self.window.window.clone().upcast())
    }

    pub fn perform(self: &Rc<Self>, request: Request) {
        self.perform_in(&self.parent(), request);
    }

    pub fn perform_in(self: &Rc<Self>, parent: &impl IsA<gtk::Window>, request: Request) {
        let this = self.clone();
        let parent = parent.as_ref().clone();
        glib::spawn_future_local(async move {
            this.send_in(&parent, request).await;
        });
    }

    /// Sends a change a control shows. If the agent refuses it, the controls show the agent's
    /// state again.
    pub fn change(self: &Rc<Self>, request: Request) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            if !this.send(request).await {
                this.refresh(None);
            }
        });
    }

    /// Sends one request, and says whether the agent took it.
    pub async fn send(&self, request: Request) -> bool {
        self.send_in(&self.parent(), request).await
    }

    pub async fn send_in(&self, parent: &impl IsA<gtk::Window>, request: Request) -> bool {
        match agent::perform(request).await {
            Ok(()) => true,
            Err(failure) => {
                self.alert_in(parent.as_ref(), failure);
                false
            }
        }
    }

    /// Prepare the selection and ask for confirmation before erasing.
    pub fn begin(
        self: &Rc<Self>,
        parent: &adw::ApplicationWindow,
        operation: Operation,
        restore: Option<Vec<Selection>>,
    ) {
        let Some(restore) = restore else { return };
        if self.state().is_none() || self.prompting.replace(true) {
            return;
        }
        let parent = parent.clone();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let result = prepare(&parent, operation, restore).await;
            this.prompting.set(false);
            match result {
                Ok(Some(request)) => this.perform_in(&parent, request),
                Ok(None) => {}
                Err(failure) => this.alert_in(parent.upcast_ref(), failure),
            }
        });
    }

    /// Asks before an action that can damage what's connected, unless the user chose not to be
    /// asked. The CLI shares that choice.
    pub async fn confirm(
        &self,
        parent: &adw::ApplicationWindow,
        hazard: Hazard,
        title: &str,
        action: &str,
    ) -> bool {
        let Some(confirmation) = self
            .state()
            .as_ref()
            .map(|state| state.confirmations.of(hazard).clone())
        else {
            return false;
        };
        if !confirmation.ask {
            return true;
        }
        let dialog = adw::AlertDialog::new(Some(title), Some(&confirmation.message));
        dialog.add_responses(&[("cancel", "_Cancel"), ("confirm", action)]);
        dialog.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
        let remember = gtk::CheckButton::with_mnemonic("_Remember this choice");
        remember.set_halign(gtk::Align::Center);
        dialog.set_extra_child(Some(&remember));
        if choose(parent, dialog).await != "confirm" {
            return false;
        }
        if remember.is_active() {
            self.send_in(parent, Request::SetConfirmation { hazard, ask: false })
                .await;
        }
        true
    }

    pub fn edit_label(self: &Rc<Self>, parent: &adw::ApplicationWindow, device: &Device) {
        let dialog = adw::AlertDialog::new(
            Some(&format!("Label for Port {}", device.port.number.number())),
            None,
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("save", "Save")]);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        let entry = gtk::Entry::builder()
            .text(device.port.label.as_deref().unwrap_or_default())
            .activates_default(true)
            .build();
        limit_to_hub_text(&entry);
        dialog.set_extra_child(Some(&entry));
        let (this, id, parent) = (self.clone(), device.id(), parent.clone());
        glib::spawn_future_local(async move {
            if choose(&parent, dialog).await == "save" {
                this.perform_in(
                    &parent,
                    Request::SetPortLabel {
                        hub: id.hub,
                        port: id.port,
                        label: entry.text().into(),
                    },
                );
            }
        });
    }

    fn update_offer(&self, serial: &str) -> Option<(String, String)> {
        let state = self.state();
        let state = state.as_ref()?;
        if state.updating_hubs.iter().any(|id| id == serial) {
            return None;
        }
        let hub = state.hubs.iter().find(|hub| hub.serial == serial)?;
        Some((hub.title.clone(), hub.update.as_ref()?.version.clone()))
    }

    pub fn update_firmware(self: &Rc<Self>, parent: &adw::ApplicationWindow, serial: &str) {
        let Some((title, version)) = self.update_offer(serial) else {
            return;
        };
        // Keep long hub names together in the narrow alert at larger text sizes.
        let separator = if title.chars().count() > 12 {
            "\n"
        } else {
            " "
        };
        let dialog = adw::AlertDialog::new(
            Some(&format!("Update{separator}{title}\nto IasisOS {version}?")),
            Some("Updating this hub will disconnect all devices and restart the hub."),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("update", "Update")]);
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some("cancel"));
        dialog.set_response_appearance("update", adw::ResponseAppearance::Suggested);
        let (app, parent, hub) = (self.clone(), parent.clone(), serial.to_owned());
        glib::spawn_future_local(async move {
            if choose(&parent, dialog).await != "update" {
                return;
            }
            if app
                .update_offer(&hub)
                .is_none_or(|(_, offered)| offered != version)
            {
                app.alert_in(
                    parent.upcast_ref(),
                    Failure {
                        title: "Update Unavailable",
                        message: format!("IasisOS {version} is no longer available for {title}."),
                    },
                );
                return;
            }
            app.send_in(&parent, Request::Update { hub, bytes: None })
                .await;
        });
    }

    pub fn importing(&self) -> Option<Importing> {
        self.importing.borrow().clone()
    }

    pub async fn import_images(self: &Rc<Self>, paths: Vec<PathBuf>) {
        if self.importing.borrow().is_some() {
            return;
        }
        for path in paths {
            let metadata = match std::fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    return self.alert(Failure {
                        title: "Import Failed",
                        message: format!("Iasis can't read {}. {error}", path.display()),
                    });
                }
            };
            *self.importing.borrow_mut() = Some(Importing {
                name: path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                bytes: metadata.len(),
                sent: 0,
            });
            self.refresh_images();
            let (progress, sent) = async_channel::unbounded();
            let weak = Rc::downgrade(self);
            let updates = glib::spawn_future_local(async move {
                while let Ok(done) = sent.recv().await {
                    let Some(this) = weak.upgrade() else { return };
                    if let Some(importing) = this.importing.borrow_mut().as_mut() {
                        importing.sent = done;
                    }
                    this.refresh_images();
                }
            });
            let result = agent::import(path, progress).await;
            updates.abort();
            self.importing.take();
            self.refresh_images();
            if let Err(message) = result {
                return self.alert(Failure::new(message));
            }
        }
    }

    pub fn save_report(self: &Rc<Self>) {
        let date = glib::DateTime::now_local()
            .and_then(|now| now.format("%Y-%m-%d"))
            .map(|date| date.to_string())
            .unwrap_or_default();
        let chooser = gtk::FileDialog::builder()
            .title("Save Diagnostic Report")
            .initial_name(format!("Iasis Diagnostic Report {date}.log"))
            .modal(true)
            .build();
        let parent = self.parent();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let Ok(file) = chooser.save_future(Some(&parent)).await else {
                return;
            };
            let Some(path) = file.path() else { return };
            let result = match agent::ask(Request::Report).await {
                Ok(Reply::Report(report)) => std::fs::write(&path, report)
                    .map_err(|error| format!("Iasis can't save the report. {error}")),
                Ok(_) => Err("The agent sent an unexpected command reply.".into()),
                Err(message) => Err(message),
            };
            if let Err(message) = result {
                this.alert(Failure::new(message));
            }
        });
    }

    pub fn alert(&self, failure: Failure) {
        self.alert_in(&self.parent(), failure);
    }

    fn alert_in(&self, parent: &gtk::Window, failure: Failure) {
        let parent = if parent.is_visible() {
            parent.clone()
        } else {
            self.parent()
        };
        eprintln!("Action failed. {}", failure.message);
        parent.present();
        let dialog = adw::AlertDialog::new(Some(failure.title), Some(&failure.message));
        dialog.add_response("ok", "OK");
        dialog.present(Some(&parent));
    }

    pub fn open_preferences(self: &Rc<Self>) {
        let preferences = self.preferences.borrow().upgrade();
        let preferences = preferences.unwrap_or_else(|| {
            let preferences = Preferences::new(Rc::downgrade(self));
            *self.preferences.borrow_mut() = Rc::downgrade(&preferences);
            preferences
        });
        self.present_dialog(preferences.dialog.upcast_ref());
    }

    pub fn open_images(self: &Rc<Self>) {
        let existing = self.images.borrow().upgrade();
        let images = existing.unwrap_or_else(|| {
            let images = Images::new(Rc::downgrade(self));
            *self.images.borrow_mut() = Rc::downgrade(&images);
            images
        });
        self.present_dialog(&images.dialog);
    }

    fn present_dialog(&self, dialog: &adw::Dialog) {
        if let Some(parent) = dialog.root().and_downcast::<gtk::Window>() {
            parent.present();
        } else {
            let parent = self.parent();
            parent.present();
            dialog.present(Some(&parent));
        }
    }

    pub fn open_activity(self: &Rc<Self>) {
        self.show_activity(None);
    }

    pub fn show_activity(self: &Rc<Self>, job: Option<u64>) {
        let existing = self.activity.borrow().upgrade();
        let activity = existing.unwrap_or_else(|| {
            let activity = Activity::new(Rc::downgrade(self));
            *self.activity.borrow_mut() = Rc::downgrade(&activity);
            activity
        });
        activity.window.present();
        if let Some(id) = job {
            activity.reveal(id);
        }
    }

    pub fn open_lights(&self) {
        let window = self.lights.upgrade().unwrap_or_else(|| {
            let window = lights::window(&self.application);
            self.lights.set(Some(&window));
            window
        });
        window.present();
    }

    pub fn about(&self) {
        adw::AboutDialog::builder()
            .application_name("Iasis")
            .application_icon(crate::APP_ID)
            .version(env!("CARGO_PKG_VERSION"))
            .developer_name("hydazz")
            .website("https://iasis.tools")
            .issue_url("https://github.com/hydazz/iasis/issues")
            .license_type(gtk::License::Apache20)
            .build()
            .present(Some(&self.parent()));
    }

    fn command(self: &Rc<Self>, command: Command) {
        match command {
            Command::Open => self.window.present(),
            Command::Activity => self.open_activity(),
            Command::OpenDevice(id) => {
                self.window.present();
                self.window.open_device(&id);
            }
            Command::HubDetails(serial) => {
                self.window.present();
                self.window.open_hub(&serial);
            }
            Command::Preferences => self.open_preferences(),
            Command::Images => self.open_images(),
            Command::Quit => self.application.quit(),
        }
    }
}

/// Closing the preparation connection cancels the request. Only a confirmed plan
/// produces an erase command.
async fn prepare(
    parent: &adw::ApplicationWindow,
    operation: Operation,
    restore: Vec<Selection>,
) -> Result<Option<Request>, Failure> {
    if !parent.is_visible() {
        return Ok(None);
    }
    let dialog = adw::AlertDialog::new(Some("Preparing Devices…"), None);
    dialog.add_response("cancel", "Cancel");
    dialog.set_close_response("cancel");
    let spinner = gtk::Spinner::new();
    spinner.start();
    dialog.set_extra_child(Some(&spinner));
    let cancel = gio::Cancellable::new();
    let stop = cancel.clone();
    dialog.connect_response(None, move |_, _| stop.cancel());
    let stop = cancel.clone();
    let hidden = parent.connect_hide(move |_| stop.cancel());
    let delay = {
        let dialog = dialog.clone();
        let parent = parent.clone();
        glib::spawn_future_local(async move {
            glib::timeout_future(std::time::Duration::from_millis(300)).await;
            dialog.present(Some(&parent));
        })
    };
    let request = Request::Plan {
        hubs: restore,
        operation,
        options: Default::default(),
    };
    let plan = agent::plan(request, |text| dialog.set_body(text));
    let result = gio::CancellableFuture::new(plan, cancel).await;
    parent.disconnect(hidden);
    delay.abort();
    if dialog.parent().is_some() {
        dialog.force_close();
    }
    let Ok(result) = result else { return Ok(None) };
    if !parent.is_visible() {
        return Ok(None);
    }
    let plan = match result {
        Ok(Reply::Prepared(hubs)) if operation == Operation::Revive => {
            return Ok(Some(Request::Revive {
                hubs,
                latest: false,
            }));
        }
        Ok(Reply::Plan(plan)) if operation == Operation::Restore => plan,
        Err(message) => {
            return Err(Failure {
                title: "Preparation Failed",
                message,
            });
        }
        Ok(_) => return Err(Failure::new("The agent sent an unexpected command reply.")),
    };
    let confirmation = RestoreConfirmation {
        planned: &plan.devices,
    };
    let latest = if let Some(choice) = &plan.software {
        let dialog = adw::AlertDialog::new(
            Some("Which software do you want to use?"),
            Some(&choice.message),
        );
        dialog.add_responses(&[
            ("cancel", "Cancel"),
            ("local", &choice.local),
            ("latest", &choice.latest),
        ]);
        dialog.set_close_response("cancel");
        dialog.set_prefer_wide_layout(true);
        match choose(parent, dialog).await.as_str() {
            "local" => false,
            "latest" => true,
            _ => return Ok(None),
        }
    } else {
        false
    };
    let dialog = adw::AlertDialog::new(
        Some(&confirmation.title()),
        Some(RestoreConfirmation::MESSAGE),
    );
    dialog.add_responses(&[("cancel", "Cancel"), ("restore", "Restore")]);
    dialog.set_close_response("cancel");
    dialog.set_default_response(Some("cancel"));
    dialog.set_response_appearance("restore", adw::ResponseAppearance::Destructive);
    let confirmed = choose(parent, dialog).await == "restore";
    Ok(confirmed.then(|| plan.request(latest)))
}

/// Closing a window may only hide it in the tray. Don't leave a prompt waiting there.
pub(crate) async fn choose(
    parent: &adw::ApplicationWindow,
    dialog: adw::AlertDialog,
) -> glib::GString {
    if !parent.is_visible() {
        return "cancel".into();
    }
    let hidden = parent.connect_hide({
        let dialog = dialog.clone();
        move |_| dialog.force_close()
    });
    let response = dialog.choose_future(Some(parent)).await;
    parent.disconnect(hidden);
    response
}

#[cfg(test)]
mod tests;
