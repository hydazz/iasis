//! Download controls shared by the model picker and image library.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use adw::prelude::*;
use iasis_api::{Fetch, Image, Request};

use crate::{
    app::App,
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
            &gtk::Image::from_icon_name("tools.iasis-circle-x-symbolic"),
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
