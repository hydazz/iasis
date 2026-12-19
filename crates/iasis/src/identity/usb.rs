//! Resolve the logical device carried by a physical connector.

use iasis_protocol::{Observed, Port, Usb};

use super::AppleDevice;
use crate::topology::{PortDevices, Snapshot, UsbDevice, below, is_superspeed};

impl UsbDevice {
    pub(crate) const DEBUG_USB_IDS: (u16, u16) =
        (restorekit::device::APPLE_VID, restorekit::device::KIS_PID);

    pub(crate) fn is_debug_usb(&self) -> bool {
        (self.vendor_id, self.product_id) == Self::DEBUG_USB_IDS
    }

    /// Apple's restore transports, port controllers and T2 interface use the serial
    /// descriptor for protocol data, a connector ID or a placeholder.
    pub(crate) fn hardware_serial(&self) -> Option<&str> {
        use restorekit::device::{APPLE_VID, BILLBOARD_PID};
        match (&self.apple, self.vendor_id, self.product_id) {
            (Some(apple), _, _) => apple.serial.as_deref(),
            (None, APPLE_VID, BILLBOARD_PID | 0x166f | 0x8600) => None,
            _ => self.serial_number.as_deref(),
        }
        .map(str::trim)
        .filter(|s| !s.is_empty())
    }

    /// Apple uses product strings for both hardware families and recovery transports.
    pub(crate) fn product_name(&self) -> Option<&str> {
        let name = self.product.as_deref()?.trim();
        if self.apple.is_none() {
            return (!name.is_empty()).then_some(name);
        }
        let family = restorekit::device::kind(name);
        (family != "device").then_some(family)
    }
}

impl PortDevices {
    /// An ECID can appear on both USB paths of one connector, or be hidden
    /// behind other devices that make the connector ambiguous.
    pub(crate) fn has_ecid(&self, ecid: u64) -> bool {
        self.devices
            .iter()
            .any(|device| device.apple.as_ref().and_then(AppleDevice::target_ecid) == Some(ecid))
    }

    /// Prefer the direct SuperSpeed path when the same serial also appears underneath Apple
    /// Debug USB.
    pub fn target(&self) -> Option<&UsbDevice> {
        self.target_index().map(|index| &self.devices[index])
    }

    pub(crate) fn target_mut(&mut self) -> Option<&mut UsbDevice> {
        self.target_index().map(|index| &mut self.devices[index])
    }

    /// Apple Debug USB on the port's USB 2 pair, whatever else the port carries.
    pub fn debug_usb(&self) -> bool {
        self.debug_index().is_some()
    }

    fn debug_index(&self) -> Option<usize> {
        self.devices
            .iter()
            .position(|device| device.topology == self.usb2 && device.is_debug_usb())
    }

    /// Whether the direct SuperSpeed path reports `ecid` and everything else is Apple Debug USB
    /// or an Apple function behind it without another identity. Those functions are on this
    /// connector, but the device can't be a target until they report their own identity.
    pub(crate) fn carries(&self, ecid: u64) -> bool {
        let Some(debug) = self.debug_index() else {
            return false;
        };
        let tunnel = &self.devices[debug].topology;
        let mut direct = false;
        for (index, device) in self.devices.iter().enumerate() {
            if index == debug {
                continue;
            }
            let Some(apple) = &device.apple else {
                return false;
            };
            let reported = apple.target_ecid();
            if is_superspeed(device.speed) && self.direct(device) {
                if direct || reported != Some(ecid) {
                    return false;
                }
                direct = true;
            } else if device.topology.port_chain.len() <= tunnel.port_chain.len()
                || !below(&device.topology, tunnel)
                || reported.is_some_and(|other| other != ecid)
            {
                return false;
            }
        }
        direct
    }

    fn target_index(&self) -> Option<usize> {
        if let Some(index) = self.direct_index() {
            return Some(index);
        }
        let debug = self.debug_index()?;
        let tunnel = &self.devices[debug].topology;
        let mut serial = None;
        let mut target = None;
        for (index, device) in self.devices.iter().enumerate() {
            if index == debug {
                continue;
            }
            let tunnelled = device.topology.port_chain.len() > tunnel.port_chain.len()
                && below(&device.topology, tunnel);
            let linked = is_superspeed(device.speed) && self.direct(device);
            let name = device
                .serial_number
                .as_deref()
                .filter(|name| !name.trim().is_empty())?;
            if device.apple.is_none()
                || !(tunnelled || linked)
                || serial.replace(name).is_some_and(|seen| seen != name)
            {
                return None;
            }
            if linked || target.is_none() {
                target = Some(index);
            }
        }
        target
    }
}

impl Snapshot {
    pub(crate) fn restore_issue(&self, port: Port) -> Option<&'static str> {
        let apple = self.target(port)?.apple.as_ref()?;
        let chip = apple.hardware.map(|(chip, _)| chip).or(apple.serial_chip)?;
        crate::restore::restore_issue(chip.into())
    }

    pub fn target(&self, port: Port) -> Option<&UsbDevice> {
        self.ports[port.index()].target()
    }

    /// See [`PortDevices::carries`].
    pub(crate) fn carries(&self, port: Port, ecid: u64) -> bool {
        self.ports[port.index()].carries(ecid) && !self.ecid_elsewhere(port, ecid)
    }

    pub(crate) fn ecid_elsewhere(&self, port: Port, ecid: u64) -> bool {
        self.matching_ports(ecid).any(|other| other != port)
    }

    pub(super) fn matching_ports(&self, ecid: u64) -> impl Iterator<Item = Port> {
        self.ports
            .iter()
            .filter(move |slot| slot.has_ecid(ecid))
            .map(|slot| slot.port)
    }

    pub fn query_identities(&mut self) {
        self.query_port_identities(u8::MAX);
    }

    pub fn query_port_identity(&mut self, port: Port) {
        self.query_port_identities(1 << port.index());
    }

    /// Fill gaps in USB descriptors using KIS, BOS or macOS RemoteXPC discovery.
    pub fn query_port_identities(&mut self, mask: u8) {
        crate::native::identify(self, mask);
    }
}

/// Report the resolved identity to firmware only when it belongs to one connector.
pub fn observe(snapshot: &Snapshot, port: Port) -> Observed {
    let devices = &snapshot.ports[port.index()].devices;
    let none = |usb| Observed { usb, ecid: None };
    if devices.is_empty() {
        return none(if snapshot.ports[port.index()].unbound.is_some() {
            Usb::Other
        } else {
            Usb::Absent
        });
    }
    let Some(device) = snapshot.target(port) else {
        return none(Usb::Ambiguous);
    };
    let Some(apple) = &device.apple else {
        return none(Usb::Other);
    };
    let ecid = apple.ecid();
    if ecid.is_some_and(|ecid| snapshot.ecid_elsewhere(port, ecid)) {
        return none(Usb::Ambiguous);
    }
    Observed {
        usb: Usb::Apple(apple.mode),
        ecid,
    }
}
