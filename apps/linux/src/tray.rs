//! The tray icon shows each hub's devices and the download under way.

use std::{cell::RefCell, sync::Arc};

use gtk::{gio, glib::prelude::*};
use iasis_api::{Overall, PortStatus, State};
use ksni::{
    MenuItem, ToolTip,
    blocking::{Handle, TrayMethods},
    menu::StandardItem,
};

use crate::model::{self, Device, DeviceId, Download, HubDevices, Mark};
use crate::row::{INFO_ICON, WARNING_ICON};

/// ksni keeps menu IDs when a replacement has the same layout. Let the tray navigate
/// to a port, and leave commands that affect hardware to its window.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Open,
    Activity,
    Images,
    OpenDevice(DeviceId),
    HubDetails(String),
    Preferences,
    Quit,
}

/// Only changes visible in the icon or menu need a D-Bus update.
pub struct Indicator {
    handle: Handle<Tray>,
    shown: RefCell<Arc<Menu>>,
}

impl Indicator {
    pub fn show(&self, state: Option<&State>, groups: &[HubDevices]) {
        let menu = Menu::new(state, groups);
        if **self.shown.borrow() != menu {
            let menu = Arc::new(menu);
            self.shown.replace(menu.clone());
            self.handle.update(move |tray| tray.menu = menu);
        }
    }
}

#[derive(PartialEq)]
struct Menu {
    overall: Overall,
    rows: Vec<Row>,
}

#[derive(PartialEq)]
enum Row {
    Item(String, &'static str, Option<Command>),
    Separator,
}

struct Tray {
    menu: Arc<Menu>,
    commands: async_channel::Sender<Command>,
}

/// The desktop's tray, where icons register.
const WATCHER: &str = "org.kde.StatusNotifierWatcher";

/// Shows the tray icon whenever the desktop runs a tray, including one that starts later, as
/// GNOME's AppIndicator extension can at login.
pub fn spawn(commands: async_channel::Sender<Command>) -> Option<Indicator> {
    let menu = Arc::new(Menu::new(None, &[]));
    let handle = Tray {
        menu: menu.clone(),
        commands,
    }
    .assume_sni_available(true)
    .spawn()
    .inspect_err(|error| eprintln!("No tray icon: {error}"))
    .ok()?;
    Some(Indicator {
        handle,
        shown: RefCell::new(menu),
    })
}

/// Whether the desktop's tray is running now.
pub fn watcher_running(bus: &gio::DBusConnection) -> bool {
    bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&(WATCHER,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
    )
    .ok()
    .and_then(|reply| reply.get::<(bool,)>())
    .is_some_and(|(running,)| running)
}

impl Row {
    fn item(text: &str, command: Option<Command>) -> Self {
        Self::Item(text.into(), "", command)
    }

    fn device(device: &Device) -> Self {
        let number = device.port.number.number();
        let mut text = match device.name() {
            Some(name) => format!("{number}  {}", model::short_name(name)),
            None => format!("Port {number}"),
        };
        let display = &device.port.display;
        if let Some(status) = &display.power_status {
            text.push_str(&format!("  {}", status.text));
        }
        let icon = match device.mark() {
            Mark::Progress(fraction) => {
                if let Some(fraction) = fraction {
                    text.push_str(&format!("  {:.0}%", fraction * 100.0));
                }
                "view-refresh-symbolic"
            }
            Mark::Complete => "object-select-symbolic",
            Mark::Intervention => "tools.iasis-circle-alert-symbolic",
            Mark::Failed => "tools.iasis-circle-x-symbolic",
            Mark::Unconfirmed => "tools.iasis-circle-question-mark-symbolic",
            Mark::None
                if device.port.fault.is_some()
                    || device.port.status == PortStatus::WaitingForPower =>
            {
                WARNING_ICON
            }
            Mark::None if display.note.is_some() => INFO_ICON,
            Mark::None => "",
        };
        Self::Item(text, icon, Some(Command::OpenDevice(device.id())))
    }

    fn hub(group: &HubDevices) -> Vec<Self> {
        let details = Command::HubDetails(group.hub.serial.clone());
        let mut items = vec![Row::item(&group.hub.title, Some(details.clone()))];
        let devices: Vec<&Device> = group
            .devices
            .iter()
            .filter(|device| device.appears_in_status_menu())
            .collect();
        let hub = &group.hub;
        let message = if hub.notice.is_some() {
            Some(if hub.ports.is_empty() {
                "Hub Unavailable"
            } else {
                "Hub Needs Attention"
            })
        } else {
            hub.display.message.as_deref()
        };
        if let Some(notice) = message {
            items.push(Row::Item(notice.into(), "dialog-warning-symbolic", None));
        }
        if group.updating {
            items.push(Row::item("Updating IasisOS…", None));
        } else if hub.update.is_some() {
            items.push(Row::Item(
                "Update Available".into(),
                crate::window::DOWNLOAD_ICON,
                Some(details),
            ));
        } else if devices.is_empty() && message.is_none() {
            items.push(Row::item("No Devices", None));
        }
        items.extend(devices.into_iter().map(Row::device));
        items
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        crate::APP_ID.into()
    }

    fn title(&self) -> String {
        "Iasis".into()
    }

    fn icon_name(&self) -> String {
        match self.menu.overall {
            Overall::Offline => "tools.iasis-offline-symbolic",
            Overall::Ready => "tools.iasis-symbolic",
            Overall::Busy => "tools.iasis-busy-symbolic",
            Overall::Attention => "tools.iasis-attention-symbolic",
        }
        .into()
    }

    fn tool_tip(&self) -> ToolTip {
        let title = match self.menu.overall {
            Overall::Offline => "Iasis, no hub connected",
            Overall::Ready => "Iasis, ready",
            Overall::Busy => "Iasis, busy",
            Overall::Attention => "Iasis, needs attention",
        };
        ToolTip {
            title: title.into(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.commands.send_blocking(Command::Open);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.menu
            .rows
            .iter()
            .map(|row| {
                let Row::Item(text, icon, command) = row else {
                    return MenuItem::Separator;
                };
                let command = command.clone();
                StandardItem {
                    // Menu labels mark access keys with underscores.
                    label: text.replace('_', "__"),
                    icon_name: (*icon).into(),
                    enabled: command.is_some(),
                    activate: Box::new(move |tray: &mut Self| {
                        if let Some(command) = &command {
                            let _ = tray.commands.send_blocking(command.clone());
                        }
                    }),
                    ..Default::default()
                }
                .into()
            })
            .collect()
    }
}

impl Menu {
    fn new(state: Option<&State>, groups: &[HubDevices]) -> Self {
        let mut items = Vec::new();
        if groups.is_empty() {
            items.push(Row::item(
                if state.is_none() {
                    "Agent Not Running"
                } else {
                    "No Hubs Connected"
                },
                None,
            ));
        }
        for group in groups {
            items.extend(Row::hub(group));
        }
        if let Some(download) = state.and_then(Download::new) {
            items.push(Row::Separator);
            items.push(Row::Item(
                format!("Downloading {} — {}%", download.title, download.percent),
                crate::window::DOWNLOAD_ICON,
                Some(Command::Images),
            ));
        }
        items.push(Row::Separator);
        items.push(Row::item("Open Iasis", Some(Command::Open)));
        items.push(Row::item("Activity", Some(Command::Activity)));
        items.push(Row::item("Preferences", Some(Command::Preferences)));
        items.push(Row::Separator);
        items.push(Row::item("Quit", Some(Command::Quit)));
        Self {
            overall: state.map_or(Overall::Offline, |s| s.overall),
            rows: items,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    /// At login the app can start before the desktop's tray, which must still show it.
    #[test]
    fn a_late_tray_registers_and_old_device_ids_only_navigate() {
        use std::{
            cell::RefCell,
            rc::Rc,
            time::{Duration, Instant},
        };

        use gtk::glib;

        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
            .expect("a session bus");
        assert!(
            !watcher_running(&bus),
            "this test needs a session bus without a tray, as `mise run test` provides"
        );
        let (commands, received) = async_channel::unbounded();
        let tray = spawn(commands).expect("a tray service");

        let context = glib::MainContext::new();
        let registered = context
            .with_thread_default(|| {
                let interface = gio::DBusNodeInfo::for_xml(
                    r#"<node><interface name="org.kde.StatusNotifierWatcher">
                        <method name="RegisterStatusNotifierItem">
                          <arg name="service" type="s" direction="in"/>
                        </method>
                      </interface></node>"#,
                )
                .unwrap()
                .lookup_interface(WATCHER)
                .unwrap();
                let registered: Rc<RefCell<Option<String>>> = Rc::default();
                let heard = registered.clone();
                let object = bus
                    .register_object("/StatusNotifierWatcher", &interface)
                    .method_call(move |_, _, _, _, _, parameters, invocation| {
                        heard.replace(parameters.get::<(String,)>().map(|(item,)| item));
                        invocation.return_value(None);
                    })
                    .build()
                    .unwrap();
                let owner = gio::bus_own_name_on_connection(
                    &bus,
                    WATCHER,
                    gio::BusNameOwnerFlags::NONE,
                    |_, _| {},
                    |_, _| {},
                );
                let deadline = Instant::now() + Duration::from_secs(10);
                while registered.borrow().is_none() && Instant::now() < deadline {
                    context.iteration(false);
                    std::thread::sleep(Duration::from_millis(10));
                }
                gio::bus_unown_name(owner);
                bus.unregister_object(object).unwrap();
                registered.take()
            })
            .unwrap();
        let service = registered.expect("the icon never registered");
        assert!(service.starts_with("org.kde.StatusNotifierItem-"));

        // Exercise the actual D-Bus ID the desktop retained across a same-model swap.
        let menu = |method, args| {
            bus.call_sync(
                Some(&service),
                "/MenuBar",
                "com.canonical.dbusmenu",
                method,
                Some(&args),
                None,
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .unwrap()
        };
        let mut state = fixtures::state();
        let id = model::devices(&state)[1].id();
        tray.show(Some(&state), &model::hub_devices(&state));
        let shown = tray.shown.borrow().clone();
        state.hubs[0].ports[1].measured_mw = Some(8000);
        tray.show(Some(&state), &model::hub_devices(&state));
        assert!(Arc::ptr_eq(&shown, &tray.shown.borrow()));
        let layout = menu("GetLayout", (0, -1, vec!["label"]).to_variant());
        let item = layout
            .child_value(1)
            .child_value(2)
            .iter()
            .filter_map(|item| item.as_variant())
            .find(|item| {
                let props = glib::VariantDict::new(Some(&item.child_value(1)));
                props.lookup::<String>("label").unwrap().as_deref() == Some("2  MacBook Air")
            })
            .expect("port 2 in the tray");
        assert_eq!(item.child_value(2).n_children(), 0);
        let old_id = item.child_get::<i32>(0);
        let port = &mut state.hubs[0].ports[1];
        port.generation += 1;
        port.ecid = Some("0000000000001234".into());
        port.serial = Some("REPLACEMENT".into());
        tray.show(Some(&state), &model::hub_devices(&state));
        menu(
            "Event",
            (old_id, "clicked", 0.to_variant(), 0u32).to_variant(),
        );
        assert_eq!(received.try_recv().unwrap(), Command::OpenDevice(id));
    }
}
