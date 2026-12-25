//! Operations, identity and connection details for the selected device.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use chrono::{DateTime, Utc};
use gtk::{gio, glib};
use iasis_api::{
    EraseVerdict, JobKind, OperationState, OperationStep, OperationSummary, PortStatus,
    Prerequisite, StepKind, StepState, Supply, UsbIdentity,
};

use crate::{
    model::{self, Device, Mark, Note},
    policy::PolicyEditor,
    row::{Glyph, INFO_ICON, MarkView, WARNING_ICON, set_class},
    timeline::Voltage,
};

pub const RESTORE_ICON: &str = "object-rotate-left-symbolic";
pub const REVIVE_ICON: &str = "tools.iasis-briefcase-medical-symbolic";

fn installation_bar(fraction: Option<f64>) -> gtk::ProgressBar {
    let bar = gtk::ProgressBar::new();
    if let Some(fraction) = fraction {
        bar.set_fraction(fraction);
    } else {
        bar.pulse();
        let last = Cell::new(0);
        bar.add_tick_callback(move |bar, clock| {
            if clock.frame_time() - last.get() >= 100_000 {
                last.set(clock.frame_time());
                bar.pulse();
            }
            glib::ControlFlow::Continue
        });
    }
    bar
}

/// Keep the estimate visible even when the phase name is long.
pub struct ProgressDetail {
    widget: gtk::Box,
    time: gtk::Label,
    finish: Option<DateTime<Utc>>,
    has_caption: bool,
}

impl ProgressDetail {
    fn new(caption: Option<&str>, finish: Option<DateTime<Utc>>) -> Self {
        let widget = gtk::Box::builder()
            .css_classes(["caption", "dimmed", "numeric"])
            .build();
        if let Some(text) = caption {
            let label = gtk::Label::builder()
                .label(text)
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .tooltip_text(text)
                .build();
            widget.append(&label);
        }
        let time = gtk::Label::new(None);
        widget.append(&time);
        let detail = Self {
            widget,
            time,
            finish,
            has_caption: caption.is_some(),
        };
        detail.tick(model::now());
        detail
    }

    pub fn tick(&self, now: DateTime<Utc>) {
        let minutes = model::minutes_remaining([self.finish], now);
        self.widget
            .set_visible(self.has_caption || minutes.is_some());
        self.time.set_visible(minutes.is_some());
        if let Some(minutes) = minutes {
            let separator = if self.has_caption { " — " } else { "" };
            self.time
                .set_label(&format!("{separator}{}", model::about_minutes(minutes)));
        }
    }
}

fn message(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .selectable(true)
        .css_classes(["caption"])
        .build()
}

fn row_content() -> gtk::Box {
    gtk::Box::builder()
        .spacing(8)
        .margin_top(9)
        .margin_bottom(9)
        .margin_start(12)
        .margin_end(12)
        .build()
}

fn column() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .hexpand(true)
        .build()
}

fn prefix(line: &gtk::Box, glyph: Glyph, status: &str) {
    let mark = MarkView::new(16);
    mark.widget.set_valign(gtk::Align::Start);
    mark.widget.set_margin_top(1);
    mark.show(glyph, Some(status));
    line.append(&mark.widget);
}

/// The selected job's individual steps in Activity.
pub fn step_row(step: &OperationStep) -> (gtk::Box, Option<ProgressDetail>) {
    let row = row_content();
    let glyph = match step.state {
        StepState::Pending | StepState::Active if step.prompt.is_some() => {
            Mark::Intervention.into()
        }
        StepState::Pending => Glyph::Pending,
        StepState::Active if model::is_active_restore(step) => {
            Glyph::Icon(if step.kind == StepKind::Restore {
                RESTORE_ICON
            } else {
                REVIVE_ICON
            })
        }
        StepState::Active => Glyph::Spinner,
        StepState::Complete => Glyph::Complete,
        StepState::NotStarted => Glyph::NotStarted,
        StepState::Failed => Glyph::Failed,
        StepState::Unconfirmed => Glyph::Unconfirmed,
        StepState::OnDevice => Mark::Intervention.into(),
        StepState::Skipped => Glyph::Skipped,
    };
    let status = model::state_title(step);
    prefix(&row, glyph, &status);
    let column = column();
    row.append(&column);
    let line = gtk::Box::builder().spacing(6).build();
    let title = gtk::Label::new(Some(
        if step.state == StepState::NotStarted || step.restarting() {
            &status
        } else {
            model::kind_title(step.kind)
        },
    ));
    set_class(
        &title,
        "dimmed",
        matches!(step.state, StepState::Pending | StepState::Skipped),
    );
    line.append(&title);
    if let Some(text) = model::step_detail(step) {
        line.append(
            &gtk::Label::builder()
                .label(&text)
                .tooltip_text(&text)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["dimmed"])
                .build(),
        );
    }
    column.append(&line);
    let progress = model::active_restore_progress(step);
    if model::is_active_restore(step) && step.prompt.is_none() {
        column.append(&installation_bar(progress.and_then(model::fraction)));
    }
    if let Some(erase) = &step.erase {
        let failed = matches!(erase, EraseVerdict::Failed { .. });
        if failed || step.state != StepState::Active {
            let label = message(&model::erase_title(erase));
            label.add_css_class(if failed { "error" } else { "dimmed" });
            column.append(&label);
        }
    }
    if let Some(text) = step
        .prompt
        .map(|p| p.instruction(step.kind))
        .or(step.error.as_deref())
    {
        column.append(&message(text));
    } else if model::is_active_restore(step) {
        let caption = progress
            .map(|p| p.name.as_str())
            .filter(|name| !name.is_empty());
        let detail = ProgressDetail::new(caption, step.estimated_completion_at);
        column.append(&detail.widget);
        return (row, Some(detail));
    }
    (row, None)
}

pub fn operation_heading(op: &OperationSummary, value: Option<&str>) -> gtk::Box {
    let line = gtk::Box::builder().spacing(6).hexpand(true).build();
    let title = gtk::Label::builder()
        .label(model::operation_title(op.kind))
        .xalign(0.0)
        .hexpand(true)
        .build();
    line.append(&title);
    if let Some(text) = value {
        let value = gtk::Label::builder()
            .label(text)
            .css_classes(["dimmed"])
            .build();
        line.append(&value);
    }
    line
}

pub fn preferences_row(content: &gtk::Box) -> gtk::Widget {
    adw::PreferencesRow::builder()
        .child(content)
        .activatable(false)
        .selectable(false)
        .build()
        .upcast()
}

pub fn property(title: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .subtitle_selectable(true)
        .css_classes(["property"])
        .build()
}

/// What the status group shows, to rebuild it only when that changes.
#[derive(Clone, PartialEq)]
struct Status {
    attention: Option<Note>,
    installed: Option<String>,
    operations: Vec<OperationSummary>,
    finish: Option<DateTime<Utc>>,
    activity: Option<String>,
    mark: Mark,
    needs: Option<Prerequisite>,
}

pub struct Inspector {
    pub widget: gtk::Stack,
    summary: gtk::Label,
    turn_on: gtk::Button,
    off_icon: gtk::Image,
    remaining: gtk::Label,
    /// When each selected restore in progress should finish, if known.
    finishes: RefCell<Vec<Option<DateTime<Utc>>>>,
    header: gtk::Box,
    icon: gtk::Image,
    name: gtk::Label,
    model: gtk::Label,
    status: adw::PreferencesGroup,
    status_rows: RefCell<Vec<gtk::Widget>>,
    shown_status: RefCell<Option<Status>>,
    progress: RefCell<Option<ProgressDetail>>,
    identity: adw::PreferencesGroup,
    state: adw::ActionRow,
    system: adw::ActionRow,
    usb_id: adw::ActionRow,
    serial: adw::ActionRow,
    ecid: adw::ActionRow,
    port: adw::ActionRow,
    label: adw::ActionRow,
    usb: adw::ActionRow,
    partner: adw::ActionRow,
    orientation: adw::ActionRow,
    voltage: Rc<Voltage>,
    power: adw::ActionRow,
    output: adw::ActionRow,
    reserved: adw::ActionRow,
    sharing: adw::ActionRow,
    connection: adw::PreferencesGroup,
    cable: adw::PreferencesGroup,
    cable_kind: adw::ActionRow,
    cable_current: adw::ActionRow,
    cable_usb: adw::ActionRow,
    pub policy: Rc<PolicyEditor>,
    controls: adw::PreferencesGroup,
    power_actions: [adw::ButtonRow; 3],
    pub timeline: gtk::Button,
    connected: adw::PreferencesGroup,
    connected_rows: RefCell<Vec<(UsbIdentity, adw::ActionRow)>>,
}

impl Inspector {
    pub fn new() -> Self {
        let empty = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .valign(gtk::Align::Center)
            .margin_start(12)
            .margin_end(12)
            .build();
        let summary = gtk::Label::builder()
            .css_classes(["title-4", "dimmed"])
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        let remaining = gtk::Label::builder()
            .css_classes(["dimmed", "numeric"])
            .build();
        let turn_on = gtk::Button::builder()
            .action_name("win.power-on")
            .halign(gtk::Align::Center)
            .margin_top(6)
            .build();
        let off_icon = gtk::Image::builder()
            .icon_name(crate::row::POWER_OFF_ICON)
            .pixel_size(28)
            .css_classes(["dimmed"])
            .build();
        empty.append(&off_icon);
        empty.append(&summary);
        empty.append(&turn_on);
        empty.append(&remaining);

        let page = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .margin_top(12)
            .margin_bottom(18)
            .margin_start(12)
            .margin_end(12)
            .build();
        let header = gtk::Box::builder().spacing(10).build();
        let icon = gtk::Image::builder()
            .pixel_size(32)
            .css_classes(["dimmed"])
            .build();
        let names = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .build();
        let name = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .selectable(true)
            .css_classes(["heading"])
            .build();
        let model = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .selectable(true)
            .css_classes(["dimmed"])
            .build();
        names.append(&name);
        names.append(&model);
        header.append(&icon);
        header.append(&names);
        page.append(&header);

        let status = adw::PreferencesGroup::new();
        let identity = adw::PreferencesGroup::new();
        let connection = adw::PreferencesGroup::new();
        let connected = adw::PreferencesGroup::builder()
            .title("Connected Devices")
            .build();
        let (state, system, usb_id, serial, ecid) = (
            property("State"),
            property("System"),
            property("USB ID"),
            property("Serial Number"),
            property("ECID"),
        );
        for row in [&state, &system, &usb_id, &serial, &ecid] {
            identity.add(row);
        }
        let (port, label, usb, voltage, power, output, reserved, sharing) = (
            property("Port"),
            property("Label"),
            property("USB"),
            property("Voltage"),
            property("Power"),
            property("Output"),
            property("Reserved"),
            property("Internet Sharing"),
        );
        let (partner, orientation) = (property("PD Partner"), property("Orientation"));
        for row in [
            &port,
            &label,
            &usb,
            &partner,
            &orientation,
            &voltage,
            &power,
            &output,
            &reserved,
            &sharing,
        ] {
            connection.add(row);
        }
        let cable = adw::PreferencesGroup::builder()
            .title("Cable Details")
            .build();
        let (cable_kind, cable_current, cable_usb) =
            (property("Type"), property("Current"), property("USB"));
        for row in [&cable_kind, &cable_current, &cable_usb] {
            cable.add(row);
        }
        let policy = PolicyEditor::new();
        let controls = adw::PreferencesGroup::new();
        let power_actions = ["win.power-on", "win.power-off", "win.power-cycle"].map(|name| {
            let action = adw::ButtonRow::builder().action_name(name).build();
            controls.add(&action);
            action
        });
        let timeline = gtk::Button::with_label("Power Timeline");
        page.append(&status);
        page.append(&identity);
        page.append(&connection);
        page.append(&cable);
        page.append(&controls);
        page.append(&policy.widget);
        page.append(&timeline);
        page.append(&connected);
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&page)
            .build();

        let widget = gtk::Stack::new();
        widget.add_named(&empty, Some("empty"));
        widget.add_named(&scrolled, Some("device"));
        Self {
            widget,
            summary,
            turn_on,
            off_icon,
            remaining,
            finishes: RefCell::default(),
            header,
            icon,
            name,
            model,
            status,
            status_rows: RefCell::default(),
            shown_status: RefCell::default(),
            progress: RefCell::default(),
            identity,
            state,
            system,
            usb_id,
            serial,
            ecid,
            port,
            label,
            usb,
            partner,
            orientation,
            voltage: Voltage::new(voltage),
            power,
            output,
            reserved,
            sharing,
            connection,
            cable,
            cable_kind,
            cable_current,
            cable_usb,
            policy,
            controls,
            power_actions,
            timeline,
            connected,
            connected_rows: RefCell::default(),
        }
    }

    pub fn show(&self, selected: &[Device], power: bool, labels: [Option<&str>; 3]) {
        self.policy.widget.set_visible(power);
        self.policy.show(if power { selected } else { &[] });
        self.controls
            .set_visible(power && labels.iter().any(Option::is_some));
        for (button, label) in self.power_actions.iter().zip(labels) {
            button.set_visible(power && label.is_some());
            if let Some(label) = label {
                button.set_title(label);
            }
        }
        let single = match selected {
            [device] if power => Some(device),
            _ => None,
        };
        self.voltage.show(single);
        self.timeline.set_visible(single.is_some());
        if power && !selected.is_empty() {
            return self.show_power(selected);
        }
        self.connection.set_visible(true);
        self.output.set_visible(false);
        self.reserved.set_visible(false);
        let off =
            matches!(selected, [device] if !device.port.enabled && device.port.fault.is_none());
        self.turn_on.set_visible(off);
        self.off_icon.set_visible(off);
        self.summary.set_visible(!off);
        match selected {
            [] => self.summary.set_label("No Selection"),
            [_] if off => self.turn_on.set_label(labels[0].unwrap_or("Port Off")),
            [device] if device.port.status == PortStatus::Empty => {
                self.summary.set_label("No Device Connected");
            }
            [device] => return self.show_device(device),
            _ => self
                .summary
                .set_label(&format!("{} Ports Selected", selected.len())),
        }
        self.shown_status.take();
        self.progress.take();
        *self.finishes.borrow_mut() = model::restore_finishes(selected);
        self.tick();
        self.widget.set_visible_child_name("empty");
    }

    fn show_power(&self, selected: &[Device]) {
        self.widget.set_visible_child_name("device");
        self.identity.set_visible(false);
        self.connected.set_visible(false);
        self.cable.set_visible(false);
        let [device] = selected else {
            self.header.set_visible(true);
            self.icon.set_visible(false);
            self.name
                .set_label(&format!("{} Ports Selected", selected.len()));
            self.model.set_visible(false);
            self.status.set_visible(false);
            self.shown_status.take();
            self.progress.take();
            self.connection.set_visible(false);
            return;
        };
        self.show_header(device);
        self.show_status(device);
        self.connection.set_visible(true);
        self.show_port(device);
        let port = &device.port;
        for row in [&self.usb, &self.partner, &self.orientation] {
            row.set_visible(false);
        }
        self.sharing.set_visible(false);
        show_value(&self.power, Some(&device.power()));
        show_value(&self.output, device.output());
        show_value(
            &self.reserved,
            (port.feed == Supply::External || port.reserved_mw > 0)
                .then(|| model::watts(port.reserved_mw))
                .as_deref(),
        );
    }

    fn show_header(&self, device: &Device) {
        self.icon.set_visible(true);
        self.icon
            .set_icon_name(Some(device.kind().unwrap_or(model::UNKNOWN_ICON)));
        let name = device.name();
        self.header.set_visible(name.is_some());
        self.name.set_label(name.unwrap_or_default());
        self.name.set_tooltip_text(name);
        self.model
            .set_label(device.port.model.as_deref().unwrap_or_default());
        self.model.set_visible(device.port.model.is_some());
    }

    fn show_port(&self, device: &Device) {
        self.port.set_subtitle(&format!(
            "{} · {}",
            device.hub_title,
            device.port.number.number()
        ));
        show_value(&self.label, device.port.label.as_deref());
    }

    fn show_device(&self, device: &Device) {
        self.widget.set_visible_child_name("device");
        self.show_header(device);
        self.show_status(device);

        let port = &device.port;
        self.identity.set_visible(device.has_identity());
        show_value(&self.state, device.state());
        self.system.set_visible(port.system.is_some());
        if let Some(system) = &port.system {
            self.system.set_title(&system.os);
            self.system
                .set_subtitle(&format!("{} ({})", system.version, system.build));
        }
        let usb = port.usb_device.as_ref();
        show_value(&self.usb_id, usb.map(model::usb_id).as_deref());
        self.usb_id
            .set_tooltip_text(usb.and_then(|usb| usb.vendor.as_deref()));
        show_value(&self.serial, port.serial.as_deref());
        show_value(&self.ecid, device.ecid().as_deref());

        self.show_port(device);
        show_value(&self.usb, model::usb_title(port).as_deref());
        let partner = port.pd_partner.as_ref().map(|partner| {
            let id = model::usb_id(partner);
            match &partner.vendor {
                Some(vendor) => format!("{vendor} ({id})"),
                None => id,
            }
        });
        show_value(&self.partner, partner.as_deref());
        show_value(&self.orientation, port.orientation.as_deref());
        show_value(&self.power, Some(&device.power()));
        self.sharing.set_visible(device.sharing.is_some());
        let problem = device
            .sharing
            .as_ref()
            .and_then(|sharing| sharing.problem.as_deref());
        set_class(&self.sharing, "alert", problem.is_some());
        self.sharing
            .set_subtitle(problem.unwrap_or(if device.shares_internet() {
                "Active"
            } else {
                "Inactive"
            }));
        self.cable.set_visible(port.cable.is_some());
        if let Some(cable) = &port.cable {
            let kind = if cable.active { "Active" } else { "Passive" };
            let label = if cable.supported {
                kind.to_owned()
            } else {
                format!("{kind} (unsupported)")
            };
            show_value(&self.cable_kind, Some(&label));
            let current = cable.milliamps.map(|current| match current {
                0 => "None".into(),
                current => model::amps(current.into()),
            });
            show_value(&self.cable_current, current.as_deref());
            show_value(&self.cable_usb, cable.usb.as_deref());
        }
        self.show_connected(&port.connected_devices);
    }

    fn show_connected(&self, devices: &[UsbIdentity]) {
        self.connected.set_visible(!devices.is_empty());
        let mut rows = self.connected_rows.borrow_mut();
        if rows.iter().map(|(device, _)| device).eq(devices) {
            return;
        }
        for (_, row) in rows.drain(..) {
            self.connected.remove(&row);
        }
        for device in devices {
            let row = property(device.product.as_deref().unwrap_or("Unknown Device"));
            row.set_subtitle(&model::usb_id(device));
            row.set_tooltip_text(device.vendor.as_deref());
            self.connected.add(&row);
            rows.push((device.clone(), row));
        }
    }

    fn show_status(&self, device: &Device) {
        let status = Status {
            attention: device.note(),
            installed: device.installed_system(),
            operations: device.port.operations.clone(),
            finish: match device.port.status {
                PortStatus::Working { finish_at, .. } => finish_at,
                _ => None,
            },
            activity: match device.port.status {
                // A running operation shows its own restart.
                PortStatus::Restarting
                    if device
                        .port
                        .operations
                        .iter()
                        .any(|op| op.state == OperationState::Running) =>
                {
                    None
                }
                PortStatus::Restarting | PortStatus::EnteringDfu | PortStatus::DfuUnconfirmed => {
                    device.activity()
                }
                _ if device.port.operations.is_empty() => device.activity(),
                _ => None,
            },
            mark: device.mark(),
            needs: device.needs.clone(),
        };
        if self.shown_status.borrow().as_ref() == Some(&status) {
            return;
        }
        self.progress.take();
        for row in self.status_rows.take() {
            self.status.remove(&row);
        }
        let mut rows: Vec<gtk::Widget> = Vec::new();
        if let Some(note) = &status.attention {
            let row = row_content();
            let icon =
                gtk::Image::from_icon_name(if note.alert { WARNING_ICON } else { INFO_ICON });
            icon.set_valign(gtk::Align::Start);
            set_class(&icon, "error", note.alert);
            row.append(&icon);
            let label = message(note.detail.as_deref().unwrap_or(&note.text));
            label.remove_css_class("caption");
            row.append(&label);
            rows.push(preferences_row(&row));
        }
        for op in &status.operations {
            let row = row_content();
            let column = column();
            if op.state == OperationState::Running && op.kind != JobKind::AdvanceSetup {
                column.append(&operation_heading(op, Some(&op.status)));
                if let Mark::Progress(fraction) = status.mark {
                    column.append(&installation_bar(fraction));
                }
                let detail = ProgressDetail::new(op.detail.as_deref(), status.finish);
                column.append(&detail.widget);
                *self.progress.borrow_mut() = Some(detail);
            } else {
                prefix(&row, Mark::from(op.state).into(), &op.status);
                let value = match op.state {
                    OperationState::Complete if op.kind == JobKind::Restore => {
                        status.installed.as_deref()
                    }
                    OperationState::Complete => None,
                    OperationState::Intervention | OperationState::Failed
                        if op.detail.is_some() =>
                    {
                        None
                    }
                    _ => Some(op.status.as_str()),
                };
                column.append(&operation_heading(op, value));
                if let Some(text) = &op.detail {
                    column.append(&message(text));
                }
            }
            row.append(&column);
            rows.push(preferences_row(&row));
        }
        if let Some(activity) = &status.activity {
            let row = row_content();
            prefix(&row, status.mark.into(), activity);
            row.append(&gtk::Label::new(Some(activity)));
            rows.push(preferences_row(&row));
        }
        if let Some(needs) = &status.needs {
            let row = adw::ActionRow::builder()
                .title(&needs.reason)
                .use_markup(false)
                .title_lines(0)
                .build();
            row.add_prefix(&gtk::Image::from_icon_name(WARNING_ICON));
            rows.push(row.upcast());
            if let Some(url) = needs.url.clone() {
                let get = adw::ButtonRow::builder()
                    .title(format!("Get {}", needs.name))
                    .end_icon_name("adw-external-link-symbolic")
                    .build();
                get.connect_activated(move |row| {
                    gtk::UriLauncher::new(&url).launch(
                        row.root().and_downcast_ref::<gtk::Window>(),
                        None::<&gio::Cancellable>,
                        |_| {},
                    );
                });
                rows.push(get.upcast());
            }
        }
        for row in &rows {
            self.status.add(row);
        }
        self.status.set_visible(!rows.is_empty());
        *self.status_rows.borrow_mut() = rows;
        *self.shown_status.borrow_mut() = Some(status);
        self.tick();
    }

    pub fn tick(&self) {
        let now = model::now();
        if let Some(progress) = self.progress.borrow().as_ref() {
            progress.tick(now);
        }
        let minutes = model::minutes_remaining(self.finishes.borrow().iter().copied(), now);
        self.remaining
            .set_label(&minutes.map(model::time_remaining).unwrap_or_default());
        self.remaining.set_visible(minutes.is_some());
    }
}

fn show_value(row: &adw::ActionRow, value: Option<&str>) {
    row.set_visible(value.is_some());
    row.set_subtitle(value.unwrap_or_default());
}
