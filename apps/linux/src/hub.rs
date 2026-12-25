//! Hub Details: a hub's name, lights, power input and identity.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use adw::prelude::*;
use gtk::glib;
use iasis_api::{HubView, Request, Supply};

use crate::{app::App, inspector::property, model, row::limit_to_hub_text};

pub struct HubDetails {
    pub dialog: adw::Dialog,
    pub serial: String,
    owner: Weak<App>,
    settings: adw::PreferencesGroup,
    name: adw::EntryRow,
    /// The hub's name when it was last shown, so an edit the user hasn't applied is kept.
    shown_name: RefCell<String>,
    brightness: gtk::Scale,
    level: Rc<RefCell<LightLevelEdit>>,
    reading: Rc<Cell<u8>>,
    power: adw::PreferencesGroup,
    source: adw::ActionRow,
    input: adw::ActionRow,
    profiles: adw::ActionRow,
    reserved: adw::ActionRow,
    host_current: adw::ActionRow,
    host_limit: adw::ActionRow,
    hardware: adw::ActionRow,
    firmware: adw::ActionRow,
    about: adw::PreferencesGroup,
    update: gtk::Button,
    updating: adw::Spinner,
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
        brightness.set_width_request(180);
        brightness.update_property(&[gtk::accessible::Property::Label("Light Brightness")]);
        let light = adw::ActionRow::builder().title("Light Brightness").build();
        light.add_suffix(&brightness);
        settings.add(&name);
        settings.add(&light);

        let power = adw::PreferencesGroup::builder().title("Power").build();
        let rows = [
            "Source",
            "Input",
            "Supply Profiles",
            "Reserved",
            "Host Current",
            "Shared by Ports",
        ]
        .map(property);
        for row in &rows {
            power.add(row);
        }
        let [source, input, profiles, reserved, host_current, host_limit] = rows;
        profiles.set_subtitle_lines(0);

        let about = adw::PreferencesGroup::builder().title("About").build();
        let serial = property("Serial Number");
        serial.set_subtitle(&hub.serial);
        let hardware = property("Hardware Version");
        let firmware = property("IasisOS");
        let update = gtk::Button::builder().valign(gtk::Align::Center).build();
        let updating = adw::Spinner::new();
        firmware.add_suffix(&updating);
        firmware.add_suffix(&update);
        for row in [&firmware, &serial, &hardware] {
            about.add(row);
        }

        let page = adw::PreferencesPage::new();
        for group in [&settings, &power, &about] {
            page.add(group);
        }
        let view = adw::ToolbarView::builder().content(&page).build();
        view.add_top_bar(&adw::HeaderBar::new());
        let dialog = adw::Dialog::builder()
            .child(&view)
            .content_width(460)
            .content_height(600)
            .build();

        let this = Rc::new(Self {
            dialog,
            serial: hub.serial.clone(),
            owner,
            settings,
            name,
            shown_name: RefCell::default(),
            brightness,
            level: Rc::default(),
            reading: Rc::default(),
            power,
            source,
            input,
            profiles,
            reserved,
            host_current,
            host_limit,
            hardware,
            firmware,
            about,
            update,
            updating,
        });
        this.connect();
        // The dialog owns its details until it closes.
        let held = RefCell::new(Some(this.clone()));
        this.dialog.connect_closed(move |_| {
            held.take();
        });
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
        self.update.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade()
                && let Some(app) = this.owner.upgrade()
            {
                app.update_firmware(&this.serial);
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
        self.dialog.set_title(&hub.title);
        let usable = !hub.ports.is_empty();
        self.settings.set_visible(usable);
        self.power.set_visible(usable);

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

        let show = |row: &adw::ActionRow, value: Option<String>| {
            row.set_visible(value.is_some());
            row.set_subtitle(&value.unwrap_or_default());
        };
        self.source.set_subtitle(match hub.supply {
            Supply::External => "PD IN",
            Supply::Host => "Host · 5 V shared",
            Supply::Off => "None",
        });
        show(
            &self.input,
            hub.supply_profile.map(model::supply_profile_reading),
        );
        let profiles: Vec<String> = hub
            .supply_profiles
            .iter()
            .copied()
            .map(model::supply_profile_reading)
            .collect();
        show(
            &self.profiles,
            (!profiles.is_empty()).then(|| profiles.join("\n")),
        );
        show(
            &self.reserved,
            hub.pool.map(|pool| {
                format!(
                    "{} of {}",
                    model::watts(pool.reserved_mw),
                    model::watts(pool.budget_mw)
                )
            }),
        );
        let on_host = |milliamps: Option<u16>| {
            milliamps
                .filter(|_| hub.supply == Supply::Host)
                .map(|milliamps| model::amps(milliamps.into()))
        };
        show(&self.host_current, on_host(hub.host_allowance_ma));
        show(&self.host_limit, on_host(hub.host_limit_ma));

        self.hardware
            .set_subtitle(hub.hardware.as_deref().unwrap_or("Unknown"));
        show(
            &self.firmware,
            (!hub.firmware.is_empty()).then(|| hub.firmware.clone()),
        );
        if let Some(update) = &hub.update {
            self.update
                .set_label(&format!("Update to {}", update.version));
        }
        let available = hub.update.is_some() && !updating;
        self.update.set_visible(available);
        self.about
            .set_description(available.then_some(UPDATE_NOTICE));
        self.updating.set_visible(updating);
    }
}

pub const UPDATE_NOTICE: &str = "Disconnects all devices. All ports restart on Automatic.";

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
