//! A hub's presets: every port's power policy under a name, to apply later or to start the
//! hub with.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use iasis_api::{Hazard, HubView, PowerPolicy, Preset, Request};

use crate::{
    app::{App, add_action},
    row::{limit_to_hub_text, popup},
};

pub struct Presets {
    pub group: adw::PreferencesGroup,
    owner: Weak<App>,
    serial: String,
    /// A row for each preset in `shown`, then one for a preset being added.
    names: gtk::ListBox,
    labels: RefCell<Vec<gtk::EditableLabel>>,
    /// What each preset gives the ports, a page apiece, so the selection never resizes the
    /// pane.
    preview: gtk::Stack,
    add: gtk::Button,
    remove: gtk::Button,
    apply: gtk::Button,
    boot: adw::ComboRow,
    shown: RefCell<Vec<Preset>>,
    /// Each port's policy now, which a new preset stores.
    current: RefCell<Vec<String>>,
    /// The preset on show. It stays while a new one is named, for cancelling to return to.
    selection: RefCell<Option<String>>,
    /// A preset to show once the hub reports it.
    saved: RefCell<Option<String>>,
    /// A port is a supply now, so saving over the boot preset starts the hub with one.
    supplying: Cell<bool>,
    /// The list and picker are following the agent rather than the user.
    following: Cell<bool>,
}

const ADDING: &str = "adding";
const EMPTY: &str = "empty";

/// Each port's policy on a line, by port number.
fn page(policies: &[String]) -> gtk::Box {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    for (index, policy) in policies.iter().enumerate() {
        if index > 0 {
            page.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        }
        let port = gtk::Label::builder()
            .label((index + 1).to_string())
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["dimmed", "numeric"])
            .build();
        port.update_property(&[gtk::accessible::Property::Label(&format!(
            "Port {}",
            index + 1
        ))]);
        let row = gtk::Box::builder()
            .spacing(12)
            .margin_start(12)
            .margin_end(12)
            .vexpand(true)
            .build();
        row.append(&port);
        row.append(&gtk::Label::new(Some(policy)));
        page.append(&row);
    }
    page
}

impl Presets {
    pub fn new(owner: Weak<App>, serial: &str) -> Rc<Self> {
        let names = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Browse)
            .activate_on_single_click(false)
            .width_request(132)
            .css_classes(["navigation-sidebar"])
            .build();
        names.update_property(&[gtk::accessible::Property::Label("Presets")]);
        let preview = gtk::Stack::builder().hexpand(true).build();
        let panes = gtk::Box::builder().height_request(184).build();
        panes.append(&names);
        panes.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        panes.append(&preview);

        let add = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text("Add")
            .build();
        let remove = gtk::Button::builder()
            .icon_name("list-remove-symbolic")
            .tooltip_text("Remove")
            .build();
        let apply = gtk::Button::builder()
            .label("Apply")
            .hexpand(true)
            .halign(gtk::Align::End)
            .css_classes(["raised"])
            .build();
        let bar = gtk::Box::builder().css_classes(["toolbar"]).build();
        bar.append(&add);
        bar.append(&remove);
        bar.append(&apply);

        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["card"])
            .build();
        card.append(&panes);
        card.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        card.append(&bar);

        let boot = adw::ComboRow::builder().title("Boot Preset").build();
        let picker = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .margin_top(12)
            .css_classes(["boxed-list"])
            .build();
        picker.append(&boot);
        boot.bind_property("visible", &picker, "visible")
            .sync_create()
            .build();
        let group = adw::PreferencesGroup::builder().title("Presets").build();
        group.add(&card);
        group.add(&picker);

        let this = Rc::new(Self {
            group,
            owner,
            serial: serial.to_owned(),
            names,
            labels: RefCell::default(),
            preview,
            add,
            remove,
            apply,
            boot,
            shown: RefCell::default(),
            current: RefCell::default(),
            selection: RefCell::default(),
            saved: RefCell::default(),
            supplying: Cell::default(),
            following: Cell::default(),
        });
        this.connect();
        this
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.names.connect_row_selected(move |_, row| {
            let Some(this) = weak.upgrade() else { return };
            if this.following.get() {
                return;
            }
            let preset = row.and_then(|row| this.shown.borrow().get(row.index() as usize).cloned());
            if let Some(preset) = preset {
                this.selection.replace(Some(preset.name));
            }
            this.preview();
        });
        let weak = Rc::downgrade(self);
        self.names.connect_row_activated(move |_, row| {
            if let Some(this) = weak.upgrade() {
                this.rename(row.index() as usize);
            }
        });

        let actions = gio::SimpleActionGroup::new();
        let weak = Rc::downgrade(self);
        add_action(&actions, "rename", move || {
            if let Some(this) = weak.upgrade()
                && let Some(row) = this.names.selected_row()
            {
                this.rename(row.index() as usize);
            }
        });
        let weak = Rc::downgrade(self);
        add_action(&actions, "remove", move || {
            if let Some(this) = weak.upgrade() {
                this.remove();
            }
        });
        let overwrite = gio::SimpleAction::new("overwrite", None);
        let weak = Rc::downgrade(self);
        overwrite.connect_activate(move |_, _| {
            if let Some(this) = weak.upgrade()
                && let Some(preset) = this.selected()
            {
                this.save(preset.name);
            }
        });
        actions.add_action(&overwrite);
        self.names.insert_action_group("presets", Some(&actions));
        let click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |_, _, x, y| {
            let Some(this) = weak.upgrade() else { return };
            let Some(row) = this.names.row_at_y(y as i32) else {
                return;
            };
            let Some(active) = this
                .shown
                .borrow()
                .get(row.index() as usize)
                .map(|preset| preset.active)
            else {
                return;
            };
            this.names.select_row(Some(&row));
            overwrite.set_enabled(!active);
            let menu = gio::Menu::new();
            menu.append(Some("Rename"), Some("presets.rename"));
            menu.append(Some("Overwrite"), Some("presets.overwrite"));
            menu.append(Some("Remove"), Some("presets.remove"));
            popup(&this.names, &menu, x, y);
        });
        self.names.add_controller(click);

        let weak = Rc::downgrade(self);
        self.add.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.add();
            }
        });
        let weak = Rc::downgrade(self);
        self.remove.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.remove();
            }
        });
        let weak = Rc::downgrade(self);
        self.apply.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.apply();
            }
        });
        let weak = Rc::downgrade(self);
        self.boot.connect_selected_notify(move |_| {
            if let Some(this) = weak.upgrade()
                && !this.following.get()
            {
                this.set_boot();
            }
        });
    }

    pub fn show(self: &Rc<Self>, hub: &HubView) {
        self.group.set_visible(!hub.ports.is_empty());
        self.add.set_sensitive(!hub.presets_full);
        self.supplying.set(
            hub.ports
                .iter()
                .any(|port| matches!(port.power_policy, PowerPolicy::Supply(_))),
        );
        let current = *self.current.borrow() != hub.display.policies;
        if current {
            self.current.replace(hub.display.policies.clone());
        }
        if *self.shown.borrow() != hub.presets {
            self.shown.replace(hub.presets.clone());
            self.list();
        } else if current {
            self.pages();
            self.preview();
        }
    }

    /// Lists the presets again, which also ends any naming.
    fn list(self: &Rc<Self>) {
        self.following.set(true);
        // An open context menu is the list's child too, and `remove_all` never returns while
        // it has one that isn't a row.
        while let Some(row) = self.names.row_at_index(0) {
            self.names.remove(&row);
        }
        let shown = self.shown.borrow();
        let labels = shown.iter().map(|preset| self.row(Some(preset))).collect();
        self.labels.replace(labels);
        self.pages();

        let index = |name: &Option<String>| {
            let name = name.as_deref()?;
            shown.iter().position(|preset| preset.name == name)
        };
        let saved = index(&self.saved.borrow());
        if saved.is_some() {
            self.saved.take();
        }
        // Follow the list when the preset on show leaves it.
        let index = saved
            .or_else(|| index(&self.selection.borrow()))
            .or_else(|| shown.iter().position(|preset| preset.active))
            .or((!shown.is_empty()).then_some(0));
        self.selection
            .replace(index.map(|index| shown[index].name.clone()));
        let row = index.and_then(|index| self.names.row_at_index(index as i32));
        self.names.select_row(row.as_ref());
        drop(shown);
        self.following.set(false);
        self.preview();
        self.follow_boot();
    }

    /// Adds a row for a preset, or for the one being added, and returns its name.
    fn row(self: &Rc<Self>, preset: Option<&Preset>) -> gtk::EditableLabel {
        let was = preset.map(|preset| preset.name.clone()).unwrap_or_default();
        // A click selects the row. The name takes clicks only while it's being typed.
        let label = gtk::EditableLabel::builder()
            .text(&was)
            .hexpand(true)
            .can_target(false)
            .build();
        limit_to_hub_text(&label);
        let weak = Rc::downgrade(self);
        label.connect_editing_notify(move |label| {
            label.set_can_target(label.is_editing());
            if label.is_editing() {
                return;
            }
            // The name settles after this signal, and losing its row also ends the typing.
            let (weak, label, was) = (weak.clone(), label.clone(), was.clone());
            glib::idle_add_local_once(move || {
                if let Some(this) = weak.upgrade()
                    && label.root().is_some()
                {
                    this.named(&was, label.text().trim());
                }
            });
        });
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        content.append(&label);
        if preset.is_some_and(|preset| preset.active) {
            let applied = gtk::Image::from_icon_name("object-select-symbolic");
            applied.update_property(&[gtk::accessible::Property::Label("Applied")]);
            content.append(&applied);
        }
        self.names.append(&content);
        label
    }

    /// A page for each preset by its place in the list, one for a preset being added and one
    /// for an empty list.
    fn pages(&self) {
        while let Some(page) = self.preview.first_child() {
            self.preview.remove(&page);
        }
        for (index, preset) in self.shown.borrow().iter().enumerate() {
            self.preview
                .add_named(&page(&preset.display), Some(&index.to_string()));
        }
        // A new preset stores the policies in effect.
        self.preview
            .add_named(&page(&self.current.borrow()), Some(ADDING));
        self.preview.add_named(&page(&[]), Some(EMPTY));
    }

    /// Shows what the selection gives each port, and what the buttons can do with it.
    fn preview(&self) {
        let shown = self.shown.borrow();
        let selected = self.names.selected_row().map(|row| row.index() as usize);
        let preset = selected.and_then(|index| shown.get(index));
        let page = match (selected, preset) {
            (Some(index), Some(_)) => index.to_string(),
            (Some(_), None) => ADDING.to_owned(),
            (None, _) => EMPTY.to_owned(),
        };
        self.preview.set_visible_child_name(&page);
        self.remove.set_sensitive(preset.is_some());
        self.apply
            .set_sensitive(preset.is_some_and(|preset| !preset.active));
    }

    fn selected(&self) -> Option<Preset> {
        let row = self.names.selected_row()?;
        self.shown.borrow().get(row.index() as usize).cloned()
    }

    fn add(self: &Rc<Self>) {
        if self.labels.borrow().len() > self.shown.borrow().len() {
            return;
        }
        let label = self.row(None);
        self.labels.borrow_mut().push(label.clone());
        self.names.select_row(
            self.names
                .row_at_index(self.shown.borrow().len() as i32)
                .as_ref(),
        );
        label.start_editing();
    }

    fn rename(&self, index: usize) {
        let label = self.labels.borrow().get(index).cloned();
        if let Some(label) = label {
            label.start_editing();
        }
    }

    /// Takes the name typed into a row. An empty or unchanged one leaves things as they were.
    fn named(self: &Rc<Self>, was: &str, typed: &str) {
        if typed.is_empty() || typed == was {
            return self.settle(None);
        }
        let name = typed.to_owned();
        if !was.is_empty() {
            let request = Request::RenamePreset {
                hub: self.serial.clone(),
                name: was.to_owned(),
                to: name.clone(),
            };
            return self.request(None, request, |this, sent| {
                this.settle(sent.then_some(name))
            });
        }
        self.save(name);
    }

    /// Stores the policies in effect under a name. Saving over the boot preset changes what
    /// the hub starts with.
    fn save(self: &Rc<Self>, name: String) {
        let boots = self
            .shown
            .borrow()
            .iter()
            .any(|preset| preset.boot && preset.name == name);
        let hazard = (boots && self.supplying.get()).then(|| {
            (
                Hazard::BootPreset,
                "Boot With These Settings?".to_owned(),
                "_Save",
            )
        });
        let request = Request::SavePreset {
            hub: self.serial.clone(),
            name: name.clone(),
        };
        self.request(hazard, request, |this, sent| {
            this.settle(sent.then_some(name))
        });
    }

    /// Returns the list to the hub's presets, showing the one just saved.
    fn settle(self: &Rc<Self>, saved: Option<String>) {
        if saved.is_some() {
            self.saved.replace(saved);
        }
        self.list();
        if let Some(row) = self.names.selected_row() {
            row.grab_focus();
        }
    }

    /// Shows the agent's boot preset in the picker.
    fn follow_boot(&self) {
        let shown = self.shown.borrow();
        let names: Vec<&str> = std::iter::once("None")
            .chain(shown.iter().map(|preset| preset.name.as_str()))
            .collect();
        let boot = shown.iter().position(|preset| preset.boot);
        self.following.set(true);
        self.boot.set_model(Some(&gtk::StringList::new(&names)));
        self.boot
            .set_selected(boot.map_or(0, |index| index as u32 + 1));
        self.boot.set_visible(!shown.is_empty());
        self.following.set(false);
    }

    /// Asks first when the request starts or stores a supply, then sends it.
    fn request(
        self: &Rc<Self>,
        hazard: Option<(Hazard, String, &'static str)>,
        request: Request,
        done: impl FnOnce(&Rc<Self>, bool) + 'static,
    ) {
        let (Some(app), Some(parent)) = (
            self.owner.upgrade(),
            self.group.root().and_downcast::<adw::ApplicationWindow>(),
        ) else {
            return;
        };
        let this = self.clone();
        glib::spawn_future_local(async move {
            let confirmed = match hazard {
                Some((hazard, title, action)) => app.confirm(&parent, hazard, &title, action).await,
                None => true,
            };
            let sent = confirmed && app.send_in(&parent, request).await;
            done(&this, sent);
        });
    }

    fn apply(self: &Rc<Self>) {
        let Some(preset) = self.selected() else {
            return;
        };
        let hazard = preset.supplies().then(|| {
            (
                Hazard::PowerSupply,
                format!("Apply {}?", preset.name),
                "_Apply",
            )
        });
        let request = Request::ApplyPreset {
            hub: self.serial.clone(),
            name: preset.name,
        };
        self.request(hazard, request, |_, _| {});
    }

    fn remove(self: &Rc<Self>) {
        let Some(preset) = self.selected() else {
            return;
        };
        let request = Request::RemovePreset {
            hub: self.serial.clone(),
            name: preset.name,
        };
        self.request(None, request, |_, _| {});
    }

    fn set_boot(self: &Rc<Self>) {
        let preset = (self.boot.selected() as usize)
            .checked_sub(1)
            .and_then(|index| self.shown.borrow().get(index).cloned());
        let hazard = preset
            .as_ref()
            .filter(|preset| preset.supplies())
            .map(|preset| {
                (
                    Hazard::BootPreset,
                    format!("Boot With {}?", preset.name),
                    "_Boot With Preset",
                )
            });
        let request = Request::SetBootPreset {
            hub: self.serial.clone(),
            name: preset.map(|preset| preset.name),
        };
        self.request(hazard, request, |this, sent| {
            if !sent {
                this.follow_boot();
            }
        });
    }
}
