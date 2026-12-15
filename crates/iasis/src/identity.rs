//! Apple identity and physical-slot selection across USB re-enumeration.

pub(crate) mod models;
mod usb;

pub use usb::observe;

pub use iasis_protocol::AppleMode;
use iasis_protocol::Port;
use serde::Serialize;
use thiserror::Error;

use crate::topology::{Snapshot, UsbDevice};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentitySource {
    UsbSerial,
    Kis,
    Bos,
    /// What a running system reported over RemoteXPC service discovery.
    #[cfg(target_os = "macos")]
    ServiceDiscovery,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Identity {
    Known { ecid: u64, source: IdentitySource },
    Missing,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AppleDevice {
    pub mode: AppleMode,
    pub model: Option<String>,
    pub identity: Identity,
    /// A CPID-ECID serial can rule out a model without identifying the board.
    #[serde(skip)]
    pub(crate) serial_chip: Option<u16>,
    /// Chip and board from a serial, a KIS read or a booted Mac descriptor.
    pub hardware: Option<(u16, u8)>,
    /// The hardware serial number, from recovery's serial or a booted Mac's.
    pub serial: Option<String>,
}

impl AppleDevice {
    pub fn ecid(&self) -> Option<u64> {
        match self.identity {
            Identity::Known { ecid, .. } => Some(ecid),
            _ => None,
        }
    }

    /// Port DFU exposes the port controller's ECID.
    pub(crate) fn target_ecid(&self) -> Option<u64> {
        self.ecid().filter(|_| self.mode != AppleMode::PortDfu)
    }

    /// A Debug USB device is in DFU only once GET_INFO identifies the chip and board.
    pub(crate) fn from_kis(read: restorekit::Device) -> Option<Self> {
        if read.mode != restorekit::UsbMode::Kis {
            return None;
        }
        let ecid = read.ecid.filter(|&ecid| ecid != 0)?;
        let identity = read.identity?;
        Some(Self {
            mode: AppleMode::KisDfu,
            model: identity.model.map(|model| model.identifier.to_owned()),
            identity: Identity::Known {
                ecid,
                source: IdentitySource::Kis,
            },
            serial_chip: None,
            hardware: Some((identity.cpid, identity.bdid)),
            serial: read.srnm,
        })
    }

    /// Decode Apple USB descriptors. DFU and recovery serials carry the ECID, chip and board
    /// IDs.
    pub(crate) fn from_usb(
        vendor: u16,
        product: u16,
        release: u16,
        serial: Option<&str>,
    ) -> Option<Self> {
        use restorekit::{UsbMode, device};
        let described = device::describe(vendor, product, serial.unwrap_or_default());
        let mode = match described.mode {
            UsbMode::Dfu => AppleMode::Dfu,
            UsbMode::PortDfu => AppleMode::PortDfu,
            UsbMode::Kis => AppleMode::Kis,
            UsbMode::Recovery => AppleMode::Recovery,
            UsbMode::Restore => AppleMode::Restore,
            UsbMode::Booted | UsbMode::Mobile => AppleMode::Booted,
            UsbMode::Wtf | UsbMode::Billboard | UsbMode::Other => return None,
        };
        // Mobile devices and the restore OS don't reliably encode the model in bcdDevice.
        let mac = (described.mode == UsbMode::Booted)
            .then(|| device::model_from_usb(product, release))
            .flatten();
        Some(Self {
            mode,
            model: mac.map(|m| m.identifier.to_owned()),
            identity: described
                .ecid
                .map_or(Identity::Missing, |ecid| Identity::Known {
                    ecid,
                    source: IdentitySource::UsbSerial,
                }),
            serial_chip: described.cpid,
            hardware: described
                .identity
                .map(|identity| (identity.cpid, identity.bdid))
                .or_else(|| mac.map(|m| (m.cpid, m.bdid))),
            serial: described.srnm,
        })
    }
}

pub fn mode_name(mode: AppleMode) -> &'static str {
    match mode {
        AppleMode::Dfu => "DFU",
        AppleMode::KisDfu => "DFU, debug USB",
        AppleMode::Kis => "debug USB",
        AppleMode::PortDfu => "port DFU",
        AppleMode::Recovery => "recovery",
        AppleMode::Restore => "restore",
        AppleMode::Booted => "booted",
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum SelectionError {
    #[error("No Apple device detected on port {0}")]
    Missing(u8),
    #[error("Iasis couldn't verify the device's ECID on port {0}")]
    IdentityMissing(u8),
    #[error("Multiple Apple devices or duplicate ECIDs on port {0}. Check the connected devices.")]
    Ambiguous(u8),
    #[error("The device on port {0} is in Port DFU. Wait for it to switch to DFU.")]
    PortDfu(u8),
}

#[derive(Clone, Debug, Serialize)]
pub struct TargetTracker {
    pub hub_serial: u64,
    pub port: Port,
    pub ecid: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Observation {
    Present { mode: AppleMode },
    Missing,
    IdentityMissing { mode: AppleMode },
    Ambiguous,
    Replaced { ecid: u64 },
    Moved { port: Port },
    HubChanged,
}

impl TargetTracker {
    /// Track the identified device on the connector where its operation started.
    pub fn pin(hub_serial: u64, snapshot: &Snapshot, port: Port) -> Result<Self, SelectionError> {
        let Some(device) = snapshot.target(port).and_then(|d| d.apple.as_ref()) else {
            return Err(
                if targets(&snapshot.ports[port.index()].devices).is_empty() {
                    SelectionError::Missing(port.number())
                } else {
                    SelectionError::Ambiguous(port.number())
                },
            );
        };
        if device.mode == AppleMode::PortDfu {
            return Err(SelectionError::PortDfu(port.number()));
        }
        let ecid = device
            .ecid()
            .ok_or(SelectionError::IdentityMissing(port.number()))?;
        if matching_ports(snapshot, ecid).len() != 1 {
            return Err(SelectionError::Ambiguous(port.number()));
        }
        Ok(Self {
            hub_serial,
            port,
            ecid,
        })
    }

    pub fn observe(&self, hub_serial: u64, snapshot: &Snapshot) -> Observation {
        if hub_serial != self.hub_serial {
            return Observation::HubChanged;
        }
        let matches = matching_ports(snapshot, self.ecid);
        if matches.len() > 1 {
            return Observation::Ambiguous;
        }
        if let [port] = matches.as_slice()
            && *port != self.port
        {
            return Observation::Moved { port: *port };
        }
        let Some(device) = snapshot.target(self.port).and_then(|d| d.apple.as_ref()) else {
            return if targets(&snapshot.ports[self.port.index()].devices).is_empty() {
                Observation::Missing
            } else {
                Observation::Ambiguous
            };
        };
        match device.target_ecid() {
            Some(ecid) if ecid == self.ecid => Observation::Present { mode: device.mode },
            Some(ecid) if ecid != self.ecid => Observation::Replaced { ecid },
            _ => Observation::IdentityMissing { mode: device.mode },
        }
    }
}

fn targets(devices: &[UsbDevice]) -> Vec<&AppleDevice> {
    devices
        .iter()
        .filter_map(|device| device.apple.as_ref())
        .collect()
}

fn matching_ports(snapshot: &Snapshot, ecid: u64) -> Vec<Port> {
    snapshot
        .ports
        .iter()
        .filter(|port| {
            targets(&port.devices)
                .iter()
                .any(|device| device.target_ecid() == Some(ecid))
        })
        .map(|port| port.port)
        .collect()
}

/// Confirmation can use an ECID reported by the current USB serial or DFU endpoint.
pub(crate) fn confirmation_ecid(snapshot: &Snapshot, port: Port) -> Option<u64> {
    let apple = snapshot.target(port)?.apple.as_ref()?;
    match apple.identity {
        Identity::Known {
            source: IdentitySource::UsbSerial | IdentitySource::Kis,
            ..
        } => apple.target_ecid(),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        Topology,
        topology::{Companion, PortDevices, Speed},
    };

    pub(super) fn snapshot() -> Snapshot {
        Snapshot {
            functions: Default::default(),
            unmapped: None,
            upstream_mbps: None,
            hub: Topology {
                bus: "1".into(),
                port_chain: vec![3],
            },
            ports: Port::ALL.map(|port| PortDevices {
                unbound: None,
                port,
                usb2: Topology {
                    bus: "1".into(),
                    port_chain: vec![3, port.number()],
                },
                superspeed: Companion::Unavailable,
                devices: Vec::new(),
            }),
        }
    }

    #[test]
    fn controller_identifiers_stay_in_usb_diagnostics() {
        for (pid, value) in [
            (0x166f, "1234567890abcdef1234567890abcdef"),
            (restorekit::device::BILLBOARD_PID, "ABC123"),
            (0x8600, "000000000000"),
        ] {
            let mut endpoint = device(pid, None);
            endpoint.serial_number = Some(value.into());
            assert_eq!(endpoint.hardware_serial(), None);
            assert_eq!(endpoint.serial_number.as_deref(), Some(value));
        }

        let mut controller = device(0x0b00, None);
        controller.vendor_id = 0x045e;
        controller.serial_number = Some("30394D4930303132333435363738".into());
        assert_eq!(
            controller.hardware_serial(),
            controller.serial_number.as_deref()
        );
    }

    pub(super) fn device(pid: u16, ecid: Option<u64>) -> UsbDevice {
        let serial = ecid.map(|ecid| {
            format!("CPID:8103 CPRV:11 CPFM:03 SCEP:01 BDID:22 ECID:{ecid:016X} IBFL:3C")
        });
        UsbDevice {
            topology: Topology {
                bus: "1".into(),
                port_chain: vec![3, 1],
            },
            vendor_id: 0x05ac,
            product_id: pid,
            serial_number: serial.clone(),
            product: None,
            speed: Speed::High,
            apple: AppleDevice::from_usb(0x05ac, pid, 0, serial.as_deref()),
            attachment: crate::topology::Attachment::default(),
            info: None,
        }
    }

    #[test]
    fn only_booted_macs_use_the_usb_release_to_identify_the_board() {
        for (pid, release, id) in [
            (0x1905, 0x1703, "Mac17,3"),
            (0x1903, 0x1001, "MacBookAir10,1"),
        ] {
            let mac = AppleDevice::from_usb(0x05ac, pid, release, Some("TESTMAC026")).unwrap();
            assert_eq!(mac.mode, AppleMode::Booted);
            assert_eq!(mac.model.as_deref(), Some(id));
            let (chip, board) = mac.hardware.unwrap();
            assert_eq!(
                restorekit::device::lookup(chip, board).unwrap().identifier,
                id
            );
            assert_eq!(mac.ecid(), None);
        }
        // An eighth-generation iPad reports 0x0711. A9 iPads share one
        // product identifier across two chips. Neither establishes a board.
        for (pid, release, serial, chip) in [
            (0x12ab, 0x0711, "00008020000000000000002A", 0x8020),
            (0x12ab, 0x0611, "00008003000000000000002A", 0x8003),
            (0x12ac, 0x1409, "00006020-000000000000002A\0", 0x6020),
        ] {
            let device = AppleDevice::from_usb(0x05ac, pid, release, Some(serial)).unwrap();
            assert_eq!(device.ecid(), Some(42));
            assert_eq!(device.serial_chip, Some(chip));
            assert_eq!((device.model, device.hardware), (None, None));
        }
        for serial in ["00008101-0000000000000000", "0000810100100000-A5150005"] {
            assert_eq!(
                AppleDevice::from_usb(0x05ac, 0x12ac, 0x1318, Some(serial))
                    .unwrap()
                    .ecid(),
                None
            );
        }
    }

    #[test]
    fn chip_alone_excludes_t2_before_confirmation() {
        let mut usb = snapshot();
        let mut target = device(0x12ac, None);
        target.apple = AppleDevice::from_usb(0x05ac, 0x12ac, 0, Some("00008012-000000000000002A"));
        usb.ports[0].devices.push(target);
        assert_eq!(confirmation_ecid(&usb, Port::ALL[0]), Some(42));
        assert!(usb.restore_issue(Port::ALL[0]).unwrap().contains("T2"));
    }

    #[test]
    fn a_dfu_serial_gives_the_ecid_chip_and_board_and_nothing_partial() {
        let dfu = |serial| AppleDevice::from_usb(0x05ac, 0x1227, 0, Some(serial)).unwrap();
        let read = dfu("CPID:8103 CPRV:11 BDID:22 ECID:001234567890ABCD IBFL:3C");
        assert_eq!(read.ecid(), Some(0x001234567890abcd));
        assert_eq!(read.hardware, Some((0x8103, 0x22)));
        for serial in [
            "CPID:8103 BDID:22 ECID:0",
            "CPID:8103 BDID:22",
            "ECID:123G",
            "",
        ] {
            assert_eq!(dfu(serial).ecid(), None, "{serial}");
        }
        // Port DFU packs the Mac's chip and board into its BDID.
        let port = AppleDevice::from_usb(
            0x05ac,
            0xf014,
            0,
            Some("CPID:1612 BDID:0E813200 ECID:00100000A5150006"),
        )
        .unwrap();
        assert_eq!(
            (port.mode, port.hardware),
            (AppleMode::PortDfu, Some((0x8132, 0x0e)))
        );
    }

    #[test]
    fn retains_ecid_across_disconnect_and_dfu_recovery_restored() {
        let mut snapshot = snapshot();
        snapshot.ports[0].devices.push(device(0x1227, Some(42)));
        let target = TargetTracker::pin(9, &snapshot, Port::ALL[0]).unwrap();
        snapshot.ports[0].devices.clear();
        assert_eq!(target.observe(9, &snapshot), Observation::Missing);
        snapshot.ports[0].devices.push(device(0x1281, Some(42)));
        assert_eq!(
            target.observe(9, &snapshot),
            Observation::Present {
                mode: AppleMode::Recovery
            }
        );
        snapshot.ports[0].devices = vec![device(0xf014, Some(99))];
        snapshot.ports[1].devices = vec![device(0xf014, Some(42))];
        assert_eq!(
            target.observe(9, &snapshot),
            Observation::IdentityMissing {
                mode: AppleMode::PortDfu
            }
        );
        assert!(!snapshot.ecid_elsewhere(Port::ALL[0], 42));
        snapshot.ports[0].devices[0].apple = Some(AppleDevice {
            model: None,
            mode: AppleMode::Restore,
            identity: Identity::Known {
                ecid: 42,
                source: IdentitySource::UsbSerial,
            },
            serial_chip: None,
            hardware: None,
            serial: None,
        });
        assert_eq!(
            target.observe(9, &snapshot),
            Observation::Present {
                mode: AppleMode::Restore
            }
        );
        assert_eq!(target.ecid, 42);
    }

    #[test]
    fn refuses_replacement_movement_duplicate_and_missing_identity() {
        let mut snapshot = snapshot();
        snapshot.ports[0].devices.push(device(0x1227, Some(42)));
        let target = TargetTracker::pin(9, &snapshot, Port::ALL[0]).unwrap();
        snapshot.ports[0].devices[0] = device(0x1227, Some(43));
        assert_eq!(
            target.observe(9, &snapshot),
            Observation::Replaced { ecid: 43 }
        );
        snapshot.ports[1].devices.push(device(0x1227, Some(42)));
        assert_eq!(
            target.observe(9, &snapshot),
            Observation::Moved { port: Port::ALL[1] }
        );
        snapshot.ports[0].devices[0] = device(0x1227, Some(42));
        assert_eq!(target.observe(9, &snapshot), Observation::Ambiguous);
        assert!(matches!(
            TargetTracker::pin(9, &snapshot, Port::ALL[0]),
            Err(SelectionError::Ambiguous(1))
        ));
        snapshot.ports[1].devices.clear();
        snapshot.ports[0].devices[0] = device(0x12ab, None);
        assert_eq!(
            target.observe(9, &snapshot),
            Observation::IdentityMissing {
                mode: AppleMode::Booted
            }
        );
        assert_eq!(target.observe(8, &snapshot), Observation::HubChanged);
    }

    #[test]
    fn port_dfu_cannot_select_a_restore_target() {
        let mut snapshot = snapshot();
        snapshot.ports[0].devices.push(device(0xf014, Some(42)));
        assert_eq!(
            TargetTracker::pin(9, &snapshot, Port::ALL[0]).unwrap_err(),
            SelectionError::PortDfu(1)
        );
    }
}
