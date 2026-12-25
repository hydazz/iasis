//! Iasis for Linux desktops: every port of every hub the agent attends, the actions it allows
//! on them, and a tray icon where the desktop shows one.

mod activity;
mod agent;
mod app;
mod downloads;
#[cfg(test)]
mod fixtures;
mod hub;
mod images;
mod inspector;
mod lights;
mod locales;
mod login;
mod model;
mod policy;
mod preferences;
mod presets;
mod row;
mod timeline;
mod tray;
mod window;

use std::{
    cell::{Cell, RefCell},
    io,
    path::PathBuf,
    rc::Rc,
};

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::app::App;

pub const APP_ID: &str = "tools.iasis";

/// This program's file. A package upgrade replaces it under a running app, and Linux then
/// names the running one as deleted.
pub fn program() -> io::Result<PathBuf> {
    let path = std::env::current_exe()?;
    Ok(path
        .to_str()
        .and_then(|text| text.strip_suffix(" (deleted)"))
        .map_or(path.clone(), PathBuf::from))
}

fn replaced() -> bool {
    std::env::current_exe().is_ok_and(|path| path.to_string_lossy().ends_with(" (deleted)"))
}

fn main() -> glib::ExitCode {
    // X11 desktops match the window's class, which GTK takes from this, to the desktop entry's
    // StartupWMClass.
    glib::set_prgname(Some(APP_ID));
    let application = adw::Application::builder().application_id(APP_ID).build();
    application.add_main_option(
        "background",
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        "Start without opening the window",
        None,
    );
    let background = Rc::new(Cell::new(false));
    let shared: Rc<RefCell<Option<Rc<App>>>> = Rc::default();
    let asked = background.clone();
    application.connect_handle_local_options(move |_, options| {
        asked.set(options.contains("background"));
        std::ops::ControlFlow::Continue(())
    });
    let started = shared.clone();
    application.connect_startup(move |application| {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(include_str!("style.css"));
        let display = gdk::Display::default().expect("a display");
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        if cfg!(debug_assertions) {
            gtk::IconTheme::for_display(&display)
                .add_search_path(concat!(env!("CARGO_MANIFEST_DIR"), "/data/icons"));
        }
        let app = App::new(application);
        add_actions(&app);
        // Closing the window decides whether Iasis quits, not the count of open windows.
        std::mem::forget(application.hold());
        *started.borrow_mut() = Some(app);
    });
    let activated = shared.clone();
    let first = Cell::new(true);
    application.connect_activate(move |_| {
        let Some(app) = activated.borrow().clone() else {
            return;
        };
        // A login start waits for the desktop's tray, or for Iasis to be opened.
        if first.replace(false) && background.get() {
            return;
        }
        app.window.present();
    });
    let code = application.run();
    let restart = shared.borrow().as_ref().and_then(|app| app.restart.get());
    if let (Some(background), Ok(program)) = (restart, program()) {
        use std::os::unix::process::CommandExt;
        let mut command = std::process::Command::new(program);
        if background {
            command.arg("--background");
        }
        eprintln!("Couldn't start the new version. {}", command.exec());
    }
    code
}

fn add_actions(app: &Rc<App>) {
    let add = |name: &str, run: fn(&Rc<App>)| {
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(app);
        action.connect_activate(move |_, _| {
            if let Some(app) = weak.upgrade() {
                run(&app);
            }
        });
        app.application.add_action(&action);
    };
    add("new-window", App::new_window);
    add("preferences", App::open_preferences);
    add("activity", App::open_activity);
    add("lights", |app| app.open_lights());
    add("images", App::open_images);
    add("save-report", App::save_report);
    add("about", |app| app.about());
    add("quit", |app| app.application.quit());
    for (action, keys) in [
        ("app.quit", ["<Control>q"].as_slice()),
        ("app.new-window", &["<Control>n"]),
        ("app.preferences", &["<Control>comma"]),
        ("window.close", &["<Control>w"]),
        ("win.restore", &["<Control>r"]),
        ("win.dfu", &["<Control><Shift>d"]),
        ("win.restart", &["<Control><Shift>r"]),
    ] {
        app.application.set_accels_for_action(action, keys);
    }
}
