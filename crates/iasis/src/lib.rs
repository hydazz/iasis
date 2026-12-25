//! USB management of an Iasis hub.

pub mod agent;
pub mod awake;
mod confirmations;
pub mod dfu;
mod history;
pub mod home;
pub mod host;
pub mod identity;
pub mod images;
pub mod inventory;
pub(crate) mod job;
pub mod logging;
pub mod native;
mod permissions;
mod post_restore;
pub mod restore;
mod restore_settings;
pub mod sharing;
pub mod supervision;
pub mod text;
mod timeline;
pub mod topology;
#[cfg(target_os = "linux")]
mod tunnel;
pub mod update;
pub mod view;
pub mod watch;

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use iasis_protocol::{
    self as protocol, CommandError, Info, PortCommand, PowerSample, Status, Timeline,
};
use nusb::{
    DeviceInfo, Endpoint, Interface, MaybeFuture,
    transfer::{Buffer, ControlIn, ControlOut, ControlType, In, Interrupt, Recipient},
};
use serde::{Serialize, de::DeserializeOwned};
use thiserror::Error;

pub use iasis_api::Topology;

const TIMEOUT: Duration = Duration::from_secs(2);

/// nusb reports Windows' general failure code as a stall.
const STALLED: &str = if cfg!(windows) {
    "stalled or failed (Windows error 31)"
} else {
    "stalled"
};

/// USB errors are part of the message, not its source, so a context chain names them once.
#[derive(Debug, Error)]
pub enum Error {
    #[error("USB access: {0}")]
    Usb(nusb::Error),
    #[error("USB transfer: {0}")]
    Transfer(nusb::transfer::TransferError),
    #[error("invalid Iasis response")]
    Protocol,
    #[error("the hub has no Iasis serial number")]
    Serial,
    #[error("could not encode Iasis request")]
    Encode,
    #[error("{0}")]
    Command(CommandError),
    #[error("The port command timed out before the hub reported a result")]
    CommandTimeout,
    #[error("{0}")]
    InvalidSetting(&'static str),
    #[error("The hub couldn't save the change.")]
    NotSaved,
    /// Firmware version mismatch. Identification and bootloader entry remain available.
    #[error("This hub's IasisOS doesn't work with this version of Iasis.")]
    Firmware(Info),
}

impl From<nusb::Error> for Error {
    fn from(error: nusb::Error) -> Self {
        Self::Usb(error)
    }
}

impl From<nusb::transfer::TransferError> for Error {
    fn from(error: nusb::transfer::TransferError) -> Self {
        Self::Transfer(error)
    }
}

fn is_management_device(vendor: u16, product: u16, name: Option<&str>) -> bool {
    vendor == protocol::DEVELOPMENT_VID
        && product == protocol::DEVELOPMENT_PID
        && name == Some("Iasis")
}

pub fn hubs(devices: impl IntoIterator<Item = DeviceInfo>, serial: Option<u64>) -> Vec<DeviceInfo> {
    devices
        .into_iter()
        .filter(|device| {
            is_management_device(
                device.vendor_id(),
                device.product_id(),
                device.product_string(),
            ) && serial.is_none_or(|serial| {
                device.serial_number().and_then(|s| parse_serial(s).ok()) == Some(serial)
            })
        })
        .collect()
}

pub struct Events {
    endpoint: Endpoint<Interrupt, In>,
    _interface: Interface,
}

impl Events {
    fn claim(device: &nusb::Device) -> Result<Self, Error> {
        let interface = device.claim_interface(protocol::EVENT_INTERFACE).wait()?;
        let endpoint = interface.endpoint::<Interrupt, In>(protocol::EVENT_ENDPOINT)?;
        let mut events = Self {
            endpoint,
            _interface: interface,
        };
        events.listen();
        Ok(events)
    }

    fn listen(&mut self) {
        if self.endpoint.pending() == 0 {
            let packet = self.endpoint.max_packet_size();
            self.endpoint.submit(Buffer::new(packet));
        }
    }

    /// Wait for a status revision, returning `None` on timeout.
    pub fn next(&mut self, timeout: Duration) -> Result<Option<u32>, Error> {
        self.listen();
        let Some(done) = self.endpoint.wait_next_complete(timeout) else {
            return Ok(None);
        };
        done.status?;
        let revision = done
            .buffer
            .first_chunk::<{ protocol::EVENT_SIZE }>()
            .ok_or(Error::Protocol)?;
        Ok(Some(u32::from_le_bytes(*revision)))
    }
}

/// Exclusive claim on the hub's management interface.
#[derive(Clone)]
pub struct Hub {
    device: nusb::Device,
    interface: Interface,
    /// A policy refusal is read back with a separate control transfer.
    policy: Arc<Mutex<()>>,
    serial: u64,
    info: Info,
    topology: Topology,
}

impl Hub {
    pub fn open(device: &DeviceInfo) -> Result<Self, Error> {
        let serial = device
            .serial_number()
            .and_then(|serial| parse_serial(serial).ok())
            .ok_or(Error::Serial)?;
        let handle = device.open().wait()?;
        let interface = handle.claim_interface(protocol::INTERFACE).wait()?;
        let info = Info::decode(&read(&interface, protocol::GET_INFO, protocol::VERSION)?)
            .map_err(|_| Error::Protocol)?;
        Ok(Self {
            device: handle,
            interface,
            policy: Arc::default(),
            serial,
            info,
            topology: topology::device_path(device),
        })
    }

    pub fn events(&self) -> Result<Events, Error> {
        self.current()?;
        Events::claim(&self.device)
    }

    pub fn serial(&self) -> u64 {
        self.serial
    }

    pub fn info(&self) -> &Info {
        &self.info
    }

    pub fn topology(&self) -> &Topology {
        &self.topology
    }

    /// Check the protocol before issuing version-dependent commands.
    pub fn current(&self) -> Result<(), Error> {
        if self.info.protocol == protocol::VERSION {
            Ok(())
        } else {
            Err(Error::Firmware(self.info))
        }
    }

    pub fn status(&self) -> Result<Status, Error> {
        self.current()?;
        decode(&read(
            &self.interface,
            protocol::GET_STATUS,
            protocol::VERSION,
        )?)
    }

    /// Read recent VBUS readings and power agreements.
    pub fn timeline(&self) -> Result<Timeline<Vec<PowerSample>>, Error> {
        self.current()?;
        decode(&read(
            &self.interface,
            protocol::GET_TIMELINE,
            protocol::VERSION,
        )?)
    }

    /// Read the log from the position with these low 16 bits. This works with any firmware
    /// that keeps a log, whatever its protocol version.
    pub(crate) fn log(&self, low: u16) -> Result<history::LogReply, Error> {
        let asked = Instant::now();
        let data = read(&self.interface, protocol::GET_LOG, low)?;
        Ok(history::LogReply {
            data,
            took: asked.elapsed(),
            received: chrono::Utc::now(),
        })
    }

    pub fn rename(&self, name: &str) -> Result<(), Error> {
        let name = protocol::Label::new(name).map_err(Error::InvalidSetting)?;
        self.setting(protocol::Setting::Name(name))
    }

    pub fn set_port_label(&self, port: protocol::Port, label: &str) -> Result<(), Error> {
        let label = protocol::Label::new(label).map_err(Error::InvalidSetting)?;
        self.setting(protocol::Setting::PortLabel(port, label))
    }

    pub fn set_power_policy(&self, change: protocol::PolicyChange) -> Result<(), Error> {
        if !change.0.iter().flatten().all(|policy| policy.valid()) {
            return Err(Error::InvalidSetting("Invalid port power policy"));
        }
        let _turn = self.policy.lock().unwrap();
        let result = self.write(protocol::POWER_POLICY, &change);
        if matches!(
            result,
            Err(Error::Transfer(nusb::transfer::TransferError::Stall))
        ) && let Ok(bytes) = read(&self.interface, protocol::POWER_POLICY, protocol::VERSION)
            && let Ok(Some((refused, reason))) =
                decode::<Option<(protocol::PolicyChange, CommandError)>>(&bytes)
            && refused == change
        {
            return Err(Error::Command(reason));
        }
        result
    }

    pub fn brightness(&self, percent: u8) -> Result<(), Error> {
        if !(protocol::BRIGHTNESS_MIN..=protocol::BRIGHTNESS_MAX).contains(&percent) {
            return Err(Error::InvalidSetting(
                "Brightness must be between 10% and 100%",
            ));
        }
        self.setting(protocol::Setting::Brightness(percent))
    }

    pub fn preset(&self, change: protocol::PresetChange) -> Result<(), Error> {
        self.store(protocol::PRESETS, &change)
    }

    fn setting(&self, change: protocol::Setting) -> Result<(), Error> {
        self.store(protocol::SETTINGS, &change)
    }

    /// Write a change the hub keeps in flash. The hub refuses one it can't save.
    fn store<T: serde::Serialize>(&self, request: u8, change: &T) -> Result<(), Error> {
        self.write(request, change).map_err(|error| match error {
            Error::Transfer(nusb::transfer::TransferError::Stall) => Error::NotSaved,
            error => error,
        })
    }

    /// Renew the lease and replace this session's per-port reports.
    pub fn host_report(&self, report: &protocol::HostReport) -> Result<(), Error> {
        self.write(protocol::HOST_REPORT, report)
    }

    pub fn host_control(&self, control: protocol::HostControl) -> Result<(), Error> {
        self.write(protocol::HOST_CONTROL, &control)
    }

    /// Queue a port command. Read its result from a later status.
    pub(crate) fn port_command(&self, command: &PortCommand) -> Result<(), Error> {
        self.write(protocol::PORT_COMMAND, command)
    }

    /// Turn off target power and request PICOBOOT. Wait for the ROM to enumerate before
    /// writing firmware.
    pub fn enter_bootloader(&self) -> Result<(), Error> {
        self.send(protocol::ENTER_BOOTLOADER, &[])
    }

    fn write(&self, request: u8, value: &impl Serialize) -> Result<(), Error> {
        self.current()?;
        let mut buffer = [0; protocol::MAX_PACKET];
        let data = protocol::encode(value, &mut buffer).map_err(|_| Error::Encode)?;
        self.send(request, data)
    }

    fn send(&self, request: u8, data: &[u8]) -> Result<(), Error> {
        let transfer = ControlOut {
            control_type: ControlType::Vendor,
            recipient: Recipient::Interface,
            request,
            value: protocol::VERSION,
            index: protocol::INTERFACE.into(),
            data,
        };
        self.interface.control_out(transfer, TIMEOUT).wait()?;
        Ok(())
    }
}

fn read(interface: &Interface, request: u8, value: u16) -> Result<Vec<u8>, Error> {
    let request = ControlIn {
        control_type: ControlType::Vendor,
        recipient: Recipient::Interface,
        request,
        value,
        index: protocol::INTERFACE.into(),
        length: protocol::MAX_PACKET as u16,
    };
    Ok(interface.control_in(request, TIMEOUT).wait()?)
}

fn decode<T: DeserializeOwned>(data: &[u8]) -> Result<T, Error> {
    protocol::decode(data).map_err(|_| Error::Protocol)
}

pub fn parse_serial(value: &str) -> Result<u64, String> {
    if value.len() != 16 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("The serial number must contain 16 hexadecimal digits".into());
    }
    u64::from_str_radix(value, 16).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_timeline_fits_one_transfer_and_retains_the_latest_samples() {
        let mut timeline = iasis_firmware::timeline::Timeline::default();
        let mut buffer = [0; protocol::MAX_PACKET];
        let sample = |age| PowerSample {
            ms: u64::MAX - age,
            mv: [Some(u16::MAX); protocol::PORT_COUNT],
            power: [Some(protocol::PortPower {
                agreement: protocol::PowerAgreement::Supply,
                millivolts: u16::MAX,
                milliamps: u16::MAX,
            }); protocol::PORT_COUNT],
            current: Some(protocol::CurrentSample {
                ms: u64::MAX - age,
                ua: [Some(i32::MIN); protocol::PORT_COUNT],
            }),
        };
        for age in (0..=25).rev() {
            timeline.push(sample(age));
        }

        let reply = timeline.reply(u32::MAX, &mut buffer).unwrap();
        let read: Timeline<Vec<PowerSample>> = decode(reply).unwrap();
        assert_eq!(read.boot, u32::MAX);
        assert_eq!(read.samples, (0..25).rev().map(sample).collect::<Vec<_>>());
    }
}
