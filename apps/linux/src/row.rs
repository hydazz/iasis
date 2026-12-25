//! Keep status beside the attachment and align port labels and indicators across hubs.

use std::{
    cell::{Cell, RefCell},
    f64::consts::{FRAC_PI_2, TAU},
    rc::Rc,
};

use adw::prelude::*;
use gtk::cairo;
use iasis_api::{HubView, Hue, PortStatus, PowerAgreement, PowerPolicy, Sharing, Supply, UsbLink};

use crate::model::{self, Device, Mark};

/// What a mark place shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    Empty,
    /// Determinate progress, as a fraction.
    Ring(f64),
    Spinner,
    Failed,
    Intervention,
    Unconfirmed,
    Complete,
    Pending,
    NotStarted,
    Skipped,
    Icon(&'static str),
}

impl From<Mark> for Glyph {
    fn from(mark: Mark) -> Self {
        match mark {
            Mark::None => Self::Empty,
            Mark::Progress(Some(fraction)) => Self::Ring(fraction),
            Mark::Progress(None) => Self::Spinner,
            Mark::Complete => Self::Complete,
            Mark::Intervention => Self::Intervention,
            Mark::Failed => Self::Failed,
            Mark::Unconfirmed => Self::Unconfirmed,
        }
    }
}

/// A square that holds one glyph and keeps its size when empty.
pub struct MarkView {
    pub widget: gtk::Stack,
    area: gtk::DrawingArea,
    spinner: adw::Spinner,
    icon: gtk::Image,
    glyph: Rc<Cell<Glyph>>,
}

impl MarkView {
    pub fn new(size: i32) -> Self {
        let widget = gtk::Stack::builder()
            .accessible_role(gtk::AccessibleRole::Img)
            .width_request(size)
            .height_request(size)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        let glyph = Rc::new(Cell::new(Glyph::Empty));
        let area = gtk::DrawingArea::builder()
            .content_width(size)
            .content_height(size)
            .build();
        let drawn = glyph.clone();
        area.set_draw_func(move |area, cairo, width, height| {
            draw(cairo, area.color(), width, height, drawn.get());
        });
        let spinner = adw::Spinner::builder()
            .width_request(size)
            .height_request(size)
            .build();
        let icon = gtk::Image::builder().pixel_size(size).build();
        widget.add_named(&area, Some("area"));
        widget.add_named(&spinner, Some("spinner"));
        widget.add_named(&icon, Some("icon"));
        Self {
            widget,
            area,
            spinner,
            icon,
            glyph,
        }
    }

    pub fn show(&self, glyph: Glyph, tooltip: Option<&str>) {
        self.widget
            .set_tooltip_text(tooltip.filter(|text| !text.is_empty()));
        self.widget
            .update_property(&[gtk::accessible::Property::Label(
                tooltip.unwrap_or_default(),
            )]);
        if self.glyph.replace(glyph) == glyph && self.widget.visible_child().is_some() {
            return;
        }
        let class = match glyph {
            Glyph::Ring(_) => Some("accent"),
            Glyph::Failed | Glyph::NotStarted => Some("error"),
            Glyph::Intervention | Glyph::Unconfirmed => Some("warning"),
            Glyph::Complete => Some("success"),
            Glyph::Pending | Glyph::Skipped | Glyph::Icon(_) => Some("dimmed"),
            Glyph::Empty | Glyph::Spinner => None,
        };
        for widget in [
            self.area.upcast_ref::<gtk::Widget>(),
            self.icon.upcast_ref(),
        ] {
            widget.set_css_classes(class.as_slice());
        }
        match glyph {
            Glyph::Spinner => self.widget.set_visible_child(&self.spinner),
            Glyph::Icon(name) => {
                self.icon.set_icon_name(Some(name));
                self.widget.set_visible_child(&self.icon);
            }
            _ => {
                self.widget.set_visible_child(&self.area);
                self.area.queue_draw();
            }
        }
    }
}

fn draw(cairo: &cairo::Context, color: gtk::gdk::RGBA, width: i32, height: i32, glyph: Glyph) {
    let (x, y) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
    let radius = x.min(y) - 1.0;
    let paint = |alpha: f64| {
        cairo.set_source_rgba(
            f64::from(color.red()),
            f64::from(color.green()),
            f64::from(color.blue()),
            f64::from(color.alpha()) * alpha,
        );
    };
    let circle = |radius: f64| {
        cairo.new_sub_path();
        cairo.arc(x, y, radius, 0.0, TAU);
    };
    cairo.set_line_cap(cairo::LineCap::Round);
    cairo.set_line_join(cairo::LineJoin::Round);
    let unit = radius / 7.0;
    match glyph {
        Glyph::Empty | Glyph::Spinner | Glyph::Icon(_) => {}
        Glyph::Ring(fraction) => {
            let radius = radius - 1.0;
            cairo.set_line_width(2.5);
            paint(0.25);
            circle(radius);
            let _ = cairo.stroke();
            paint(1.0);
            cairo.new_sub_path();
            cairo.arc(
                x,
                y,
                radius,
                -FRAC_PI_2,
                -FRAC_PI_2 + TAU * fraction.clamp(0.0, 1.0),
            );
            let _ = cairo.stroke();
        }
        Glyph::Failed | Glyph::Intervention | Glyph::Unconfirmed | Glyph::Complete => {
            paint(1.0);
            circle(radius);
            let _ = cairo.fill();
            cairo.set_source_rgb(1.0, 1.0, 1.0);
            cairo.set_line_width(1.8 * unit);
            match glyph {
                Glyph::Failed => {
                    let d = 2.6 * unit;
                    cairo.move_to(x - d, y - d);
                    cairo.line_to(x + d, y + d);
                    cairo.move_to(x + d, y - d);
                    cairo.line_to(x - d, y + d);
                    let _ = cairo.stroke();
                }
                Glyph::Complete => {
                    cairo.move_to(x - 3.0 * unit, y + 0.2 * unit);
                    cairo.line_to(x - 0.8 * unit, y + 2.4 * unit);
                    cairo.line_to(x + 3.2 * unit, y - 2.4 * unit);
                    let _ = cairo.stroke();
                }
                Glyph::Intervention => {
                    cairo.move_to(x, y - 3.4 * unit);
                    cairo.line_to(x, y + 0.8 * unit);
                    let _ = cairo.stroke();
                    cairo.arc(x, y + 3.4 * unit, 1.0 * unit, 0.0, TAU);
                    let _ = cairo.fill();
                }
                _ => {
                    cairo.new_sub_path();
                    cairo.arc(x, y - 1.6 * unit, 2.1 * unit, -std::f64::consts::PI, 0.6);
                    cairo.line_to(x, y + 1.2 * unit);
                    let _ = cairo.stroke();
                    cairo.arc(x, y + 3.6 * unit, 1.0 * unit, 0.0, TAU);
                    let _ = cairo.fill();
                }
            }
        }
        Glyph::Pending | Glyph::NotStarted | Glyph::Skipped => {
            cairo.set_line_width(1.5);
            paint(1.0);
            circle(radius - 0.75);
            let _ = cairo.stroke();
            cairo.set_line_width(1.6 * unit);
            match glyph {
                Glyph::NotStarted => {
                    cairo.move_to(x, y - 3.2 * unit);
                    cairo.line_to(x, y + 0.8 * unit);
                    let _ = cairo.stroke();
                    cairo.arc(x, y + 3.2 * unit, 0.9 * unit, 0.0, TAU);
                    let _ = cairo.fill();
                }
                Glyph::Skipped => {
                    cairo.move_to(x - 3.0 * unit, y);
                    cairo.line_to(x + 3.0 * unit, y);
                    let _ = cairo.stroke();
                }
                _ => {}
            }
        }
    }
}

pub fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

/// Refuses an edit the hub couldn't store, which holds up to 16 printable ASCII characters.
pub fn limit_to_hub_text(field: &impl IsA<gtk::Editable>) {
    let text = field.delegate().and_downcast::<gtk::Text>().unwrap();
    text.set_max_length(16);
    text.connect_insert_text(|text, added, _| {
        if !added.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
            text.error_bell();
            text.stop_signal_emission_by_name("insert-text");
        }
    });
}

pub const SHARING_ICON: &str = "network-wired-symbolic";
pub const LINK_ICON: &str = "tools.iasis-cable-symbolic";
pub const POWER_ICON: &str = "tools.iasis-zap-symbolic";
pub const POWER_OFF_ICON: &str = "tools.iasis-zap-off-symbolic";
pub const PLUG_ICON: &str = "tools.iasis-plug-symbolic";
pub const WARNING_ICON: &str = "dialog-warning-symbolic";
pub const INFO_ICON: &str = "help-about-symbolic";

pub struct PortRow {
    pub row: gtk::ListBoxRow,
    kind: gtk::Image,
    name: gtk::Label,
    status: gtk::Label,
    label: gtk::Label,
    sharing: gtk::Image,
    link: gtk::Image,
    power: gtk::Image,
    policy: gtk::Label,
    rating: gtk::Label,
    mark: MarkView,
    shown: RefCell<Option<Device>>,
}

impl PortRow {
    pub fn new(number: u8) -> Self {
        let line = gtk::Box::builder()
            .spacing(8)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();
        let number = gtk::Label::builder()
            .label(number.to_string())
            .css_classes(["dimmed", "numeric"])
            .width_chars(1)
            .build();
        let kind = gtk::Image::builder()
            .pixel_size(16)
            .width_request(20)
            .css_classes(["dimmed"])
            .build();
        let name = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let status = gtk::Label::builder().xalign(0.0).wrap(true).build();
        let attachment = gtk::Box::builder()
            .spacing(7)
            .halign(gtk::Align::Start)
            .hexpand(true)
            .build();
        attachment.append(&name);
        attachment.append(&status);
        // The label gets the space left by the reading and connection marks.
        let label = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .hexpand(true)
            .max_width_chars(0)
            .css_classes(["dimmed"])
            .build();
        let place = || {
            gtk::Image::builder()
                .pixel_size(16)
                .width_request(18)
                .css_classes(["dimmed"])
                .build()
        };
        let (sharing, link, power) = (place(), place(), place());
        let mark = MarkView::new(18);
        line.append(&number);
        line.append(&kind);
        let policy = gtk::Label::builder().css_classes(["dimmed"]).build();
        line.append(&attachment);
        line.append(&policy);
        let marks = gtk::Box::builder()
            .spacing(4)
            .halign(gtk::Align::End)
            .build();
        marks.append(&sharing);
        marks.append(&link);
        marks.append(&power);
        let rating = gtk::Label::builder()
            .xalign(1.0)
            .css_classes(["numeric"])
            .build();
        let details = gtk::Box::builder()
            .spacing(8)
            .width_request(180)
            .hexpand(false)
            .build();
        details.append(&label);
        details.append(&rating);
        details.append(&marks);
        line.append(&details);
        line.append(&mark.widget);
        let row = gtk::ListBoxRow::builder().child(&line).build();
        Self {
            row,
            kind,
            name,
            status,
            label,
            sharing,
            link,
            power,
            policy,
            rating,
            mark,
            shown: RefCell::default(),
        }
    }

    pub fn show_power(&self, power: bool) {
        if let Some(device) = self.shown.borrow().as_ref() {
            self.show_status(device, power);
        }
    }

    fn show_status(&self, device: &Device, power: bool) {
        self.sharing.set_visible(!power);
        self.link.set_visible(!power);
        let policy = match device.port.power_policy {
            PowerPolicy::Limit(watts) if power => format!("Limit {watts} W"),
            PowerPolicy::Priority(watts) if power => format!("Priority {watts} W"),
            _ => String::new(),
        };
        self.policy.set_visible(!policy.is_empty());
        self.policy.set_label(&policy);
        let rating = if power {
            device.power_rating()
        } else {
            String::new()
        };
        self.rating.set_label(&rating);
        self.rating.set_tooltip_text(device.power_help().as_deref());
        let status = if power {
            device.power_issue().or_else(|| device.row_status())
        } else {
            device.row_status()
        };
        self.status.set_visible(status.is_some());
        self.status.set_label(status.as_deref().unwrap_or_default());
        let mark = device.mark();
        let error = (power && device.port.fault.is_some()) || mark == Mark::Failed;
        let warning = !error
            && (matches!(mark, Mark::Intervention | Mark::Unconfirmed)
                || device.output().is_some()
                || device.port.status == PortStatus::WaitingForPower);
        set_class(&self.status, "error", error);
        set_class(&self.status, "warning", warning);
        set_class(&self.status, "dimmed", !error && !warning);
    }

    pub fn update(&self, device: &Device, power: bool) {
        if self.shown.borrow().as_ref() == Some(device) {
            return;
        }
        let port = &device.port;
        self.kind.set_icon_name(device.kind());
        let name = device.name();
        self.name.set_label(name.as_deref().unwrap_or_default());
        self.name.set_visible(name.is_some());
        self.name.set_tooltip_text(name.as_deref());
        let supply = port.power_policy.setpoint().is_some();
        let label = port.label.as_deref();
        self.label.set_label(label.unwrap_or_default());
        self.label.set_tooltip_text(label);
        if !port.enabled || port.status == iasis_api::PortStatus::Empty {
            let state = if port.enabled { "not connected" } else { "off" };
            let mut spoken = format!("Port {}", port.number.number());
            for part in name.as_deref().into_iter().chain(label).chain([state]) {
                spoken.push_str(&format!(", {part}"));
            }
            self.row
                .update_property(&[gtk::accessible::Property::Label(&spoken)]);
        } else {
            self.row.reset_property(gtk::AccessibleProperty::Label);
        }
        set_class(
            &self.name,
            "dimmed",
            !port.enabled || (!supply && port.device.is_none()),
        );
        self.show_status(device, power);
        let mark = device.mark();
        match device.sharing.as_ref().filter(|_| port.enabled) {
            Some(sharing) if sharing.problem.is_some() => {
                self.sharing.set_icon_name(Some(WARNING_ICON));
                self.sharing.set_css_classes(&["warning"]);
                self.sharing.set_tooltip_text(sharing.problem.as_deref());
            }
            Some(sharing) if sharing.active => {
                self.sharing.set_icon_name(Some(SHARING_ICON));
                self.sharing.set_css_classes(&["dimmed"]);
                self.sharing
                    .set_tooltip_text(Some("Sharing internet over USB"));
            }
            _ => {
                self.sharing.set_icon_name(None);
                self.sharing.set_tooltip_text(None);
            }
        }
        let reason = device.power_help();
        let link = port.link.filter(|_| port.enabled);
        self.link.set_icon_name(link.map(|_| LINK_ICON));
        self.link.set_tooltip_text(
            link.map(|link| model::link_title(link, port.link_mbps))
                .as_deref(),
        );
        self.link.set_css_classes(if link == Some(UsbLink::Usb3) {
            &["accent"]
        } else {
            &["dimmed"]
        });
        let (icon, class) = match port.power.map(|power| power.agreement) {
            _ if port.fault.is_some() => (Some(WARNING_ICON), "error"),
            _ if !port.enabled => (Some(POWER_OFF_ICON), "dimmed"),
            _ if port.status == PortStatus::WaitingForPower => {
                (Some("document-open-recent-symbolic"), "warning")
            }
            _ if port.feed == Supply::Off => (None, "dimmed"),
            Some(PowerAgreement::Supply) => (Some("tools.iasis-supply-symbolic"), "supply"),
            _ => (Some(POWER_ICON), "dimmed"),
        };
        self.power.set_icon_name(icon);
        self.power.set_css_classes(&[class]);
        self.power.set_tooltip_text(reason.as_deref());
        self.row
            .update_property(&[gtk::accessible::Property::Description(
                reason.as_deref().unwrap_or_default(),
            )]);
        let summary = device.summary().filter(|_| mark != Mark::None);
        self.mark.show(mark.into(), summary.as_deref());
        *self.shown.borrow_mut() = Some(device.clone());
    }
}

pub struct HubHeader {
    pub widget: gtk::Button,
    update: gtk::Label,
    indicators: gtk::Box,
    pool: gtk::Box,
    reserved: gtk::Label,
}

impl HubHeader {
    pub fn new(hub: &HubView, sharing: Option<&Sharing>) -> Self {
        let header = adw::WrapBox::builder()
            .child_spacing(12)
            .line_spacing(4)
            .wrap_policy(adw::WrapPolicy::Natural)
            .build();
        let title = gtk::Label::builder()
            .label(&hub.title)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["heading"])
            .build();
        let details = gtk::Image::from_icon_name("help-about-symbolic");
        details.add_css_class("dimmed");
        let heading = gtk::Box::builder().spacing(8).build();
        heading.append(&title);
        heading.append(&details);
        let update = gtk::Label::builder()
            .label("Update Available")
            .css_classes(["accent", "heading"])
            .build();
        heading.append(&update);
        header.append(&heading);
        let indicators = gtk::Box::builder()
            .spacing(10)
            .hexpand(true)
            .halign(gtk::Align::End)
            .build();
        header.append(&indicators);
        let caption = |icon: &str, tooltip: &str| {
            let item = gtk::Box::builder()
                .spacing(4)
                .css_classes(["caption", "dimmed", "numeric"])
                .tooltip_text(tooltip)
                .build();
            item.append(&gtk::Image::from_icon_name(icon));
            item
        };
        if let Some(sharing) = sharing {
            match &sharing.problem {
                Some(problem) => {
                    let item = caption(WARNING_ICON, problem);
                    indicators.append(&item);
                    item.remove_css_class("dimmed");
                    item.add_css_class("warning");
                }
                None => {
                    indicators.append(&caption(SHARING_ICON, "Sharing internet over USB"));
                }
            }
        }
        if let Some(speed) = hub.upstream_mbps {
            let link = if speed >= 5000 {
                UsbLink::Usb3
            } else {
                UsbLink::Usb2
            };
            let item = caption(
                LINK_ICON,
                &format!("Connected at {}", model::link_title(link, Some(speed))),
            );
            indicators.append(&item);
            if link == UsbLink::Usb3 {
                item.remove_css_class("dimmed");
                item.add_css_class("accent");
            }
        }
        let pool = caption(PLUG_ICON, "");
        let reserved = gtk::Label::new(None);
        pool.append(&reserved);
        indicators.append(&pool);
        let widget = gtk::Button::builder()
            .child(&header)
            .css_classes(["flat"])
            .tooltip_text("Hub Details")
            .margin_top(10)
            .margin_bottom(4)
            .build();
        Self {
            widget,
            update,
            indicators,
            pool,
            reserved,
        }
    }

    pub fn update(&self, hub: &HubView, updating: bool) {
        self.update.set_visible(hub.update.is_some() && !updating);
        self.pool.set_visible(hub.pool.is_some());
        self.indicators.set_visible(
            self.pool.get_visible()
                || self.indicators.first_child().as_ref() != Some(self.pool.upcast_ref()),
        );
        let Some(pool) = hub.pool else {
            return;
        };
        self.reserved.set_label(&format!(
            "{} / {} W",
            model::whole_watts(pool.reserved_mw),
            model::whole_watts(pool.budget_mw)
        ));
        self.pool.set_tooltip_text(Some(&format!(
            "{} of {} reserved",
            model::watts(pool.reserved_mw),
            model::watts(pool.budget_mw)
        )));
    }
}

/// A message row under a hub's header, which can't be selected.
pub fn message_row(icon: &str, message: &str) -> gtk::ListBoxRow {
    let line = gtk::Box::builder()
        .spacing(8)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .build();
    line.append(
        &gtk::Image::builder()
            .icon_name(icon)
            .width_request(20)
            .css_classes(["dimmed"])
            .build(),
    );
    let label = gtk::Label::builder()
        .label(message)
        .xalign(0.0)
        .wrap(true)
        .hexpand(true)
        .css_classes(["dimmed"])
        .build();
    line.append(&label);
    gtk::ListBoxRow::builder()
        .child(&line)
        .selectable(false)
        .activatable(false)
        .build()
}

/// Opens a menu at a point in a widget, and lets it go once it closes.
pub fn popup(
    parent: &impl IsA<gtk::Widget>,
    menu: &gtk::gio::Menu,
    x: f64,
    y: f64,
) -> gtk::PopoverMenu {
    let popover = gtk::PopoverMenu::builder()
        .menu_model(menu)
        .has_arrow(false)
        .halign(gtk::Align::Start)
        .pointing_to(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1))
        .build();
    popover.set_parent(parent);
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        gtk::glib::idle_add_local_once(move || popover.unparent());
    });
    // GTK adds section separators on idle. Let them contribute to the menu's height.
    let weak = popover.downgrade();
    gtk::glib::idle_add_local_once(move || {
        if let Some(menu) = weak.upgrade().filter(|menu| menu.parent().is_some()) {
            menu.popup();
        }
    });
    popover
}

pub fn light_sample(hue: Hue, pattern: Option<&str>) -> gtk::Box {
    let sample = gtk::Box::builder()
        .css_classes(["light", hue_class(hue)])
        .valign(gtk::Align::Center)
        .build();
    if let Some(pattern) = pattern {
        sample.add_css_class(pattern);
    }
    sample
}
pub fn hue_class(hue: Hue) -> &'static str {
    match hue {
        Hue::Off => "off",
        Hue::Red => "red",
        Hue::Green => "green",
        Hue::White => "white",
        Hue::Blue => "blue",
        Hue::Cyan => "cyan",
        Hue::Amber => "amber",
        Hue::Purple => "purple",
    }
}
