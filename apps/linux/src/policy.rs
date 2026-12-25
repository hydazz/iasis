//! Sets the power policy for every selected port. A mode takes effect as soon as it has a
//! wattage, and a new wattage once it's applied.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use iasis_api::PowerPolicy;

use crate::model::{Device, DeviceId};

/// The last choice, listed only while the selected ports have different policies.
const MIXED: u32 = 3;

pub struct PolicyEditor {
    pub widget: adw::PreferencesGroup,
    modes: gtk::StringList,
    mode: adw::ComboRow,
    watts: adw::EntryRow,
    /// The selection and the policy its ports share. A change replaces an unfinished edit.
    shown: RefCell<(Vec<DeviceId>, Option<PowerPolicy>)>,
    placing: Cell<bool>,
}

impl PolicyEditor {
    pub fn new(apply: impl Fn(PowerPolicy) + 'static) -> Rc<Self> {
        let widget = adw::PreferencesGroup::builder()
            .description("Policies last until the hub restarts.")
            .build();
        let modes = gtk::StringList::new(&["Automatic", "Limit", "Priority"]);
        let mode = adw::ComboRow::builder()
            .title("Power Policy")
            .model(&modes)
            .build();
        let watts = adw::EntryRow::builder()
            .input_purpose(gtk::InputPurpose::Digits)
            .show_apply_button(true)
            .tooltip_text("5-80 W")
            .build();
        widget.add(&mode);
        widget.add(&watts);
        let this = Rc::new(Self {
            widget,
            modes,
            mode,
            watts,
            shown: RefCell::default(),
            placing: Cell::new(false),
        });
        let apply = Rc::new(apply);
        let commit = {
            let (weak, apply) = (Rc::downgrade(&this), apply.clone());
            move || {
                let Some(this) = weak.upgrade().filter(|this| !this.placing.get()) else {
                    return;
                };
                let policy = this.chosen();
                this.show_watts();
                if let Some(policy) = policy
                    && this.shown.borrow().1 != Some(policy)
                {
                    apply(policy);
                }
            }
        };
        this.mode.connect_selected_notify({
            let commit = commit.clone();
            move |_| commit()
        });
        this.watts.connect_apply(move |_| commit());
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
        self.placing.set(true);
        let (selected, watts) = match policy {
            Some(PowerPolicy::Automatic) => (0, None),
            Some(PowerPolicy::Limit(watts)) => (1, Some(watts)),
            Some(PowerPolicy::Priority(watts)) => (2, Some(watts)),
            None => (MIXED, None),
        };
        match (selected == MIXED, self.modes.n_items() > MIXED) {
            (true, false) => self.modes.append("Mixed"),
            (false, true) => self.modes.remove(MIXED),
            _ => {}
        }
        self.mode.set_selected(selected);
        self.watts
            .set_text(&watts.map(|watts| watts.to_string()).unwrap_or_default());
        self.show_watts();
        self.placing.set(false);
    }

    fn show_watts(&self) {
        let title = match self.mode.selected() {
            1 => "Maximum (W)",
            2 => "Target (W)",
            _ => "",
        };
        self.watts.set_title(title);
        self.watts.set_visible(!title.is_empty());
    }

    fn chosen(&self) -> Option<PowerPolicy> {
        let watts = self.watts.text().parse();
        match self.mode.selected() {
            0 => Some(PowerPolicy::Automatic),
            1 => watts.ok().map(PowerPolicy::Limit),
            2 => watts.ok().map(PowerPolicy::Priority),
            _ => None,
        }
        .filter(|policy| policy.valid())
    }
}
