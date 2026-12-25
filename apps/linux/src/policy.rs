//! Sets the power policy for every selected port. A mode takes effect as soon as it has a
//! wattage, and a new wattage once it's applied. A supply waits for Apply.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use gtk::{gio, glib};
use iasis_api::{PowerPolicy, Setpoint};

use crate::model::{Device, DeviceId, scaled};

/// The last choice, listed only while the selected ports have different policies.
const MIXED: u32 = 4;
const SUPPLY: u32 = 3;

pub struct PolicyEditor {
    pub widget: adw::PreferencesGroup,
    mixed: gtk::StringList,
    mode: adw::ComboRow,
    watts: adw::EntryRow,
    volts: adw::EntryRow,
    amps: adw::EntryRow,
    apply: adw::ButtonRow,
    /// The selection and the policy its ports share. A change replaces an unfinished edit.
    shown: RefCell<(Vec<DeviceId>, Option<PowerPolicy>)>,
    placing: Cell<bool>,
}

impl PolicyEditor {
    pub fn new(apply: impl Fn(PowerPolicy) + 'static) -> Rc<Self> {
        let widget = adw::PreferencesGroup::builder()
            .description("Policies last until the hub restarts.")
            .build();
        let mixed = gtk::StringList::new(&[]);
        let sections = gio::ListStore::new::<gtk::StringList>();
        sections.append(&gtk::StringList::new(&["Automatic", "Limit", "Priority"]));
        sections.append(&gtk::StringList::new(&["Power Supply"]));
        sections.append(&mixed);
        let mode = adw::ComboRow::builder()
            .title("Power Policy")
            .model(&gtk::FlattenListModel::new(Some(sections)))
            .header_factory(&dividers())
            .css_classes(["sections"])
            .build();
        let watts = adw::EntryRow::builder()
            .input_purpose(gtk::InputPurpose::Digits)
            .show_apply_button(true)
            .tooltip_text("5-80 W")
            .build();
        let setting = |title, range| {
            adw::EntryRow::builder()
                .title(title)
                .input_purpose(gtk::InputPurpose::Number)
                .tooltip_text(range)
                .build()
        };
        let volts = setting("Voltage (V)", "4.2-20 V in 0.02 V steps");
        let amps = setting("Current Limit (A)", "0.05-4 A in 0.05 A steps");
        let button = adw::ButtonRow::builder().title("Apply").build();
        widget.add(&mode);
        widget.add(&watts);
        widget.add(&volts);
        widget.add(&amps);
        widget.add(&button);
        let this = Rc::new(Self {
            widget,
            mixed,
            mode,
            watts,
            volts,
            amps,
            apply: button,
            shown: RefCell::default(),
            placing: Cell::new(false),
        });
        let commit = {
            let weak = Rc::downgrade(&this);
            Rc::new(move || {
                if let Some(this) = weak.upgrade()
                    && let Some(policy) = this.edited()
                {
                    apply(policy);
                }
            })
        };
        this.mode.connect_selected_notify({
            let (weak, commit) = (Rc::downgrade(&this), commit.clone());
            move |mode| {
                let Some(this) = weak.upgrade().filter(|this| !this.placing.get()) else {
                    return;
                };
                if mode.selected() != SUPPLY {
                    this.show_fields();
                    commit();
                    return;
                }
                glib::spawn_future_local(async move {
                    if confirm_supply(&this.widget).await {
                        this.show_fields();
                    } else {
                        this.reset();
                    }
                });
            }
        });
        this.watts.connect_apply({
            let commit = commit.clone();
            move |_| commit()
        });
        for row in [&this.volts, &this.amps] {
            row.connect_changed({
                let weak = Rc::downgrade(&this);
                move |_| {
                    if let Some(this) = weak.upgrade() {
                        this.apply.set_sensitive(this.edited().is_some());
                    }
                }
            });
            row.connect_entry_activated({
                let commit = commit.clone();
                move |_| commit()
            });
        }
        this.apply.connect_activated(move |_| commit());
        this
    }

    pub fn show(&self, devices: &[Device]) {
        let first = devices.first().map(|device| device.port.power_policy);
        let policy = first.filter(|policy| {
            devices
                .iter()
                .all(|device| device.port.power_policy == *policy)
        });
        let next = (devices.iter().map(Device::id).collect(), policy);
        if *self.shown.borrow() == next {
            return;
        }
        *self.shown.borrow_mut() = next;
        self.reset();
    }

    fn reset(&self) {
        let policy = self.shown.borrow().1;
        self.placing.set(true);
        let (selected, watts, supply) = match policy {
            Some(PowerPolicy::Automatic) => (0, None, None),
            Some(PowerPolicy::Limit(watts)) => (1, Some(watts), None),
            Some(PowerPolicy::Priority(watts)) => (2, Some(watts), None),
            Some(PowerPolicy::Supply(setpoint)) => (SUPPLY, None, Some(setpoint)),
            None => (MIXED, None, None),
        };
        match (selected == MIXED, self.mixed.n_items()) {
            (true, 0) => self.mixed.append("Mixed"),
            (false, 1) => self.mixed.remove(0),
            _ => {}
        }
        self.mode.set_selected(selected);
        self.watts
            .set_text(&watts.map(|watts| watts.to_string()).unwrap_or_default());
        let (volts, amps) = supply
            .map(|supply| {
                (
                    scaled(supply.millivolts.into(), 1000),
                    scaled(supply.milliamps.into(), 1000),
                )
            })
            .unwrap_or_default();
        self.volts.set_text(&volts);
        self.amps.set_text(&amps);
        self.show_fields();
        self.placing.set(false);
    }

    fn show_fields(&self) {
        let supply = self.mode.selected() == SUPPLY;
        self.volts.set_visible(supply);
        self.amps.set_visible(supply);
        self.apply.set_visible(supply);
        self.apply.set_sensitive(self.edited().is_some());
        let title = match self.mode.selected() {
            1 => "Maximum (W)",
            2 => "Target (W)",
            _ => "",
        };
        self.watts.set_title(title);
        self.watts.set_visible(!title.is_empty());
    }

    /// The policy as entered, once it's complete and new.
    fn edited(&self) -> Option<PowerPolicy> {
        let watts = self.watts.text().parse();
        match self.mode.selected() {
            0 => Some(PowerPolicy::Automatic),
            1 => watts.ok().map(PowerPolicy::Limit),
            2 => watts.ok().map(PowerPolicy::Priority),
            SUPPLY => thousandths(&self.volts.text())
                .zip(thousandths(&self.amps.text()))
                .map(|(millivolts, milliamps)| {
                    PowerPolicy::Supply(Setpoint {
                        millivolts,
                        milliamps,
                    })
                }),
            _ => None,
        }
        .filter(|policy| policy.valid() && self.shown.borrow().1 != Some(*policy))
    }
}

/// Divides the sections after the first.
fn dividers() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_bind(|_, header| {
        let header = header.downcast_ref::<gtk::ListHeader>().unwrap();
        let divider =
            (header.start() > 0).then(|| gtk::Separator::new(gtk::Orientation::Horizontal));
        header.set_child(divider.as_ref());
    });
    factory
}

async fn confirm_supply(parent: &impl IsA<gtk::Widget>) -> bool {
    let dialog = adw::AlertDialog::new(
        Some("Switch to Power Supply?"),
        Some("The wrong voltage can damage connected equipment."),
    );
    dialog.add_responses(&[("cancel", "Cancel"), ("switch", "Switch")]);
    dialog.set_close_response("cancel");
    dialog.choose_future(Some(parent)).await == "switch"
}

/// Volts or amps, if they're a whole number of thousandths.
fn thousandths(text: &str) -> Option<u16> {
    let value = text.trim().parse::<f64>().ok()? * 1000.0;
    let rounded = value.round();
    ((value - rounded).abs() < 1e-6).then_some(rounded as u16)
}
