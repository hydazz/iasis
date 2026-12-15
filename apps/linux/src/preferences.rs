//! Preferences: opening at login, internet sharing, the agent's restore settings, each hub's
//! name, lights and IasisOS, and the agent's restore images.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use iasis_api::{
    CatalogModel, Fetch, HubView, Image, Release, Reply, Request, RestoreOptions, SetupChoices,
    SetupLanguage, Supervision,
};

use crate::{
    agent::{self, Failure},
    app::{App, Importing},
    inspector::{RESTORE_ICON, property},
    locales, login,
    model::{self, Mark},
    row::{Glyph, MarkView, WARNING_ICON},
};

pub const GENERAL: &str = "general";
pub const RESTORE: &str = "restore";
pub const HUBS: &str = "hubs";
pub const IMAGES: &str = "images";

pub struct Preferences {
    pub dialog: adw::PreferencesDialog,
    owner: Weak<App>,
    /// Set while the state is shown, so the controls' handlers know the user didn't act.
    showing: Cell<bool>,
    login: adw::SwitchRow,
    sharing: adw::SwitchRow,
    sharing_problem: adw::ActionRow,
    shutdown: adw::SwitchRow,
    advance: adw::SwitchRow,
    language: adw::ComboRow,
    languages: RefCell<Vec<String>>,
    region: adw::ComboRow,
    /// Each choice's region and the locale it sets.
    regions: RefCell<Vec<(String, String)>>,
    enroll: adw::SwitchRow,
    identity: adw::ActionRow,
    identity_actions: gio::SimpleActionGroup,
    supervision: RefCell<Supervision>,
    supervision_problem: adw::ActionRow,
    hubs_page: adw::PreferencesPage,
    hub: RefCell<Option<String>>,
    hub_view: RefCell<Option<HubSettings>>,
    images: adw::PreferencesGroup,
    image_rows: RefCell<Vec<ImageRow>>,
    import_row: RefCell<Option<ImportRow>>,
    image_extras: RefCell<Vec<gtk::Widget>>,
    shown_images: RefCell<Option<ImagesShape>>,
}

impl Preferences {
    pub fn new(owner: Weak<App>) -> Rc<Self> {
        let dialog = adw::PreferencesDialog::builder()
            .title("Preferences")
            .search_enabled(false)
            .build();

        let general = page("General", GENERAL, "preferences-system-symbolic");
        let application = group("Application");
        let login = adw::SwitchRow::builder().title("Open at Login").build();
        application.add(&login);
        let devices = group("Devices");
        let sharing = adw::SwitchRow::builder()
            .title("Share Internet over USB")
            .build();
        let sharing_problem = problem_row();
        devices.add(&sharing);
        devices.add(&sharing_problem);
        general.add(&application);
        general.add(&devices);

        let restore = page("Restore", RESTORE, RESTORE_ICON);
        let mac = group("After Erasing a Mac");
        let shutdown = adw::SwitchRow::builder().title("Shut Down").build();
        mac.add(&shutdown);
        let setup = group("iPhone and iPad Setup");
        setup.set_description(Some(
            "These settings apply to restores started from the app, the CLI or the hub.",
        ));
        let advance = adw::SwitchRow::builder()
            .title("Advance Setup After Erase")
            .build();
        let language = adw::ComboRow::builder()
            .title("Language")
            .enable_search(true)
            .build();
        let region = adw::ComboRow::builder()
            .title("Region")
            .enable_search(true)
            .build();
        for combo in [&language, &region] {
            combo.set_expression(Some(gtk::PropertyExpression::new(
                gtk::StringObject::static_type(),
                None::<&gtk::Expression>,
                "string",
            )));
        }
        let enroll = adw::SwitchRow::builder()
            .title("Request Enrollment")
            .build();
        for row in [
            advance.upcast_ref::<gtk::Widget>(),
            language.upcast_ref(),
            region.upcast_ref(),
            enroll.upcast_ref(),
        ] {
            setup.add(row);
        }
        let supervision = group("Supervision");
        supervision.set_description(Some(
            "Add this certificate to an enrollment profile to let supervised devices pair without a Trust prompt.",
        ));
        let identity = adw::ActionRow::builder()
            .title("Identity")
            .subtitle_selectable(true)
            .css_classes(["property"])
            .build();
        let menu = gio::Menu::new();
        let section = gio::Menu::new();
        section.append(Some("Create Identity"), Some("identity.create"));
        section.append(Some("Export Certificate…"), Some("identity.certificate"));
        section.append(Some("Back Up Identity…"), Some("identity.backup"));
        section.append(Some("Import…"), Some("identity.import"));
        menu.append_section(None, &section);
        let section = gio::Menu::new();
        section.append(Some("Copy Fingerprint"), Some("identity.copy-fingerprint"));
        menu.append_section(None, &section);
        identity.add_suffix(
            &gtk::MenuButton::builder()
                .icon_name("view-more-symbolic")
                .menu_model(&menu)
                .valign(gtk::Align::Center)
                .tooltip_text("Identity Actions")
                .css_classes(["flat"])
                .build(),
        );
        let supervision_problem = problem_row();
        supervision.add(&identity);
        supervision.add(&supervision_problem);
        restore.add(&mac);
        restore.add(&setup);
        restore.add(&supervision);

        let hubs_page = page("Hubs", HUBS, "tools.iasis-cpu-symbolic");

        let images_page = page("Images", IMAGES, "drive-harddisk-symbolic");
        let images = adw::PreferencesGroup::new();
        let add = gio::Menu::new();
        add.append(Some("Download…"), Some("images.download"));
        add.append(Some("From File…"), Some("images.from-file"));
        images.set_header_suffix(Some(
            &gtk::MenuButton::builder()
                .label("Add Image")
                .menu_model(&add)
                .valign(gtk::Align::Center)
                .build(),
        ));
        images_page.add(&images);

        for page in [&general, &restore, &hubs_page, &images_page] {
            dialog.add(page);
        }

        let this = Rc::new(Self {
            dialog,
            owner,
            showing: Cell::new(false),
            login,
            sharing,
            sharing_problem,
            shutdown,
            advance,
            language,
            languages: RefCell::default(),
            region,
            regions: RefCell::default(),
            enroll,
            identity,
            identity_actions: gio::SimpleActionGroup::new(),
            supervision: RefCell::default(),
            supervision_problem,
            hubs_page,
            hub: RefCell::default(),
            hub_view: RefCell::default(),
            images,
            image_rows: RefCell::default(),
            import_row: RefCell::default(),
            image_extras: RefCell::default(),
            shown_images: RefCell::default(),
        });
        this.connect();
        this.show();
        // The dialog holds the view for as long as it is open.
        let held = RefCell::new(Some(this.clone()));
        this.dialog.connect_closed(move |_| {
            held.take();
        });
        this
    }

    fn app(&self) -> Option<Rc<App>> {
        self.owner.upgrade()
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.login.connect_active_notify(move |row| {
            let Some(this) = weak.upgrade().filter(|this| !this.showing.get()) else {
                return;
            };
            if let Err(error) = login::set(row.is_active())
                && let Some(app) = this.app()
            {
                app.alert(Failure::new(format!(
                    "Iasis can't change Open at Login. {error}"
                )));
            }
            this.show();
        });
        let weak = Rc::downgrade(self);
        self.sharing.connect_active_notify(move |row| {
            if let Some(this) = weak.upgrade().filter(|this| !this.showing.get())
                && let Some(app) = this.app()
            {
                app.change(Request::Sharing {
                    enabled: row.is_active(),
                });
            }
        });
        self.on_switch(&self.shutdown, |on| RestoreOptions {
            shutdown_macs: Some(on),
            ..RestoreOptions::default()
        });
        self.on_switch(&self.advance, |on| RestoreOptions {
            advance_setup: Some(on),
            ..RestoreOptions::default()
        });
        self.on_switch(&self.enroll, |on| {
            setup_change(SetupChoices {
                enroll: Some(on),
                ..SetupChoices::default()
            })
        });
        let weak = Rc::downgrade(self);
        self.language.connect_selected_notify(move |row| {
            if let Some(this) = weak.upgrade()
                && let Some(language) = this.languages.borrow().get(row.selected() as usize)
            {
                this.change_settings(setup_change(SetupChoices {
                    language: Some(language.clone()),
                    ..SetupChoices::default()
                }));
            }
        });
        let weak = Rc::downgrade(self);
        self.region.connect_selected_notify(move |row| {
            if let Some(this) = weak.upgrade()
                && let Some((_, locale)) = this.regions.borrow().get(row.selected() as usize)
            {
                this.change_settings(setup_change(SetupChoices {
                    locale: Some(locale.clone()),
                    ..SetupChoices::default()
                }));
            }
        });

        let identity = &self.identity_actions;
        for (name, export) in [
            ("certificate", Export::Certificate),
            ("backup", Export::Identity),
        ] {
            let weak = Rc::downgrade(self);
            add_action(identity, name, move || {
                if let Some(this) = weak.upgrade() {
                    glib::spawn_future_local(this.export_identity(export));
                }
            });
        }
        let weak = Rc::downgrade(self);
        add_action(identity, "create", move || {
            if let Some(app) = weak.upgrade().and_then(|this| this.app()) {
                app.perform(Request::CreateSupervision);
            }
        });
        let weak = Rc::downgrade(self);
        add_action(identity, "import", move || {
            if let Some(this) = weak.upgrade() {
                glib::spawn_future_local(this.import_identity());
            }
        });
        let weak = Rc::downgrade(self);
        add_action(identity, "copy-fingerprint", move || {
            if let Some(this) = weak.upgrade()
                && let Some(fingerprint) = this.supervision.borrow().fingerprint.clone()
            {
                this.dialog.clipboard().set_text(&fingerprint);
            }
        });
        self.dialog
            .insert_action_group("identity", Some(&self.identity_actions));

        let images = gio::SimpleActionGroup::new();
        let weak = Rc::downgrade(self);
        add_action(&images, "download", move || {
            if let Some(this) = weak.upgrade() {
                ReleasePicker::open(&this);
            }
        });
        let weak = Rc::downgrade(self);
        add_action(&images, "from-file", move || {
            if let Some(this) = weak.upgrade() {
                glib::spawn_future_local(this.choose_image());
            }
        });
        self.dialog.insert_action_group("images", Some(&images));
    }

    fn on_switch(self: &Rc<Self>, row: &adw::SwitchRow, change: fn(bool) -> RestoreOptions) {
        let weak = Rc::downgrade(self);
        row.connect_active_notify(move |row| {
            if let Some(this) = weak.upgrade() {
                this.change_settings(change(row.is_active()));
            }
        });
    }

    /// Sends a restore settings change the user made. The controls show the agent's settings
    /// again if it refuses.
    fn change_settings(&self, options: RestoreOptions) {
        if !self.showing.get()
            && let Some(app) = self.app()
        {
            app.change(Request::RestoreSettings(options));
        }
    }

    /// Shows the current state and choices without acting on them.
    pub fn show(self: &Rc<Self>) {
        let Some(app) = self.app() else { return };
        self.showing.set(true);
        let state = app.state();
        self.login.set_active(login::enabled());
        if let Some(state) = state.as_ref() {
            let settings = &state.restore_settings;
            self.shutdown.set_active(settings.shutdown_macs);
            self.advance.set_active(settings.advance_setup);
            self.enroll.set_active(settings.setup.enroll);
            self.show_choices(&settings.setup.region);
            self.sharing.set_active(
                state
                    .sharing
                    .as_ref()
                    .is_some_and(|sharing| sharing.enabled),
            );
        }
        for row in [
            self.sharing.upcast_ref::<gtk::Widget>(),
            self.shutdown.upcast_ref(),
            self.advance.upcast_ref(),
            self.language.upcast_ref(),
            self.region.upcast_ref(),
            self.enroll.upcast_ref(),
        ] {
            row.set_sensitive(state.is_some());
        }
        show_problem(
            &self.sharing_problem,
            state
                .as_ref()
                .and_then(|state| state.sharing.as_ref()?.problem.as_deref()),
        );

        let supervision = state
            .as_ref()
            .map(|state| state.supervision.clone())
            .unwrap_or_default();
        self.identity
            .set_subtitle(&if supervision.certificate.is_some() {
                glib::markup_escape_text(supervision.name.as_deref().unwrap_or("Unnamed"))
                    .to_string()
            } else {
                "No Identity".into()
            });
        self.identity.set_tooltip_text(
            supervision
                .fingerprint
                .as_ref()
                .map(|fingerprint| format!("SHA-256 {fingerprint}"))
                .as_deref(),
        );
        for (name, enabled) in [
            (
                "create",
                state.is_some()
                    && supervision.certificate.is_none()
                    && supervision.problem.is_none(),
            ),
            ("certificate", supervision.certificate.is_some()),
            ("backup", supervision.certificate.is_some()),
            ("import", state.is_some()),
            ("copy-fingerprint", supervision.fingerprint.is_some()),
        ] {
            if let Some(action) = self
                .identity_actions
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                action.set_enabled(enabled);
            }
        }
        show_problem(&self.supervision_problem, supervision.problem.as_deref());
        *self.supervision.borrow_mut() = supervision;

        let updating = app.updating();
        self.show_hubs(state.as_ref().map(|state| state.hubs.as_slice()), &updating);
        let importing = app.importing();
        self.show_images(
            state.as_ref().map(|state| &state.images),
            importing.as_ref(),
        );
        self.showing.set(false);
    }

    /// Lists a language or region Iasis doesn't know first, under its identifier.
    fn show_choices(&self, setup: &SetupLanguage) {
        let mut languages: Vec<(String, String)> = locales::languages()
            .iter()
            .map(|language| (language.id.to_owned(), language.name.to_owned()))
            .collect();
        if !languages.iter().any(|(id, _)| *id == setup.language) {
            languages.insert(0, (setup.language.clone(), setup.language.clone()));
        }
        let region = locales::region_of(&setup.locale).to_owned();
        let mut regions: Vec<(String, String, String)> = locales::regions()
            .iter()
            .map(|choice| {
                (
                    choice.id.to_owned(),
                    choice.name.to_owned(),
                    choice.locale.to_owned(),
                )
            })
            .collect();
        if !regions.iter().any(|(id, ..)| *id == region) {
            regions.insert(
                0,
                (region.clone(), setup.locale.clone(), setup.locale.clone()),
            );
        }
        let language_ids: Vec<String> = languages.iter().map(|(id, _)| id.clone()).collect();
        if *self.languages.borrow() != language_ids {
            let names: Vec<&str> = languages.iter().map(|(_, name)| name.as_str()).collect();
            self.language.set_model(Some(&gtk::StringList::new(&names)));
            *self.languages.borrow_mut() = language_ids;
        }
        let region_ids: Vec<(String, String)> = regions
            .iter()
            .map(|(id, _, locale)| (id.clone(), locale.clone()))
            .collect();
        if *self.regions.borrow() != region_ids {
            let names: Vec<&str> = regions.iter().map(|(_, name, _)| name.as_str()).collect();
            self.region.set_model(Some(&gtk::StringList::new(&names)));
            *self.regions.borrow_mut() = region_ids;
        }
        if let Some(index) = self
            .languages
            .borrow()
            .iter()
            .position(|id| *id == setup.language)
        {
            self.language.set_selected(index as u32);
        }
        if let Some(index) = self
            .regions
            .borrow()
            .iter()
            .position(|(id, _)| *id == region)
        {
            self.region.set_selected(index as u32);
        }
    }

    fn show_hubs(
        self: &Rc<Self>,
        hubs: Option<&[HubView]>,
        updating: &std::collections::BTreeSet<String>,
    ) {
        let selected = hubs.and_then(|hubs| {
            let chosen = self.hub.borrow().clone();
            hubs.iter()
                .find(|hub| Some(&hub.serial) == chosen.as_ref())
                .or_else(|| hubs.first())
        });
        let titles: Vec<(String, String)> = hubs
            .unwrap_or_default()
            .iter()
            .map(|hub| (hub.serial.clone(), hub.title.clone()))
            .collect();
        let shape = HubShape {
            connected: hubs.is_some(),
            titles,
            selected: selected.map(|hub| hub.serial.clone()),
            usable: selected.is_some_and(|hub| !hub.ports.is_empty()),
            notice: selected.and_then(|hub| hub.notice.clone()),
            update_required: selected
                .and_then(|hub| hub.update.as_ref())
                .is_some_and(|update| update.required),
            firmware: selected.map(|hub| hub.firmware.clone()),
            update: selected
                .and_then(|hub| hub.update.as_ref())
                .map(|update| update.version.clone()),
            updating: selected.is_some_and(|hub| updating.contains(&hub.serial)),
        };
        let current = self
            .hub_view
            .borrow()
            .as_ref()
            .map(|view| view.shape.clone());
        if current.as_ref() != Some(&shape) {
            if let Some(view) = self.hub_view.take() {
                for group in view.groups {
                    self.hubs_page.remove(&group);
                }
            }
            *self.hub_view.borrow_mut() = Some(HubSettings::new(self, shape, selected));
        }
        if let (Some(view), Some(hub)) = (self.hub_view.borrow().as_ref(), selected) {
            view.show(hub);
        }
    }

    fn show_images(
        self: &Rc<Self>,
        store: Option<&iasis_api::Images>,
        importing: Option<&Importing>,
    ) {
        let available = store.is_some_and(|store| store.error.is_none());
        self.images.header_suffix().unwrap().set_visible(available);
        self.images.set_description(
            available.then_some("Missing IPSWs download automatically during restore."),
        );
        let shape = ImagesShape {
            error: store.and_then(|store| store.error.clone()),
            images: store
                .map(|store| {
                    store
                        .images
                        .iter()
                        .map(|image| (image.id.clone(), image.ready))
                        .collect()
                })
                .unwrap_or_default(),
            importing: importing.is_some(),
            connected: store.is_some(),
        };
        if self.shown_images.borrow().as_ref() != Some(&shape) {
            for row in self.image_rows.take() {
                self.images.remove(&row.row);
            }
            if let Some(row) = self.import_row.take() {
                self.images.remove(&row.row);
            }
            for widget in self.image_extras.take() {
                self.images.remove(&widget);
            }
            let mut extras: Vec<gtk::Widget> = Vec::new();
            if let Some(store) = store {
                let rows: Vec<ImageRow> = store
                    .images
                    .iter()
                    .map(|image| ImageRow::new(self, image))
                    .collect();
                for row in &rows {
                    self.images.add(&row.row);
                }
                *self.image_rows.borrow_mut() = rows;
            }
            if importing.is_some() {
                let row = ImportRow::new();
                self.images.add(&row.row);
                *self.import_row.borrow_mut() = Some(row);
            }
            let empty = match store {
                None => Some("Agent Not Running"),
                Some(store) if store.error.is_some() => store.error.as_deref(),
                Some(store) if store.images.is_empty() && importing.is_none() => Some("No Images"),
                Some(_) => None,
            };
            if let Some(text) = empty {
                let label = adw::ActionRow::builder()
                    .use_markup(false)
                    .title(text)
                    .css_classes(["dimmed"])
                    .build();
                self.images.add(&label);
                extras.push(label.upcast());
            }
            *self.image_extras.borrow_mut() = extras;
            *self.shown_images.borrow_mut() = Some(shape);
        }
        self.images.set_title(
            &store
                .filter(|_| available)
                .map_or_else(String::new, |store| model::images_summary(&store.images)),
        );
        if let Some(store) = store {
            for (row, image) in self.image_rows.borrow().iter().zip(&store.images) {
                row.show(image, store.fetch.as_ref());
            }
        }
        if let (Some(importing), Some(row)) = (importing, self.import_row.borrow().as_ref()) {
            row.show(importing);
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
            file.set_subtitle(&glib::markup_escape_text(path));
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
        let models = group("Supported Models");
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search by name or model identifier")
            .build();
        models.add(&search);
        for name in &image.models {
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(name)
                .title_selectable(true)
                .build();
            models.add(&row);
            search.connect_search_changed(move |entry| {
                row.set_visible(
                    row.title()
                        .to_lowercase()
                        .contains(&entry.text().to_lowercase()),
                )
            });
        }
        let actions = adw::PreferencesGroup::new();
        let remove = adw::ButtonRow::builder()
            .title("Remove Image")
            .sensitive(!image.in_use)
            .css_classes(["destructive-action"])
            .build();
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
            .content_width(360)
            .content_height(460)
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
            .title("Add Restore Image")
            .accept_label("Add")
            .filters(&filters)
            .modal(true)
            .build();
        let parent = self.dialog.root().and_downcast::<gtk::Window>();
        let Ok(file) = chooser.open_future(parent.as_ref()).await else {
            return;
        };
        if let (Some(path), Some(app)) = (file.path(), self.app()) {
            app.import_image(path);
        }
    }

    async fn supervision_access(&self) -> bool {
        let Some(app) = self.app() else { return false };
        app.send(Request::CheckSupervisionAccess).await
    }

    async fn export_identity(self: Rc<Self>, choice: Export) {
        let supervision = self.supervision.borrow().clone();
        let name = supervision.name.clone().unwrap_or_else(|| "Unnamed".into());
        let (file_name, data) = match choice {
            Export::Certificate => {
                let Some(certificate) = &supervision.certificate else {
                    return;
                };
                (format!("{name}.cer"), glib::base64_decode(certificate))
            }
            Export::Identity => {
                if !self.supervision_access().await {
                    return;
                }
                let Some(password) = ask_backup_password(&self.dialog).await else {
                    return;
                };
                match agent::ask(Request::ExportSupervision { password }).await {
                    Ok(Reply::Supervision(archive)) => {
                        (format!("{name}.p12"), glib::base64_decode(&archive))
                    }
                    Ok(_) => return self.alert("The agent sent an unexpected command reply."),
                    Err(message) => return self.alert(&message),
                }
            }
        };
        let chooser = gtk::FileDialog::builder()
            .initial_name(file_name)
            .modal(true)
            .build();
        let parent = self.dialog.root().and_downcast::<gtk::Window>();
        let Ok(file) = chooser.save_future(parent.as_ref()).await else {
            return;
        };
        if let Some(path) = file.path()
            && let Err(error) = std::fs::write(&path, data)
        {
            self.alert(&format!("Iasis can't save the file. {error}"));
        }
    }

    async fn import_identity(self: Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("PKCS #12 Archives"));
        filter.add_suffix("p12");
        filter.add_suffix("pfx");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let chooser = gtk::FileDialog::builder()
            .filters(&filters)
            .modal(true)
            .build();
        let parent = self.dialog.root().and_downcast::<gtk::Window>();
        let Ok(file) = chooser.open_future(parent.as_ref()).await else {
            return;
        };
        let archive = match file.path().map(std::fs::read) {
            Some(Ok(archive)) => archive,
            Some(Err(error)) => return self.alert(&format!("Iasis can't read the file. {error}")),
            None => return,
        };
        if !self.supervision_access().await {
            return;
        }
        let Some(password) = ask_import(&self.dialog).await else {
            return;
        };
        if let Some(app) = self.app() {
            app.perform(Request::ImportSupervision {
                pkcs12: glib::base64_encode(&archive).to_string(),
                password,
            });
        }
    }

    fn alert(&self, message: &str) {
        if let Some(app) = self.app() {
            app.alert(Failure::new(message));
        }
    }
}

fn page(title: &str, name: &str, icon: &str) -> adw::PreferencesPage {
    adw::PreferencesPage::builder()
        .title(title)
        .name(name)
        .icon_name(icon)
        .build()
}

fn group(title: &str) -> adw::PreferencesGroup {
    adw::PreferencesGroup::builder().title(title).build()
}

fn setup_change(setup: SetupChoices) -> RestoreOptions {
    RestoreOptions {
        setup,
        ..RestoreOptions::default()
    }
}

fn problem_row() -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title_lines(0)
        .title_selectable(true)
        .visible(false)
        .build();
    row.add_prefix(
        &gtk::Image::builder()
            .icon_name(WARNING_ICON)
            .css_classes(["warning"])
            .build(),
    );
    row
}

fn show_problem(row: &adw::ActionRow, problem: Option<&str>) {
    row.set_title(problem.unwrap_or_default());
    row.set_visible(problem.is_some());
}

fn add_action(group: &gio::SimpleActionGroup, name: &str, run: impl Fn() + 'static) {
    let action = gio::SimpleAction::new(name, None);
    action.connect_activate(move |_, _| run());
    group.add_action(&action);
}

/// What decides the Images page's rows. Other changes update them in place.
#[derive(PartialEq)]
struct ImagesShape {
    error: Option<String>,
    images: Vec<(String, bool)>,
    importing: bool,
    connected: bool,
}

/// What decides the Hubs page's groups. Other changes update them in place.
#[derive(Clone, PartialEq)]
struct HubShape {
    connected: bool,
    titles: Vec<(String, String)>,
    selected: Option<String>,
    usable: bool,
    notice: Option<String>,
    update_required: bool,
    firmware: Option<String>,
    update: Option<String>,
    updating: bool,
}

struct HubSettings {
    shape: HubShape,
    groups: Vec<adw::PreferencesGroup>,
    name: Option<adw::EntryRow>,
    shown_name: Rc<RefCell<String>>,
    brightness: Option<gtk::Scale>,
    level: Rc<RefCell<LightLevelEdit>>,
    reading: Rc<Cell<u8>>,
}

impl HubSettings {
    fn new(preferences: &Rc<Preferences>, shape: HubShape, hub: Option<&HubView>) -> Self {
        let page = &preferences.hubs_page;
        let mut groups = Vec::new();
        let mut name = None;
        let mut brightness = None;
        let level = Rc::new(RefCell::new(LightLevelEdit::default()));
        let reading = Rc::new(Cell::new(hub.map_or(0, |hub| hub.brightness)));
        let shown_name = Rc::new(RefCell::new(String::new()));
        let Some(hub) = hub else {
            let group = adw::PreferencesGroup::new();
            group.add(
                &adw::ActionRow::builder()
                    .title(if shape.connected {
                        "No Hubs Connected"
                    } else {
                        "Agent Not Running"
                    })
                    .css_classes(["dimmed"])
                    .build(),
            );
            page.add(&group);
            groups.push(group);
            return Self {
                shape,
                groups,
                name,
                shown_name,
                brightness,
                level,
                reading,
            };
        };

        let settings = adw::PreferencesGroup::new();
        if shape.titles.len() > 1 {
            let titles: Vec<&str> = shape
                .titles
                .iter()
                .map(|(_, title)| title.as_str())
                .collect();
            let picker = adw::ComboRow::builder()
                .title("Hub")
                .model(&gtk::StringList::new(&titles))
                .build();
            if let Some(index) = shape
                .titles
                .iter()
                .position(|(serial, _)| *serial == hub.serial)
            {
                picker.set_selected(index as u32);
            }
            let (weak, serials) = (
                Rc::downgrade(preferences),
                shape
                    .titles
                    .iter()
                    .map(|(serial, _)| serial.clone())
                    .collect::<Vec<_>>(),
            );
            picker.connect_selected_notify(move |picker| {
                let Some(this) = weak.upgrade() else { return };
                if let Some(serial) = serials.get(picker.selected() as usize) {
                    *this.hub.borrow_mut() = Some(serial.clone());
                    glib::idle_add_local_once(move || this.show());
                }
            });
            let pick = adw::PreferencesGroup::new();
            pick.add(&picker);
            page.add(&pick);
            groups.push(pick);
        }
        if hub.ports.is_empty() {
            settings.add(
                &adw::ActionRow::builder()
                    .title(glib::markup_escape_text(match &hub.notice {
                        Some(notice) => notice,
                        None if shape.update_required => "Update IasisOS to use this hub.",
                        None => "Hub Unavailable",
                    }))
                    .title_lines(0)
                    .build(),
            );
        } else {
            let entry = adw::EntryRow::builder()
                .title("Name")
                .text(&hub.name)
                .show_apply_button(true)
                .tooltip_text("Use up to 16 printable ASCII characters. Leave blank for Iasis.")
                .build();
            shown_name.replace(hub.name.clone());
            let (weak, serial) = (preferences.owner.clone(), hub.serial.clone());
            let shown = shown_name.clone();
            entry.connect_apply(move |entry| {
                let name = entry.text().to_string();
                if name != *shown.borrow()
                    && let Some(app) = weak.upgrade()
                {
                    app.perform(Request::Rename {
                        hub: serial.clone(),
                        name,
                    });
                }
            });
            settings.add(&entry);
            name = Some(entry);

            let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 10.0, 100.0, 1.0);
            scale.set_hexpand(true);
            scale.set_valign(gtk::Align::Center);
            scale.set_draw_value(false);
            scale.set_value(f64::from(hub.brightness));
            scale.update_property(&[gtk::accessible::Property::Label("Light Brightness")]);
            let row = adw::ActionRow::builder().title("Light Brightness").build();
            scale.set_width_request(180);
            row.add_suffix(&scale);
            settings.add(&row);
            connect_brightness(preferences, &scale, &level, &reading, &hub.serial);
            brightness = Some(scale);
        }
        page.add(&settings);
        groups.push(settings);

        let about = group("About");
        let serial = property("Serial Number");
        serial.set_subtitle(&hub.serial);
        about.add(&serial);
        if !hub.firmware.is_empty() {
            let firmware = property("IasisOS");
            firmware.set_subtitle(&hub.firmware);
            if shape.updating {
                firmware.add_suffix(&adw::Spinner::new());
            } else if let Some(update) = &hub.update {
                let button = gtk::Button::builder()
                    .label(format!("Update to {}", update.version))
                    .valign(gtk::Align::Center)
                    .build();
                let (weak, serial) = (preferences.owner.clone(), hub.serial.clone());
                button.connect_clicked(move |_| {
                    if let Some(app) = weak.upgrade() {
                        app.update_firmware(&serial);
                    }
                });
                firmware.add_suffix(&button);
            }
            about.add(&firmware);
        }
        page.add(&about);
        groups.push(about);
        Self {
            shape,
            groups,
            name,
            shown_name,
            brightness,
            level,
            reading,
        }
    }

    fn show(&self, hub: &HubView) {
        if let Some(entry) = &self.name {
            let mut shown = self.shown_name.borrow_mut();
            // Keep an edit the user hasn't applied.
            if entry.text() == *shown && *shown != hub.name {
                entry.set_text(&hub.name);
            }
            shown.clone_from(&hub.name);
        }
        self.reading.set(hub.brightness);
        if let Some(scale) = &self.brightness {
            let value = self.level.borrow().value(hub.brightness);
            if (scale.value() - value).abs() >= 0.5 {
                scale.set_value(value);
            }
        }
    }
}

/// A drag shows at once, and is sent once the thumb rests.
fn connect_brightness(
    preferences: &Rc<Preferences>,
    scale: &gtk::Scale,
    level: &Rc<RefCell<LightLevelEdit>>,
    reading: &Rc<Cell<u8>>,
    serial: &str,
) {
    let resting: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let (owner, level, reading, serial) = (
        preferences.owner.clone(),
        level.clone(),
        reading.clone(),
        serial.to_owned(),
    );
    let shown = scale.downgrade();
    scale.connect_change_value(move |_, _, value| {
        level.borrow_mut().drag(value.clamp(10.0, 100.0));
        if let Some(source) = resting.take() {
            source.remove();
        }
        let (owner, level, reading, serial, shown, resting_slot) = (
            owner.clone(),
            level.clone(),
            reading.clone(),
            serial.clone(),
            shown.clone(),
            resting.clone(),
        );
        let source = glib::timeout_add_local_once(Duration::from_millis(250), move || {
            resting_slot.take();
            let Some(percent) = level.borrow_mut().release(reading.get()) else {
                return;
            };
            let Some(app) = owner.upgrade() else { return };
            glib::spawn_future_local(async move {
                app.send(Request::Brightness {
                    hub: serial,
                    percent,
                })
                .await;
                level.borrow_mut().reconcile(percent);
                if let Some(scale) = shown.upgrade() {
                    scale.set_value(level.borrow().value(reading.get()));
                }
            });
        });
        resting.replace(Some(source));
        glib::Propagation::Proceed
    });
}

/// Shows a submitted brightness until the agent has written it.
#[derive(Debug, Default)]
pub struct LightLevelEdit {
    drag: Option<f64>,
    submitted: Option<u8>,
}

impl LightLevelEdit {
    pub fn value(&self, reading: u8) -> f64 {
        self.drag
            .unwrap_or_else(|| f64::from(self.submitted.unwrap_or(reading)))
    }

    pub fn drag(&mut self, value: f64) {
        self.drag = Some(value);
    }

    pub fn release(&mut self, reading: u8) -> Option<u8> {
        let percent = self.drag.take()?.round() as u8;
        if percent == self.submitted.unwrap_or(reading) {
            return None;
        }
        self.submitted = Some(percent);
        Some(percent)
    }

    pub fn reconcile(&mut self, percent: u8) {
        if self.submitted == Some(percent) {
            self.submitted = None;
        }
    }
}

struct ImageRow {
    row: adw::ActionRow,
    mark: Option<MarkView>,
    actions: gio::SimpleActionGroup,
}

impl ImageRow {
    fn new(preferences: &Rc<Preferences>, image: &Image) -> Self {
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
        let mut mark = None;
        if image.ready {
            let info = gtk::Button::builder()
                .icon_name("help-about-symbolic")
                .valign(gtk::Align::Center)
                .tooltip_text("Show image details and supported models")
                .css_classes(["flat"])
                .build();
            let (weak, id) = (Rc::downgrade(preferences), id.clone());
            info.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.show_info(&id);
                }
            });
            row.add_suffix(&info);
        } else {
            let view = MarkView::new(16);
            let action = gtk::Stack::new();
            action.add_named(&view.widget, Some("progress"));
            action.add_named(
                &gtk::Image::from_icon_name("process-stop-symbolic"),
                Some("cancel"),
            );
            let cancel = gtk::Button::builder()
                .child(&action)
                .valign(gtk::Align::Center)
                .tooltip_text("Cancel this download")
                .css_classes(["flat"])
                .build();
            let (weak, id) = (Rc::downgrade(preferences), id.clone());
            cancel.update_property(&[gtk::accessible::Property::Label("Cancel Download")]);
            cancel.connect_state_flags_changed(move |button, _| {
                let active = gtk::StateFlags::PRELIGHT | gtk::StateFlags::FOCUS_VISIBLE;
                action.set_visible_child_name(if button.state_flags().intersects(active) {
                    "cancel"
                } else {
                    "progress"
                });
            });
            cancel.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.remove_image(&id);
                }
            });
            row.add_suffix(&cancel);
            mark = Some(view);
        }

        let actions = gio::SimpleActionGroup::new();
        let weak = Rc::downgrade(preferences);
        let shown = id.clone();
        add_action(&actions, "show-in-folder", move || {
            if let Some(this) = weak.upgrade() {
                this.show_in_folder(&shown);
            }
        });
        let weak = Rc::downgrade(preferences);
        let shown = id.clone();
        add_action(&actions, "info", move || {
            if let Some(this) = weak.upgrade() {
                this.show_info(&shown);
            }
        });
        let weak = Rc::downgrade(preferences);
        add_action(&actions, "remove", move || {
            if let Some(this) = weak.upgrade() {
                this.remove_image(&id);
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
            } else {
                "Cancel Download"
            }),
            Some("image.remove"),
        );
        context_menu(&row, menu);
        let this = Self { row, mark, actions };
        this.show(image, None);
        this
    }

    fn show(&self, image: &Image, fetch: Option<&Fetch>) {
        let mut subtitle = model::image_subtitle(image, fetch);
        if !image.ready
            && let Some(error) = &image.error
        {
            subtitle.push('\n');
            subtitle.push_str(error);
        }
        self.row.set_subtitle(&glib::markup_escape_text(&subtitle));
        if let Some(action) = self
            .actions
            .lookup_action("remove")
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(!image.in_use);
        }
        if let Some(mark) = &self.mark {
            let (glyph, text) = if image.error.is_some() {
                (Mark::Failed, "Not Downloaded".to_owned())
            } else if let Some(fetch) = fetch.filter(|fetch| fetch.id == image.id) {
                let fraction = fetch.done as f64 / fetch.bytes.max(1) as f64;
                (
                    Mark::Progress(Some(fraction)),
                    format!("Downloading {}%", fetch.done * 100 / fetch.bytes.max(1)),
                )
            } else {
                (Mark::Progress(Some(0.0)), "Waiting to Download".to_owned())
            };
            mark.show(glyph.into(), Some(&text));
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
                .icon_name("package-x-generic-symbolic")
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

struct ReleasePicker {
    dialog: adw::Dialog,
    navigation: adw::NavigationView,
    search: gtk::SearchEntry,
    models: gtk::ListBox,
    stack: gtk::Stack,
    catalog: RefCell<Option<Vec<CatalogModel>>>,
    owner: Weak<App>,
}

impl ReleasePicker {
    fn open(preferences: &Rc<Preferences>) {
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
            owner: preferences.owner.clone(),
        });
        let weak = Rc::downgrade(&this);
        this.search.connect_search_changed(move |_| {
            if let Some(this) = weak.upgrade() {
                this.show_models();
            }
        });
        this.dialog.present(Some(&preferences.dialog));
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
        for entry in catalog.iter().filter(|entry| {
            search.is_empty()
                || entry.name.to_lowercase().contains(&search)
                || entry.identifier.to_lowercase().contains(&search)
        }) {
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&entry.name))
                .tooltip_text(&entry.identifier)
                .activatable(true)
                .build();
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

    fn show_releases(self: &Rc<Self>, entry: CatalogModel) {
        let stack = gtk::Stack::new();
        stack.add_named(&loading(), Some("loading"));
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&stack));
        self.navigation
            .push(&adw::NavigationPage::new(&toolbar, &entry.name));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = agent::ask(Request::Releases {
                model: entry.identifier.clone(),
            })
            .await;
            let Some(this) = weak.upgrade() else { return };
            let status = |title: &str, message: &str| {
                adw::StatusPage::builder()
                    .icon_name("network-error-symbolic")
                    .title(title)
                    .description(glib::markup_escape_text(message))
                    .build()
            };
            let releases: Vec<Release> = match reply {
                Ok(Reply::Releases(releases)) => releases,
                Ok(_) => Vec::new(),
                Err(message) => {
                    stack.add_named(&status("Releases Unavailable", &message), Some("problem"));
                    stack.set_visible_child_name("problem");
                    return;
                }
            };
            if releases.is_empty() {
                let page = status("No Signed Releases", "");
                page.set_icon_name(Some("dialog-information-symbolic"));
                stack.add_named(&page, Some("problem"));
                stack.set_visible_child_name("problem");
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
            let state = app.state();
            for release in releases {
                let stored = state.as_ref().and_then(|s| {
                    s.images
                        .images
                        .iter()
                        .find(|i| release.image.as_ref() == Some(&i.id) && i.error.is_none())
                });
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
                let download = gtk::Button::builder()
                    .label(match stored {
                        Some(image) if image.ready => "Downloaded",
                        Some(_) => "Downloading…",
                        None => "Download",
                    })
                    .sensitive(stored.is_none())
                    .valign(gtk::Align::Center)
                    .build();
                let (weak, model) = (Rc::downgrade(&this), entry.identifier.clone());
                download.connect_clicked(move |_| {
                    let Some(this) = weak.upgrade() else { return };
                    if let Some(app) = this.owner.upgrade() {
                        app.perform(Request::Download {
                            model: model.clone(),
                            build: Some(release.build.clone()),
                        });
                    }
                    this.dialog.close();
                });
                row.add_suffix(&download);
                list.append(&row);
            }
            stack.add_named(
                &gtk::ScrolledWindow::builder()
                    .hscrollbar_policy(gtk::PolicyType::Never)
                    .child(&adw::Clamp::builder().child(&list).build())
                    .build(),
                Some("releases"),
            );
            stack.set_visible_child_name("releases");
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

#[derive(Clone, Copy)]
enum Export {
    Certificate,
    Identity,
}

async fn ask_backup_password(parent: &impl IsA<gtk::Widget>) -> Option<String> {
    let dialog = adw::AlertDialog::new(
        Some("Back Up Supervision Identity"),
        Some(
            "Anyone with this file and its password can pair with devices that trust the certificate.",
        ),
    );
    dialog.add_responses(&[("cancel", "Cancel"), ("backup", "Back Up…")]);
    dialog.set_response_appearance("backup", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("backup"));
    dialog.set_close_response("cancel");
    dialog.set_response_enabled("backup", false);
    let password = gtk::PasswordEntry::builder()
        .placeholder_text("Password")
        .show_peek_icon(true)
        .activates_default(true)
        .build();
    let again = gtk::PasswordEntry::builder()
        .placeholder_text("Confirm Password")
        .activates_default(true)
        .build();
    let fields = gtk::Box::new(gtk::Orientation::Vertical, 6);
    fields.append(&password);
    fields.append(&again);
    dialog.set_extra_child(Some(&fields));
    for field in [&password, &again] {
        field.connect_changed(glib::clone!(
            #[weak]
            dialog,
            #[weak]
            password,
            #[weak]
            again,
            move |_| {
                let text = password.text();
                dialog.set_response_enabled("backup", !text.is_empty() && text == again.text());
            }
        ));
    }
    (dialog.choose_future(Some(parent)).await == "backup").then(|| password.text().to_string())
}

async fn ask_import(parent: &impl IsA<gtk::Widget>) -> Option<String> {
    let dialog = adw::AlertDialog::new(
        Some("Import Supervision Identity"),
        Some(
            "Importing replaces this computer's supervision identity. Devices enrolled with its current certificate may ask you to tap Trust until they enroll with the new one.",
        ),
    );
    dialog.add_responses(&[("cancel", "Cancel"), ("replace", "Replace")]);
    dialog.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("replace"));
    dialog.set_close_response("cancel");
    dialog.set_response_enabled("replace", false);
    let password = gtk::PasswordEntry::builder()
        .placeholder_text("Password")
        .show_peek_icon(true)
        .activates_default(true)
        .build();
    dialog.set_extra_child(Some(&password));
    password.connect_changed({
        let dialog = dialog.clone();
        move |password| dialog.set_response_enabled("replace", !password.text().is_empty())
    });
    (dialog.choose_future(Some(parent)).await == "replace").then(|| password.text().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_submitted_level_holds_until_the_hub_reports_it() {
        let mut level = LightLevelEdit::default();
        level.drag(63.8);
        assert_eq!(level.release(50), Some(64));
        assert_eq!(level.value(50), 64.0);
        // A reading from before the hub applied the write must not move the thumb back.
        level.drag(72.2);
        assert_eq!(level.release(50), Some(72));
        level.reconcile(64);
        assert_eq!(level.value(64), 72.0);
        level.reconcile(72);
        assert_eq!(level.value(58), 58.0);
        // Releasing on the displayed level writes nothing.
        level.drag(58.2);
        assert_eq!(level.release(58), None);
    }
}
