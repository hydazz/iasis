//! The tray icon, where the desktop shows StatusNotifierItems: each hub's devices with their
//! actions, the download under way, and the window, Preferences and Quit.

use std::collections::BTreeSet;

use gtk::{gio, glib::prelude::*};
use iasis_api::{Overall, State};
use ksni::{
    MenuItem, ToolTip,
    blocking::{Handle, TrayMethods},
    menu::{StandardItem, SubMenu},
};

use crate::model::{self, Device, DeviceActions, DeviceId, Download, HubDevices};

/// A device as a menu showed it. An ECID survives a restart; until one is known, a command
/// applies only to the attachment it was shown for.
#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub id: DeviceId,
    session: Option<u32>,
    ecid: Option<String>,
    generation: u32,
}

impl Attachment {
    pub fn new(device: &Device) -> Self {
        Self {
            id: device.id(),
            session: device.session,
            ecid: device.port.ecid.clone(),
            generation: device.port.generation,
        }
    }

    /// Whether the live device is the one this menu showed.
    pub fn holds(&self, device: &Device) -> bool {
        device.id() == self.id
            && device.appears_in_status_menu()
            && device.session == self.session
            && match &self.ecid {
                Some(ecid) => device.port.ecid.as_ref() == Some(ecid),
                None => device.port.generation == self.generation,
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceCommand {
    Open,
    Dfu,
    Restart,
    Revive,
    Restore,
    AdvanceSetup,
}

/// What a choice in the tray asks the app to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Open,
    Device(Attachment, DeviceCommand),
    UpdateFirmware(String),
    Preferences,
    Quit,
}

pub struct Tray {
    pub state: Option<State>,
    pub updating: BTreeSet<String>,
    commands: async_channel::Sender<Command>,
}

/// The desktop's tray, where icons register.
const WATCHER: &str = "org.kde.StatusNotifierWatcher";

/// Shows the tray icon whenever the desktop runs a tray, including one that starts later, as
/// GNOME's AppIndicator extension can at login.
pub fn spawn(commands: async_channel::Sender<Command>) -> Option<Handle<Tray>> {
    Tray {
        state: None,
        updating: BTreeSet::new(),
        commands,
    }
    .assume_sni_available(true)
    .spawn()
    .inspect_err(|error| eprintln!("No tray icon: {error}"))
    .ok()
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

/// Menu labels mark access keys with underscores.
fn label(text: &str) -> String {
    text.replace('_', "__")
}

impl Tray {
    fn item(&self, text: &str, command: Option<Command>) -> MenuItem<Self> {
        StandardItem {
            label: label(text),
            enabled: command.is_some(),
            activate: Box::new(move |tray: &mut Self| {
                if let Some(command) = &command {
                    let _ = tray.commands.send_blocking(command.clone());
                }
            }),
            ..Default::default()
        }
        .into()
    }

    fn icon_item(&self, text: &str, icon: &str, command: Option<Command>) -> MenuItem<Self> {
        match self.item(text, command) {
            MenuItem::Standard(mut item) => {
                item.icon_name = icon.into();
                item.into()
            }
            item => item,
        }
    }

    fn device(&self, device: &Device) -> MenuItem<Self> {
        let actions = DeviceActions::new(std::slice::from_ref(device));
        let attachment = Attachment::new(device);
        let command = |command: DeviceCommand, available: bool| {
            available.then(|| Command::Device(attachment.clone(), command))
        };
        let name = device.name();
        let mut text = format!(
            "{}  {}",
            device.port.number.number(),
            model::short_name(&name)
        );
        if let Some(summary) = device.summary() {
            text = format!("{text} — {summary}");
        }
        SubMenu {
            label: label(&text),
            submenu: vec![
                self.item("Open Device", command(DeviceCommand::Open, true)),
                MenuItem::Separator,
                self.item(
                    "Restore…",
                    command(DeviceCommand::Restore, actions.restore.is_some()),
                ),
                self.item(
                    "Revive",
                    command(DeviceCommand::Revive, actions.restore.is_some()),
                ),
                MenuItem::Separator,
                self.item(
                    "Enter DFU",
                    command(DeviceCommand::Dfu, actions.dfu.is_some()),
                ),
                self.item(
                    "Restart",
                    command(DeviceCommand::Restart, actions.restart.is_some()),
                ),
                MenuItem::Separator,
                self.item(
                    "Advance Setup",
                    command(DeviceCommand::AdvanceSetup, actions.advance_setup.is_some()),
                ),
            ],
            ..Default::default()
        }
        .into()
    }

    /// Without the agent, nothing is connected.
    fn overall(&self) -> Overall {
        self.state
            .as_ref()
            .map_or(Overall::Offline, |state| state.overall)
    }

    fn hub(&self, group: &HubDevices) -> Vec<MenuItem<Self>> {
        let mut items = vec![self.item(&group.hub.title, None)];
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
            model::hub_message(hub)
        };
        if let Some(notice) = message {
            items.push(self.icon_item(notice, "dialog-warning-symbolic", None));
        } else if hub.update.as_ref().is_some_and(|update| update.required) {
            let command = (!self.updating.contains(&hub.serial))
                .then(|| Command::UpdateFirmware(hub.serial.clone()));
            items.push(self.icon_item("Update IasisOS", crate::window::DOWNLOAD_ICON, command));
        } else if devices.is_empty() {
            items.push(self.item("No Devices", None));
        }
        items.extend(devices.into_iter().map(|device| self.device(device)));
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
        match self.overall() {
            Overall::Offline => "tools.iasis-offline-symbolic",
            Overall::Ready => "tools.iasis-symbolic",
            Overall::Busy => "tools.iasis-busy-symbolic",
            Overall::Attention => "tools.iasis-attention-symbolic",
        }
        .into()
    }

    fn tool_tip(&self) -> ToolTip {
        let title = match self.overall() {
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
        let mut items = Vec::new();
        let groups = self
            .state
            .as_ref()
            .map(model::hub_devices)
            .unwrap_or_default();
        if groups.is_empty() {
            items.push(self.item(
                if self.state.is_none() {
                    "Agent Not Running"
                } else {
                    "No Hubs Connected"
                },
                None,
            ));
        }
        for group in &groups {
            items.extend(self.hub(group));
        }
        if let Some(download) = self.state.as_ref().and_then(Download::new) {
            items.push(MenuItem::Separator);
            items.push(self.icon_item(
                &format!("Downloading {} — {}%", download.title, download.percent),
                crate::window::DOWNLOAD_ICON,
                None,
            ));
        }
        items.push(MenuItem::Separator);
        items.push(self.item("Open Iasis", Some(Command::Open)));
        items.push(self.item("Preferences", Some(Command::Preferences)));
        items.push(MenuItem::Separator);
        items.push(self.item("Quit", Some(Command::Quit)));
        items
    }
}

#[cfg(test)]
mod tests {
    use ksni::Tray as _;

    use super::*;
    use crate::fixtures;

    fn tray(state: Option<State>) -> (Tray, async_channel::Receiver<Command>) {
        let (commands, received) = async_channel::unbounded();
        let tray = Tray {
            state,
            updating: BTreeSet::new(),
            commands,
        };
        (tray, received)
    }

    fn labels(items: &[MenuItem<Tray>]) -> Vec<String> {
        items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Standard(item) => Some(item.label.clone()),
                MenuItem::SubMenu(item) => Some(item.label.clone()),
                _ => None,
            })
            .collect()
    }

    /// Activates each top-level command item and returns what it sent.
    fn activated(
        items: Vec<MenuItem<Tray>>,
        tray: &mut Tray,
        received: &async_channel::Receiver<Command>,
    ) -> Vec<Command> {
        for item in items {
            if let MenuItem::Standard(item) = item {
                (item.activate)(tray);
            }
        }
        std::iter::from_fn(|| received.try_recv().ok()).collect()
    }

    #[test]
    fn the_menu_lists_the_present_devices_and_the_download() {
        let (tray, _) = tray(Some(fixtures::state()));
        let items = tray.menu();
        let devices: Vec<String> = items
            .iter()
            .filter_map(|item| match item {
                MenuItem::SubMenu(device) => Some(device.label.clone()),
                _ => None,
            })
            .collect();
        // Ports 2 to 5 hold something. Port 1 is empty.
        assert_eq!(devices.len(), 4);
        assert!(devices[0].contains("MacBook Air") && !devices[0].contains("13-inch"));
        assert!(devices[1].contains("43%"));
        assert!(labels(&items).iter().any(|label| label.contains("42%")));
    }

    #[test]
    fn the_tray_leaves_hub_diagnostics_in_the_devices_window() {
        let mut state = fixtures::state();
        let hub = &mut state.hubs[0];
        hub.shortage = None;
        hub.notice = Some("USB access denied".into());
        hub.ports.clear();
        assert_eq!(model::hub_message(hub), Some("USB access denied"));
        let menu = labels(&tray(Some(state)).0.menu());
        assert!(menu.iter().any(|s| s == "Hub Unavailable"));
        assert!(!menu.iter().any(|s| s.contains("USB access denied")));
    }

    #[test]
    fn the_menu_opens_the_window_and_preferences_and_quits() {
        let (mut tray, received) = tray(Some(fixtures::state()));
        let sent = activated(tray.menu(), &mut tray, &received);
        assert_eq!(sent.len(), 3);
        for command in [Command::Open, Command::Preferences, Command::Quit] {
            assert!(sent.contains(&command), "{sent:?}");
        }
    }

    #[test]
    fn a_command_applies_to_the_attachment_the_menu_showed() {
        let mut state = fixtures::state();
        let mut port = state.hubs[0].ports[3].clone();
        port.device = Some("iPad Air".into());
        port.ecid = None;
        state.hubs[0].ports[3] = port.clone();
        let shown = Attachment::new(&model::devices(&state)[3]);
        assert!(shown.holds(&model::devices(&state)[3]));

        // Restarting keeps the device while the hub counts a new attachment.
        state.hubs[0].ports[3].occupied = false;
        state.hubs[0].ports[3].generation += 1;
        state.hubs[0].ports[3].status = iasis_api::PortStatus::Restarting;
        assert!(!shown.holds(&model::devices(&state)[3]));

        // A different device on the same port is a different attachment.
        port.generation += 6;
        state.hubs[0].ports[3] = port;
        assert!(!shown.holds(&model::devices(&state)[3]));

        // Once the device has an ECID, its restarts keep the command.
        let mut state = fixtures::state();
        let shown = Attachment::new(&model::devices(&state)[1]);
        state.hubs[0].ports[1].generation += 1;
        assert!(shown.holds(&model::devices(&state)[1]));
        state.hubs[0].session = state.hubs[0].session.map(|session| session + 1);
        assert!(!shown.holds(&model::devices(&state)[1]));
    }

    #[test]
    fn a_device_submenu_offers_the_actions_its_port_allows() {
        use DeviceCommand::*;
        // The Mac can restore but not enter DFU. The restored Mac can enter DFU but not restore.
        let mut state = fixtures::state();
        state.hubs[0].ports[1].restore = true;
        state.hubs[0].ports[3].restore = false;
        let (mut tray, received) = tray(Some(state));
        let submenus: Vec<Vec<MenuItem<Tray>>> = tray
            .menu()
            .into_iter()
            .filter_map(|item| match item {
                MenuItem::SubMenu(device) => Some(device.submenu),
                _ => None,
            })
            .collect();
        let offered: Vec<Vec<DeviceCommand>> = submenus
            .into_iter()
            .map(|items| {
                activated(items, &mut tray, &received)
                    .into_iter()
                    .map(|command| match command {
                        Command::Device(_, command) => command,
                        other => panic!("{other:?} is not a device command"),
                    })
                    .collect()
            })
            .collect();
        // Ports 2 to 5: a Mac in DFU, an iPad restoring, a restored Mac and a faulted port.
        let expected: [&[DeviceCommand]; 4] = [
            &[Open, Restart, Revive, Restore],
            &[Open],
            &[Open, Dfu, Restart],
            &[Open],
        ];
        for (offered, expected) in offered.iter().zip(expected) {
            assert_eq!(offered.len(), expected.len(), "{offered:?}");
            for command in expected {
                assert!(offered.contains(command), "{offered:?}");
            }
        }
    }

    /// At login the app can start before the desktop's tray, which must still show it.
    #[test]
    fn the_icon_registers_with_a_tray_that_starts_later() {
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
        let (commands, _) = async_channel::unbounded();
        let _tray = spawn(commands).expect("a tray service");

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
        assert!(
            registered.is_some_and(|item| item.starts_with("org.kde.StatusNotifierItem-")),
            "the icon never registered"
        );
    }
}
