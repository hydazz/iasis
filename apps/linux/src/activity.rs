//! Recent jobs: each device's result, and the selected job's steps.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use iasis_api::{JobRecord, OperationRun, StepKind};

use crate::{app::App, inspector::StepRow, model, window::OFFLINE_ICON};

const HISTORY_ICON: &str = "document-open-recent-symbolic";

struct JobRow {
    row: gtk::ListBoxRow,
    id: u64,
    icon: gtk::Image,
    device: gtk::Label,
    serial: gtk::Label,
    port: gtk::Label,
    result: gtk::Label,
    follow_up: gtk::Label,
}

pub struct Activity {
    pub window: adw::Window,
    owner: Weak<App>,
    all: Cell<bool>,
    content: gtk::Stack,
    status: adw::StatusPage,
    list: gtk::ListBox,
    rows: RefCell<Vec<JobRow>>,
    columns: [gtk::SizeGroup; 4],
    detail: gtk::Box,
    detail_title: gtk::Label,
    steps: gtk::Box,
    shown_steps: RefCell<Option<(u64, OperationRun)>>,
    step_rows: RefCell<Vec<StepRow>>,
    jobs: RefCell<Vec<JobRecord>>,
}

impl Activity {
    pub fn new(owner: Weak<App>) -> Rc<Self> {
        let window = adw::Window::builder()
            .title("Activity")
            .default_width(640)
            .default_height(480)
            .width_request(360)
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
        filter.set_active_name(Some("restores"));
        let header = adw::HeaderBar::builder().title_widget(&filter).build();

        let columns = [
            gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
        ];
        let titles = gtk::Box::builder()
            .spacing(12)
            .margin_start(18)
            .margin_end(18)
            .margin_top(6)
            .margin_bottom(6)
            .css_classes(["caption-heading", "dimmed"])
            .build();
        // Device and Result take the spare width, as their cells do in the rows.
        for ((title, expand), column) in [
            ("Device", true),
            ("Serial Number", false),
            ("Port", false),
            ("Result", true),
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
            .css_classes(["navigation-sidebar"])
            .build();
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        let detail_title = gtk::Label::builder()
            .xalign(0.0)
            .css_classes(["heading"])
            .margin_start(12)
            .margin_end(12)
            .build();
        let steps = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        let detail_column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_top(12)
            .margin_bottom(12)
            .build();
        detail_column.append(&detail_title);
        detail_column.append(&steps);
        let detail_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(210)
            .child(&detail_column)
            .build();
        let detail = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .visible(false)
            .build();
        detail.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        detail.append(&detail_scroll);
        let table = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        table.append(&titles);
        table.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        table.append(&scrolled);
        table.append(&detail);
        let status = adw::StatusPage::new();
        let content = gtk::Stack::new();
        content.add_named(&table, Some("table"));
        content.add_named(&status, Some("status"));
        let toolbar = adw::ToolbarView::builder().content(&content).build();
        toolbar.add_top_bar(&header);
        window.set_content(Some(&toolbar));

        let this = Rc::new(Self {
            window,
            owner,
            all: Cell::new(false),
            content,
            status,
            list,
            rows: RefCell::default(),
            columns,
            detail,
            detail_title,
            steps,
            shown_steps: RefCell::default(),
            step_rows: RefCell::default(),
            jobs: RefCell::default(),
        });
        let weak = Rc::downgrade(&this);
        filter.connect_active_name_notify(move |filter| {
            if let Some(this) = weak.upgrade() {
                this.all.set(filter.active_name().as_deref() == Some("all"));
                this.show();
            }
        });
        let weak = Rc::downgrade(&this);
        this.list.connect_selected_rows_changed(move |_| {
            if let Some(this) = weak.upgrade() {
                this.show_detail();
            }
        });
        this.connect_context_menu();
        let weak = Rc::downgrade(&this);
        let ticker = glib::timeout_add_seconds_local(1, move || {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let now = model::now();
            for step in this.step_rows.borrow().iter() {
                step.tick(now);
            }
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
            return;
        };
        if state.jobs.is_empty() {
            self.status.set_icon_name(Some(HISTORY_ICON));
            self.status.set_title("No Recent Activity");
            self.status.set_description(None);
            self.content.set_visible_child_name("status");
            return;
        }
        let jobs: Vec<JobRecord> = state
            .jobs
            .iter()
            .rev()
            .filter(|job| {
                self.all.get()
                    || job.run.steps.first().map(|step| step.kind) == Some(StepKind::Restore)
            })
            .cloned()
            .collect();
        if jobs.is_empty() {
            self.status.set_icon_name(Some(HISTORY_ICON));
            self.status.set_title("No Recent Restores");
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
            row.icon.set_icon_name(Some(model::kind_icon(name)));
            row.device.set_label(name);
            row.serial.set_label(job.serial.as_deref().unwrap_or("—"));
            row.port.set_label(&job.port.number().to_string());
            row.result.set_label(&model::job_result(job));
            let follow_up = model::job_follow_up(job);
            row.follow_up
                .set_label(follow_up.as_deref().unwrap_or_default());
            row.follow_up.set_visible(follow_up.is_some());
        }
        drop(jobs);
        let hub_titles: Vec<(String, String)> = state
            .hubs
            .iter()
            .map(|hub| (hub.serial.clone(), model::hub_title(state, hub)))
            .collect();
        *self.jobs.borrow_mut() = state.jobs.clone();
        self.show_detail_with(&hub_titles);
    }

    fn job_row(&self, id: u64) -> JobRow {
        let line = gtk::Box::builder()
            .spacing(12)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();
        let device_cell = gtk::Box::builder().spacing(8).width_request(200).build();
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
        let result_cell = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .build();
        let result = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let follow_up = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption", "dimmed"])
            .build();
        result_cell.append(&result);
        result_cell.append(&follow_up);
        for (cell, column) in [
            device_cell.upcast_ref::<gtk::Widget>(),
            serial.upcast_ref(),
            port.upcast_ref(),
            result_cell.upcast_ref(),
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
            icon,
            device,
            serial,
            port,
            result,
            follow_up,
        }
    }

    fn show_detail(&self) {
        let titles = self
            .owner
            .upgrade()
            .and_then(|app| {
                let state = app.state();
                let state = state.as_ref()?;
                Some(
                    state
                        .hubs
                        .iter()
                        .map(|hub| (hub.serial.clone(), model::hub_title(state, hub)))
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap_or_default();
        self.show_detail_with(&titles);
    }

    fn show_detail_with(&self, hub_titles: &[(String, String)]) {
        let Some(job) = self.selected() else {
            self.detail.set_visible(false);
            self.shown_steps.take();
            return;
        };
        self.detail.set_visible(true);
        let hub = hub_titles
            .iter()
            .find(|(serial, _)| *serial == job.hub)
            .map_or(job.hub.as_str(), |(_, title)| title.as_str());
        self.detail_title
            .set_label(&format!("{hub} · Port {}", job.port.number()));
        let shown = Some((job.id, job.run.clone()));
        if *self.shown_steps.borrow() == shown {
            return;
        }
        while let Some(child) = self.steps.first_child() {
            self.steps.remove(&child);
        }
        let rows: Vec<StepRow> = job
            .run
            .steps
            .iter()
            .map(|step| {
                let row = StepRow::new();
                row.show(step, false);
                self.steps.append(&row.widget);
                row
            })
            .collect();
        *self.step_rows.borrow_mut() = rows;
        *self.shown_steps.borrow_mut() = shown;
    }
}
