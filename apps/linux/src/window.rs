//! The main window: every hub's ports in one list, the inspector for the selection and the
//! actions that apply to it.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use iasis_api::{HubView, Operation, Port, PowerPolicy, Request, SetupChoices, Sharing, State};

use crate::{
    app::App,
    hub::HubDetails,
    inspector::Inspector,
    model::{self, Device, DeviceActions, DeviceId, Download, HubDevices},
    row::{self, PortRow, WARNING_ICON},
};

pub const OFFLINE_ICON: &str = crate::row::POWER_OFF_ICON;
pub const DOWNLOAD_ICON: &str = "tools.iasis-circle-arrow-down-symbolic";

/// What decides the list's rows. Anything else updates rows in place.
#[derive(Clone, PartialEq)]
struct Section {
    hub: String,
    notice: Option<String>,
    update_required: bool,
    ports: Vec<Port>,
}

/// Only changes to the fixed captions require a new header.
struct Header {
    hub: HubView,
    updating: bool,
    sharing: Option<Sharing>,
    view: row::HubHeader,
}

enum Entry {
    Port(Box<PortRow>, DeviceId),
    Message(gtk::ListBoxRow),
}

impl Entry {
    fn row(&self) -> &gtk::ListBoxRow {
        match self {
            Self::Port(row, _) => &row.row,
            Self::Message(row) => row,
        }
    }
}

pub struct Window {
    pub window: adw::ApplicationWindow,
    owner: Weak<App>,
    content: gtk::Stack,
    status: adw::StatusPage,
    list: gtk::ListBox,
    entries: RefCell<Vec<Entry>>,
    sections: RefCell<Vec<Section>>,
    /// Each hub's selectable header, in list order.
    headers: Rc<RefCell<Vec<Header>>>,
    /// The hub of each row, by index.
    row_hubs: Rc<RefCell<Vec<String>>>,
    devices: RefCell<Vec<Device>>,
    rebuilding: Cell<bool>,
    split: adw::OverlaySplitView,
    inspector: Inspector,
    hub: RefCell<Option<Rc<HubDetails>>>,
    actions_button: gtk::MenuButton,
    context: glib::WeakRef<gtk::PopoverMenu>,
    actions: RefCell<DeviceActions>,
    /// Switches every row and the inspector between Devices and Power.
    mode: adw::ToggleGroup,
    downloads: gtk::Button,
    download_fraction: Rc<Cell<f64>>,
    download_icon: gtk::DrawingArea,
}

const ACTIONS: [&str; 10] = [
    "restore",
    "revive",
    "dfu",
    "restart",
    "advance-setup",
    "power-on",
    "power-off",
    "power-cycle",
    "edit-label",
    "show-job",
];

impl Window {
    pub fn new(application: &adw::Application, owner: Weak<App>) -> Rc<Self> {
        let window = adw::ApplicationWindow::builder()
            .application(application)
            .title("Iasis")
            .default_width(1000)
            .default_height(640)
            .width_request(900)
            .height_request(294)
            .build();

        let action_title = adw::ButtonContent::builder()
            .icon_name("view-more-horizontal-symbolic")
            .label("Actions")
            .build();
        let actions = gtk::MenuButton::builder()
            .child(&action_title)
            .menu_model(&action_menu(&DeviceActions::default(), false))
            .tooltip_text("Actions for the selected ports")
            .build();

        let primary = gio::Menu::new();
        let section = gio::Menu::new();
        section.append(Some("New Window"), Some("app.new-window"));
        section.append(Some("Restore Images"), Some("app.images"));
        primary.append_section(None, &section);
        let section = gio::Menu::new();
        section.append(Some("Preferences"), Some("app.preferences"));
        section.append(Some("Indicator Lights"), Some("app.lights"));
        section.append(Some("Save Diagnostic Report…"), Some("app.save-report"));
        primary.append_section(None, &section);
        let section = gio::Menu::new();
        section.append(Some("About Iasis"), Some("app.about"));
        section.append(Some("Quit"), Some("app.quit"));
        primary.append_section(None, &section);
        let primary = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .menu_model(&primary)
            .primary(true)
            .tooltip_text("Main Menu")
            .build();
        let activity = gtk::Button::builder()
            .icon_name("tools.iasis-history-symbolic")
            .action_name("app.activity")
            .tooltip_text("Show recent device activity")
            .build();
        let toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-right-symbolic")
            .tooltip_text("Show or hide details")
            .active(true)
            .build();
        let download_fraction = Rc::new(Cell::new(0.0));
        let download_icon = gtk::DrawingArea::builder()
            .content_width(16)
            .content_height(16)
            .build();
        download_icon.set_draw_func({
            let fraction = download_fraction.clone();
            move |area, cairo, width, height| {
                draw_progress(area, cairo, width, height, fraction.get())
            }
        });
        let downloads = gtk::Button::builder()
            .child(&download_icon)
            .action_name("app.images")
            .tooltip_text("Restore Images")
            .visible(false)
            .build();
        downloads.update_property(&[gtk::accessible::Property::Label("Restore Images")]);

        // The Details toggle sits at the end, over the pane it shows.
        let header = adw::HeaderBar::new();
        let mode = adw::ToggleGroup::new();
        for label in ["Devices", "Power"] {
            mode.add(adw::Toggle::builder().label(label).build());
        }
        header.pack_start(&mode);
        header.pack_end(&toggle);
        header.pack_end(&primary);
        header.pack_end(&activity);
        header.pack_start(&actions);
        header.pack_end(&downloads);

        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Multiple)
            // With single-click activation, GTK adds each clicked row to a multiple selection
            // and ignores Ctrl and Shift.
            .activate_on_single_click(false)
            .css_classes(["navigation-sidebar"])
            .build();
        list.update_property(&[gtk::accessible::Property::Label("Ports")]);
        let viewport = gtk::Viewport::builder()
            .scroll_to_focus(true)
            .child(&list)
            .build();
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&viewport)
            .build();
        let status = adw::StatusPage::new();
        let content = gtk::Stack::new();
        content.add_named(&scrolled, Some("list"));
        content.add_named(&status, Some("status"));

        let inspector = Inspector::new();
        let split = adw::OverlaySplitView::builder()
            .content(&content)
            .sidebar(&inspector.widget)
            .sidebar_position(gtk::PackType::End)
            .sidebar_width_unit(adw::LengthUnit::Px)
            .min_sidebar_width(280.0)
            .max_sidebar_width(330.0)
            .sidebar_width_fraction(0.35)
            .build();
        split
            .bind_property("show-sidebar", &toggle, "active")
            .bidirectional()
            .sync_create()
            .build();
        let view = adw::ToolbarView::builder().content(&split).build();
        view.add_top_bar(&header);
        window.set_content(Some(&view));

        let this = Rc::new(Self {
            window,
            owner,
            content,
            status,
            list,
            entries: RefCell::default(),
            sections: RefCell::default(),
            headers: Rc::default(),
            row_hubs: Rc::default(),
            devices: RefCell::default(),
            rebuilding: Cell::new(false),
            split,
            inspector,
            hub: RefCell::default(),
            actions_button: actions,
            context: glib::WeakRef::new(),
            actions: RefCell::default(),
            mode,
            downloads,
            download_fraction,
            download_icon,
        });
        this.connect();
        this.show();
        this
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.mode.connect_active_notify(move |_| {
            if let Some(this) = weak.upgrade() {
                for entry in this.entries.borrow().iter() {
                    if let Entry::Port(row, _) = entry {
                        row.show_power(this.shows_power());
                    }
                }
                this.inspector.scroll_to_top();
                this.show_selection();
            }
        });
        let weak = Rc::downgrade(self);
        self.inspector.policy.connect(move |ids, policy| {
            if let Some(this) = weak.upgrade() {
                this.set_policy(ids, policy);
            }
        });
        let weak = Rc::downgrade(self);
        self.inspector.timeline.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade()
                && let [device] = this.selected().as_slice()
            {
                crate::timeline::open(&this.window, device);
            }
        });
        for name in ACTIONS {
            let action = gio::SimpleAction::new(name, None);
            action.set_enabled(false);
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(this) = weak.upgrade() {
                    this.act(name);
                }
            });
            self.window.add_action(&action);
        }

        let (headers, row_hubs) = (self.headers.clone(), self.row_hubs.clone());
        self.list.set_header_func(move |row, before| {
            let hubs = row_hubs.borrow();
            let hub = usize::try_from(row.index())
                .ok()
                .and_then(|index| hubs.get(index));
            let previous = before
                .and_then(|before| usize::try_from(before.index()).ok())
                .and_then(|index| hubs.get(index));
            let header = hub.filter(|hub| previous != Some(*hub)).and_then(|hub| {
                headers
                    .borrow()
                    .iter()
                    .find(|header| &header.hub.serial == hub)
                    .map(|header| header.view.widget.clone())
            });
            row.set_header(header.as_ref());
        });

        let weak = Rc::downgrade(self);
        self.list.connect_selected_rows_changed(move |_| {
            if let Some(this) = weak.upgrade()
                && !this.rebuilding.get()
            {
                this.inspector.scroll_to_top();
                this.show_selection();
            }
        });
        let split = self.split.downgrade();
        self.list.connect_row_activated(move |_, _| {
            if let Some(split) = split.upgrade() {
                split.set_show_sidebar(true);
            }
        });

        let click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |click, _, x, y| {
            if let Some(this) = weak.upgrade() {
                click.set_state(gtk::EventSequenceState::Claimed);
                this.open_context(x, y);
            }
        });
        self.list.add_controller(click);
        let press = gtk::GestureLongPress::builder().touch_only(true).build();
        let weak = Rc::downgrade(self);
        press.connect_pressed(move |_, x, y| {
            if let Some(this) = weak.upgrade() {
                this.open_context(x, y);
            }
        });
        self.list.add_controller(press);
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let menu = key == gdk::Key::Menu
                || (key == gdk::Key::F10 && modifiers.contains(gdk::ModifierType::SHIFT_MASK));
            let Some(this) = weak.upgrade().filter(|_| menu) else {
                return glib::Propagation::Proceed;
            };
            let Some(bounds) = this
                .list
                .focus_child()
                .and_then(|row| row.compute_bounds(&this.list))
            else {
                return glib::Propagation::Proceed;
            };
            this.open_context(
                f64::from(bounds.x() + 24.0),
                f64::from(bounds.y() + bounds.height() / 2.0),
            );
            glib::Propagation::Stop
        });
        self.list.add_controller(keys);
    }

    pub fn present(&self) {
        self.window.present();
    }

    fn app(&self) -> Option<Rc<App>> {
        self.owner.upgrade()
    }

    /// Shows the agent's state, or why there is none.
    pub fn show(self: &Rc<Self>) {
        let Some(app) = self.app() else { return };
        let state = app.state();
        let groups = state.as_ref().map(model::hub_devices).unwrap_or_default();
        match state.as_ref() {
            None => {
                self.status.set_icon_name(Some(OFFLINE_ICON));
                self.status.set_title("Agent Unavailable");
                self.status.set_description(Some(&glib::markup_escape_text(
                    &app.problem()
                        .unwrap_or_else(|| "Connecting to the agent…".into()),
                )));
                self.content.set_visible_child_name("status");
            }
            Some(_) if groups.is_empty() => {
                self.status
                    .set_icon_name(Some("tools.iasis-unplug-symbolic"));
                self.status.set_title("No Hubs Connected");
                self.status.set_description(None);
                self.content.set_visible_child_name("status");
            }
            Some(_) => self.content.set_visible_child_name("list"),
        }
        self.show_list(&groups, state.as_ref());
        self.show_progress(state.as_ref());
        drop(state);
        self.show_selection();
    }

    fn show_list(self: &Rc<Self>, groups: &[HubDevices], state: Option<&State>) {
        let sections: Vec<Section> = groups
            .iter()
            .map(|group| Section {
                hub: group.hub.serial.clone(),
                notice: model::hub_message(&group.hub).map(str::to_owned),
                update_required: group
                    .hub
                    .update
                    .as_ref()
                    .is_some_and(|update| update.required),
                ports: group
                    .devices
                    .iter()
                    .map(|device| device.port.number)
                    .collect(),
            })
            .collect();
        if *self.sections.borrow() != sections {
            self.rebuild(groups);
            *self.sections.borrow_mut() = sections;
        }
        let sharing = state
            .and_then(|state| state.sharing.as_ref())
            .filter(|sharing| sharing.ready || sharing.problem.is_some())
            .map(|sharing| Sharing {
                ports: Vec::new(),
                ..sharing.clone()
            });
        let headers = self.headers.borrow();
        let rebuild = headers.len() != groups.len()
            || headers.iter().zip(groups).any(|(header, group)| {
                let (old, new) = (&header.hub, &group.hub);
                old.serial != new.serial
                    || old.title != new.title
                    || old.upstream_mbps != new.upstream_mbps
                    || header.sharing != sharing
            });
        drop(headers);
        if rebuild {
            *self.headers.borrow_mut() = groups
                .iter()
                .map(|group| {
                    let view = row::HubHeader::new(&group.hub, sharing.as_ref());
                    let (weak, serial) = (Rc::downgrade(self), group.hub.serial.clone());
                    view.widget.connect_clicked(move |_| {
                        if let Some(this) = weak.upgrade() {
                            this.open_hub(&serial);
                        }
                    });
                    Header {
                        hub: group.hub.clone(),
                        updating: group.updating,
                        sharing: sharing.clone(),
                        view,
                    }
                })
                .collect();
            self.list.invalidate_headers();
        }
        for (header, group) in self.headers.borrow_mut().iter_mut().zip(groups) {
            header.hub.clone_from(&group.hub);
            header.updating = group.updating;
            header.view.update(&group.hub, group.updating);
        }
        let devices: Vec<Device> = groups
            .iter()
            .flat_map(|group| group.devices.iter().cloned())
            .collect();
        for entry in self.entries.borrow().iter() {
            if let Entry::Port(row, id) = entry
                && let Some(device) = devices.iter().find(|device| &device.id() == id)
            {
                row.update(device, self.shows_power());
            }
        }
        *self.devices.borrow_mut() = devices;
    }

    /// Replaces the rows, keeping the selection of ports that remain.
    fn rebuild(&self, groups: &[HubDevices]) {
        let selected = self.selected_ids();
        self.rebuilding.set(true);
        for entry in self.entries.take() {
            self.list.remove(entry.row());
        }
        let mut entries = Vec::new();
        let mut hubs = Vec::new();
        for group in groups {
            let serial = &group.hub.serial;
            if let Some(notice) = model::hub_message(&group.hub) {
                entries.push(Entry::Message(row::message_row(WARNING_ICON, notice)));
                hubs.push(serial.clone());
            }
            if group
                .hub
                .update
                .as_ref()
                .is_some_and(|update| update.required)
            {
                entries.push(Entry::Message(row::message_row(
                    DOWNLOAD_ICON,
                    "Update IasisOS to use this hub",
                )));
                hubs.push(serial.clone());
            }
            for device in &group.devices {
                let row = Box::new(PortRow::new(device.port.number.number()));
                row.update(device, self.shows_power());
                entries.push(Entry::Port(row, device.id()));
                hubs.push(serial.clone());
            }
        }
        *self.row_hubs.borrow_mut() = hubs;
        for entry in &entries {
            self.list.append(entry.row());
        }
        for entry in &entries {
            if let Entry::Port(row, id) = entry
                && selected.contains(id)
            {
                self.list.select_row(Some(&row.row));
            }
        }
        *self.entries.borrow_mut() = entries;
        self.rebuilding.set(false);
    }

    fn shows_power(&self) -> bool {
        self.mode.active() == 1
    }

    fn set_policy(&self, ids: &[DeviceId], policy: PowerPolicy) {
        let Some(app) = self.app() else { return };
        if ids != self.selected_ids() {
            return;
        }
        let mut hubs = BTreeMap::<String, Vec<Port>>::new();
        for id in ids {
            hubs.entry(id.hub.clone()).or_default().push(id.port);
        }
        let confirm = matches!(policy, PowerPolicy::Supply(_))
            && self
                .selected()
                .iter()
                .any(|d| !matches!(d.port.power_policy, PowerPolicy::Supply(_)));
        let parent = self.window.clone();
        let editor = Rc::downgrade(&self.inspector.policy);
        let ids = ids.to_vec();
        glib::spawn_future_local(async move {
            if confirm {
                let dialog = adw::AlertDialog::new(
                    Some("Switch to Power Supply?"),
                    Some("The wrong voltage can damage connected equipment."),
                );
                dialog.add_responses(&[("cancel", "_Cancel"), ("apply", "_Apply")]);
                dialog.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
                if crate::app::choose(&parent, dialog).await != "apply" {
                    return;
                }
            }
            for (hub, ports) in hubs {
                if !app
                    .send_in(&parent, Request::SetPowerPolicy { hub, ports, policy })
                    .await
                {
                    if let Some(editor) = editor.upgrade() {
                        editor.rejected(&ids, policy);
                    }
                    break;
                }
            }
        });
    }

    fn selected_ids(&self) -> Vec<DeviceId> {
        let selected = self.list.selected_rows();
        self.entries
            .borrow()
            .iter()
            .filter_map(|entry| match entry {
                Entry::Port(row, id) if selected.contains(&row.row) => Some(id.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn selected(&self) -> Vec<Device> {
        let ids = self.selected_ids();
        self.devices
            .borrow()
            .iter()
            .filter(|device| ids.contains(&device.id()))
            .cloned()
            .collect()
    }

    pub fn open_hub(&self, serial: &str) {
        let headers = self.headers.borrow();
        let Some(header) = headers.iter().find(|h| h.hub.serial == serial) else {
            return;
        };
        if self
            .hub
            .borrow()
            .as_ref()
            .is_some_and(|details| details.serial == serial)
        {
            self.split.set_show_sidebar(true);
            return;
        }
        self.list.unselect_all();
        self.clear_hub();
        let details = HubDetails::new(self.owner.clone(), &header.hub);
        self.inspector.widget.add_child(&details.widget);
        self.hub.replace(Some(details));
        self.show_selection();
        self.split.set_show_sidebar(true);
    }

    fn clear_hub(&self) {
        if let Some(details) = self.hub.take() {
            self.inspector.widget.remove(&details.widget);
        }
    }

    /// Updates the inspector and the actions after the selection or state changes.
    fn show_selection(&self) {
        let selected = self.selected();
        let actions = DeviceActions::new(&selected);
        let labels = actions.power_labels();
        let headers = self.headers.borrow();
        let mut showing_hub = false;
        for header in headers.iter() {
            let details = self.hub.borrow();
            let selected_hub = details
                .as_ref()
                .filter(|details| selected.is_empty() && details.serial == header.hub.serial);
            row::set_class(&header.view.widget, "selected-hub", selected_hub.is_some());
            if let Some(details) = selected_hub {
                details.show(&header.hub, header.updating);
                self.inspector.widget.set_visible_child(&details.widget);
                showing_hub = true;
            }
        }
        if !showing_hub {
            self.clear_hub();
            self.inspector.show(&selected, self.shows_power(), &actions);
        }
        for (name, enabled) in [
            ("restore", actions.restore.is_some()),
            ("revive", actions.restore.is_some()),
            ("dfu", actions.dfu.is_some()),
            ("restart", actions.restart.is_some()),
            ("advance-setup", actions.advance_setup.is_some()),
            ("power-on", labels[0].is_some()),
            ("power-off", labels[1].is_some()),
            ("power-cycle", labels[2].is_some()),
            ("edit-label", actions.label),
            ("show-job", actions.job.is_some()),
        ] {
            if let Some(action) = self
                .window
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                action.set_enabled(enabled);
            }
        }
        if *self.actions.borrow() != actions {
            // Targets or setpoints can change even when the labels stay the same.
            if let Some(menu) = self.context.upgrade() {
                if menu.get_visible() {
                    menu.popdown();
                } else {
                    // The menu may still be waiting for GTK to lay out its sections.
                    menu.unparent();
                }
            }
            self.actions_button.popdown();
            self.actions_button
                .set_menu_model(Some(&action_menu(&actions, false)));
            self.actions.replace(actions);
        }
    }

    fn act(&self, name: &str) {
        let Some(app) = self.app() else { return };
        let actions = self.actions.borrow().clone();
        let request = match name {
            "restore" => return app.begin(&self.window, Operation::Restore, actions.restore),
            "revive" => return app.begin(&self.window, Operation::Revive, actions.restore),
            "dfu" => actions.dfu.map(|hubs| Request::Dfu { hubs }),
            "restart" => actions.restart.map(|hubs| Request::Restart { hubs }),
            "power-cycle" => actions.power_cycle.map(|hubs| Request::PowerCycle { hubs }),
            "advance-setup" => actions.advance_setup.map(|hubs| Request::AdvanceSetup {
                hubs,
                setup: SetupChoices::default(),
            }),
            "power-on" | "power-off" => {
                let requests = if name == "power-on" {
                    actions.power_on
                } else {
                    actions.power_off
                };
                let parent = self.window.clone();
                glib::spawn_future_local(async move {
                    for request in requests {
                        if !app.send_in(&parent, request).await {
                            break;
                        }
                    }
                });
                return;
            }
            "edit-label" => {
                return if let [device] = self.selected().as_slice() {
                    app.edit_label(&self.window, device);
                };
            }
            "show-job" => return app.show_activity(actions.job),
            _ => None,
        };
        if let Some(request) = request {
            app.perform_in(&self.window, request);
        }
    }

    /// The selection's available actions at a point in the list. A row outside the selection
    /// becomes the selection.
    fn open_context(&self, x: f64, y: f64) {
        let Some(row) = self
            .list
            .row_at_y(y as i32)
            .filter(|row| row.is_selectable())
        else {
            return;
        };
        if !row.is_selected() {
            self.list.unselect_all();
            self.list.select_row(Some(&row));
        }
        let menu = {
            let actions = self.actions.borrow();
            action_menu(&actions, true)
        };
        if menu.n_items() == 0 {
            return;
        }
        self.context
            .set(Some(&crate::row::popup(&self.list, &menu, x, y)));
    }

    /// Selects one port alone and shows it in the inspector.
    pub fn open_device(&self, id: &DeviceId) {
        let entries = self.entries.borrow();
        let Some(row) = entries.iter().find_map(|entry| match entry {
            Entry::Port(row, shown) if shown == id => Some(row.row.clone()),
            _ => None,
        }) else {
            return;
        };
        drop(entries);
        self.list.unselect_all();
        self.list.select_row(Some(&row));
        row.grab_focus();
        self.split.set_show_sidebar(true);
    }

    fn show_progress(&self, state: Option<&State>) {
        let download = state.and_then(Download::new);
        self.downloads
            .set_visible(state.is_some_and(|s| s.images.images.iter().any(|image| !image.ready)));
        self.download_fraction
            .set(download.as_ref().map_or(0.0, |d| d.fraction));
        self.download_icon.queue_draw();
    }

    pub fn tick(&self) {
        self.inspector.tick();
    }
}

/// A pie that fills as the download progresses, like the Files operations button.
fn draw_progress(
    area: &gtk::DrawingArea,
    cairo: &gtk::cairo::Context,
    width: i32,
    height: i32,
    fraction: f64,
) {
    let color = area.color();
    let (x, y) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
    let radius = x.min(y) - 1.0;
    let start = -std::f64::consts::FRAC_PI_2;
    cairo.set_source_rgba(
        color.red().into(),
        color.green().into(),
        color.blue().into(),
        f64::from(color.alpha()) * 0.25,
    );
    cairo.arc(x, y, radius, 0.0, std::f64::consts::TAU);
    let _ = cairo.fill();
    cairo.set_source_rgba(
        color.red().into(),
        color.green().into(),
        color.blue().into(),
        color.alpha().into(),
    );
    cairo.move_to(x, y);
    cairo.arc(
        x,
        y,
        radius,
        start,
        start + fraction * std::f64::consts::TAU,
    );
    cairo.close_path();
    let _ = cairo.fill();
}

/// The Actions menu lists every action. Given the selection's actions, the context menu lists
/// only the ones it supports.
fn action_menu(actions: &DeviceActions, context: bool) -> gio::Menu {
    let [on, off, cycle] = actions.power_labels();
    let [restore, revive, dfu, restart, setup] = actions.device_labels();
    let listed = |available| !context || available;
    let menu = gio::Menu::new();
    for section in [
        vec![
            (
                restore.as_str(),
                "win.restore",
                listed(actions.restore.is_some()),
            ),
            (
                revive.as_str(),
                "win.revive",
                listed(actions.restore.is_some()),
            ),
        ],
        vec![
            (dfu.as_str(), "win.dfu", listed(actions.dfu.is_some())),
            (
                restart.as_str(),
                "win.restart",
                listed(actions.restart.is_some()),
            ),
        ],
        vec![(
            setup.as_str(),
            "win.advance-setup",
            listed(actions.advance_setup.is_some()),
        )],
        vec![
            (on.unwrap_or_default(), "win.power-on", on.is_some()),
            (
                cycle.unwrap_or_default(),
                "win.power-cycle",
                cycle.is_some(),
            ),
            (off.unwrap_or_default(), "win.power-off", off.is_some()),
        ],
        vec![("Edit Port Label…", "win.edit-label", listed(actions.label))],
        vec![(
            "Show in Activity",
            "win.show-job",
            listed(actions.job.is_some()),
        )],
    ] {
        let items = gio::Menu::new();
        for (label, action, shown) in section {
            if shown {
                items.append(Some(label), Some(action));
            }
        }
        if items.n_items() > 0 {
            menu.append_section(None, &items);
        }
    }
    menu
}
