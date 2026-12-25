//! Recent jobs in a table, with the selected job's timing and steps in the inspector.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use adw::prelude::*;
use chrono::{DateTime, Utc};
use gtk::{gdk, gio, glib};
use iasis_api::{JobKind, JobRecord, OperationSummary, State};

use crate::{
    app::App,
    inspector::{self, ProgressDetail, property},
    model,
    row::MarkView,
    window::OFFLINE_ICON,
};

const HISTORY_ICON: &str = "document-open-recent-symbolic";

struct JobRow {
    row: gtk::ListBoxRow,
    id: u64,
    started: gtk::Label,
    icon: gtk::Image,
    device: gtk::Label,
    serial: gtk::Label,
    port: gtk::Label,
    result: gtk::Box,
    operations: RefCell<Vec<OperationSummary>>,
}

/// Where the selected job ran, when, and its steps.
struct JobInspector {
    widget: gtk::Stack,
    scrolled: gtk::ScrolledWindow,
    hub: adw::ActionRow,
    port: adw::ActionRow,
    started: adw::ActionRow,
    finished: adw::ActionRow,
    duration: adw::ActionRow,
    cancel: gtk::Button,
    steps: adw::PreferencesGroup,
    step_rows: RefCell<Vec<gtk::Widget>>,
    progress: RefCell<Option<ProgressDetail>>,
    shown: RefCell<Option<JobRecord>>,
}

impl JobInspector {
    fn new() -> Self {
        let empty = gtk::Label::builder()
            .label("No Selection")
            .css_classes(["title-4", "dimmed"])
            .margin_start(12)
            .margin_end(12)
            .build();
        let page = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .margin_top(12)
            .margin_bottom(18)
            .margin_start(12)
            .margin_end(12)
            .build();
        let (hub, port) = (property("Hub"), property("Port"));
        let place = adw::PreferencesGroup::new();
        place.add(&hub);
        place.add(&port);
        let (started, finished, duration) = (
            property("Started"),
            property("Finished"),
            property("Duration"),
        );
        let times = adw::PreferencesGroup::new();
        for row in [&started, &finished, &duration] {
            row.add_css_class("numeric");
            times.add(row);
        }
        let steps = adw::PreferencesGroup::builder().title("Steps").build();
        let cancel = gtk::Button::with_label("Cancel Job");
        page.append(&place);
        page.append(&cancel);
        page.append(&times);
        page.append(&steps);
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&page)
            .build();
        let widget = gtk::Stack::new();
        widget.add_named(&empty, Some("empty"));
        widget.add_named(&scrolled, Some("job"));
        Self {
            widget,
            scrolled,
            hub,
            port,
            started,
            finished,
            duration,
            cancel,
            steps,
            step_rows: RefCell::default(),
            progress: RefCell::default(),
            shown: RefCell::default(),
        }
    }

    fn show(&self, selected: Option<(&JobRecord, &str)>) {
        let Some((job, hub)) = selected else {
            self.widget.set_visible_child_name("empty");
            for row in self.step_rows.take() {
                self.steps.remove(&row);
            }
            self.progress.take();
            self.shown.take();
            return;
        };
        self.widget.set_visible_child_name("job");
        self.cancel.set_visible(job.can_cancel);
        self.hub.set_subtitle(hub);
        self.port.set_subtitle(&job.port.number().to_string());
        self.started
            .set_subtitle(&model::local_time(job.started_at));
        self.finished.set_visible(job.finished_at.is_some());
        if let Some(finished) = job.finished_at {
            self.finished.set_subtitle(&model::local_time(finished));
        }
        self.duration.set_title(if job.finished_at.is_some() {
            "Duration"
        } else {
            "Elapsed"
        });
        let previous = self.shown.replace(Some(job.clone()));
        self.tick(model::now());
        let same_job = previous.as_ref().map(|shown| shown.id) == Some(job.id);
        if same_job && previous.is_some_and(|shown| shown.run == job.run) {
            return;
        }
        if !same_job {
            self.scrolled.vadjustment().set_value(0.0);
        }
        for row in self.step_rows.take() {
            self.steps.remove(&row);
        }
        self.progress.take();
        let rows: Vec<gtk::Widget> = job
            .run
            .steps
            .iter()
            .map(|step| {
                let (row, progress) = inspector::step_row(step);
                if progress.is_some() {
                    self.progress.replace(progress);
                }
                inspector::preferences_row(&row)
            })
            .collect();
        for row in &rows {
            self.steps.add(row);
        }
        *self.step_rows.borrow_mut() = rows;
    }

    fn tick(&self, now: DateTime<Utc>) {
        if let Some(job) = self.shown.borrow().as_ref() {
            self.duration
                .set_subtitle(&model::duration_text(model::job_duration(job, now)));
        }
        if let Some(progress) = self.progress.borrow().as_ref() {
            progress.tick(now);
        }
    }
}

pub struct Activity {
    pub window: adw::Window,
    owner: Weak<App>,
    filter: adw::ToggleGroup,
    content: gtk::Stack,
    status: adw::StatusPage,
    split: adw::OverlaySplitView,
    list: gtk::ListBox,
    rows: RefCell<Vec<JobRow>>,
    columns: [gtk::SizeGroup; 5],
    inspector: JobInspector,
    jobs: RefCell<Vec<JobRecord>>,
}

impl Activity {
    pub fn new(owner: Weak<App>) -> Rc<Self> {
        let window = adw::Window::builder()
            .title("Activity")
            .default_width(1180)
            .default_height(570)
            // The table needs about 700 px, more for longer date formats.
            .width_request(760)
            .height_request(294)
            .build();
        if let Some(app) = owner.upgrade() {
            window.set_application(Some(&app.application));
        }
        let filter = adw::ToggleGroup::new();
        filter.add(
            adw::Toggle::builder()
                .name("restores")
                .label("Restores")
                .build(),
        );
        filter.add(adw::Toggle::builder().name("all").label("All Jobs").build());
        filter.set_active_name(Some("all"));
        let toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-right-symbolic")
            .tooltip_text("Show or hide details")
            .build();
        let header = adw::HeaderBar::builder().title_widget(&filter).build();
        header.pack_end(&toggle);

        let columns = std::array::from_fn(|_| gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal));
        let titles = gtk::Box::builder()
            .spacing(12)
            .margin_start(18)
            .margin_end(18)
            .margin_top(6)
            .margin_bottom(6)
            .css_classes(["caption-heading", "dimmed"])
            .build();
        // Device and Operations take the spare width, as their cells do in the rows.
        for ((title, expand), column) in [
            ("Started", false),
            ("Device", true),
            ("Serial Number", false),
            ("Port", false),
            ("Operations", true),
        ]
        .into_iter()
        .zip(&columns)
        {
            let label = gtk::Label::builder()
                .label(title)
                .xalign(0.0)
                .hexpand(expand)
                .build();
            column.add_widget(&label);
            titles.append(&label);
        }
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .activate_on_single_click(false)
            .css_classes(["navigation-sidebar"])
            .build();
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        let table = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        table.append(&titles);
        table.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        table.append(&scrolled);
        let status = adw::StatusPage::new();
        let content = gtk::Stack::new();
        content.add_named(&table, Some("table"));
        content.add_named(&status, Some("status"));

        let inspector = JobInspector::new();
        let split = adw::OverlaySplitView::builder()
            .content(&content)
            .sidebar(&inspector.widget)
            .sidebar_position(gtk::PackType::End)
            .sidebar_width_unit(adw::LengthUnit::Px)
            .min_sidebar_width(280.0)
            .max_sidebar_width(360.0)
            .sidebar_width_fraction(0.3)
            .show_sidebar(owner.upgrade().is_none_or(|app| app.activity_details.get()))
            .build();
        split
            .bind_property("show-sidebar", &toggle, "active")
            .bidirectional()
            .sync_create()
            .build();
        let view = adw::ToolbarView::builder().content(&split).build();
        view.add_top_bar(&header);
        window.set_content(Some(&view));
        let breakpoint = adw::Breakpoint::new(
            // Below this, the table and the pane don't fit side by side.
            adw::BreakpointCondition::parse("max-width: 1080sp").expect("a valid condition"),
        );
        breakpoint.add_setter(&split, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(breakpoint);

        let this = Rc::new(Self {
            window,
            owner,
            filter: filter.clone(),
            content,
            status,
            split,
            list,
            rows: RefCell::default(),
            columns,
            inspector,
            jobs: RefCell::default(),
        });
        let weak = Rc::downgrade(&this);
        filter.connect_active_name_notify(move |_| {
            if let Some(this) = weak.upgrade() {
                this.show();
            }
        });
        let weak = Rc::downgrade(&this);
        this.list.connect_selected_rows_changed(move |_| {
            if let Some(this) = weak.upgrade() {
                this.show_detail();
            }
        });
        let split = this.split.downgrade();
        this.list.connect_row_activated(move |_, _| {
            if let Some(split) = split.upgrade() {
                split.set_show_sidebar(true);
            }
        });
        // The overlay opens and closes on its own as the window narrows and widens.
        let owner = this.owner.clone();
        this.split.connect_show_sidebar_notify(move |split| {
            if let Some(app) = owner.upgrade()
                && !split.is_collapsed()
            {
                app.activity_details.set(split.shows_sidebar());
            }
        });
        let weak = Rc::downgrade(&this);
        this.inspector.cancel.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade()
                && let Some(job) = this.selected().filter(|job| job.can_cancel)
                && let Some(app) = this.owner.upgrade()
            {
                app.perform_in(&this.window, iasis_api::Request::CancelJob { id: job.id });
            }
        });
        this.connect_context_menu();
        let weak = Rc::downgrade(&this);
        let ticker = glib::timeout_add_seconds_local(1, move || {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            this.inspector.tick(model::now());
            glib::ControlFlow::Continue
        });
        let ticker = RefCell::new(Some(ticker));
        // The window holds the view until it closes.
        let held = RefCell::new(Some(this.clone()));
        this.window.connect_close_request(move |_| {
            if let Some(ticker) = ticker.take() {
                ticker.remove();
            }
            held.take();
            glib::Propagation::Proceed
        });
        this.show();
        this
    }

    fn connect_context_menu(self: &Rc<Self>) {
        let copy = gio::SimpleAction::new("copy-serial", None);
        let weak = Rc::downgrade(self);
        copy.connect_activate(move |_, _| {
            if let Some(this) = weak.upgrade()
                && let Some(serial) = this.selected().and_then(|job| job.serial)
            {
                this.window.clipboard().set_text(&serial);
            }
        });
        let actions = gio::SimpleActionGroup::new();
        actions.add_action(&copy);
        self.window.insert_action_group("activity", Some(&actions));
        let click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |_, _, x, y| {
            let Some(this) = weak.upgrade() else { return };
            let Some(row) = this.list.row_at_y(y as i32) else {
                return;
            };
            this.list.select_row(Some(&row));
            if this.selected().and_then(|job| job.serial).is_none() {
                return;
            }
            let menu = gio::Menu::new();
            menu.append(Some("Copy Serial Number"), Some("activity.copy-serial"));
            crate::row::popup(&this.list, &menu, x, y);
        });
        self.list.add_controller(click);
    }

    fn selected(&self) -> Option<JobRecord> {
        let row = self.list.selected_row()?;
        let id = self.rows.borrow().iter().find(|shown| shown.row == row)?.id;
        self.jobs.borrow().iter().find(|job| job.id == id).cloned()
    }

    pub fn reveal(&self, id: u64) {
        let kind = self
            .jobs
            .borrow()
            .iter()
            .find(|job| job.id == id)
            .map(|job| job.kind);
        let Some(kind) = kind else { return };
        if kind != JobKind::Restore {
            self.filter.set_active_name(Some("all"));
        }
        if let Some(row) = self.rows.borrow().iter().find(|row| row.id == id) {
            self.list.select_row(Some(&row.row));
            self.split.set_show_sidebar(true);
            // Opening the window or changing the filter can leave the row awaiting layout.
            row.row.add_tick_callback(|row, _| {
                if !row.is_selected() {
                    return glib::ControlFlow::Break;
                }
                if row.height() == 0 {
                    return glib::ControlFlow::Continue;
                }
                // A focus change scrolls automatically. A repeated request needs an explicit scroll.
                if row.is_focus()
                    && let Some(viewport) = row
                        .ancestor(gtk::Viewport::static_type())
                        .and_downcast::<gtk::Viewport>()
                {
                    viewport.scroll_to(row, None);
                } else {
                    row.grab_focus();
                }
                glib::ControlFlow::Break
            });
        }
    }

    pub fn show(&self) {
        let Some(app) = self.owner.upgrade() else {
            return;
        };
        let state = app.state();
        let Some(state) = state.as_ref() else {
            self.status.set_icon_name(Some(OFFLINE_ICON));
            self.status.set_title("Agent Unavailable");
            self.status.set_description(Some(&glib::markup_escape_text(
                &app.problem()
                    .unwrap_or_else(|| "Connecting to the Iasis agent…".into()),
            )));
            self.content.set_visible_child_name("status");
            self.inspector.show(None);
            return;
        };
        self.show_jobs(state);
    }

    fn show_jobs(&self, state: &State) {
        let all = self.filter.active_name().as_deref() == Some("all");
        let jobs: Vec<_> = state
            .jobs
            .iter()
            .rev()
            .filter(|job| all || job.kind == JobKind::Restore)
            .collect();
        if jobs.is_empty() {
            self.status.set_icon_name(Some(HISTORY_ICON));
            self.status.set_title(if state.jobs.is_empty() {
                "No Recent Activity"
            } else {
                "No Recent Restores"
            });
            self.status.set_description(None);
            self.content.set_visible_child_name("status");
        } else {
            self.content.set_visible_child_name("table");
        }
        let ids: Vec<u64> = jobs.iter().map(|job| job.id).collect();
        let shown: Vec<u64> = self.rows.borrow().iter().map(|row| row.id).collect();
        if ids != shown {
            let selected = self.selected().map(|job| job.id);
            for row in self.rows.take() {
                self.list.remove(&row.row);
            }
            let rows: Vec<JobRow> = jobs.iter().map(|job| self.job_row(job.id)).collect();
            for row in &rows {
                self.list.append(&row.row);
            }
            *self.rows.borrow_mut() = rows;
            if let Some(row) = self
                .rows
                .borrow()
                .iter()
                .find(|row| Some(row.id) == selected)
            {
                self.list.select_row(Some(&row.row));
            }
        }
        for (row, job) in self.rows.borrow().iter().zip(&jobs) {
            let name = job.device.as_deref().unwrap_or("Apple Device");
            row.started.set_label(&model::local_time(job.started_at));
            row.icon
                .set_icon_name(Some(model::kind_icon(job.device_kind)));
            row.device.set_label(name);
            row.serial.set_label(job.serial.as_deref().unwrap_or("—"));
            row.port.set_label(&job.port.number().to_string());
            if *row.operations.borrow() != job.operations {
                while let Some(child) = row.result.first_child() {
                    row.result.remove(&child);
                }
                for op in &job.operations {
                    let line = gtk::Box::builder().spacing(6).build();
                    let mark = MarkView::new(16);
                    mark.show(model::operation_mark(job, op).into(), None);
                    line.append(&mark.widget);
                    line.append(&inspector::operation_heading(op, Some(&op.status)));
                    line.set_tooltip_text(op.detail.as_deref());
                    row.result.append(&line);
                }
                row.operations.replace(job.operations.clone());
            }
        }
        *self.jobs.borrow_mut() = state.jobs.clone();
        self.show_detail_in(state);
    }

    fn job_row(&self, id: u64) -> JobRow {
        let line = gtk::Box::builder()
            .spacing(12)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();
        let started = gtk::Label::builder()
            .xalign(0.0)
            .css_classes(["numeric"])
            .build();
        let device_cell = gtk::Box::builder().spacing(8).width_request(140).build();
        let icon = gtk::Image::builder().css_classes(["dimmed"]).build();
        let device = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        device_cell.append(&icon);
        device_cell.append(&device);
        let serial = gtk::Label::builder()
            .xalign(0.0)
            .width_request(110)
            .selectable(false)
            .css_classes(["numeric"])
            .build();
        let port = gtk::Label::builder()
            .xalign(0.0)
            .width_request(36)
            .css_classes(["numeric"])
            .build();
        let result = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(3)
            .hexpand(true)
            .build();
        for (cell, column) in [
            started.upcast_ref::<gtk::Widget>(),
            device_cell.upcast_ref(),
            serial.upcast_ref(),
            port.upcast_ref(),
            result.upcast_ref(),
        ]
        .into_iter()
        .zip(&self.columns)
        {
            column.add_widget(cell);
            line.append(cell);
        }
        JobRow {
            row: gtk::ListBoxRow::builder().child(&line).build(),
            id,
            started,
            icon,
            device,
            serial,
            port,
            result,
            operations: RefCell::default(),
        }
    }

    fn show_detail(&self) {
        if let Some(app) = self.owner.upgrade()
            && let Some(state) = app.state().as_ref()
        {
            self.show_detail_in(state);
        }
    }

    fn show_detail_in(&self, state: &State) {
        let job = self.selected();
        self.inspector.show(job.as_ref().map(|job| {
            let hub = state.hubs.iter().find(|hub| hub.serial == job.hub);
            (job, hub.map_or(job.hub.as_str(), |hub| hub.title.as_str()))
        }));
    }
}
