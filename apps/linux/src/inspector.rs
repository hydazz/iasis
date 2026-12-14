//! The selected device: what needs attention and the operation's steps, then its identity and
//! connection.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use chrono::{DateTime, Utc};
use gtk::gio;
use iasis_api::{EraseVerdict, OperationRun, OperationStep, Prerequisite, StepKind, StepState};

use crate::{
    model::{self, Device, Mark, Note},
    row::{Glyph, MarkView, WARNING_ICON, set_class},
};

pub const RESTORE_ICON: &str = "object-rotate-left-symbolic";
pub const REVIVE_ICON: &str = "tools.iasis-briefcase-medical-symbolic";

/// One step of an operation, with its progress, erase verdict and any error.
pub struct StepRow {
    pub widget: gtk::Box,
    mark: MarkView,
    title: gtk::Label,
    detail: gtk::Label,
    bar: gtk::ProgressBar,
    erase: gtk::Label,
    error: gtk::Label,
    progress: gtk::Box,
    caption: gtk::Label,
    time: gtk::Label,
    finish: Cell<Option<DateTime<Utc>>>,
}

impl StepRow {
    pub fn new() -> Self {
        let widget = gtk::Box::builder()
            .spacing(8)
            .margin_top(8)
            .margin_bottom(8)
            .margin_start(12)
            .margin_end(12)
            .build();
        let mark = MarkView::new(16);
        mark.widget.set_valign(gtk::Align::Start);
        mark.widget.set_margin_top(1);
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .hexpand(true)
            .build();
        let line = gtk::Box::builder().spacing(6).build();
        let title = gtk::Label::builder().xalign(0.0).build();
        let detail = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["dimmed"])
            .build();
        line.append(&title);
        line.append(&detail);
        let bar = gtk::ProgressBar::builder().visible(false).build();
        let small = |classes: &[&str]| {
            gtk::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .visible(false)
                .css_classes(classes)
                .build()
        };
        let erase = small(&["caption"]);
        let error = small(&["caption"]);
        error.set_selectable(true);
        let progress = gtk::Box::builder()
            .visible(false)
            .css_classes(["caption", "dimmed", "numeric"])
            .build();
        let caption = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let time = gtk::Label::new(None);
        progress.append(&caption);
        progress.append(&time);
        for child in [
            line.upcast_ref::<gtk::Widget>(),
            bar.upcast_ref(),
            erase.upcast_ref(),
            error.upcast_ref(),
            progress.upcast_ref(),
        ] {
            column.append(child);
        }
        widget.append(&mark.widget);
        widget.append(&column);
        Self {
            widget,
            mark,
            title,
            detail,
            bar,
            erase,
            error,
            progress,
            caption,
            time,
            finish: Cell::new(None),
        }
    }

    pub fn show(&self, step: &OperationStep, waiting_for_image: bool, show_erase_result: bool) {
        let glyph = match step.state {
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
            StepState::OnDevice => Glyph::Icon("phone-apple-iphone-symbolic"),
            StepState::Skipped => Glyph::Skipped,
        };
        self.mark.show(glyph, Some(&model::state_title(step)));
        self.title
            .set_label(&if step.state == StepState::NotStarted {
                model::state_title(step)
            } else {
                model::kind_title(step.kind).to_owned()
            });
        set_class(
            &self.title,
            "dimmed",
            matches!(step.state, StepState::Pending | StepState::Skipped),
        );
        let detail = model::step_detail(step);
        self.detail.set_label(detail.as_deref().unwrap_or_default());
        self.detail.set_tooltip_text(detail.as_deref());

        let progress = model::active_restore_progress(step);
        self.bar.set_visible(progress.is_some());
        if let Some(progress) = progress {
            self.bar.set_fraction(f64::from(progress.percent) / 100.0);
        }
        match &step.erase {
            Some(erase) => {
                self.erase.set_label(&model::erase_title(erase));
                let failed = matches!(erase, EraseVerdict::Failed { .. });
                set_class(&self.erase, "error", failed);
                set_class(&self.erase, "dimmed", !failed);
                self.erase
                    .set_visible(failed || (show_erase_result && step.state != StepState::Active));
            }
            None => self.erase.set_visible(false),
        }
        let message = step
            .prompt
            .map(|prompt| prompt.instruction())
            .or(step.error.as_deref());
        self.error.set_label(message.unwrap_or_default());
        self.error.set_visible(message.is_some());
        let caption = progress
            .map(|progress| progress.name.as_str())
            .filter(|name| !name.is_empty());
        self.caption.set_label(caption.unwrap_or_default());
        self.caption.set_visible(caption.is_some());
        self.finish.set(
            step.estimated_completion_at
                .filter(|_| model::is_active_restore(step)),
        );
        self.progress.set_visible(
            step.error.is_none()
                && !waiting_for_image
                && (caption.is_some() || self.finish.get().is_some()),
        );
        self.tick(model::now());
    }

    /// Keeps the time visible when the phase is too long to show whole.
    pub fn tick(&self, now: DateTime<Utc>) {
        let minutes = self
            .finish
            .get()
            .and_then(|finish| model::minutes_remaining([Some(finish)], now));
        match minutes {
            Some(minutes) => {
                let separator = if self.caption.is_visible() {
                    " — "
                } else {
                    ""
                };
                self.time
                    .set_label(&format!("{separator}{}", model::about_minutes(minutes)));
                self.time.set_visible(true);
            }
            None => self.time.set_visible(false),
        }
    }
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
    run: Option<OperationRun>,
    activity: Option<String>,
    mark: Mark,
    needs: Option<Prerequisite>,
    waiting_for_image: bool,
}

pub struct Inspector {
    pub widget: gtk::Stack,
    summary: gtk::Label,
    remaining: gtk::Label,
    /// When each selected restore in progress should finish, if known.
    finishes: RefCell<Vec<Option<DateTime<Utc>>>>,
    icon: gtk::Image,
    name: gtk::Label,
    model: gtk::Label,
    status: adw::PreferencesGroup,
    status_rows: RefCell<Vec<gtk::Widget>>,
    steps: RefCell<Vec<StepRow>>,
    shown_status: RefCell<Option<Status>>,
    identity: adw::PreferencesGroup,
    state: adw::ActionRow,
    system: adw::ActionRow,
    serial: adw::ActionRow,
    ecid: adw::ActionRow,
    port: adw::ActionRow,
    usb: adw::ActionRow,
    power: adw::ActionRow,
    sharing: adw::ActionRow,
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
        empty.append(&summary);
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
        let (state, system, serial, ecid) = (
            property("State"),
            property("System"),
            property("Serial Number"),
            property("ECID"),
        );
        for row in [&state, &system, &serial, &ecid] {
            identity.add(row);
        }
        let (port, usb, power, sharing) = (
            property("Port"),
            property("USB"),
            property("Power"),
            property("Internet Sharing"),
        );
        for row in [&port, &usb, &power, &sharing] {
            connection.add(row);
        }
        page.append(&status);
        page.append(&identity);
        page.append(&connection);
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
            remaining,
            finishes: RefCell::default(),
            icon,
            name,
            model,
            status,
            status_rows: RefCell::default(),
            steps: RefCell::default(),
            shown_status: RefCell::default(),
            identity,
            state,
            system,
            serial,
            ecid,
            port,
            usb,
            power,
            sharing,
        }
    }

    /// Shows one selected device, or how many ports are selected.
    pub fn show(&self, selected: &[Device], selection: usize) {
        let [device] = selected else {
            self.summary.set_label(&match selection {
                0 | 1 => "No Selection".to_owned(),
                count => format!("{count} Ports Selected"),
            });
            *self.finishes.borrow_mut() = if selection > 1 {
                model::restore_finishes(selected)
            } else {
                Vec::new()
            };
            self.tick();
            self.widget.set_visible_child_name("empty");
            self.shown_status.take();
            return;
        };
        self.widget.set_visible_child_name("device");
        self.icon
            .set_icon_name(Some(device.kind().unwrap_or(model::UNKNOWN_ICON)));
        let name = device.name();
        self.name.set_label(&name);
        self.name.set_tooltip_text(Some(&name));
        self.model
            .set_label(device.port.model.as_deref().unwrap_or_default());
        self.model.set_visible(device.port.model.is_some());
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
        show_value(&self.serial, port.serial.as_deref());
        show_value(&self.ecid, device.ecid().as_deref());

        self.port
            .set_subtitle(&format!("{} · {}", device.hub_title, port.number.number()));
        show_value(&self.usb, model::usb_title(port).as_deref());
        self.power.set_visible(port.power.is_some());
        if let Some(power) = &port.power {
            self.power.set_subtitle(&model::power_reading(power));
        }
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
    }

    fn show_status(&self, device: &Device) {
        let status = Status {
            attention: device.attention(),
            run: device.run().cloned(),
            activity: device.activity(),
            mark: device.mark(),
            needs: device.needs.clone(),
            waiting_for_image: device.port.awaiting.is_some(),
        };
        if self.shown_status.borrow().as_ref() == Some(&status) {
            return;
        }
        for row in self.status_rows.take() {
            self.status.remove(&row);
        }
        self.steps.borrow_mut().clear();
        let mut rows: Vec<gtk::Widget> = Vec::new();
        if let Some(note) = &status.attention {
            let row = adw::ActionRow::builder()
                .title(&note.text)
                .use_markup(false)
                .title_lines(0)
                .subtitle_lines(0)
                .subtitle_selectable(true)
                .build();
            if let Some(detail) = &note.detail {
                row.set_subtitle(detail);
            }
            set_class(&row, "alert-title", note.alert);
            rows.push(row.upcast());
        }
        if let Some(run) = &status.run {
            if run.no_changes() {
                rows.push(
                    adw::ActionRow::builder()
                        .title("No changes were needed.")
                        .build()
                        .upcast(),
                );
            }
            let mut steps = self.steps.borrow_mut();
            for step in &run.steps {
                let view = StepRow::new();
                view.show(step, status.waiting_for_image, false);
                rows.push(
                    adw::PreferencesRow::builder()
                        .child(&view.widget)
                        .activatable(false)
                        .selectable(false)
                        .build()
                        .upcast(),
                );
                steps.push(view);
            }
        } else if let Some(activity) = &status.activity {
            let line = gtk::Box::builder()
                .spacing(8)
                .margin_top(10)
                .margin_bottom(10)
                .margin_start(12)
                .margin_end(12)
                .build();
            let mark = MarkView::new(16);
            mark.show(status.mark.into(), Some(activity));
            line.append(&mark.widget);
            line.append(&gtk::Label::builder().label(activity).xalign(0.0).build());
            rows.push(
                adw::PreferencesRow::builder()
                    .child(&line)
                    .activatable(false)
                    .selectable(false)
                    .build()
                    .upcast(),
            );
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
    }

    pub fn tick(&self) {
        let now = model::now();
        for step in self.steps.borrow().iter() {
            step.tick(now);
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
