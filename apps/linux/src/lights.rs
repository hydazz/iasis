//! What the hub's lights mean, port by port and for the status light.

use adw::prelude::*;
use iasis_api::Hue;

use crate::row::light_sample;

const PORTS: &[(Hue, Option<&str>, &str, &str)] = &[
    (Hue::White, None, "White", "Device connected"),
    (Hue::Green, None, "Green", "Device ready for hub actions"),
    (
        Hue::White,
        Some("pulse"),
        "Pulsing White",
        "DFU or reboot requested",
    ),
    (Hue::Amber, None, "Amber", "Waiting for power"),
    (
        Hue::Purple,
        None,
        "Purple",
        "Waiting for the host to report",
    ),
    (
        Hue::Purple,
        Some("pulse"),
        "Pulsing Purple",
        "Restore, revive or setup in progress",
    ),
    (Hue::Red, None, "Red", "Port fault"),
];

const STATUS: &[(Hue, Option<&str>, &str, &str)] = &[
    (
        Hue::White,
        None,
        "White",
        "Hub running without the host agent",
    ),
    (Hue::Green, None, "Green", "Host agent connected"),
    (Hue::Blue, None, "Blue", "DFU selected"),
    (Hue::Amber, None, "Amber", "Reboot selected"),
    (Hue::Purple, None, "Purple", "Restore selected"),
    (
        Hue::Purple,
        Some("blink"),
        "Blinking Purple",
        "Waiting for erase confirmation",
    ),
    (
        Hue::Red,
        None,
        "Red",
        "Port power off after an input or I²C fault",
    ),
];

pub fn window(application: &adw::Application) -> adw::Window {
    let page = adw::PreferencesPage::new();
    for (title, description, lights) in [
        (
            "Port Lights",
            Some("Unselected ports dim. Faults stay bright."),
            PORTS,
        ),
        ("Status Light", None, STATUS),
    ] {
        let group = adw::PreferencesGroup::builder().title(title).build();
        group.set_description(description);
        for &(hue, pattern, name, meaning) in lights {
            let row = adw::ActionRow::builder()
                .title(name)
                .subtitle(meaning)
                .use_markup(false)
                .build();
            row.add_prefix(&light_sample(hue, pattern));
            group.add(&row);
        }
        page.add(&group);
    }
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&page));
    adw::Window::builder()
        .application(application)
        .title("Indicator Lights")
        .default_width(420)
        .default_height(640)
        .width_request(360)
        .height_request(294)
        .content(&toolbar)
        .build()
}
