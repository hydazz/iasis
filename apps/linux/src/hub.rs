//! Hub Details: a hub's name, lights, presets, power input and identity.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use adw::prelude::*;
use gtk::glib;
use iasis_api::{HubView, Request};

use crate::{app::App, inspector::Facts, presets::Presets, row::limit_to_hub_text};

pub struct HubDetails {
    pub widget: gtk::ScrolledWindow,
    title: gtk::Label,
    pub serial: String,
    owner: Weak<App>,
    settings: adw::PreferencesGroup,
    name: adw::EntryRow,
    /// The hub's name when it was last shown, so an edit the user hasn't applied is kept.
    shown_name: RefCell<String>,
    brightness: gtk::Scale,
    level: Rc<RefCell<LightLevelEdit>>,
    reading: Rc<Cell<u8>>,
    presets: Rc<Presets>,
    power: Facts,
    about: Facts,
    version: adw::PreferencesGroup,
    update: adw::ButtonRow,
    updating: adw::ActionRow,
}

impl HubDetails {
    pub fn new(owner: Weak<App>, hub: &HubView) -> Rc<Self> {
        let settings = adw::PreferencesGroup::new();
        let name = adw::EntryRow::builder()
            .title("Name")
            .show_apply_button(true)
            .build();
        limit_to_hub_text(&name);
        let brightness = gtk::Scale::with_range(gtk::Orientation::Horizontal, 10.0, 100.0, 1.0);
        brightness.set_hexpand(true);
        brightness.set_valign(gtk::Align::Center);
        brightness.set_draw_value(false);
        brightness.set_width_request(96);
        brightness.update_property(&[gtk::accessible::Property::Label("LED Brightness")]);
        let light = adw::ActionRow::builder().title("LED Brightness").build();
        light.add_suffix(&brightness);
        settings.add(&name);
        settings.add(&light);

        let presets = Presets::new(owner.clone(), &hub.serial);
        let power = adw::PreferencesGroup::builder().title("Power").build();
        let about = adw::PreferencesGroup::builder().title("About").build();
        let update = adw::ButtonRow::builder().title("Update IasisOS…").build();
        let updating = adw::ActionRow::builder().title("Updating IasisOS…").build();
        updating.add_suffix(&adw::Spinner::new());
        let version = adw::PreferencesGroup::new();
        version.add(&update);
        version.add(&updating);

        let page = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .margin_top(12)
            .margin_bottom(18)
            .margin_start(12)
            .margin_end(12)
            .build();
        let title = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["heading"])
            .build();
        page.append(&title);
        page.append(&settings);
        page.append(&version);
        page.append(&presets.group);
        page.append(&power);
        page.append(&about);
        let widget = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&page)
            .build();

        let this = Rc::new(Self {
            widget,
            title,
            serial: hub.serial.clone(),
            owner,
            settings,
            name,
            shown_name: RefCell::default(),
            brightness,
            level: Rc::default(),
            reading: Rc::default(),
            presets,
            power: Facts::new(&power),
            about: Facts::new(&about),
            version,
            update,
            updating,
        });
        this.connect();
        this
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.name.connect_apply(move |entry| {
            let Some(this) = weak.upgrade() else { return };
            let name = entry.text().to_string();
            if name != *this.shown_name.borrow()
                && let Some(app) = this.owner.upgrade()
            {
                app.perform(Request::Rename {
                    hub: this.serial.clone(),
                    name,
                });
            }
        });
        let weak = Rc::downgrade(self);
        self.update.connect_activated(move |button| {
            if let Some(this) = weak.upgrade()
                && let Some(app) = this.owner.upgrade()
                && let Some(parent) = button.root().and_downcast::<adw::ApplicationWindow>()
            {
                app.update_firmware(&parent, &this.serial);
            }
        });
        connect_brightness(
            &self.owner,
            &self.brightness,
            &self.level,
            &self.reading,
            &self.serial,
        );
    }

    pub fn show(&self, hub: &HubView, updating: bool) {
        self.title.set_label(&hub.title);
        self.settings.set_visible(!hub.ports.is_empty());

        let mut shown = self.shown_name.borrow_mut();
        if self.name.text() == *shown && *shown != hub.name {
            self.name.set_text(&hub.name);
        }
        shown.clone_from(&hub.name);
        self.reading.set(hub.brightness);
        let level = self.level.borrow().value(hub.brightness);
        if (self.brightness.value() - level).abs() >= 0.5 {
            self.brightness.set_value(level);
        }

        self.presets.show(hub);
        self.power.show(&hub.display.power, None);
        self.about.show(&hub.display.about, None);
        let offered = hub.update.is_some() && !updating;
        self.version.set_visible(offered || updating);
        self.update.set_visible(offered);
        self.updating.set_visible(updating);
    }
}

/// A drag shows at once, and is sent once the thumb rests.
fn connect_brightness(
    owner: &Weak<App>,
    scale: &gtk::Scale,
    level: &Rc<RefCell<LightLevelEdit>>,
    reading: &Rc<Cell<u8>>,
    serial: &str,
) {
    let resting: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let (owner, level, reading, serial) = (
        owner.clone(),
        level.clone(),
        reading.clone(),
        serial.to_owned(),
    );
    let shown = scale.downgrade();
    scale.connect_change_value(move |_, _, value| {
        level.borrow_mut().drag(value.clamp(10.0, 100.0));
        if let Some(source) = resting.take() {
            source.remove();
        }
        let (owner, level, reading, serial, shown, resting_slot) = (
            owner.clone(),
            level.clone(),
            reading.clone(),
            serial.clone(),
            shown.clone(),
            resting.clone(),
        );
        let source = glib::timeout_add_local_once(Duration::from_millis(250), move || {
            resting_slot.take();
            let Some(percent) = level.borrow_mut().release(reading.get()) else {
                return;
            };
            let Some(app) = owner.upgrade() else { return };
            glib::spawn_future_local(async move {
                app.send(Request::Brightness {
                    hub: serial,
                    percent,
                })
                .await;
                level.borrow_mut().reconcile(percent);
                if let Some(scale) = shown.upgrade() {
                    scale.set_value(level.borrow().value(reading.get()));
                }
            });
        });
        resting.replace(Some(source));
        glib::Propagation::Proceed
    });
}

/// Shows a submitted brightness until the agent has written it.
#[derive(Debug, Default)]
struct LightLevelEdit {
    drag: Option<f64>,
    submitted: Option<u8>,
}

impl LightLevelEdit {
    fn value(&self, reading: u8) -> f64 {
        self.drag
            .unwrap_or_else(|| f64::from(self.submitted.unwrap_or(reading)))
    }

    fn drag(&mut self, value: f64) {
        self.drag = Some(value);
    }

    fn release(&mut self, reading: u8) -> Option<u8> {
        let percent = self.drag.take()?.round() as u8;
        if percent == self.submitted.unwrap_or(reading) {
            return None;
        }
        self.submitted = Some(percent);
        Some(percent)
    }

    fn reconcile(&mut self, percent: u8) {
        if self.submitted == Some(percent) {
            self.submitted = None;
        }
    }
}
