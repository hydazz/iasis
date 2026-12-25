//! What the windows and the tray share: the agent's state and the flows that ask before
//! acting.

use std::{
    cell::{Cell, Ref, RefCell},
    collections::BTreeSet,
    path::PathBuf,
    rc::{Rc, Weak},
};

use adw::prelude::*;
use gtk::{gio, glib};
use iasis_api::{Operation, Reply, Request, Selection, State};

use crate::{
    activity::Activity,
    agent::{self, Event, Failure},
    hub::HubDetails,
    lights,
    model::{self, Device, DeviceActions, RestoreConfirmation},
    preferences::Preferences,
    row::limit_to_hub_text,
    tray::{self, Command, DeviceCommand},
    window::Window,
};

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
    tray: Option<ksni::blocking::Handle<tray::Tray>>,
    preferences: RefCell<Weak<Preferences>>,
    hub_details: RefCell<Weak<HubDetails>>,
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
            hub_details: RefCell::default(),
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
        this.refresh();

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
        match event {
            Event::State(state) => {
                *self.state.borrow_mut() = Some(*state);
                self.problem.take();
            }
            // The agent thread retries each second while the agent is away.
            Event::Problem(problem) if self.problem.borrow().as_ref() == Some(&problem) => return,
            Event::Problem(problem) => {
                self.state.take();
                *self.problem.borrow_mut() = Some(problem);
            }
        }
        self.refresh();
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
        window.present();
        self.additional.borrow_mut().push(window);
    }

    /// Shows the current state everywhere it appears.
    pub fn refresh(&self) {
        self.window.show();
        for window in self.additional.borrow().iter() {
            window.show();
        }
        if let Some(preferences) = self.preferences.borrow().upgrade() {
            preferences.show();
        }
        if let Some(details) = self.hub_details.borrow().upgrade() {
            self.show_hub_details(&details);
        }
        if let Some(activity) = self.activity.borrow().upgrade() {
            activity.show();
        }
        if let Some(tray) = &self.tray {
            let (state, updating) = (self.state().clone(), self.updating());
            tray.update(move |tray| {
                tray.state = state;
                tray.updating = updating;
            });
        }
    }

    /// Sends a request, and shows why if the agent refuses it.
    pub fn perform(self: &Rc<Self>, request: Request) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            this.send(request).await;
        });
    }

    /// Sends a change a control shows. If the agent refuses it, the controls show the agent's
    /// state again.
    pub fn change(self: &Rc<Self>, request: Request) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            if !this.send(request).await {
                this.refresh();
            }
        });
    }

    /// Sends one request, and says whether the agent took it.
    pub async fn send(&self, request: Request) -> bool {
        match agent::perform(request).await {
            Ok(()) => true,
            Err(failure) => {
                self.alert(failure);
                false
            }
        }
    }

    /// Prepare the selection and ask for confirmation before erasing.
    pub fn begin(
        self: &Rc<Self>,
        operation: Operation,
        restore: Option<Vec<Selection>>,
        show: bool,
    ) {
        let Some(restore) = restore else { return };
        if self.state().is_none() {
            return;
        }
        if show {
            self.window.present();
        }
        if self.prompting.get() {
            return;
        }
        self.prompting.set(true);
        let this = self.clone();
        glib::spawn_future_local(async move {
            let dialog = adw::AlertDialog::new(Some("Preparing Devices…"), None);
            dialog.add_response("cancel", "Cancel");
            dialog.set_close_response("cancel");
            let spinner = gtk::Spinner::new();
            spinner.start();
            dialog.set_extra_child(Some(&spinner));
            let cancel = gio::Cancellable::new();
            let stop = cancel.clone();
            dialog.connect_response(None, move |_, _| stop.cancel());
            let delay = {
                let dialog = dialog.clone();
                let parent = this.window.window.clone();
                glib::spawn_future_local(async move {
                    glib::timeout_future(std::time::Duration::from_millis(300)).await;
                    dialog.present(Some(&parent));
                })
            };
            let request = Request::Plan {
                hubs: restore,
                operation,
            };
            let plan = agent::plan(request, |text| dialog.set_body(text));
            let result = gio::CancellableFuture::new(plan, cancel).await;
            delay.abort();
            if dialog.parent().is_some() {
                dialog.force_close();
            }
            this.prompting.set(false);
            let plan = match result {
                Err(_) => return,
                Ok(Ok(Reply::Prepared(hubs))) if operation == Operation::Revive => {
                    return this.perform(Request::Revive {
                        hubs,
                        latest: false,
                    });
                }
                Ok(Ok(Reply::Plan(plan))) if operation == Operation::Restore => plan,
                Ok(Err(message)) => {
                    return this.alert(Failure {
                        title: "Preparation Failed",
                        message,
                    });
                }
                Ok(Ok(_)) => {
                    return this.alert(Failure::new("The agent sent an unexpected command reply."));
                }
            };
            this.prompting.set(true);
            let confirmation = RestoreConfirmation {
                planned: plan.devices,
            };
            let dialog = adw::AlertDialog::new(
                Some(&confirmation.title()),
                Some(RestoreConfirmation::MESSAGE),
            );
            let choices = confirmation.choices();
            dialog.add_response("cancel", "Cancel");
            dialog.set_close_response("cancel");
            dialog.set_default_response(Some("cancel"));
            for (index, choice) in choices.iter().enumerate() {
                let id = index.to_string();
                dialog.add_response(&id, choice.title);
                dialog.set_response_appearance(&id, adw::ResponseAppearance::Destructive);
            }
            if choices.len() > 1 {
                dialog.set_prefer_wide_layout(true);
            }
            let response = dialog.choose_future(Some(&this.window.window)).await;
            this.prompting.set(false);
            if let Some(choice) = response
                .parse::<usize>()
                .ok()
                .and_then(|index| choices.get(index))
            {
                this.perform(confirmation.request(choice.latest));
            }
        });
    }

    pub fn edit_label(self: &Rc<Self>, device: &Device) {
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
        let (this, id) = (self.clone(), device.id());
        glib::spawn_future_local(async move {
            if dialog.choose_future(Some(&this.window.window)).await == "save" {
                this.perform(Request::SetPortLabel {
                    hub: id.hub,
                    port: id.port,
                    label: entry.text().into(),
                });
            }
        });
    }

    /// The agent lists a hub once it accepts its update.
    pub fn updating(&self) -> BTreeSet<String> {
        self.state()
            .as_ref()
            .map(|state| state.updating_hubs.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn update_firmware(self: &Rc<Self>, hub: &str) {
        if !self.updating().contains(hub) {
            self.perform(Request::Update {
                hub: hub.to_owned(),
                bytes: None,
            });
        }
    }

    pub fn importing(&self) -> Option<Importing> {
        self.importing.borrow().clone()
    }

    pub fn import_image(self: &Rc<Self>, path: PathBuf) {
        if self.importing.borrow().is_some() {
            return;
        }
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
        self.refresh();
        let (progress, sent) = async_channel::unbounded();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(done) = sent.recv().await {
                let Some(this) = weak.upgrade() else { return };
                if let Some(importing) = this.importing.borrow_mut().as_mut() {
                    importing.sent = done;
                }
                if let Some(preferences) = this.preferences.borrow().upgrade() {
                    preferences.show();
                }
            }
        });
        let this = self.clone();
        glib::spawn_future_local(async move {
            let result = agent::import(path, progress).await;
            this.importing.take();
            this.refresh();
            if let Err(message) = result {
                this.alert(Failure::new(message));
            }
        });
    }

    /// Asks for an IPSW to add, then shows its progress in Preferences.
    pub fn choose_image(self: &Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Restore Images"));
        filter.add_suffix("ipsw");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let chooser = gtk::FileDialog::builder()
            .title("Add Restore Image")
            .accept_label("Add")
            .filters(&filters)
            .modal(true)
            .build();
        self.window.present();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let Ok(file) = chooser.open_future(Some(&this.window.window)).await else {
                return;
            };
            if let Some(path) = file.path() {
                this.import_image(path);
                this.open_preferences(Some(crate::preferences::IMAGES));
            }
        });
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
        self.window.present();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let Ok(file) = chooser.save_future(Some(&this.window.window)).await else {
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
        show_failure(&self.window, failure);
    }

    pub fn open_preferences(self: &Rc<Self>, page: Option<&str>) {
        self.window.present();
        let preferences = self.preferences.borrow().upgrade();
        let preferences = preferences.unwrap_or_else(|| {
            let preferences = Preferences::new(Rc::downgrade(self));
            *self.preferences.borrow_mut() = Rc::downgrade(&preferences);
            preferences
        });
        if let Some(page) = page {
            preferences.dialog.set_visible_page_name(page);
        }
        if preferences.dialog.parent().is_none() {
            preferences.dialog.present(Some(&self.window.window));
        }
    }

    pub fn open_hub_details(self: &Rc<Self>, serial: &str) {
        let details = {
            let state = self.state();
            let hubs = state.as_ref().map_or(&[][..], |state| &state.hubs);
            let Some(hub) = hubs.iter().find(|hub| hub.serial == serial) else {
                return;
            };
            HubDetails::new(Rc::downgrade(self), hub)
        };
        *self.hub_details.borrow_mut() = Rc::downgrade(&details);
        self.show_hub_details(&details);
        details.dialog.present(Some(&self.window.window));
    }

    /// Closes the details of a hub that has gone.
    fn show_hub_details(&self, details: &HubDetails) {
        let state = self.state();
        let hubs = state.as_ref().map_or(&[][..], |state| &state.hubs);
        match hubs.iter().find(|hub| hub.serial == details.serial) {
            Some(hub) => details.show(hub, self.updating().contains(&hub.serial)),
            None => {
                details.dialog.force_close();
            }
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
            .present(Some(&self.window.window));
    }

    fn command(self: &Rc<Self>, command: Command) {
        match command {
            Command::Open => self.window.present(),
            Command::Activity => self.open_activity(),
            Command::Device(attachment, command) => {
                let live = self.state().as_ref().and_then(|state| {
                    model::devices(state)
                        .into_iter()
                        .find(|device| attachment.holds(device))
                });
                let Some(live) = live else { return };
                let actions = DeviceActions::new(std::slice::from_ref(&live));
                let request = match command {
                    DeviceCommand::Open => {
                        self.window.present();
                        self.window.open_device(&live.id());
                        None
                    }
                    DeviceCommand::Revive => {
                        self.begin(Operation::Revive, actions.revive, true);
                        None
                    }
                    DeviceCommand::Restore => {
                        self.begin(Operation::Restore, actions.restore, true);
                        None
                    }
                    DeviceCommand::Dfu => actions.dfu,
                    DeviceCommand::Restart => actions.restart,
                    DeviceCommand::AdvanceSetup => actions.advance_setup,
                };
                if let Some(request) = request {
                    self.perform(request);
                }
            }
            Command::UpdateFirmware(hub) => {
                let required = self.state().as_ref().is_some_and(|state| {
                    state.hubs.iter().any(|shown| {
                        shown.serial == hub
                            && shown.notice.is_none()
                            && shown.update.as_ref().is_some_and(|update| update.required)
                    })
                });
                if required {
                    self.update_firmware(&hub);
                }
            }
            Command::Preferences => self.open_preferences(None),
            Command::Quit => self.application.quit(),
        }
    }
}

fn show_failure(window: &Window, failure: Failure) {
    eprintln!("Action failed. {}", failure.message);
    window.present();
    let dialog = adw::AlertDialog::new(Some(failure.title), Some(&failure.message));
    dialog.add_response("ok", "OK");
    dialog.present(Some(&window.window));
}
