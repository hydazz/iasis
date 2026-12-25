//! Preferences for this computer.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use adw::prelude::*;
use gtk::{gio, glib};
use iasis_api::{Reply, Request, RestoreOptions, SetupChoices, SetupLanguage, Supervision};

use crate::{
    agent::{self, Failure},
    app::{App, add_action},
    inspector::RESTORE_ICON,
    locales, login,
    row::WARNING_ICON,
};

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
}

impl Preferences {
    pub fn new(owner: Weak<App>) -> Rc<Self> {
        let dialog = adw::PreferencesDialog::builder()
            .title("Preferences")
            .search_enabled(false)
            .build();

        let general = page("General", "tools.iasis-settings-symbolic");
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

        let restore = page("Restore", RESTORE_ICON);
        let mac = group("After Erasing a Mac");
        let shutdown = adw::SwitchRow::builder().title("Shut Down").build();
        mac.add(&shutdown);
        let setup = group("iPhone &amp; iPad Setup");
        restore.set_description(
            "These settings apply to restores started from the app, the CLI or the hub.",
        );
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
                .icon_name("view-more-horizontal-symbolic")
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

        for page in [&general, &restore] {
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

fn page(title: &str, icon: &str) -> adw::PreferencesPage {
    adw::PreferencesPage::builder()
        .title(title)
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
            "Importing replaces the supervision identity. Devices enrolled with the current certificate may ask you to tap Trust until they enroll with the new one.",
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
