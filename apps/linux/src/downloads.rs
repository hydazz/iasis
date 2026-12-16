//! Download controls shared by the model picker, image library and toolbar.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use adw::prelude::*;
use chrono::{DateTime, Utc};
use iasis_api::{Fetch, Image, Images, Request};

use crate::{
    app::App,
    model::{self, Download},
    row::{Glyph, MarkView},
    window::DOWNLOAD_ICON,
};

pub struct DownloadControl {
    pub widget: gtk::Stack,
    button: gtk::Button,
    mark: MarkView,
    action: Rc<RefCell<Option<Request>>>,
}

impl DownloadControl {
    pub fn new(owner: Weak<App>) -> Self {
        let mark = MarkView::new(16);
        let content = gtk::Stack::new();
        content.add_named(&mark.widget, Some("state"));
        content.add_named(
            &gtk::Image::from_icon_name("process-stop-symbolic"),
            Some("cancel"),
        );
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["flat"])
            .build();
        let widget = gtk::Stack::builder().valign(gtk::Align::Center).build();
        widget.add_named(&button, Some("button"));
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        check.set_tooltip_text(Some("Downloaded"));
        check.update_property(&[gtk::accessible::Property::Label("Downloaded")]);
        widget.add_named(&check, Some("ready"));
        let action = Rc::new(RefCell::new(None));
        let current = action.clone();
        button.connect_clicked(move |_| {
            if let (Some(app), Some(request)) = (owner.upgrade(), current.borrow().clone()) {
                app.perform(request);
            }
        });
        let current = action.clone();
        button.connect_state_flags_changed(move |button, _| {
            show_action(button, &current.borrow());
        });
        Self {
            widget,
            button,
            action,
            mark,
        }
    }

    pub fn show(&self, image: Option<&Image>, fetch: Option<&Fetch>, download: Option<Request>) {
        if image.is_some_and(|i| i.ready) {
            self.action.take();
            self.widget.set_visible_child_name("ready");
            return;
        }
        let (glyph, label, action) = match image {
            None => (Glyph::Icon(DOWNLOAD_ICON), "Download".to_owned(), download),
            Some(image) => {
                let id = image.id.clone();
                if let Some(error) = &image.error {
                    (
                        Glyph::Icon("view-refresh-symbolic"),
                        format!("Retry Download\n{error}"),
                        (!image.in_use).then_some(Request::RetryDownload { image: id }),
                    )
                } else {
                    let (glyph, state) = if let Some(fetch) = fetch.filter(|f| f.id == id) {
                        let fraction = fetch.done as f64 / fetch.bytes.max(1) as f64;
                        (
                            Glyph::Ring(fraction),
                            format!("Downloading {:.0}%", fraction * 100.0),
                        )
                    } else {
                        (
                            Glyph::Icon("document-open-recent-symbolic"),
                            "Queued".into(),
                        )
                    };
                    if image.in_use {
                        (glyph, format!("{state} · Required by a restore"), None)
                    } else {
                        (
                            glyph,
                            format!("{state} · Cancel Download"),
                            Some(Request::CancelDownload { image: id }),
                        )
                    }
                }
            }
        };
        let enabled = action.is_some();
        self.action.replace(action);
        self.mark.show(glyph, None);
        self.button.set_sensitive(enabled);
        self.button.set_tooltip_text(Some(&label));
        self.button
            .update_property(&[gtk::accessible::Property::Label(&label)]);
        show_action(&self.button, &self.action.borrow());
        self.widget.set_visible_child_name("button");
    }
}

fn show_action(button: &gtk::Button, action: &Option<Request>) {
    let hover = gtk::StateFlags::PRELIGHT | gtk::StateFlags::FOCUS_VISIBLE;
    let cancel = matches!(action, Some(Request::CancelDownload { .. }))
        && button.state_flags().intersects(hover);
    if let Some(content) = button.child().and_downcast::<gtk::Stack>() {
        content.set_visible_child_name(if cancel { "cancel" } else { "state" });
    }
}

struct DownloadRow {
    id: String,
    summary: Option<String>,
    row: adw::ActionRow,
    control: DownloadControl,
}

pub struct DownloadList {
    pub widget: gtk::ScrolledWindow,
    list: gtk::ListBox,
    rows: RefCell<Vec<DownloadRow>>,
}

impl DownloadList {
    pub fn new() -> Self {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let widget = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_width(340)
            .max_content_height(380)
            .propagate_natural_height(true)
            .build();
        Self {
            widget,
            list,
            rows: RefCell::default(),
        }
    }

    pub fn show(&self, owner: &Weak<App>, store: Option<&Images>) {
        let mut rows = self.rows.borrow_mut();
        let pending = store
            .into_iter()
            .flat_map(|s| &s.images)
            .filter(|image| !image.ready);
        if !rows
            .iter()
            .map(|r| &r.id)
            .eq(pending.clone().map(|i| &i.id))
        {
            self.list.remove_all();
            *rows = pending
                .clone()
                .map(|image| {
                    let row = adw::ActionRow::builder()
                        .use_markup(false)
                        .title(format!(
                            "{} ({})",
                            model::image_title(&image.os, &image.version),
                            image.build
                        ))
                        .build();
                    let control = DownloadControl::new(owner.clone());
                    row.add_suffix(&control.widget);
                    self.list.append(&row);
                    DownloadRow {
                        id: image.id.clone(),
                        summary: image.summary.clone(),
                        row,
                        control,
                    }
                })
                .collect();
        }
        for (item, image) in rows.iter().zip(pending) {
            let fetch = store.and_then(|s| s.fetch.as_ref());
            item.control.show(Some(image), fetch, None);
            item.row.set_subtitle(
                &image
                    .error
                    .clone()
                    .unwrap_or_else(|| model::image_subtitle(image, fetch)),
            );
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.borrow().is_empty()
    }

    pub fn tick(&self, download: &Download, now: DateTime<Utc>) {
        if let Some(item) = self.rows.borrow().iter().find(|r| r.id == download.id) {
            let detail = download.detail(now);
            if let Some(name) = &item.summary {
                item.row.set_subtitle(&format!("{name} · {detail}"));
            } else {
                item.row.set_subtitle(&detail);
            }
        }
    }
}
