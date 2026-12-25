//! Restore images on this computer, including transfers and the release picker.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use iasis_api::{CatalogModel, Fetch, Image, Release, Reply, Request};

use crate::{
    agent::{self, Failure},
    app::{App, Importing, add_action},
    downloads::DownloadControl,
    inspector::property,
    model,
    row::{Glyph, MarkView},
};

pub struct Images {
    pub dialog: adw::Dialog,
    owner: Weak<App>,
    add: gtk::MenuButton,
    import: gio::SimpleAction,
    transfers: adw::PreferencesGroup,
    stored: adw::PreferencesGroup,
    content: gtk::Stack,
    empty: adw::StatusPage,
    rows: RefCell<Vec<ImageRow>>,
    importing: ImportRow,
    picker: RefCell<Weak<ReleasePicker>>,
}

impl Images {
    pub fn new(owner: Weak<App>) -> Rc<Self> {
        let page = adw::PreferencesPage::new();
        let menu = gio::Menu::new();
        menu.append(Some("Download…"), Some("images.download"));
        menu.append(Some("Import…"), Some("images.import"));
        let add = gtk::MenuButton::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text("Add Restore Image")
            .menu_model(&menu)
            .build();
        let actions = gio::SimpleActionGroup::new();
        let import = gio::SimpleAction::new("import", None);
        actions.add_action(&import);
        add.insert_action_group("images", Some(&actions));
        let transfers = adw::PreferencesGroup::builder().title("Transfers").build();
        let importing = ImportRow::new();
        transfers.add(&importing.row);
        let stored = adw::PreferencesGroup::new();
        page.add(&transfers);
        page.add(&stored);
        let empty = adw::StatusPage::builder()
            .icon_name("tools.iasis-hard-drive-symbolic")
            .build();
        let content = gtk::Stack::new();
        content.add_named(&empty, Some("empty"));
        content.add_named(&page, Some("images"));
        let toolbar = adw::ToolbarView::builder().content(&content).build();
        let header = adw::HeaderBar::new();
        header.pack_start(&add);
        toolbar.add_top_bar(&header);
        let dialog = adw::Dialog::builder()
            .title("Restore Images")
            .content_width(500)
            .content_height(530)
            .child(&toolbar)
            .build();
        let this = Rc::new(Self {
            dialog,
            owner,
            add,
            import,
            transfers,
            stored,
            content,
            empty,
            importing,
            rows: RefCell::default(),
            picker: RefCell::default(),
        });
        let weak = Rc::downgrade(&this);
        add_action(&actions, "download", move || {
            if let Some(this) = weak.upgrade() {
                ReleasePicker::open(&this);
            }
        });
        let weak = Rc::downgrade(&this);
        this.import.connect_activate(move |_, _| {
            if let Some(this) = weak.upgrade() {
                glib::spawn_future_local(this.choose_image());
            }
        });
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let weak = Rc::downgrade(&this);
        drop.connect_drop(move |_, value, _, _| {
            let Some(this) = weak.upgrade() else {
                return false;
            };
            let Ok(files) = value.get::<gdk::FileList>() else {
                return false;
            };
            this.import_files(files.files())
        });
        toolbar.add_controller(drop);
        this.show();
        let held = RefCell::new(Some(this.clone()));
        this.dialog.connect_closed(move |_| {
            held.take();
        });
        this
    }

    fn app(&self) -> Option<Rc<App>> {
        self.owner.upgrade()
    }

    pub fn show(self: &Rc<Self>) {
        let Some(app) = self.app() else { return };
        let state = app.state();
        let store = state.as_ref().map(|s| &s.images);
        if let Some(picker) = self.picker.borrow().upgrade() {
            picker.show_downloads(store);
        }
        let images = store.map_or(&[][..], |store| &store.images);
        let importing = app.importing();
        let available = store.is_some_and(|s| s.error.is_none());
        self.add.set_sensitive(available);
        self.import.set_enabled(available && importing.is_none());
        self.importing.row.set_visible(importing.is_some());
        if let Some(importing) = &importing {
            self.importing.show(importing);
        }
        let transfers = importing.is_some() || images.iter().any(|i| !i.ready);
        self.transfers.set_visible(transfers);
        self.stored.set_title(if transfers { "Stored" } else { "" });
        let stored = images.iter().any(|image| image.ready);
        self.stored.set_visible(stored);
        self.stored
            .set_description(stored.then(|| model::images_summary(images)).as_deref());
        if !available || (!stored && !transfers) {
            let (title, description) = match store {
                None => ("Agent Not Running", None),
                Some(s) if s.error.is_some() => ("Images Unavailable", s.error.as_deref()),
                Some(_) => (
                    "No Restore Images",
                    Some("Drop IPSW files here or use + to download or import an image."),
                ),
            };
            self.empty.set_title(title);
            self.empty
                .set_description(description.map(glib::markup_escape_text).as_deref());
            self.content.set_visible_child_name("empty");
        } else {
            self.content.set_visible_child_name("images");
        }
        let group = |ready| if ready { &self.stored } else { &self.transfers };
        let mut rows = self.rows.borrow_mut();
        if rows.len() != images.len()
            || rows.iter().zip(images).any(|(row, image)| {
                row.id != image.id
                    || row.download.is_none() != image.ready
                    || row.failed != image.error.is_some()
            })
        {
            for row in rows.drain(..) {
                group(row.download.is_none()).remove(&row.row);
            }
            for image in images {
                let row = ImageRow::new(self, image);
                group(image.ready).add(&row.row);
                rows.push(row);
            }
        }
        for (row, image) in rows.iter().zip(images) {
            row.show(image, store.and_then(|s| s.fetch.as_ref()));
        }
    }

    pub fn tick(&self) {
        let Some(app) = self.app() else { return };
        let state = app.state();
        let Some(store) = state.as_ref().map(|s| &s.images) else {
            return;
        };
        if let Some(fetch) = &store.fetch
            && let Some((row, image)) = self
                .rows
                .borrow()
                .iter()
                .zip(&store.images)
                .find(|(row, _)| row.id == fetch.id)
        {
            row.show(image, Some(fetch));
        }
    }

    fn remove_image(&self, id: &str) {
        let Some(app) = self.app() else { return };
        let in_use = app
            .state()
            .as_ref()
            .and_then(|state| state.images.images.iter().find(|image| image.id == id))
            .is_none_or(|image| image.in_use);
        if !in_use {
            app.perform(Request::Remove {
                image: id.to_owned(),
            });
        }
    }

    fn image(&self, id: &str) -> Option<Image> {
        self.app()?
            .state()
            .as_ref()?
            .images
            .images
            .iter()
            .find(|image| image.id == id)
            .cloned()
    }

    fn show_info(self: &Rc<Self>, id: &str) {
        let Some(image) = self.image(id) else { return };
        let about = adw::PreferencesGroup::new();
        for (title, value) in [
            ("Build", image.build.clone()),
            ("Size", model::byte_count(image.bytes)),
        ] {
            let row = property(title);
            row.set_subtitle(&value);
            about.add(&row);
        }
        if image.in_use {
            about.set_description(Some("You can remove this image when the restore finishes."));
        }
        if let Some(path) = &image.path {
            let file = property("File");
            let name = std::path::Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path);
            file.set_subtitle(name);
            file.set_tooltip_text(Some(path));
            let reveal = gtk::Button::builder()
                .icon_name("folder-open-symbolic")
                .tooltip_text("Show in Folder")
                .valign(gtk::Align::Center)
                .build();
            let (weak, id) = (Rc::downgrade(self), id.to_owned());
            reveal.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.show_in_folder(&id);
                }
            });
            file.add_suffix(&reveal);
            about.add(&file);
        }
        let models = adw::PreferencesGroup::builder()
            .title("Supported Models")
            .build();
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search by name or model identifier")
            .build();
        if image.models.len() > 1 {
            let row = adw::PreferencesRow::builder()
                .child(&search)
                .activatable(false)
                .selectable(false)
                .build();
            models.add(&row);
        }
        for entry in &image.models {
            let row = model_row(entry);
            row.set_title_selectable(true);
            models.add(&row);
            let model = entry.clone();
            search.connect_search_changed(move |entry| {
                row.set_visible(matches_model(&model, &entry.text().to_lowercase()));
            });
        }
        let actions = adw::PreferencesGroup::new();
        let remove = adw::ButtonRow::builder()
            .title("Remove Image")
            .sensitive(!image.in_use)
            .build();
        remove.add_css_class("destructive-action");
        actions.add(&remove);
        let page = adw::PreferencesPage::new();
        page.add(&about);
        page.add(&models);
        page.add(&actions);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&page));
        let dialog = adw::Dialog::builder()
            .title(model::image_title(&image.os, &image.version))
            .content_width(420)
            .content_height(500)
            .child(&toolbar)
            .build();
        let (weak, id) = (Rc::downgrade(self), image.id.clone());
        let shown = dialog.downgrade();
        remove.connect_activated(move |_| {
            if let Some(this) = weak.upgrade() {
                this.remove_image(&id);
            }
            if let Some(dialog) = shown.upgrade() {
                dialog.close();
            }
        });
        dialog.present(Some(&self.dialog));
    }

    fn show_in_folder(&self, id: &str) {
        let Some(path) = self.image(id).and_then(|image| image.path) else {
            return;
        };
        let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(path)));
        let parent = self.dialog.root().and_downcast::<gtk::Window>();
        let owner = self.owner.clone();
        glib::spawn_future_local(async move {
            if let Err(error) = launcher
                .open_containing_folder_future(parent.as_ref())
                .await
                && let Some(app) = owner.upgrade()
            {
                app.alert(Failure::new(error.to_string()));
            }
        });
    }

    async fn choose_image(self: Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Restore Images"));
        filter.add_suffix("ipsw");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let chooser = gtk::FileDialog::builder()
            .title("Import Restore Image")
            .accept_label("Import")
            .filters(&filters)
            .modal(true)
            .build();
        let parent = self.dialog.root().and_downcast::<gtk::Window>();
        let Ok(file) = chooser.open_future(parent.as_ref()).await else {
            return;
        };
        self.import_files(vec![file]);
    }

    fn import_files(&self, files: Vec<gio::File>) -> bool {
        let Some(app) = self.app() else { return false };
        if !self.import.is_enabled() || files.is_empty() {
            return false;
        }
        let Some(paths) = files
            .iter()
            .map(|file| {
                file.path().filter(|path| {
                    path.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("ipsw"))
                })
            })
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        glib::spawn_future_local(async move { app.import_images(paths).await });
        true
    }
}

struct ImageRow {
    id: String,
    failed: bool,
    row: adw::ActionRow,
    download: Option<DownloadControl>,
    actions: gio::SimpleActionGroup,
}

impl ImageRow {
    fn new(images: &Rc<Images>, image: &Image) -> Self {
        let row = adw::ActionRow::builder()
            .title(format!(
                "{} <span alpha=\"60%\">({})</span>",
                glib::markup_escape_text(&model::image_title(&image.os, &image.version)),
                glib::markup_escape_text(&image.build)
            ))
            .title_lines(2)
            .css_classes(["numeric"])
            .build();
        row.add_prefix(
            &gtk::Image::builder()
                .icon_name(model::system_icon(&image.os))
                .pixel_size(24)
                .css_classes(["dimmed"])
                .build(),
        );
        let id = image.id.clone();
        let mut download = None;
        if image.ready {
            let info = gtk::Button::builder()
                .icon_name("help-about-symbolic")
                .valign(gtk::Align::Center)
                .tooltip_text("Show image details and supported models")
                .css_classes(["flat"])
                .build();
            let (weak, id) = (Rc::downgrade(images), id.clone());
            info.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.show_info(&id);
                }
            });
            row.add_suffix(&info);
        } else {
            let control = DownloadControl::new(images.owner.clone());
            row.add_suffix(&control.widget);
            download = Some(control);
        }

        let actions = gio::SimpleActionGroup::new();
        let weak = Rc::downgrade(images);
        let shown = id.clone();
        add_action(&actions, "show-in-folder", move || {
            if let Some(this) = weak.upgrade() {
                this.show_in_folder(&shown);
            }
        });
        let weak = Rc::downgrade(images);
        let shown = id.clone();
        add_action(&actions, "info", move || {
            if let Some(this) = weak.upgrade() {
                this.show_info(&shown);
            }
        });
        let weak = Rc::downgrade(images);
        let ready = image.ready;
        add_action(&actions, "remove", move || {
            if let Some(this) = weak.upgrade() {
                if ready {
                    this.remove_image(&id);
                } else if let Some(app) = this.app() {
                    app.perform(Request::CancelDownload { image: id.clone() });
                }
            }
        });
        row.insert_action_group("image", Some(&actions));
        let menu = gio::Menu::new();
        if image.ready {
            let section = gio::Menu::new();
            section.append(Some("Show in Folder"), Some("image.show-in-folder"));
            section.append(Some("Get Info"), Some("image.info"));
            menu.append_section(None, &section);
        }
        menu.append(
            Some(if image.ready {
                "Remove Image"
            } else if image.error.is_some() {
                "Dismiss"
            } else {
                "Cancel Download"
            }),
            Some("image.remove"),
        );
        context_menu(&row, menu);
        Self {
            id: image.id.clone(),
            failed: image.error.is_some(),
            row,
            download,
            actions,
        }
    }

    fn show(&self, image: &Image, fetch: Option<&Fetch>) {
        let mut subtitle = model::image_subtitle(image, fetch);
        if !image.ready
            && let Some(error) = &image.error
        {
            subtitle.push('\n');
            subtitle.push_str(error);
        } else if !image.ready && fetch.is_none_or(|f| f.id != image.id) {
            subtitle.push_str(" · Queued");
        }
        if image.in_use {
            subtitle.push_str(" · In use");
        }
        self.row.set_subtitle(&glib::markup_escape_text(&subtitle));
        if let Some(action) = self
            .actions
            .lookup_action("remove")
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(!image.in_use);
        }
        if let Some(control) = &self.download {
            control.show(Some(image), fetch, None);
        }
    }
}

struct ImportRow {
    row: adw::ActionRow,
    mark: MarkView,
}

impl ImportRow {
    fn new() -> Self {
        let row = adw::ActionRow::builder().use_markup(false).build();
        row.add_prefix(
            &gtk::Image::builder()
                .icon_name(model::ARCHIVE_ICON)
                .pixel_size(24)
                .css_classes(["dimmed"])
                .build(),
        );
        let mark = MarkView::new(16);
        row.add_suffix(&mark.widget);
        Self { row, mark }
    }

    fn show(&self, importing: &Importing) {
        self.row.set_title(&importing.name);
        let (glyph, text) = if importing.sent < importing.bytes {
            let fraction = importing.sent as f64 / importing.bytes.max(1) as f64;
            (
                Glyph::Ring(fraction),
                format!("Adding {}%", (fraction * 100.0).round()),
            )
        } else {
            (Glyph::Spinner, "Checking".to_owned())
        };
        self.row.set_subtitle(&text);
        self.mark.show(glyph, Some(&text));
    }
}

/// Opens a menu of the row's actions where it is right-clicked or long-pressed.
fn context_menu(row: &impl IsA<gtk::Widget>, menu: gio::Menu) {
    let open = {
        let row = row.as_ref().downgrade();
        move |x: f64, y: f64| {
            let Some(row) = row.upgrade() else { return };
            crate::row::popup(&row, &menu, x, y);
        }
    };
    let click = gtk::GestureClick::builder()
        .button(gdk::BUTTON_SECONDARY)
        .build();
    let clicked = open.clone();
    click.connect_pressed(move |_, _, x, y| clicked(x, y));
    row.add_controller(click);
    let press = gtk::GestureLongPress::builder().touch_only(true).build();
    press.connect_pressed(move |_, x, y| open(x, y));
    row.add_controller(press);
}

fn matches_model(entry: &CatalogModel, search: &str) -> bool {
    entry.name.to_lowercase().contains(search) || entry.identifier.to_lowercase().contains(search)
}

fn model_row(entry: &CatalogModel) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title(&entry.name)
        .tooltip_text(&entry.identifier)
        .build();
    if entry.ambiguous {
        let id = gtk::Label::new(Some(&entry.identifier));
        id.add_css_class("dimmed");
        row.add_suffix(&id);
    }
    row
}

struct ReleasePicker {
    dialog: adw::Dialog,
    navigation: adw::NavigationView,
    search: gtk::SearchEntry,
    models: gtk::ListBox,
    stack: gtk::Stack,
    catalog: RefCell<Option<Vec<CatalogModel>>>,
    releases: RefCell<Vec<(Release, DownloadControl, Request)>>,
    owner: Weak<App>,
}

impl ReleasePicker {
    fn open(images: &Rc<Images>) {
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search by name or model identifier")
            .hexpand(true)
            .build();
        let models = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .valign(gtk::Align::Start)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        let stack = gtk::Stack::new();
        stack.add_named(&loading(), Some("loading"));
        stack.add_named(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vexpand(true)
                .child(&adw::Clamp::builder().child(&models).build())
                .build(),
            Some("models"),
        );
        let toolbar = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        toolbar.add_top_bar(&header);
        let bar = gtk::SearchBar::builder()
            .search_mode_enabled(true)
            .child(&search)
            .build();
        bar.connect_entry(&search);
        toolbar.add_top_bar(&bar);
        toolbar.set_content(Some(&stack));
        let navigation = adw::NavigationView::new();
        navigation.add(&adw::NavigationPage::new(&toolbar, "Download Image"));
        let dialog = adw::Dialog::builder()
            .title("Download Image")
            .content_width(460)
            .content_height(560)
            .child(&navigation)
            .build();
        let this = Rc::new(Self {
            dialog,
            navigation,
            search,
            models,
            stack,
            catalog: RefCell::default(),
            releases: RefCell::default(),
            owner: images.owner.clone(),
        });
        let weak = Rc::downgrade(&this);
        this.search.connect_search_changed(move |_| {
            if let Some(this) = weak.upgrade() {
                this.show_models();
            }
        });
        *images.picker.borrow_mut() = Rc::downgrade(&this);
        this.dialog.present(Some(&images.dialog));
        let weak = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            let reply = agent::ask(Request::Catalog).await;
            let Some(this) = weak.upgrade() else { return };
            match reply {
                Ok(Reply::Catalog(mut models)) => {
                    let Some(app) = this.owner.upgrade() else {
                        return;
                    };
                    let state = app.state();
                    let connected: Vec<_> = state
                        .iter()
                        .flat_map(|s| &s.hubs)
                        .flat_map(|hub| &hub.ports)
                        .filter_map(|port| port.model.as_deref())
                        .collect();
                    models.sort_by_key(|m| {
                        (
                            !connected.contains(&m.identifier.as_str()),
                            m.name.to_lowercase(),
                        )
                    });
                    *this.catalog.borrow_mut() = Some(models);
                    this.show_models();
                }
                Ok(_) => this.show_problem("The agent sent an unexpected command reply."),
                Err(message) => this.show_problem(&message),
            }
        });
        // The dialog holds the picker for as long as it is open.
        let held = RefCell::new(Some(this.clone()));
        this.dialog.connect_closed(move |_| {
            held.take();
        });
    }

    fn show_problem(&self, message: &str) {
        self.stack.add_named(
            &adw::StatusPage::builder()
                .icon_name("network-error-symbolic")
                .title("Catalog Unavailable")
                .description(glib::markup_escape_text(message))
                .build(),
            Some("problem"),
        );
        self.stack.set_visible_child_name("problem");
    }

    fn show_models(self: &Rc<Self>) {
        let catalog = self.catalog.borrow();
        let Some(catalog) = catalog.as_ref() else {
            return;
        };
        self.models.remove_all();
        let search = self.search.text().to_lowercase();
        let mut shown = 0;
        for entry in catalog.iter().filter(|entry| matches_model(entry, &search)) {
            let row = model_row(entry);
            row.set_activatable(true);
            row.add_prefix(
                &gtk::Image::builder()
                    .icon_name(model::kind_icon(entry.kind))
                    .css_classes(["dimmed"])
                    .build(),
            );
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let (weak, entry) = (Rc::downgrade(self), entry.clone());
            row.connect_activated(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.show_releases(entry.clone());
                }
            });
            self.models.append(&row);
            shown += 1;
        }
        if shown == 0 {
            if self.stack.child_by_name("empty").is_none() {
                self.stack.add_named(
                    &adw::StatusPage::builder()
                        .icon_name("edit-find-symbolic")
                        .title("No Results")
                        .build(),
                    Some("empty"),
                );
            }
            self.stack.set_visible_child_name("empty");
        } else {
            self.stack.set_visible_child_name("models");
        }
    }

    fn show_downloads(&self, store: Option<&iasis_api::Images>) {
        for (release, control, request) in self.releases.borrow().iter() {
            let stored = store.and_then(|s| {
                s.images
                    .iter()
                    .find(|i| release.image.as_ref() == Some(&i.id))
            });
            control.show(
                stored,
                store.and_then(|s| s.fetch.as_ref()),
                store.filter(|s| s.error.is_none()).map(|_| request.clone()),
            );
        }
    }

    fn show_releases(self: &Rc<Self>, entry: CatalogModel) {
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&loading()));
        self.releases.borrow_mut().clear();
        let page = adw::NavigationPage::new(&toolbar, &entry.name);
        self.navigation.push(&page);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = agent::ask(Request::Releases {
                model: entry.identifier.clone(),
            })
            .await;
            let Some(this) = weak.upgrade() else { return };
            if this.navigation.visible_page().as_ref() != Some(&page) {
                return;
            }
            let problem = |message: &str| {
                toolbar.set_content(Some(
                    &adw::StatusPage::builder()
                        .icon_name("network-error-symbolic")
                        .title("Releases Unavailable")
                        .description(glib::markup_escape_text(message))
                        .build(),
                ));
            };
            let releases = match reply {
                Ok(Reply::Releases(releases)) => releases,
                Ok(_) => return problem("The agent sent an unexpected command reply."),
                Err(message) => return problem(&message),
            };
            if releases.is_empty() {
                let label = gtk::Label::new(Some("No Downloads"));
                label.add_css_class("dim-label");
                toolbar.set_content(Some(&label));
                return;
            }
            let list = gtk::ListBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .css_classes(["boxed-list"])
                .valign(gtk::Align::Start)
                .margin_top(12)
                .margin_bottom(12)
                .margin_start(12)
                .margin_end(12)
                .build();
            let Some(app) = this.owner.upgrade() else {
                return;
            };
            for release in releases {
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&model::image_title(
                        &release.os,
                        &release.version,
                    )))
                    .subtitle(format!(
                        "{} · {}",
                        release.build,
                        model::byte_count(release.bytes)
                    ))
                    .css_classes(["numeric"])
                    .build();
                let download = DownloadControl::new(this.owner.clone());
                row.add_suffix(&download.widget);
                list.append(&row);
                let request = Request::Download {
                    model: entry.identifier.clone(),
                    build: Some(release.build.clone()),
                };
                this.releases
                    .borrow_mut()
                    .push((release, download, request));
            }
            this.show_downloads(app.state().as_ref().map(|s| &s.images));
            toolbar.set_content(Some(
                &gtk::ScrolledWindow::builder()
                    .hscrollbar_policy(gtk::PolicyType::Never)
                    .child(&adw::Clamp::builder().child(&list).build())
                    .build(),
            ));
        });
    }
}

fn loading() -> gtk::Widget {
    adw::Spinner::builder()
        .width_request(32)
        .height_request(32)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build()
        .upcast()
}
