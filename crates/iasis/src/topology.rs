//! Physical connector discovery using host USB port relationships.

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(crate) mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(target_os = "linux")]
pub use linux::{behind_hub, linux_usb_id};
#[cfg(target_os = "macos")]
pub use macos::{link_addresses, ncm_interfaces};

use std::fmt;

use iasis_protocol::{PORT_COUNT, Port};
use nusb::{DeviceId, DeviceInfo, MaybeFuture};
use serde::Serialize;
use thiserror::Error;

pub use iasis_api::{Companion, Speed};

use crate::{
    Topology,
    identity::{AppleDevice, AppleMode, mode_name},
};

const MANAGEMENT_PORT: u8 = 6;

/// Underlying errors are part of the message, not its source, so a context chain names them
/// once.
#[derive(Debug, Error)]
pub enum Error {
    #[error("Iasis management topology must identify USB2 hub port 6 on a known bus")]
    InvalidManagementTopology,
    #[error("USB enumeration: {0}")]
    Usb(nusb::Error),
    #[error("host USB port enumeration: {0}")]
    Host(std::io::Error),
}

impl From<nusb::Error> for Error {
    fn from(error: nusb::Error) -> Self {
        Self::Usb(error)
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Host(error)
    }
}

pub(crate) fn is_superspeed(speed: Speed) -> bool {
    matches!(speed, Speed::Super | Speed::SuperPlus)
}

pub(crate) fn mbps(speed: Speed) -> Option<u16> {
    match speed {
        Speed::SuperPlus => Some(10000),
        Speed::Super => Some(5000),
        Speed::High => Some(480),
        Speed::Full => Some(12),
        _ => None,
    }
}

fn usb_speed(speed: Option<nusb::Speed>) -> Speed {
    match speed {
        Some(nusb::Speed::Low) => Speed::Low,
        Some(nusb::Speed::Full) => Speed::Full,
        Some(nusb::Speed::High) => Speed::High,
        Some(nusb::Speed::Super) => Speed::Super,
        Some(nusb::Speed::SuperPlus) => Speed::SuperPlus,
        _ => Speed::Unknown,
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct UsbDevice {
    pub topology: Topology,
    pub vendor_id: u16,
    pub product_id: u16,
    pub serial_number: Option<String>,
    pub product: Option<String>,
    pub speed: Speed,
    pub apple: Option<AppleDevice>,
    #[serde(skip)]
    pub attachment: Attachment,
    /// Synthetic tunnel devices have no OS handle to open.
    #[serde(skip)]
    pub info: Option<DeviceInfo>,
}

/// For the log and reports.
impl fmt::Display for UsbDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04x}:{:04x}", self.vendor_id, self.product_id)?;
        if let Some(product) = &self.product {
            write!(f, " {product}")?;
        }
        if let Some(apple) = &self.apple {
            match apple.mode {
                // A booted iPad can use the restore OS's product ID.
                AppleMode::Restore => f.write_str(", restore or booted")?,
                mode => write!(f, ", {}", mode_name(mode))?,
            }
            if let Some(model) = &apple.model {
                write!(f, ", {model}")?;
            }
            if let Some(ecid) = apple.ecid() {
                write!(f, ", ECID {ecid:#X}")?;
            }
        }
        write!(f, ", {}", self.speed)?;
        match &self.serial_number {
            Some(serial) => write!(f, ", serial {serial}"),
            None => Ok(()),
        }
    }
}

/// USB addresses are reused. Include the bus and path, or use the IOKit registry entry, to
/// distinguish enumerations.
#[derive(Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Attachment {
    #[cfg(target_os = "macos")]
    registry: u64,
    #[cfg(not(target_os = "macos"))]
    bus: String,
    #[cfg(not(target_os = "macos"))]
    address: u8,
    #[cfg(not(target_os = "macos"))]
    ports: Vec<u8>,
}

impl Attachment {
    pub fn of(info: &DeviceInfo) -> Self {
        Self {
            #[cfg(target_os = "macos")]
            registry: info.registry_entry_id(),
            #[cfg(not(target_os = "macos"))]
            bus: info.bus_id().to_owned(),
            #[cfg(not(target_os = "macos"))]
            address: info.device_address(),
            #[cfg(not(target_os = "macos"))]
            ports: info.port_chain().to_vec(),
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn presented(topology: &Topology, address: u8) -> Self {
        Self {
            bus: topology.bus.clone(),
            address,
            ports: topology.port_chain.clone(),
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn address(&self) -> u8 {
        self.address
    }

    #[cfg(unix)]
    pub fn id(&self) -> Option<u64> {
        #[cfg(target_os = "macos")]
        {
            Some(self.registry)
        }
        #[cfg(target_os = "linux")]
        {
            linux_usb_id(self.bus.parse().ok()?, self.address, &self.ports)
        }
    }
}

pub(crate) fn device_path(device: &DeviceInfo) -> Topology {
    Topology {
        bus: device.bus_id().to_owned(),
        port_chain: device.port_chain().to_vec(),
    }
}

impl From<DeviceInfo> for UsbDevice {
    fn from(device: DeviceInfo) -> Self {
        // Windows reports string descriptors with their trailing NULs.
        let text = |text: Option<&str>| text.map(|text| text.trim_end_matches('\0').to_owned());
        let serial_number = restorekit::device::usb_serial_number(&device).map(|mut serial| {
            serial.truncate(serial.trim_end_matches('\0').len());
            serial
        });
        let product = text(device.product_string());
        Self {
            topology: device_path(&device),
            vendor_id: device.vendor_id(),
            product_id: device.product_id(),
            apple: AppleDevice::from_usb(
                device.vendor_id(),
                device.product_id(),
                device.device_version(),
                serial_number.as_deref(),
            ),
            serial_number,
            product,
            speed: usb_speed(device.speed()),
            attachment: Attachment::of(&device),
            info: Some(device),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct PortDevices {
    /// Apple USB product seen by Windows PnP without a corresponding USB interface.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) unbound: Option<u16>,
    pub port: Port,
    pub usb2: Topology,
    pub superspeed: Companion,
    /// An empty list does not establish physical detachment.
    pub devices: Vec<UsbDevice>,
}

impl PortDevices {
    /// The serial of another Iasis hub wired to this port by its host port.
    pub fn hub(&self) -> Option<u64> {
        let management = self.management();
        let device = self
            .devices
            .iter()
            .find(|device| device.topology == management)?;
        if !crate::is_management_device(
            device.vendor_id,
            device.product_id,
            device.product.as_deref(),
        ) {
            return None;
        }
        crate::parse_serial(device.serial_number.as_deref()?).ok()
    }

    /// Where another hub's management interface would be: port 6 of its own USB 2 hub
    /// function, which takes this port.
    fn management(&self) -> Topology {
        let mut management = self.usb2.clone();
        management.port_chain.push(MANAGEMENT_PORT);
        management
    }

    /// A device on the port's own connector rather than behind a hub on it.
    pub(crate) fn direct(&self, device: &UsbDevice) -> bool {
        device.topology == self.usb2
            || matches!(&self.superspeed, Companion::Mapped { topology } if *topology == device.topology)
    }

    /// The upstream link of a USB hub. Descendants establish a hub even if the OS hasn't
    /// supplied its class. They are never a single restore target.
    pub(crate) fn direct_hub(&self) -> Option<&UsbDevice> {
        self.devices
            .iter()
            .filter(|device| self.direct(device))
            .filter(|device| {
                device.info.as_ref().is_some_and(|info| info.class() == 9)
                    || self.devices.iter().any(|child| {
                        child.topology != device.topology
                            && below(&child.topology, &device.topology)
                    })
            })
            .max_by_key(|device| is_superspeed(device.speed))
    }

    /// Resolve a single direct device or the upstream link of a downstream Iasis.
    pub(crate) fn direct_index(&self) -> Option<usize> {
        if self.hub().is_some() {
            // The other hub's USB 3 function carries its link, or its USB 2 function without one.
            return (0..self.devices.len())
                .filter(|index| self.direct(&self.devices[*index]))
                .max_by_key(|index| is_superspeed(self.devices[*index].speed));
        }
        match self.devices.as_slice() {
            [device] if self.direct(device) => Some(0),
            _ => None,
        }
    }
}

/// The USB 2 and SuperSpeed hubs inside an Iasis hub, as the host lists them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Functions {
    pub usb2: Option<DeviceId>,
    pub superspeed: Option<DeviceId>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub hub: Topology,
    pub upstream_mbps: Option<u16>,
    pub ports: [PortDevices; PORT_COUNT],
    #[serde(skip)]
    pub(crate) functions: Functions,
    /// Why the hub's ports couldn't be found, if they're empty only because of that.
    #[serde(skip)]
    pub(crate) unmapped: Option<String>,
}

impl Snapshot {
    /// Losing the USB mapping is not evidence that a downstream hub has gone.
    pub(crate) fn can_switch(&self, port: Port) -> bool {
        let devices = &self.ports[port.index()];
        // Either USB7206 function can enumerate before the management device.
        self.unmapped.is_none()
            && devices.hub().is_none()
            && !devices.devices.iter().any(|device| {
                devices.direct(device)
                    && matches!(
                        (device.vendor_id, device.product_id),
                        USB2_HUB | SUPERSPEED_HUB
                    )
            })
    }

    pub(crate) fn vacant(management: &Topology) -> Self {
        let mut hub = management.clone();
        hub.port_chain.pop();
        Self {
            upstream_mbps: None,
            functions: Functions::default(),
            unmapped: None,
            ports: Port::ALL.map(|port| {
                let mut usb2 = hub.clone();
                usb2.port_chain.push(port.number());
                PortDevices {
                    unbound: None,
                    port,
                    usb2,
                    superspeed: Companion::Unavailable,
                    devices: Vec::new(),
                }
            }),
            hub,
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn with_pnp_ports(mut self, pnp: [Option<u16>; PORT_COUNT]) -> Self {
        for (slot, pid) in self.ports.iter_mut().zip(pnp) {
            slot.unbound = pid.filter(|_| slot.devices.is_empty());
        }
        self
    }
}

/// Match the first port below this hub to its physical connector.
pub fn physical_port(management: &Topology, device: &Topology) -> Result<Option<Port>, Error> {
    let hub = hub_path(management)?;
    if device.bus != management.bus || device.port_chain.contains(&0) {
        return Ok(None);
    }
    Ok(device
        .port_chain
        .strip_prefix(hub)
        .and_then(|suffix| suffix.first())
        .and_then(|port| Port::try_from(*port).ok()))
}

pub fn discover(management: &Topology) -> Result<Snapshot, Error> {
    locate(management, nusb::list_devices().wait()?.collect())
}

#[cfg(target_os = "macos")]
pub(crate) fn port_for_attachment(id: u64) -> std::io::Result<Option<PortDevices>> {
    use std::io;
    let devices: Vec<_> = nusb::list_devices()
        .wait()
        .map_err(io::Error::other)?
        .collect();
    let management = crate::hubs(devices.iter().cloned(), None)
        .into_iter()
        .filter(|device| {
            device
                .serial_number()
                .is_some_and(|serial| crate::parse_serial(serial).is_ok())
        })
        .map(|device| UsbDevice::from(device).topology);
    let host = macos::host(&devices)?;
    let devices: Vec<_> = devices.into_iter().map(UsbDevice::from).collect();
    Ok(unique_port(id, management, &devices, &host))
}

#[cfg(target_os = "macos")]
fn unique_port(
    id: u64,
    management: impl IntoIterator<Item = Topology>,
    devices: &[UsbDevice],
    host: &Host,
) -> Option<PortDevices> {
    let mut ports = management
        .into_iter()
        .filter_map(|management| group_devices(&management, devices.iter().cloned(), host).ok())
        .filter(|snapshot| usb2_hub(&snapshot.hub, devices).is_some())
        .flat_map(|snapshot| snapshot.ports)
        .filter(|port| {
            port.devices
                .iter()
                .any(|device| device.attachment.id() == Some(id))
        });
    let port = ports.next()?;
    ports.next().is_none().then_some(port)
}

/// Leave SuperSpeed paths unassigned when the host's companion link and container IDs
/// disagree.
pub fn locate(management: &Topology, devices: Vec<DeviceInfo>) -> Result<Snapshot, Error> {
    #[cfg(windows)]
    let pnp = windows::pnp_ports(devices.iter())
        .remove(management)
        .unwrap_or_default();
    locate_listed(
        management,
        devices,
        #[cfg(windows)]
        pnp,
    )
}

pub(crate) fn locate_listed(
    management: &Topology,
    devices: Vec<DeviceInfo>,
    #[cfg(windows)] pnp: [Option<u16>; PORT_COUNT],
) -> Result<Snapshot, Error> {
    hub_path(management)?;
    #[cfg(target_os = "linux")]
    let host = linux::host(management, &devices)?;
    #[cfg(target_os = "macos")]
    let host = macos::host(&devices)?;
    #[cfg(windows)]
    let host = Host {
        ports: Vec::new(),
        containers: windows::containers(&devices),
    };
    #[cfg(windows)]
    let devices = windows::devices(devices);
    #[cfg(unix)]
    let devices = devices.into_iter().map(UsbDevice::from);
    let snapshot = group_devices(management, devices, &host)?;
    #[cfg(windows)]
    let snapshot = snapshot.with_pnp_ports(pnp);
    Ok(snapshot)
}

fn hub_path(management: &Topology) -> Result<&[u8], Error> {
    match management.port_chain.split_last() {
        Some((&MANAGEMENT_PORT, parent))
            if !management.bus.is_empty() && !parent.is_empty() && !parent.contains(&0) =>
        {
            Ok(parent)
        }
        _ => Err(Error::InvalidManagementTopology),
    }
}

/// The hub's Microchip USB7206: its USB 2 and SuperSpeed hub functions.
const USB2_HUB: (u16, u16) = (0x0424, 0x4206);
const SUPERSPEED_HUB: (u16, u16) = (0x0424, 0x7206);

fn usb2_hub<'a>(topology: &Topology, devices: &'a [UsbDevice]) -> Option<&'a UsbDevice> {
    let mut present = devices
        .iter()
        .filter(|device| device.topology == *topology && !is_superspeed(device.speed));
    let hub = present.next()?;
    (present.next().is_none() && (hub.vendor_id, hub.product_id) == USB2_HUB).then_some(hub)
}

#[derive(Debug)]
struct Host {
    ports: Vec<HostPort>,
    /// Hub Container IDs from their BOS descriptors.
    containers: Vec<(Topology, [u8; 16])>,
}

impl Host {
    fn container(&self, device: &Topology) -> Option<&[u8; 16]> {
        self.containers
            .iter()
            .find(|(location, _)| location == device)
            .map(|(_, id)| id)
    }
}

#[derive(Clone, Debug)]
struct HostPort {
    path: String,
    topology: Topology,
    peer: Option<String>,
}

fn companion(port: &Topology, records: &[HostPort]) -> Companion {
    let candidates: Vec<_> = records
        .iter()
        .filter(|record| record.topology == *port)
        .collect();
    let [source] = candidates.as_slice() else {
        return if candidates.is_empty() {
            Companion::Unavailable
        } else {
            Companion::Ambiguous
        };
    };
    let Some(path) = &source.peer else {
        return Companion::Unavailable;
    };
    let peers: Vec<_> = records
        .iter()
        .filter(|record| record.path == *path)
        .collect();
    match peers.as_slice() {
        [] => Companion::Unavailable,
        [peer] if peer.peer.as_ref() == Some(&source.path) && peer.topology != *port => {
            Companion::Mapped {
                topology: peer.topology.clone(),
            }
        }
        _ => Companion::Ambiguous,
    }
}

/// Match hub functions by the host companion link or the BOS Container ID (USB 3.2 §11.1).
/// Return `Ok(None)` for a USB 2-only connection.
fn superspeed_hub<'a>(
    usb2: &UsbDevice,
    devices: &'a [UsbDevice],
    host: &Host,
) -> Result<Option<&'a UsbDevice>, Companion> {
    let linked = match companion(&usb2.topology, &host.ports) {
        Companion::Mapped { topology } => Some(devices.iter().find(|d| d.topology == topology)),
        Companion::Unavailable => None,
        Companion::Ambiguous => return Err(Companion::Ambiguous),
    };
    let shared = match host.container(&usb2.topology) {
        Some(id) => {
            let (superspeed, others): (Vec<_>, Vec<_>) = devices
                .iter()
                .filter(|d| d.topology != usb2.topology && host.container(&d.topology) == Some(id))
                .partition(|d| is_superspeed(d.speed));
            // A second USB 2 hub with this ID would make any pairing a guess.
            match (superspeed.as_slice(), others.as_slice()) {
                ([], []) => Some(None),
                ([function], []) => Some(Some(*function)),
                _ => return Err(Companion::Ambiguous),
            }
        }
        None => None,
    };
    let is_superspeed_hub =
        |d: &UsbDevice| (d.vendor_id, d.product_id) == SUPERSPEED_HUB && is_superspeed(d.speed);
    let found = match (linked, shared) {
        (Some(a), Some(b)) if a.map(|d| &d.topology) == b.map(|d| &d.topology) => a,
        (Some(found), None) | (None, Some(found)) => found,
        (Some(_), Some(_)) => return Err(Companion::Ambiguous),
        // Missing companion evidence implies USB 2 only when no matching SuperSpeed hub
        // exists.
        (None, None) if devices.iter().any(is_superspeed_hub) => {
            return Err(Companion::Unavailable);
        }
        (None, None) => None,
    };
    match found {
        Some(hub) if !is_superspeed_hub(hub) => Err(Companion::Ambiguous),
        found => Ok(found),
    }
}

pub(crate) fn below(device: &Topology, connector: &Topology) -> bool {
    device.bus == connector.bus
        && !device.port_chain.contains(&0)
        && device.port_chain.starts_with(&connector.port_chain)
}

fn group_devices(
    management: &Topology,
    devices: impl IntoIterator<Item = UsbDevice>,
    host: &Host,
) -> Result<Snapshot, Error> {
    let hub = Topology {
        bus: management.bus.clone(),
        port_chain: hub_path(management)?.to_vec(),
    };
    let devices: Vec<_> = devices.into_iter().collect();
    let usb2 = usb2_hub(&hub, &devices);
    let superspeed = match usb2 {
        Some(usb2) => superspeed_hub(usb2, &devices, host),
        None => Err(Companion::Unavailable),
    };
    let upstream_mbps = match superspeed {
        Ok(found) => found.or(usb2).and_then(|d| mbps(d.speed)),
        Err(_) => None,
    };
    let id = |device: &UsbDevice| Some(device.info.as_ref()?.id());
    let functions = Functions {
        usb2: usb2.and_then(id),
        superspeed: superspeed.as_ref().ok().copied().flatten().and_then(id),
    };
    // A USB 3 hub numbers each connector's USB 2 and SuperSpeed ports alike.
    let superspeed = superspeed.map(|found| found.map(|d| d.topology.clone()));
    let mut ports = Port::ALL.map(|port| {
        let mut usb2 = hub.clone();
        usb2.port_chain.push(port.number());
        PortDevices {
            unbound: None,
            port,
            superspeed: match &superspeed {
                Ok(Some(hub)) => {
                    let mut topology = hub.clone();
                    topology.port_chain.push(port.number());
                    Companion::Mapped { topology }
                }
                Ok(None) => Companion::Unavailable,
                Err(state) => state.clone(),
            },
            usb2,
            devices: Vec::new(),
        }
    });
    for device in devices {
        let matches: Vec<_> = ports.iter().enumerate().filter(|(_, port)| {
            let usb2 = !is_superspeed(device.speed) && below(&device.topology, &port.usb2);
            let superspeed = (is_superspeed(device.speed) || device.speed == Speed::Unknown)
                && matches!(&port.superspeed, Companion::Mapped { topology } if below(&device.topology, topology));
            usb2 || superspeed
        }).map(|(index, _)| index).collect();
        if let [index] = matches.as_slice() {
            ports[*index].devices.push(device);
        }
    }
    for port in &mut ports {
        port.devices.sort_by(|a, b| {
            (&a.topology.bus, &a.topology.port_chain)
                .cmp(&(&b.topology.bus, &b.topology.port_chain))
        });
        // Another hub lists what's attached to it. This port keeps the hub's own functions.
        if port.hub().is_some() {
            let devices = std::mem::take(&mut port.devices);
            let management = port.management();
            port.devices = devices
                .into_iter()
                .filter(|device| port.direct(device) || device.topology == management)
                .collect();
        }
    }
    Ok(Snapshot {
        unmapped: None,
        hub,
        upstream_mbps,
        ports,
        functions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location(bus: &str, chain: &[u8]) -> Topology {
        Topology {
            bus: bus.to_owned(),
            port_chain: chain.to_vec(),
        }
    }

    fn device(bus: &str, chain: &[u8], speed: Speed) -> UsbDevice {
        UsbDevice {
            topology: location(bus, chain),
            vendor_id: 0,
            product_id: 0,
            serial_number: None,
            product: None,
            speed,
            apple: None,
            attachment: Attachment::default(),
            info: None,
        }
    }

    fn hub(bus: &str, chain: &[u8], speed: Speed) -> UsbDevice {
        let mut hub = device(bus, chain, speed);
        (hub.vendor_id, hub.product_id) = if is_superspeed(speed) {
            SUPERSPEED_HUB
        } else {
            USB2_HUB
        };
        hub
    }

    #[test]
    fn an_apple_hardware_serial_comes_only_from_the_device_not_its_usb_serial() {
        let mut d = device("02", &[1, 4], Speed::High);
        d.vendor_id = 0x05ac;
        d.apple = AppleDevice::from_usb(d.vendor_id, 0x1281, 0, None);
        d.serial_number = Some("CPID:8103 ECID:001122".into());
        assert_eq!(d.hardware_serial(), None);
        d.apple.as_mut().unwrap().serial = Some("AB12".into());
        assert_eq!(d.hardware_serial(), Some("AB12"));
    }

    #[test]
    fn debug_usb_carries_the_target_behind_it() {
        let apple = |pid, chain: &[u8], speed, serial: Option<&str>| UsbDevice {
            vendor_id: 0x05ac,
            product_id: pid,
            serial_number: serial.map(str::to_owned),
            apple: AppleDevice::from_usb(0x05ac, pid, 0x1705, serial),
            ..device("1", chain, speed)
        };
        let restore = "00008140-000E0000A5150015";
        let debug = apple(0x1881, &[1, 1], Speed::High, None);
        let recovery = apple(
            0x1281,
            &[1, 1, 1],
            Speed::High,
            Some("CPID:8140 ECID:000E0000A5150015"),
        );
        let tunnelled = apple(0x12ac, &[1, 1, 1], Speed::High, Some(restore));
        let direct = apple(0x12ac, &[2, 1], Speed::SuperPlus, Some(restore));
        let slot = |devices: Vec<UsbDevice>| PortDevices {
            unbound: None,
            port: Port::ALL[0],
            usb2: location("1", &[1, 1]),
            superspeed: Companion::Mapped {
                topology: location("1", &[2, 1]),
            },
            devices,
        };
        let paths = slot(vec![debug.clone(), tunnelled.clone(), direct.clone()]);
        assert_eq!(paths.direct_index(), None);
        assert_eq!(paths.target().unwrap().topology, direct.topology);
        let target = |devices| {
            slot(devices)
                .target()
                .map(|d| (d.product_id, d.topology.clone()))
        };

        assert_eq!(
            target(vec![debug.clone()]),
            Some((0x1881, location("1", &[1, 1])))
        );
        assert_eq!(
            target(vec![debug.clone(), recovery.clone()]),
            Some((0x1281, location("1", &[1, 1, 1])))
        );
        assert_eq!(
            target(vec![tunnelled.clone(), debug.clone(), direct.clone()]),
            Some((0x12ac, location("1", &[2, 1])))
        );
        let mut other = direct.clone();
        other.serial_number = Some("00008140-000E0000A5150016".into());
        assert_eq!(target(vec![debug.clone(), tunnelled.clone(), other]), None);
        let mut nameless = recovery.clone();
        nameless.serial_number = None;
        assert_eq!(target(vec![debug.clone(), nameless]), None);
        assert_eq!(
            target(vec![debug, device("1", &[1, 1, 1], Speed::High)]),
            None
        );
        assert_eq!(target(vec![recovery]), None);
    }

    #[test]
    fn an_anonymous_debug_usb_function_keeps_the_direct_ecid_on_the_port_without_a_target() {
        let apple = |pid, chain: &[u8], speed, serial: Option<&str>| UsbDevice {
            vendor_id: 0x05ac,
            product_id: pid,
            serial_number: serial.map(str::to_owned),
            apple: AppleDevice::from_usb(0x05ac, pid, 0x1705, serial),
            ..device("1", chain, speed)
        };
        let ecid = 0x000E_0000_A515_0015;
        let restore = "00008140-000E0000A5150015";
        let debug = apple(0x1881, &[1, 1], Speed::High, None);
        let direct = apple(0x12ac, &[2, 1], Speed::SuperPlus, Some(restore));
        // Apple Devices on Windows can't read the serial behind Debug USB.
        let anonymous = apple(0x12ac, &[1, 1, 1], Speed::High, None);
        let slot = |devices: Vec<UsbDevice>| PortDevices {
            unbound: None,
            port: Port::ALL[0],
            usb2: location("1", &[1, 1]),
            superspeed: Companion::Mapped {
                topology: location("1", &[2, 1]),
            },
            devices,
        };
        let paths = slot(vec![debug.clone(), anonymous.clone(), direct.clone()]);
        assert!(paths.target().is_none());
        assert!(paths.carries(ecid));
        assert!(!paths.carries(ecid + 1));

        let named = apple(0x12ac, &[1, 1, 1], Speed::High, Some(restore));
        assert!(slot(vec![debug.clone(), named, direct.clone()]).carries(ecid));
        let other = apple(
            0x12ac,
            &[1, 1, 1],
            Speed::High,
            Some("00008140-000E0000A5150016"),
        );
        let usb2 = apple(0x12ac, &[1, 1], Speed::High, None);
        let beside = apple(0x12ac, &[1, 2], Speed::High, None);
        for devices in [
            vec![debug.clone(), anonymous.clone()],
            vec![anonymous.clone(), direct.clone()],
            vec![usb2, direct.clone()],
            vec![debug.clone(), other, direct.clone()],
            vec![debug.clone(), beside, direct.clone()],
            vec![debug, device("1", &[1, 1, 1], Speed::High), direct],
        ] {
            assert!(!slot(devices).carries(ecid));
        }
    }

    #[test]
    fn usb2_siblings_and_nested_hubs_retain_the_physical_connector() {
        let management = location("1", &[4, 6]);
        for port in Port::ALL {
            assert_eq!(
                physical_port(&management, &location("1", &[4, port.number(), 3])).unwrap(),
                Some(port)
            );
        }
        for path in [
            &[][..],
            &[4],
            &[4, 6],
            &[4, 6, 1],
            &[4, 7],
            &[4, 0, 1],
            &[5, 2],
        ] {
            assert_eq!(
                physical_port(&management, &location("1", path)).unwrap(),
                None
            );
        }
        assert_eq!(
            physical_port(&management, &location("2", &[4, 2])).unwrap(),
            None
        );
    }

    #[test]
    fn rejects_unknown_management_location() {
        for management in [
            location("1", &[]),
            location("1", &[6]),
            location("1", &[2, 5]),
            location("1", &[0, 6]),
            location("", &[2, 6]),
        ] {
            assert!(matches!(
                physical_port(&management, &location("1", &[2, 1])),
                Err(Error::InvalidManagementTopology)
            ));
        }
    }

    #[test]
    fn container_ids_pair_each_hubs_usb_hub_functions_across_host_controllers() {
        // Linux on a host whose USB-C ports carry USB 2 and USB 3 on separate
        // controllers: no companion links, two hubs, both on SuperSpeed.
        let (a, b) = ([1; 16], [2; 16]);
        let mut host = Host {
            ports: Vec::new(),
            containers: vec![
                (location("003", &[1]), a),
                (location("002", &[3]), a),
                (location("003", &[3]), b),
                (location("002", &[1]), b),
            ],
        };
        let devices = [
            hub("003", &[1], Speed::High),
            hub("002", &[3], Speed::SuperPlus),
            hub("003", &[3], Speed::High),
            hub("002", &[1], Speed::SuperPlus),
            device("002", &[3, 1], Speed::SuperPlus),
            device("002", &[1, 2], Speed::SuperPlus),
        ];
        let place = |management: &Topology, host: &Host| {
            group_devices(management, devices.clone(), host).unwrap()
        };
        let first = place(&location("003", &[1, 6]), &host);
        assert_eq!(first.upstream_mbps, Some(10000));
        assert_eq!(first.ports[0].devices[0].topology, location("002", &[3, 1]));
        assert!(first.ports[1].devices.is_empty());
        let second = place(&location("003", &[3, 6]), &host);
        assert_eq!(
            second.ports[1].devices[0].topology,
            location("002", &[1, 2])
        );
        assert!(second.ports[0].devices.is_empty());

        host.ports = vec![
            HostPort {
                path: "usb3-port1".into(),
                topology: location("003", &[1]),
                peer: Some("usb2-port1".into()),
            },
            HostPort {
                path: "usb2-port1".into(),
                topology: location("002", &[1]),
                peer: Some("usb3-port1".into()),
            },
        ];
        let conflict = place(&location("003", &[1, 6]), &host);
        assert_eq!(conflict.ports[0].superspeed, Companion::Ambiguous);
        assert_eq!(conflict.upstream_mbps, None);
        host.ports.clear();

        host.containers[2].1 = a;
        assert_eq!(
            place(&location("003", &[1, 6]), &host).ports[0].superspeed,
            Companion::Ambiguous
        );
    }

    fn root_companions() -> Host {
        // macOS records companions for root ports but not hub ports.
        Host {
            ports: vec![
                HostPort {
                    path: "root-1".into(),
                    topology: location("00", &[1]),
                    peer: Some("root-2".into()),
                },
                HostPort {
                    path: "root-2".into(),
                    topology: location("00", &[2]),
                    peer: Some("root-1".into()),
                },
            ],
            containers: Vec::new(),
        }
    }

    #[test]
    fn a_host_link_pairs_hub_functions_without_container_ids() {
        let host = root_companions();
        let management = location("00", &[1, 6]);
        let target = device("00", &[2, 1], Speed::SuperPlus);
        let mut usb3 = hub("00", &[2], Speed::SuperPlus);
        let place = |devices: Vec<UsbDevice>, host: &Host| {
            group_devices(&management, devices, host).unwrap()
        };
        let usb2 = hub("00", &[1], Speed::High);
        let snapshot = place(vec![usb2.clone(), usb3.clone(), target.clone()], &host);
        assert_eq!(snapshot.ports[0].devices.len(), 1);
        assert_eq!(snapshot.upstream_mbps, Some(10000));
        let usb2_only = place(vec![usb2.clone(), target.clone()], &host);
        assert_eq!(usb2_only.upstream_mbps, Some(480));
        assert_eq!(usb2_only.ports[0].superspeed, Companion::Unavailable);
        let one_way = Host {
            ports: vec![host.ports[0].clone()],
            containers: Vec::new(),
        };
        assert_eq!(
            place(vec![usb2.clone(), usb3.clone(), target.clone()], &one_way).ports[0].superspeed,
            Companion::Unavailable
        );
        usb3.product_id = 0x1234;
        let other = place(vec![usb2, usb3, target], &host);
        assert_eq!(other.ports[0].superspeed, Companion::Ambiguous);
        assert!(other.ports[0].devices.is_empty());
    }

    #[test]
    fn a_hub_on_a_port_keeps_its_own_functions() {
        let management = location("00", &[1, 6]);
        let iasis = |chain: &[u8]| UsbDevice {
            vendor_id: iasis_protocol::DEVELOPMENT_VID,
            product_id: iasis_protocol::DEVELOPMENT_PID,
            product: Some("Iasis".into()),
            serial_number: Some("a0e012192cdfdb67".into()),
            ..device("00", chain, Speed::Full)
        };
        let ours = [
            hub("00", &[1], Speed::High),
            hub("00", &[2], Speed::SuperPlus),
        ];
        let theirs = [
            hub("00", &[1, 5], Speed::High),
            hub("00", &[2, 5], Speed::SuperPlus),
        ];
        let attached = [
            device("00", &[2, 5, 3], Speed::SuperPlus),
            device("00", &[1, 5, 1], Speed::Full),
        ];
        let place = |devices: Vec<UsbDevice>| {
            group_devices(&management, devices, &root_companions())
                .unwrap()
                .ports[4]
                .clone()
        };

        let port = place([&ours[..], &theirs, &attached, &[iasis(&[1, 5, 6])]].concat());
        assert_eq!(port.hub(), Some(0xa0e0_1219_2cdf_db67));
        let mut snapshot = Snapshot::vacant(&management);
        assert!(snapshot.can_switch(port.port));
        snapshot.ports[4] = port.clone();
        assert!(!snapshot.can_switch(port.port));
        let mut bootloader = device("00", &[1, 5, 6], Speed::Full);
        (bootloader.vendor_id, bootloader.product_id) = (0x2e8a, 0x000f);
        snapshot.ports[4] = place([&ours[..], &theirs, &[bootloader]].concat());
        assert_eq!(snapshot.ports[4].hub(), None);
        assert!(!snapshot.can_switch(port.port));
        for function in &theirs {
            snapshot.ports[4] = place([&ours[..], std::slice::from_ref(function)].concat());
            assert!(!snapshot.can_switch(port.port));
        }
        snapshot.unmapped = Some("USB inventory unavailable".into());
        assert!(!snapshot.can_switch(Port::ALL[0]));
        assert_eq!(port.devices.len(), 3);
        assert_eq!(port.target().unwrap().topology, location("00", &[2, 5]));

        // An Iasis further down belongs to the hub on this port.
        let port = place([&ours[..], &theirs, &attached, &[iasis(&[1, 5, 1, 6])]].concat());
        assert_eq!(port.hub(), None);
        assert_eq!(port.devices.len(), 5);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn sharing_binds_an_attachment_to_one_target_of_a_recognized_hub() {
        let management = location("00", &[1, 6]);
        let host = root_companions();
        let apple = |pid, path: &[u8], speed, registry| UsbDevice {
            vendor_id: 0x05ac,
            product_id: pid,
            serial_number: Some("target".into()),
            apple: AppleDevice::from_usb(0x05ac, pid, 0, Some("target")),
            attachment: Attachment { registry },
            ..device("00", path, speed)
        };
        let mut devices = vec![
            hub("00", &[1], Speed::High),
            hub("00", &[2], Speed::Super),
            apple(0x12ab, &[1, 1], Speed::High, 10),
            apple(0x1881, &[1, 2], Speed::High, 11),
            apple(0x12ab, &[1, 2, 1], Speed::High, 12),
            apple(0x12ab, &[2, 2], Speed::Super, 13),
            apple(0x12ab, &[3, 1], Speed::High, 14),
            apple(0x1281, &[1, 3], Speed::High, 15),
            apple(0x12ab, &[1, 6], Speed::High, 16),
        ];
        let allowed = |id, devices: &[UsbDevice]| {
            let port = unique_port(id, [management.clone()], devices, &host);
            port.is_some_and(|port| crate::sharing::apple::matches_attachment(&port, id))
        };
        assert!(allowed(10, &devices));
        assert!(allowed(13, &devices));
        for denied in [11, 12, 14, 15, 16, 99] {
            assert!(!allowed(denied, &devices), "attachment {denied}");
        }
        devices.retain(|device| device.attachment.id() != Some(13));
        assert!(allowed(12, &devices));
        assert!(!allowed(13, &devices));
        assert!(unique_port(10, [], &devices, &host).is_none());
        assert!(unique_port(10, [location("00", &[1, 4])], &devices, &host).is_none());
        assert!(
            unique_port(
                10,
                [management.clone(), management.clone()],
                &devices,
                &host
            )
            .is_none()
        );
        devices[0].product_id = 0;
        assert!(!allowed(10, &devices));
        devices.push(hub("00", &[1], Speed::High));
        assert!(!allowed(10, &devices));
    }
}
