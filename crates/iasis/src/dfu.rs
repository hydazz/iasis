//! DFU observations for one physical connector and one attachment generation.

use iasis_api::Prerequisite;
use iasis_protocol::{
    CommandResult, DebugActions, Port, PortAction, PortError, PortState, PortStatus, RestoreAccess,
    Status, Supply,
};
use serde::Serialize;

use crate::{
    identity::{AppleMode, Observation, TargetTracker},
    topology::{Companion, Snapshot, UsbDevice},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    Available,
    AlreadyDfu,
    /// iPhone and iPad recovery can accept an image directly. Macs restore from DFU.
    AlreadyRecovery,
    /// Use host-initiated recovery when the hub cannot signal DFU.
    Recoverable,
    PortDfu,
    Restoring,
    Disabled,
    NoAttachment,
    NoTargetPower,
    /// The hub's host power limit has no room for this device.
    HostPowerShort,
    WaitingPower,
    Fault,
    Busy,
    Settling,
    NoPdContract,
    NoDebug,
    NotOffered,
    NotDfuPort,
    Ambiguous,
    DifferentDevice,
    InterfaceUnavailable,
    HostComputer,
}

impl Signal {
    pub fn description(self) -> &'static str {
        match self {
            Self::Available => "The hub can request DFU on this port.",
            Self::AlreadyDfu => "The device is already in DFU.",
            Self::AlreadyRecovery => "The device is in recovery.",
            Self::Recoverable => "The host can restart this device into recovery for a restore.",
            Self::PortDfu => "Wait for the device to switch from Port DFU to DFU.",
            Self::Restoring => "A restore is running or its result is still unknown.",
            Self::Disabled => "Turn on this port before sending a command.",
            Self::NoAttachment => "No device detected on this USB-C port.",
            Self::NoTargetPower => {
                "To power the target ports, connect a power supply or use a USB-C host offering 1.5 A or 3 A."
            }
            Self::HostPowerShort => {
                "The hub has reached its shared USB power limit. Connect a power supply to the hub or disconnect some devices."
            }
            Self::WaitingPower => {
                "The hub can't power this port yet. Check the power supply and the load on the other ports."
            }
            Self::Fault => "Port or power supply fault. Check `iasis status`.",
            Self::Busy => "A port command is pending.",
            Self::Settling => "Waiting for the device's power connection to settle.",
            Self::NoPdContract => {
                "DFU signalling needs a USB Power Delivery contract. This device has none."
            }
            Self::NoDebug => "DFU signalling is unavailable on this connection.",
            Self::NotOffered => "The device doesn't support a DFU request on this connection.",
            Self::NotDfuPort => "Connect the cable to the device's DFU port.",
            Self::Ambiguous => {
                "Iasis can't identify a single device on this port. Check for a USB hub or duplicate device identities."
            }
            Self::HostComputer => "This port is connected to the computer running Iasis.",
            Self::InterfaceUnavailable => {
                "Windows detected the device. Its USB interface is unavailable. If this persists, check Windows Update for Apple USB drivers."
            }
            Self::DifferentDevice => "USB device connected. Apple DFU signalling is unavailable.",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Dfu,
    DfuAfterReattach,
    DebugUsb,
    PortDfu,
    Recovery,
    StillBooted,
    StillEnumerated,
    UsbDisappeared,
    CheckMacSocket,
    CheckMacAfterReattach,
    NoDfuObserved,
    AttachmentChanged,
    HubRestarted,
    IdentityChanged,
    TargetUnclear,
    IdentityUnverified,
}

impl Outcome {
    pub fn description(self) -> &'static str {
        match self {
            Self::Dfu => "The host detected the device in DFU.",
            Self::DfuAfterReattach => {
                "A device reconnected in DFU. Iasis couldn't match it to the original device."
            }
            Self::DebugUsb => {
                "Apple Debug USB detected. Check the mode in Finder or Apple Configurator."
            }
            Self::PortDfu => "The device is in Port DFU. Wait for it to switch to DFU.",
            Self::Recovery => "The host detected the device in recovery.",
            Self::StillBooted => {
                "The device is still running. If the device or cable doesn't support a DFU request, put the device in DFU manually."
            }
            Self::StillEnumerated => "The USB mode hasn't changed. The host hasn't detected DFU.",
            Self::UsbDisappeared => {
                "The device acknowledged the request, then disconnected from USB. The port still has power. Check the data cable."
            }
            Self::CheckMacAfterReattach => {
                "The connection changed after the Mac acknowledged the request. The port still has power but no data link. If the same Mac is connected, check its DFU port and data cable."
            }
            Self::CheckMacSocket => {
                "The Mac acknowledged the request, then disconnected from USB. The port still has power. Check the Mac's DFU port and data cable."
            }
            Self::NoDfuObserved => "The host hasn't detected a device in DFU.",
            Self::HubRestarted => {
                "The hub restarted. Check which device is connected before trying again."
            }
            Self::AttachmentChanged => {
                "The USB-C connection changed. Check which device is connected before trying again."
            }
            Self::IdentityChanged => {
                "The device moved to another port or its ECID changed. Check which devices are connected."
            }
            Self::TargetUnclear => {
                "The host can no longer identify a single Apple device on this port."
            }
            Self::IdentityUnverified => {
                "The host detected the USB mode but couldn't match the device to its original ECID."
            }
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Assessment {
    pub generation: u32,
    #[serde(skip)]
    uptime_ms: u64,
    pub usb_mode: Option<AppleMode>,
    pub ecid: Option<u64>,
    pub signal: Signal,
    #[serde(skip)]
    ready: bool,
    pub port_state: PortState,
    pub port_error: Option<PortError>,
    pub transport_result: Option<CommandResult>,
    pub prior_ecid: Option<u64>,
    pub outcome: Option<Outcome>,
}

impl Assessment {
    /// Combine port capabilities with the host prerequisites for each restore path.
    pub(crate) fn actions(
        &self,
        port: &PortStatus,
        missing: impl Fn(AppleMode) -> Option<Prerequisite>,
    ) -> Actions {
        let refused = |signal: Signal| Err(self.reason(signal));
        let hub = dfu_signal(port);
        // Include an idle restore OS left on USB after an interrupted job.
        let wants_dfu = match self.signal {
            Signal::Available | Signal::AlreadyRecovery | Signal::Recoverable => true,
            Signal::Restoring => self.usb_mode == Some(AppleMode::Restore) && !port.restoring(),
            _ => false,
        };
        let dfu = if !wants_dfu {
            refused(self.signal)
        } else if hub != Signal::Available {
            refused(hub)
        } else if !self.ready {
            refused(Signal::Settling)
        } else {
            Ok(())
        };
        let reboot = match self.signal {
            Signal::Restoring if port.restoring() => refused(Signal::Restoring),
            signal @ (Signal::HostComputer
            | Signal::Fault
            | Signal::Disabled
            | Signal::NoAttachment
            | Signal::NoTargetPower
            | Signal::HostPowerShort
            | Signal::WaitingPower
            | Signal::Busy
            | Signal::Settling
            | Signal::NoPdContract
            | Signal::InterfaceUnavailable) => refused(signal),
            _ if port.debug_actions == DebugActions::Pending || !self.ready => {
                refused(Signal::Settling)
            }
            _ if !port.offers(PortAction::Reboot) => {
                Err("The device doesn't support a restart request on this connection.".into())
            }
            _ => Ok(()),
        };
        let path = match self.signal {
            Signal::AlreadyDfu if self.ecid.is_some() => Ok((
                RestoreAccess::InDfu,
                self.usb_mode.unwrap_or(AppleMode::Dfu),
            )),
            Signal::AlreadyRecovery if self.ecid.is_some() => {
                Ok((RestoreAccess::InRecovery, AppleMode::Recovery))
            }
            _ if wants_dfu && hub == Signal::Available => {
                Ok((RestoreAccess::EnterDfu, AppleMode::Dfu))
            }
            Signal::Recoverable if self.ecid.is_some() => {
                Ok((RestoreAccess::EnterRecovery, AppleMode::Booted))
            }
            Signal::AlreadyDfu | Signal::AlreadyRecovery | Signal::Recoverable => {
                Err("Iasis hasn't identified the device's ECID yet.".into())
            }
            signal => Err(self.reason(signal)),
        };
        let needs = path.as_ref().ok().and_then(|&(_, mode)| missing(mode));
        let restore = match (path, &needs) {
            (Ok(_), Some(needs)) => Err(needs.reason.clone()),
            (path, _) => path.map(|(access, _)| access),
        };
        Actions {
            dfu,
            reboot,
            restore,
            needs,
        }
    }

    fn reason(&self, signal: Signal) -> String {
        match (signal, self.port_error) {
            (Signal::Fault, Some(error)) => format!("Port fault: {error}."),
            _ => signal.description().into(),
        }
    }

    /// A device behind Debug USB may disappear briefly on its way into DFU.
    pub fn unclear(&self) -> bool {
        self.outcome == Some(Outcome::TargetUnclear) && self.signal != Signal::DifferentDevice
    }

    pub fn describe(&self) -> String {
        let mode = match self.usb_mode {
            Some(AppleMode::Dfu) => "USB DFU (05ac:1227)",
            Some(AppleMode::KisDfu) => "DFU over Apple Debug USB (05ac:1881)",
            Some(AppleMode::Kis) => "Apple Debug USB (05ac:1881)",
            Some(AppleMode::Recovery) => "Recovery mode",
            Some(AppleMode::PortDfu) => "Port DFU",
            Some(AppleMode::Booted) => "Booted",
            Some(AppleMode::Restore) => "Restore",
            None => "",
        };
        let mut parts = Vec::new();
        if !mode.is_empty() {
            parts.push(match self.ecid {
                Some(ecid) => format!("{mode}, ECID {ecid:016x}."),
                None if matches!(
                    self.usb_mode,
                    Some(AppleMode::Dfu | AppleMode::Kis | AppleMode::KisDfu)
                ) =>
                {
                    format!("{mode}. ECID unavailable.")
                }
                None => format!("{mode}."),
            });
        }
        match (self.signal, self.outcome) {
            (Signal::AlreadyDfu, _) | (Signal::Available | Signal::PortDfu, Some(_)) => {}
            _ => parts.push(self.reason(self.signal)),
        }
        if let Some(outcome) = self.outcome {
            if outcome == Outcome::Dfu {
                if self.prior_ecid.is_none() {
                    parts.push("The device's ECID was unknown before the request.".into());
                }
            } else {
                parts.push(outcome.description().into());
            }
        }
        parts.join(" ")
    }
}

/// Available actions and refusal reasons shared by the UI and command handlers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Actions {
    pub dfu: Result<(), String>,
    pub reboot: Result<(), String>,
    pub restore: Result<RestoreAccess, String>,
    pub needs: Option<Prerequisite>,
}

pub struct Attempt {
    generation: u32,
    uptime_ms: u64,
    before: Option<AppleMode>,
    was_mac: bool,
    tracker: Option<TargetTracker>,
    result: CommandResult,
}

impl Attempt {
    pub fn new(
        serial: u64,
        port: Port,
        before: &Assessment,
        snapshot: &Snapshot,
        result: CommandResult,
    ) -> Self {
        let was_mac = snapshot.target(port).is_some_and(is_mac);
        Self {
            generation: before.generation,
            uptime_ms: before.uptime_ms,
            before: before.usb_mode,
            was_mac,
            result,
            tracker: before.ecid.map(|ecid| TargetTracker {
                hub_serial: serial,
                port,
                ecid,
            }),
        }
    }
}

/// Recovery and DFU identify the model by chip and board.
fn is_mac(device: &UsbDevice) -> bool {
    let Some(apple) = &device.apple else {
        return false;
    };
    let mac_name = |name: &str| name.starts_with("Mac") || name.starts_with("iMac");
    if let Some(model) = apple.model.as_deref() {
        return mac_name(model);
    }
    if let Some((chip, board)) = apple.hardware {
        return restorekit::device::lookup(chip, board)
            .is_some_and(|model| mac_name(model.identifier));
    }
    device.product.as_deref().is_some_and(mac_name)
}

/// Require an attachment that advertises both the DFU action and the USB path for it.
fn dfu_signal(p: &PortStatus) -> Signal {
    if p.state != PortState::Contract {
        Signal::NoPdContract
    } else if p.debug_actions == DebugActions::Pending {
        Signal::Settling
    } else if p.debug_actions == DebugActions::Silent {
        Signal::NoDebug
    } else if !p.offers(PortAction::Dfu) {
        if p.dfu_on_another_port() {
            Signal::NotDfuPort
        } else {
            Signal::NotOffered
        }
    } else {
        Signal::Available
    }
}

pub fn job_in_progress(p: &PortStatus) -> bool {
    p.restoring()
}

pub fn assess(
    serial: u64,
    port: Port,
    status: &Status,
    snapshot: &Snapshot,
    attempt: Option<&Attempt>,
) -> Assessment {
    let p = &status.ports[port.index()];
    let slot = &snapshot.ports[port.index()];
    let devices = slot.devices.as_slice();
    let single = snapshot.target(port);
    let apple = single.and_then(|d| d.apple.as_ref());
    let usb_mode = apple.map(|a| a.mode);
    let ecid = apple.and_then(|a| a.ecid());
    let duplicates = ecid.is_some_and(|id| snapshot.ecid_elsewhere(port, id));
    let signal = if single.is_some_and(UsbDevice::is_host) {
        Signal::HostComputer
    } else if (!devices.is_empty() && single.is_none()) || duplicates {
        Signal::Ambiguous
    } else if job_in_progress(p) || usb_mode == Some(AppleMode::Restore) {
        Signal::Restoring
    } else if matches!(usb_mode, Some(AppleMode::Dfu | AppleMode::KisDfu)) {
        // Only DFU confirmed on USB skips the DFU action. Debug USB alone does
        // not establish the mode, so it goes on to the hub's checks.
        Signal::AlreadyDfu
    } else if usb_mode == Some(AppleMode::PortDfu) {
        Signal::PortDfu
    } else if usb_mode == Some(AppleMode::Recovery) && !single.is_some_and(is_mac) {
        Signal::AlreadyRecovery
    } else if status.i2c_root_fault
        || status.brick_input_fault
        || p.error.is_some()
        || p.state == PortState::Fault
        || p.faults.is_some_and(|f| f.cc)
    {
        Signal::Fault
    } else if !p.enabled || p.state == PortState::Disabled {
        Signal::Disabled
    } else if p.state == PortState::WaitingPower {
        if status.supply == Supply::Off && status.charging_budget_mw == 0 {
            Signal::NoTargetPower
        } else if status.supply == Supply::HostPresence && status.host_power_short {
            Signal::HostPowerShort
        } else {
            Signal::WaitingPower
        }
    } else if p.state == PortState::Unattached {
        Signal::NoAttachment
    } else if p.command_result == CommandResult::Pending {
        Signal::Busy
    } else if !matches!(p.state, PortState::Ready | PortState::Contract)
        || p.orientation.is_none()
        || !p.vbus_ok
    {
        Signal::Settling
    } else if slot.unbound.is_some() {
        Signal::InterfaceUnavailable
    } else if single.is_some() && apple.is_none() {
        Signal::DifferentDevice
    } else if usb_mode == Some(AppleMode::Booted)
        && ecid.is_some()
        && !single.is_some_and(is_mac)
        && (p.state != PortState::Contract || p.debug_actions == DebugActions::Silent)
    {
        Signal::Recoverable
    } else {
        dfu_signal(p)
    };
    let outcome = attempt.map(|attempt| {
        if status.uptime_ms < attempt.uptime_ms {
            return Outcome::HubRestarted;
        }
        let powered_but_missing = attempt.before.is_some()
            && usb_mode.is_none()
            && attempt.result == CommandResult::Acknowledged
            && signal == Signal::Available
            && p.faults.is_some()
            && matches!(slot.superspeed, Companion::Mapped { .. });
        let identity = attempt
            .tracker
            .as_ref()
            .map(|target| target.observe(serial, snapshot));
        if identity == Some(Observation::Ambiguous)
            || matches!(signal, Signal::Ambiguous | Signal::DifferentDevice)
        {
            return Outcome::TargetUnclear;
        }
        if matches!(
            identity,
            Some(
                Observation::Moved { .. } | Observation::Replaced { .. } | Observation::HubChanged
            )
        ) {
            return Outcome::IdentityChanged;
        }
        if p.generation != attempt.generation {
            if signal == Signal::AlreadyDfu && ecid.is_some() {
                return if matches!(identity, Some(Observation::Present { .. })) {
                    Outcome::Dfu
                } else {
                    Outcome::DfuAfterReattach
                };
            }
            return if powered_but_missing && attempt.was_mac {
                Outcome::CheckMacAfterReattach
            } else {
                Outcome::AttachmentChanged
            };
        }
        if matches!(identity, Some(Observation::IdentityMissing { .. }))
            && matches!(
                usb_mode,
                Some(AppleMode::Dfu | AppleMode::Kis | AppleMode::KisDfu)
            )
        {
            return Outcome::IdentityUnverified;
        }
        match usb_mode {
            Some(AppleMode::Dfu | AppleMode::KisDfu) => Outcome::Dfu,
            Some(AppleMode::Kis) => Outcome::DebugUsb,
            Some(AppleMode::PortDfu) => Outcome::PortDfu,
            Some(AppleMode::Recovery) => Outcome::Recovery,
            Some(AppleMode::Booted) if attempt.before == Some(AppleMode::Booted) => {
                Outcome::StillBooted
            }
            Some(mode) if attempt.before == Some(mode) => Outcome::StillEnumerated,
            None if powered_but_missing => {
                if attempt.was_mac {
                    Outcome::CheckMacSocket
                } else {
                    Outcome::UsbDisappeared
                }
            }
            _ => Outcome::NoDfuObserved,
        }
    });
    Assessment {
        generation: p.generation,
        uptime_ms: status.uptime_ms,
        usb_mode,
        ecid,
        signal,
        ready: status.ready_mask() & (1 << port.index()) != 0,
        port_state: p.state,
        port_error: p.error,
        transport_result: attempt.map(|a| a.result),
        prior_ecid: attempt.and_then(|a| a.tracker.as_ref().map(|t| t.ecid)),
        outcome,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        Topology,
        identity::{AppleDevice, Identity, IdentitySource},
        topology::{PortDevices, Speed},
    };
    use iasis_protocol::{Orientation, PortFaults};

    const P: Port = Port::ALL[0];
    fn topology(port: Port, bus: &str) -> Topology {
        Topology {
            bus: bus.into(),
            port_chain: vec![1, port.number()],
        }
    }
    pub(crate) fn snapshot() -> Snapshot {
        Snapshot {
            functions: Default::default(),
            unmapped: None,
            upstream_mbps: None,
            hub: Topology {
                bus: "00".into(),
                port_chain: vec![1],
            },
            ports: Port::ALL.map(|port| PortDevices {
                unbound: None,
                port,
                usb2: topology(port, "00"),
                superspeed: Companion::Mapped {
                    topology: topology(port, "01"),
                },
                devices: vec![],
            }),
        }
    }
    pub(crate) fn status() -> Status {
        let mut status = Status::default();
        status.ports[0] = PortStatus {
            enabled: true,
            generation: 2,
            state: PortState::Contract,
            debug_actions: DebugActions::Listed([
                0x0606, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ]),
            supply: Supply::Brick,
            vbus_ok: true,
            orientation: Some(Orientation::Cc1),
            faults: Some(PortFaults {
                power: false,
                cc: false,
            }),
            ..PortStatus::default()
        };
        status
    }
    pub(crate) fn apple(mode: AppleMode, pid: u16, ecid: Option<u64>) -> UsbDevice {
        UsbDevice {
            topology: topology(P, "00"),
            vendor_id: 0x05ac,
            product_id: pid,
            serial_number: None,
            product: None,
            speed: Speed::High,
            attachment: crate::topology::Attachment::default(),
            info: None,
            apple: Some(AppleDevice {
                model: None,
                mode,
                identity: ecid.map_or(Identity::Missing, |ecid| Identity::Known {
                    ecid,
                    source: IdentitySource::UsbSerial,
                }),
                hardware: None,
                serial: None,
            }),
        }
    }
    fn report(st: &Status, s: &Snapshot, attempt: Option<&Attempt>) -> Assessment {
        assess(8, P, st, s, attempt)
    }
    fn sent(st: &Status, s: &Snapshot, result: CommandResult) -> Attempt {
        Attempt::new(8, P, &report(st, s, None), s, result)
    }
    fn lacking() -> Prerequisite {
        Prerequisite {
            id: "usbmuxd".into(),
            name: "usbmuxd".into(),
            url: None,
            reason: "Restart usbmuxd.".into(),
        }
    }
    /// Select an entry path the restore engine can use.
    fn access(
        seen: &Assessment,
        port: &PortStatus,
        supports: impl Fn(AppleMode) -> bool,
    ) -> RestoreAccess {
        seen.actions(port, |mode| (!supports(mode)).then(lacking))
            .restore
            .unwrap_or_default()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_mac_running_the_agent_cannot_be_its_own_target() {
        let Some(serial) = crate::topology::host_serial() else {
            return;
        };
        let mut snapshot = snapshot();
        let mut mac = apple(AppleMode::Booted, 0x1905, Some(42));
        mac.serial_number = Some(serial.into());
        snapshot.ports[0].devices.push(mac);
        let status = status();
        let seen = report(&status, &snapshot, None);
        assert_eq!(seen.signal, Signal::HostComputer);
        let actions = seen.actions(&status.ports[0], |_| None);
        assert!(actions.dfu.is_err() && actions.reboot.is_err() && actions.restore.is_err());
        snapshot.ports[0].devices[0].serial_number = Some(format!("{serial}-other"));
        assert_ne!(
            report(&status, &snapshot, None).signal,
            Signal::HostComputer
        );
    }

    #[test]
    fn debug_usb_carries_a_restore_os_left_on_the_port() {
        let mut s = snapshot();
        let mut direct = apple(AppleMode::Restore, 0x12ac, Some(0x1234));
        direct.topology = topology(P, "01");
        direct.speed = Speed::SuperPlus;
        direct.serial_number = Some("00008140-0000000000001234".into());
        let mut tunnelled = direct.clone();
        tunnelled.topology = topology(P, "00");
        tunnelled.topology.port_chain.push(1);
        tunnelled.speed = Speed::High;
        let debug = apple(AppleMode::Kis, 0x1881, None);
        s.ports[0].devices = vec![tunnelled, debug, direct];
        let st = status();
        let seen = report(&st, &s, None);
        assert_eq!(seen.signal, Signal::Restoring);
        assert_eq!(
            (seen.usb_mode, seen.ecid),
            (Some(AppleMode::Restore), Some(0x1234))
        );
        assert_eq!(
            access(&seen, &st.ports[0], |_| true),
            RestoreAccess::EnterDfu
        );

        for change in 0..5 {
            let mut other = s.clone();
            let devices = &mut other.ports[0].devices;
            match change {
                0 => devices[0].serial_number = Some("different".into()),
                1 => devices[0].topology = topology(Port::ALL[1], "00"),
                2 => devices[1].product_id = 0x1227,
                3 => devices[2].speed = Speed::High,
                _ => {
                    let copy = devices[2].clone();
                    other.ports[1].devices.push(copy);
                }
            }
            assert_eq!(
                report(&st, &other, None).signal,
                Signal::Ambiguous,
                "{change}"
            );
        }
    }

    #[test]
    fn existing_modes_disambiguate_signaling_from_host_evidence() {
        let st = status();
        let mut s = snapshot();
        for (mode, signal) in [
            (AppleMode::Dfu, Signal::AlreadyDfu),
            (AppleMode::KisDfu, Signal::AlreadyDfu),
            (AppleMode::Kis, Signal::Available),
            (AppleMode::PortDfu, Signal::PortDfu),
            (AppleMode::Recovery, Signal::AlreadyRecovery),
            (AppleMode::Booted, Signal::Available),
            (AppleMode::Restore, Signal::Restoring),
        ] {
            s.ports[0].devices = vec![apple(mode, 0x1227, Some(42))];
            let observation = report(&st, &s, None);
            assert_eq!(observation.signal, signal);
            assert_eq!(observation.usb_mode, Some(mode));
            assert!(observation.outcome.is_none());
        }
        // A Mac in recovery, by its chip and board, restores from DFU.
        let mut mac = apple(AppleMode::Recovery, 0x1281, Some(42));
        mac.apple.as_mut().unwrap().hardware = Some((0x8103, 0x26));
        s.ports[0].devices = vec![mac];
        assert_eq!(report(&st, &s, None).signal, Signal::Available);
        // A Debug USB connection alone does not establish that the device has entered DFU.
        s.ports[0].devices = vec![apple(AppleMode::Kis, 0x1881, None)];
        assert_eq!(
            access(&report(&st, &s, None), &st.ports[0], |_| true),
            RestoreAccess::EnterDfu
        );
    }

    #[test]
    fn socket_hint_requires_a_seen_mac_ack_mapped_path_and_healthy_power() {
        let mut st = status();
        let mut s = snapshot();
        s.ports[0]
            .devices
            .push(apple(AppleMode::Booted, 0x1905, Some(42)));
        s.ports[0].devices[0].apple.as_mut().unwrap().model = Some("Mac16,1".into());
        let attempt = sent(&st, &s, CommandResult::Acknowledged);
        let unconfirmed = sent(&st, &s, CommandResult::Unconfirmed);
        s.ports[0].devices.clear();
        assert_eq!(
            report(&st, &s, Some(&attempt)).outcome,
            Some(Outcome::CheckMacSocket)
        );
        assert_eq!(
            report(&st, &s, Some(&unconfirmed)).outcome,
            Some(Outcome::NoDfuObserved)
        );
        st.ports[0].generation += 1;
        assert_eq!(
            report(&st, &s, Some(&attempt)).outcome,
            Some(Outcome::CheckMacAfterReattach)
        );
        st.ports[0].vbus_ok = false;
        assert_eq!(
            report(&st, &s, Some(&attempt)).outcome,
            Some(Outcome::AttachmentChanged)
        );
        st = status();
        s.ports[0].superspeed = Companion::Unavailable;
        assert_eq!(
            report(&st, &s, Some(&attempt)).outcome,
            Some(Outcome::NoDfuObserved)
        );
        st.brick_input_fault = true;
        assert_eq!(report(&st, &s, Some(&attempt)).signal, Signal::Fault);
    }

    #[test]
    fn dfu_on_a_new_attachment_distinguishes_matched_and_missing_prior_identity() {
        for (prior, expected) in [
            (Some(42), Outcome::Dfu),
            (None, Outcome::DfuAfterReattach),
            (Some(43), Outcome::IdentityChanged),
        ] {
            let mut st = status();
            let mut s = snapshot();
            s.ports[0].devices = vec![apple(AppleMode::Booted, 0x1905, prior)];
            let attempt = sent(&st, &s, CommandResult::Acknowledged);
            st.ports[0].generation += 2;
            s.ports[0].devices = vec![apple(AppleMode::KisDfu, 0x1881, Some(42))];
            assert_eq!(report(&st, &s, Some(&attempt)).outcome, Some(expected));
        }
    }

    #[test]
    fn normal_ipad_stays_normal_and_swaps_cannot_confirm_a_dfu_command() {
        let st = status();
        let mut s = snapshot();
        s.ports[0]
            .devices
            .push(apple(AppleMode::Booted, 0x12ab, Some(42)));
        let attempt = sent(&st, &s, CommandResult::Unconfirmed);
        assert_eq!(
            report(&st, &s, Some(&attempt)).outcome,
            Some(Outcome::StillBooted)
        );
        for (mode, ecid, outcome) in [
            (AppleMode::Dfu, Some(42), Outcome::Dfu),
            (AppleMode::Kis, None, Outcome::IdentityUnverified),
            (AppleMode::KisDfu, Some(43), Outcome::IdentityChanged),
            (AppleMode::Recovery, Some(42), Outcome::Recovery),
        ] {
            s.ports[0].devices = vec![apple(mode, 0x1227, ecid)];
            assert_eq!(report(&st, &s, Some(&attempt)).outcome, Some(outcome));
        }
        s.ports[0].devices[0].topology.port_chain.push(3);
        assert_eq!(report(&st, &s, None).signal, Signal::Ambiguous);
        s.ports[0].devices.clear();
        s.ports[2]
            .devices
            .push(apple(AppleMode::Dfu, 0x1227, Some(42)));
        assert_eq!(
            report(&st, &s, Some(&attempt)).outcome,
            Some(Outcome::IdentityChanged)
        );
        s.ports[0]
            .devices
            .push(apple(AppleMode::Dfu, 0x1227, Some(42)));
        assert_eq!(report(&st, &s, None).signal, Signal::Ambiguous);
        s.ports[2].devices.clear();
        s.ports[0]
            .devices
            .push(apple(AppleMode::Dfu, 0x1227, Some(72)));
        assert_eq!(report(&st, &s, None).signal, Signal::Ambiguous);
    }

    #[test]
    fn missing_usb_never_establishes_detach_or_a_previous_signal() {
        let mut st = status();
        let s = snapshot();
        assert_eq!(report(&st, &s, None).signal, Signal::Available);
        st.ports[0].state = PortState::Unattached;
        assert_eq!(report(&st, &s, None).signal, Signal::NoAttachment);
        st.ports[0].state = PortState::Debouncing;
        st.ports[0].supply = Supply::Off;
        st.supply = Supply::Brick;
        assert_eq!(report(&st, &s, None).signal, Signal::Settling);
        st.ports[0].state = PortState::WaitingPower;
        st.supply = Supply::Off;
        st.host_allowance_ma = 500;
        assert_eq!(report(&st, &s, None).signal, Signal::NoTargetPower);
        st.supply = Supply::HostPresence;
        st.host_allowance_ma = 1500;
        st.host_power_short = true;
        assert_eq!(report(&st, &s, None).signal, Signal::HostPowerShort);
        st.supply = Supply::Brick;
        st.charging_budget_mw = 60_000;
        assert_eq!(report(&st, &s, None).signal, Signal::WaitingPower);
        st.ports[0].error = Some(PortError::DischargeTimeout);
        assert_eq!(report(&st, &s, None).signal, Signal::Fault);
        assert!(report(&st, &s, None).transport_result.is_none());
    }

    #[test]
    fn a_power_pin_pulse_is_not_a_fault() {
        // On host power, a port's eFuse asserts its pin near its current limit and while the
        // shared rail sags. The firmware leaves both to the eFuse.
        let mut st = status();
        let s = snapshot();
        let pins = |power, cc| Some(PortFaults { power, cc });
        st.ports[0].faults = pins(true, false);
        assert_eq!(report(&st, &s, None).signal, Signal::Available);
        st.ports[0].error = Some(PortError::Voltage);
        assert_eq!(report(&st, &s, None).signal, Signal::Fault);
        st.ports[0].error = None;
        st.ports[0].state = PortState::Fault;
        assert_eq!(report(&st, &s, None).signal, Signal::Fault);

        // Tripped CC protection can hide a device before the port has an error.
        st.ports[0].state = PortState::Unattached;
        st.ports[0].faults = pins(false, true);
        assert_eq!(report(&st, &s, None).signal, Signal::Fault);
    }

    #[test]
    fn a_non_pd_peripheral_can_enumerate_without_becoming_a_dfu_target() {
        let mut st = status();
        st.ports[0].state = PortState::Ready;
        st.ports[0].debug_actions = DebugActions::Pending;
        let mut s = snapshot();
        assert_eq!(report(&st, &s, None).signal, Signal::NoPdContract);

        let mut device = apple(AppleMode::Booted, 0x1001, None);
        device.vendor_id = 0x303a;
        device.apple = None;
        s.ports[0].devices.push(device);
        assert_eq!(report(&st, &s, None).signal, Signal::DifferentDevice);
    }

    #[test]
    fn usb_only_restore_requires_an_identified_mode_the_host_supports() {
        let mut st = status();
        st.ports[0].state = PortState::Ready;
        let mut usb = snapshot();
        for (mode, ecid, supports, expected) in [
            (
                AppleMode::Booted,
                Some(42),
                true,
                RestoreAccess::EnterRecovery,
            ),
            (
                AppleMode::Booted,
                Some(42),
                false,
                RestoreAccess::Unavailable,
            ),
            (AppleMode::Booted, None, true, RestoreAccess::Unavailable),
            (
                AppleMode::Recovery,
                Some(42),
                true,
                RestoreAccess::InRecovery,
            ),
            (
                AppleMode::PortDfu,
                Some(42),
                true,
                RestoreAccess::Unavailable,
            ),
            (AppleMode::Dfu, None, true, RestoreAccess::Unavailable),
            (AppleMode::Dfu, Some(42), true, RestoreAccess::InDfu),
            (
                AppleMode::KisDfu,
                Some(42),
                false,
                RestoreAccess::Unavailable,
            ),
            (AppleMode::KisDfu, Some(42), true, RestoreAccess::InDfu),
        ] {
            usb.ports[0].devices = vec![apple(mode, 0x1227, ecid)];
            assert_eq!(
                access(&report(&st, &usb, None), &st.ports[0], |_| supports),
                expected
            );
        }
    }

    #[test]
    fn a_connector_without_dfu_usb_gets_the_port_hint_whatever_is_on_usb() {
        let mut st = status();
        let mut usb = snapshot();
        st.ports[0].debug_actions =
            DebugActions::Listed([0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        // A locked Mac withholds its USB.
        assert_eq!(report(&st, &usb, None).signal, Signal::NotDfuPort);
        usb.ports[0]
            .devices
            .push(apple(AppleMode::Booted, 0x1905, Some(42)));
        usb.ports[0].devices[0].apple.as_mut().unwrap().model = Some("Mac15,8".to_owned());
        assert_eq!(report(&st, &usb, None).signal, Signal::NotDfuPort);
        st.ports[0].debug_actions = DebugActions::Silent;
        assert_eq!(report(&st, &usb, None).signal, Signal::NoDebug);
        st.ports[0].debug_actions =
            DebugActions::Listed([0x0606, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(report(&st, &usb, None).signal, Signal::NotOffered);
    }

    #[test]
    fn a_macs_other_port_is_not_ready_for_dfu() {
        // The M1's other connector omits the DFU action. The M5 and Neo can advertise it
        // there without providing DFU USB.
        let mut st = status();
        for list in [
            [0x0105, 0x0303, 0x0803, 0x0809, 0x0103, 0, 0, 0, 0, 0, 0, 0],
            [
                0x4606, 0x0106, 0x0105, 0x0303, 0x0803, 0x0809, 0x0103, 0, 0, 0, 0, 0,
            ],
        ] {
            st.ports[0].debug_actions = DebugActions::Listed(list);
            assert_eq!(report(&st, &snapshot(), None).signal, Signal::NotDfuPort);
        }
    }

    #[test]
    fn an_iphone_or_ipad_restores_through_recovery_and_a_mac_through_dfu() {
        let mut st = status();
        let mut usb = snapshot();
        // A Lightning cable may negotiate PD without exposing Apple debug actions.
        st.ports[0].debug_actions = DebugActions::Silent;
        usb.ports[0]
            .devices
            .push(apple(AppleMode::Booted, 0x12ab, Some(42)));
        usb.ports[0].devices[0].apple.as_mut().unwrap().model = Some("iPad12,1".to_owned());
        let running = report(&st, &usb, None);
        assert_eq!(running.signal, Signal::Recoverable);
        assert_eq!(
            access(&running, &st.ports[0], |_| true),
            RestoreAccess::EnterRecovery
        );
        assert_eq!(
            access(&running, &st.ports[0], |mode| mode != AppleMode::Booted),
            RestoreAccess::Unavailable
        );
        st.ports[0].state = PortState::Ready;
        usb.ports[0].devices = vec![apple(AppleMode::Recovery, 0x1281, Some(42))];
        usb.ports[0].devices[0].apple.as_mut().unwrap().hardware = Some((0x8030, 0x18));
        let recovery = report(&st, &usb, None);
        assert_eq!(recovery.signal, Signal::AlreadyRecovery);
        assert_eq!(
            access(&recovery, &st.ports[0], |_| true),
            RestoreAccess::InRecovery
        );
        let mut signallable = st;
        signallable.ports[0].state = PortState::Contract;
        signallable.ports[0].debug_actions = status().ports[0].debug_actions;
        assert_eq!(
            access(
                &report(&signallable, &usb, None),
                &signallable.ports[0],
                |_| true
            ),
            RestoreAccess::InRecovery
        );
        usb.ports[0].devices = vec![apple(AppleMode::Booted, 0x1905, Some(42))];
        usb.ports[0].devices[0].apple.as_mut().unwrap().model = Some("Mac15,8".to_owned());
        assert_ne!(report(&st, &usb, None).signal, Signal::Recoverable);
    }

    #[test]
    fn one_answer_says_what_each_target_takes_and_why_not() {
        let mut st = status();
        st.ports[0].restore = None;
        let mut usb = snapshot();
        let none = |_| None;
        usb.ports[0].devices = vec![apple(AppleMode::Restore, 0x12ac, Some(42))];
        let left = report(&st, &usb, None).actions(&st.ports[0], none);
        assert_eq!(left.dfu, Ok(()));
        assert_eq!(left.restore, Ok(RestoreAccess::EnterDfu));
        st.ports[0].restore = Some(iasis_protocol::RestoreStatus {
            ecid: 42,
            phase: iasis_protocol::RestorePhase::Running,
            progress: 10,
        });
        let running = report(&st, &usb, None).actions(&st.ports[0], none);
        assert!(running.dfu.is_err() && running.reboot.is_err() && running.restore.is_err());
        st.ports[0].restore = None;

        // Lightning uses host-initiated recovery and needs a working usbmux service.
        st.ports[0].debug_actions = DebugActions::Silent;
        usb.ports[0].devices = vec![apple(AppleMode::Booted, 0x12a8, Some(42))];
        let iphone = report(&st, &usb, None).actions(&st.ports[0], none);
        assert_eq!(iphone.dfu, Err(Signal::NoDebug.description().into()));
        assert!(iphone.reboot.is_err());
        assert_eq!(iphone.restore, Ok(RestoreAccess::EnterRecovery));
        assert_eq!(iphone.needs, None);
        let lacks = |mode| (mode == AppleMode::Booted).then(lacking);
        let without = report(&st, &usb, None).actions(&st.ports[0], lacks);
        assert_eq!(without.restore, Err("Restart usbmuxd.".into()));
        assert_eq!(without.needs, Some(lacking()));

        st.ports[0].debug_actions = status().ports[0].debug_actions;
        usb.ports[0].devices = vec![apple(AppleMode::Dfu, 0x1227, Some(42))];
        let dfu = report(&st, &usb, None).actions(&st.ports[0], |_| Some(lacking()));
        assert_eq!(dfu.dfu, Err(Signal::AlreadyDfu.description().into()));
        assert_eq!(dfu.reboot, Ok(()));
        assert_eq!(dfu.needs, Some(lacking()));
        assert!(dfu.restore.is_err());

        // PD renegotiation delays signalling until the contract settles.
        usb.ports[0].devices.clear();
        st.ports[0].pd_transition = true;
        let renegotiating = report(&st, &usb, None).actions(&st.ports[0], none);
        assert_eq!(
            renegotiating.dfu,
            Err(Signal::Settling.description().into())
        );
        assert_eq!(
            renegotiating.reboot,
            Err(Signal::Settling.description().into())
        );
        assert_eq!(renegotiating.restore, Ok(RestoreAccess::EnterDfu));
    }
}
