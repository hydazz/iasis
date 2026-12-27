//! What the hub's lights mean, port by port and for the status light.

use adw::prelude::*;

const PORTS: &[(&str, Option<&str>, &str, &str)] = &[
    ("white", None, "White", "Connected"),
    ("green", None, "Green", "Job complete"),
    ("amber", None, "Amber", "Waiting for power"),
    ("cyan", None, "Cyan", "Supplying power"),
    ("purple", None, "Purple", "Awaiting host report"),
    (
        "white",
        Some("pulse"),
        "Pulsing White",
        "DFU or restart requested",
    ),
    (
        "amber",
        Some("pulse"),
        "Pulsing Amber",
        "Job needs attention",
    ),
    (
        "purple",
        Some("pulse"),
        "Pulsing Purple",
        "Operation in progress",
    ),
    ("red", None, "Red", "Port fault"),
];

const HUB: &[(&str, Option<&str>, &str, &str)] = &[
    ("white", None, "White", "Host agent disconnected"),
    ("green", None, "Green", "Host agent connected"),
    ("red", None, "Red", "Power or I²C fault"),
];

const ACTIONS: &[(&str, Option<&str>, &str, &str)] = &[
    ("blue", None, "Blue", "DFU"),
    ("amber", None, "Amber", "Restart"),
    ("purple", None, "Purple", "Restore"),
    (
        "purple",
        Some("blink"),
        "Blinking Purple",
        "Erase confirmation",
    ),
];

pub fn window(application: &adw::Application) -> adw::Window {
    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(16)
        .margin_end(16)
        .build();
    let names = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
    for (title, footer, lights) in [
        (
            "Port Lights",
            Some("Action targets light up white. Faults stay red."),
            PORTS,
        ),
        ("Hub Status", None, HUB),
        ("Action Selection", None, ACTIONS),
    ] {
        let group = adw::PreferencesGroup::builder().title(title).build();
        for &(hue, pattern, name, meaning) in lights {
            let content = gtk::Box::builder()
                .spacing(12)
                .margin_start(12)
                .margin_end(12)
                .margin_top(3)
                .margin_bottom(3)
                .build();
            let sample = gtk::Box::builder()
                .css_classes(["light", hue])
                .valign(gtk::Align::Center)
                .build();
            if let Some(pattern) = pattern {
                sample.add_css_class(pattern);
            }
            content.append(&sample);
            let label = gtk::Label::builder().label(name).xalign(0.0).build();
            names.add_widget(&label);
            content.append(&label);
            content.append(
                &gtk::Label::builder()
                    .label(meaning)
                    .css_classes(["dimmed"])
                    .wrap(true)
                    .xalign(0.0)
                    .hexpand(true)
                    .build(),
            );
            group.add(
                &adw::PreferencesRow::builder()
                    .activatable(false)
                    .selectable(false)
                    .child(&content)
                    .build(),
            );
        }
        if let Some(footer) = footer {
            group.add(
                &gtk::Label::builder()
                    .label(footer)
                    .margin_top(6)
                    .css_classes(["caption", "dimmed"])
                    .wrap(true)
                    .xalign(0.0)
                    .build(),
            );
        }
        page.append(&group);
    }
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&adw::Clamp::builder().child(&page).build())
            .build(),
    ));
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
