//! Sets the power policy for every selected port. A mode takes effect as soon as it has a
//! wattage, and a new wattage once it's applied. A supply needs an explicit Apply or Save.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use gtk::gio;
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
    note: gtk::Label,
    shown: RefCell<Selection>,
    placing: Cell<bool>,
}

/// A change to these values replaces an unfinished edit.
#[derive(Default, PartialEq)]
struct Selection {
    ids: Vec<DeviceId>,
    policy: Option<PowerPolicy>,
    live: bool,
}

impl PolicyEditor {
    pub fn new() -> Rc<Self> {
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
        let button = adw::ButtonRow::new();
        let note = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["caption"])
            .margin_top(6)
            .build();
        widget.add(&mode);
        widget.add(&watts);
        widget.add(&volts);
        widget.add(&amps);
        widget.add(&button);
        widget.add(&note);
        Rc::new(Self {
            widget,
            mixed,
            mode,
            watts,
            volts,
            amps,
            apply: button,
            note,
            shown: RefCell::default(),
            placing: Cell::new(false),
        })
    }

    pub fn connect(self: &Rc<Self>, apply: impl Fn(&[DeviceId], PowerPolicy) + 'static) {
        let commit = {
            let weak = Rc::downgrade(self);
            Rc::new(move || {
                if let Some(this) = weak.upgrade()
                    && !this.placing.get()
                    && let Some(policy) = this.edited()
                    && this.shown.borrow().policy != Some(policy)
                {
                    apply(&this.shown.borrow().ids, policy);
                }
            })
        };
        self.mode.connect_selected_notify({
            let (weak, commit) = (Rc::downgrade(self), commit.clone());
            move |mode| {
                let Some(this) = weak.upgrade().filter(|this| !this.placing.get()) else {
                    return;
                };
                this.show_fields();
                if mode.selected() != SUPPLY {
                    commit();
                }
            }
        });
        self.watts.connect_apply({
            let commit = commit.clone();
            move |_| commit()
        });
        for row in [&self.watts, &self.volts, &self.amps] {
            row.connect_changed({
                let weak = Rc::downgrade(self);
                move |_| {
                    if let Some(this) = weak.upgrade().filter(|this| !this.placing.get()) {
                        this.show_fields();
                    }
                }
            });
        }
        self.apply.connect_activated(move |_| commit());
    }

    /// A late refusal must not replace a newer edit or a different selection.
    pub fn rejected(&self, ids: &[DeviceId], policy: PowerPolicy) {
        if self.shown.borrow().ids == ids && self.edited() == Some(policy) {
            self.reset();
        }
    }

    pub fn show(&self, devices: &[Device]) {
        let first = devices.first().map(|device| device.port.power_policy);
        let policy = first.filter(|policy| {
            devices
                .iter()
                .all(|device| device.port.power_policy == *policy)
        });
        let next = Selection {
            ids: devices.iter().map(Device::id).collect(),
            policy,
            live: devices.iter().any(|device| device.port.enabled),
        };
        if *self.shown.borrow() == next {
            return;
        }
        *self.shown.borrow_mut() = next;
        self.reset();
    }

    fn reset(&self) {
        let policy = self.shown.borrow().policy;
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
        let policy = self.edited();
        let selected = self.shown.borrow();
        self.apply
            .set_sensitive(policy.is_some() && policy != selected.policy);
        if supply {
            let target = match selected.ids.as_slice() {
                [id] => format!("Port {}", id.port.number()),
                ids => format!("{} Ports", ids.len()),
            };
            let voltage = policy
                .and_then(PowerPolicy::setpoint)
                .map(|s| format!(" {} V", scaled(s.millivolts.into(), 1000)))
                .unwrap_or_default();
            self.apply.set_title(&if selected.live {
                format!("Apply{voltage} to {target}")
            } else {
                format!("Save{voltage} for {target}")
            });
        }
        let title = match self.mode.selected() {
            1 => "Maximum (W)",
            2 => "Target (W)",
            _ => "",
        };
        self.watts.set_title(title);
        self.watts.set_visible(!title.is_empty());
        let note = match self.mode.selected() {
            1 | 2 if policy.is_none() && !self.watts.text().is_empty() => {
                "Enter a whole number from 5 to 80 W."
            }
            1 | 2 => "Limit and Priority apply only on PD IN.",
            SUPPLY
                if policy.is_none()
                    && !self.volts.text().is_empty()
                    && !self.amps.text().is_empty() =>
            {
                "Enter 4.2-20 V in 0.02 V steps and 0.05-4 A in 0.05 A steps."
            }
            SUPPLY => "The wrong voltage can damage connected equipment. Off ports stay off.",
            _ => "",
        };
        self.note.set_label(note);
        self.note.set_visible(!note.is_empty());
    }

    /// The policy as entered, once it's complete and valid.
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
        .filter(|policy| policy.valid())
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

/// Volts or amps, if they're a whole number of thousandths.
fn thousandths(text: &str) -> Option<u16> {
    let value = text.trim().parse::<f64>().ok()? * 1000.0;
    let rounded = value.round();
    ((value - rounded).abs() < 1e-6).then_some(rounded as u16)
}
