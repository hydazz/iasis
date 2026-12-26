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
    Prerequisite, StepKind, StepState,
    display::{Fact, PortDetails, Remark},
};

use crate::{
    model::{self, Device, DeviceActions, Mark},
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
        let minutes = model::minutes_remaining(self.finish, now);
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

fn operation_heading(op: &OperationSummary, value: Option<&str>) -> gtk::Box {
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

/// Facts in the agent's order and words. A row lasts until a label at or before it changes, so
/// a changing value keeps its selection and a live reading keeps its stream.
pub struct Facts {
    parent: Parent,
    /// The label leads, as a device's name does. Otherwise the value does.
    titled: bool,
    rows: RefCell<Vec<FactRow>>,
    voltage: Rc<Voltage>,
}

struct FactRow {
    label: String,
    live: bool,
    info: Option<String>,
    row: adw::ActionRow,
}

enum Parent {
    Group(adw::PreferencesGroup),
    Expander(adw::ExpanderRow),
}

impl Facts {
    pub fn new(group: &adw::PreferencesGroup) -> Self {
        Self::within(Parent::Group(group.clone()), false)
    }

    fn within(parent: Parent, titled: bool) -> Self {
        Self {
            parent,
            titled,
            rows: RefCell::default(),
            voltage: Voltage::new(property("Voltage")),
        }
    }

    /// `live` is the port whose readings stay current.
    pub fn show(&self, facts: &[Fact], live: Option<&Device>) {
        let mut rows = self.rows.borrow_mut();
        let kept = rows
            .iter()
            .zip(facts)
            .take_while(|(item, fact)| {
                item.label == fact.label
                    && item.live == fact.live.is_some()
                    && item.info == fact.info
            })
            .count();
        for FactRow { row, .. } in rows.drain(kept..) {
            match &self.parent {
                Parent::Group(group) => group.remove(&row),
                Parent::Expander(expander) => expander.remove(&row),
            }
        }
        for fact in &facts[kept..] {
            let row = if fact.live.is_some() {
                self.voltage.row.set_title(&fact.label);
                self.voltage.row.clone()
            } else if self.titled {
                adw::ActionRow::builder()
                    .title(&fact.label)
                    .use_markup(false)
                    .title_selectable(true)
                    .subtitle_selectable(true)
                    .build()
            } else {
                property(&fact.label)
            };
            if let Some(info) = &fact.info {
                let text = gtk::Label::builder()
                    .label(info)
                    .wrap(true)
                    .max_width_chars(34)
                    .margin_top(8)
                    .margin_bottom(8)
                    .margin_start(8)
                    .margin_end(8)
                    .build();
                let button = gtk::MenuButton::builder()
                    .icon_name(INFO_ICON)
                    .has_frame(false)
                    .valign(gtk::Align::Center)
                    .popover(&gtk::Popover::builder().child(&text).build())
                    .build();
                button.update_property(&[gtk::accessible::Property::Label(&format!(
                    "About {}",
                    fact.label
                ))]);
                row.add_suffix(&button);
            }
            match &self.parent {
                Parent::Group(group) => group.add(&row),
                Parent::Expander(expander) => expander.add_row(&row),
            }
            rows.push(FactRow {
                label: fact.label.clone(),
                live: fact.live.is_some(),
                info: fact.info.clone(),
                row,
            });
        }
        for (FactRow { row, .. }, fact) in rows.iter().zip(facts) {
            if fact.live.is_none() {
                row.set_subtitle(&fact.value);
            }
            row.set_tooltip_text(fact.help.as_deref());
            set_class(row, "alert", fact.alert);
        }
        let live = live.filter(|_| facts.iter().any(|fact| fact.live.is_some()));
        self.voltage.show(live);
        match &self.parent {
            Parent::Group(group) => group.set_visible(!facts.is_empty()),
            Parent::Expander(expander) => expander.set_visible(!facts.is_empty()),
        }
    }
}

/// What the status group shows, to rebuild it only when that changes.
#[derive(Clone, Default, PartialEq)]
struct Status {
    attention: Option<Remark>,
    installed: Option<String>,
    operations: Vec<OperationSummary>,
    finish: Option<DateTime<Utc>>,
    activity: Option<String>,
    mark: Mark,
    needs: Option<Prerequisite>,
}

pub struct Inspector {
    pub widget: gtk::Stack,
    scrolled: gtk::ScrolledWindow,
    summary: gtk::Label,
    turn_on: gtk::Button,
    header: gtk::Box,
    icon: gtk::Image,
    name: gtk::Label,
    model: gtk::Label,
    status: adw::PreferencesGroup,
    status_rows: RefCell<Vec<gtk::Widget>>,
    shown_status: RefCell<Option<Status>>,
    progress: RefCell<Option<ProgressDetail>>,
    identity: Facts,
    /// The connection, or the port's power while the window shows power.
    connection: Facts,
    cable: Facts,
    cable_group: adw::PreferencesGroup,
    pub policy: Rc<PolicyEditor>,
    controls: adw::PreferencesGroup,
    power_actions: [adw::ButtonRow; 2],
    pub timeline: gtk::Button,
    connected: Facts,
}

impl Inspector {
    pub fn new() -> Self {
        let ui = gtk::Builder::from_string(include_str!("inspector.ui"));
        let widget = gtk::Stack::new();
        let summary: gtk::Label = ui.object("summary").unwrap();
        let scrolled: gtk::ScrolledWindow = ui.object("device").unwrap();
        ui.object::<gtk::Image>("off-icon")
            .unwrap()
            .set_icon_name(Some(crate::row::POWER_OFF_ICON));
        widget.add_named(&summary, Some("empty"));
        widget.add_named(&ui.object::<gtk::Box>("off").unwrap(), Some("off"));
        widget.add_named(&scrolled, Some("device"));

        let group = |name| ui.object::<adw::PreferencesGroup>(name).unwrap();
        Self {
            widget,
            scrolled,
            summary,
            turn_on: ui.object("turn-on").unwrap(),
            header: ui.object("header").unwrap(),
            icon: ui.object("icon").unwrap(),
            name: ui.object("name").unwrap(),
            model: ui.object("model").unwrap(),
            status: group("status"),
            status_rows: RefCell::default(),
            shown_status: RefCell::default(),
            progress: RefCell::default(),
            identity: Facts::new(&group("identity")),
            connection: Facts::new(&group("connection")),
            cable: Facts::within(Parent::Expander(ui.object("cable").unwrap()), false),
            cable_group: group("cable-group"),
            policy: PolicyEditor::new(group("policy")),
            controls: group("controls"),
            power_actions: ["power-on", "power-off"].map(|id| ui.object(id).unwrap()),
            timeline: ui.object("timeline").unwrap(),
            connected: Facts::within(Parent::Group(group("connected")), true),
        }
    }

    pub fn scroll_to_top(&self) {
        self.scrolled.vadjustment().set_value(0.0);
    }

    pub fn show(&self, selected: &[Device], power: bool, actions: &DeviceActions) {
        let [mut on, mut off, _] = actions.power_labels();
        self.policy.widget.set_visible(power);
        self.policy.show(if power { selected } else { &[] });
        let single = match selected {
            [device] => Some(device),
            _ => None,
        };
        let controls = single.is_some_and(|d| d.port.fault.is_some() || !d.port.enabled);
        // The switch can briefly be busy during negotiation. Keep its place
        // and let the same window action control its sensitivity.
        if power && let Some(device) = single {
            if device.port.enabled {
                off.get_or_insert("Turn Power Off");
            } else {
                on.get_or_insert("Turn Power On");
            }
        }
        self.controls
            .set_visible((power || controls) && (on.is_some() || off.is_some()));
        for (button, label) in self.power_actions.iter().zip([on, off]) {
            button.set_visible(label.is_some());
            if let Some(label) = label {
                button.set_title(label);
            }
        }
        self.timeline.set_visible(power && single.is_some());

        if let Some(device) = single {
            if power {
                self.show_power(device);
                return;
            }
            if device.port.fault.is_some()
                || device.is_present()
                || (device.port.enabled && device.port.status != PortStatus::Empty)
            {
                self.show_device(device);
                return;
            }
        }
        self.shown_status.take();
        self.progress.take();
        if power && selected.len() > 1 {
            self.widget.set_visible_child_name("device");
            self.header.set_visible(false);
            self.status.set_visible(false);
            self.show_details(None, &[], None);
            return;
        }
        match selected {
            [] => self.summary.set_label("No Selection"),
            [device] if !device.port.enabled => {
                self.turn_on.set_label(on.unwrap_or("Turn Power On"));
                self.widget.set_visible_child_name("off");
                return;
            }
            [_] => self.summary.set_label("No Device Connected"),
            ports => self
                .summary
                .set_label(&format!("{} Ports Selected", ports.len())),
        }
        self.widget.set_visible_child_name("empty");
    }

    fn show_power(&self, device: &Device) {
        self.widget.set_visible_child_name("device");
        // USB discovery doesn't change which port the controls operate.
        self.header.set_visible(false);
        self.show_status(device, true);
        self.show_details(None, &device.port.display.details.power, Some(device));
    }

    fn show_header(&self, device: &Device) {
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

    fn show_device(&self, device: &Device) {
        self.widget.set_visible_child_name("device");
        self.show_header(device);
        self.show_status(device, false);
        let details = &device.port.display.details;
        self.show_details(Some(details), &details.connection, Some(device));
    }

    /// The device's own facts are left out while the port is the subject.
    fn show_details(
        &self,
        device: Option<&PortDetails>,
        connection: &[Fact],
        live: Option<&Device>,
    ) {
        let facts = |facts: fn(&PortDetails) -> &Vec<Fact>| device.map_or(&[][..], |d| facts(d));
        self.identity.show(facts(|d| &d.identity), None);
        self.connection.show(connection, live);
        let cable = facts(|d| &d.cable);
        self.cable_group.set_visible(!cable.is_empty());
        self.cable.show(cable, None);
        self.connected.show(facts(|d| &d.connected), None);
    }

    fn show_status(&self, device: &Device, power: bool) {
        let display = &device.port.display;
        let status = if power {
            Status {
                attention: display.note.clone(),
                ..Status::default()
            }
        } else {
            Status {
                attention: display.note.clone(),
                installed: device.installed_system(),
                operations: device.port.operations.clone(),
                finish: match device.port.status {
                    PortStatus::Working { finish_at, .. } => finish_at,
                    _ => None,
                },
                activity: display
                    .activity
                    .as_ref()
                    .filter(|a| a.standalone)
                    .map(|a| a.help.clone()),
                mark: device.mark(),
                needs: device.needs.clone(),
            }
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
            if note.alert {
                let icon = gtk::Image::from_icon_name(WARNING_ICON);
                icon.set_valign(gtk::Align::Start);
                icon.add_css_class("error");
                row.append(&icon);
            }
            let label = message(&note.text);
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
    }
}
