//! USB management of an Iasis hub.

pub mod agent;
pub mod awake;
pub mod describe;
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
pub mod topology;
#[cfg(target_os = "linux")]
mod tunnel;
pub mod update;
pub mod view;
pub mod watch;

use std::time::{Duration, Instant};

use iasis_protocol::{self as protocol, CommandError, Info, PortCommand, Status};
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
    #[error("port command failed: {0}")]
    Command(CommandError),
    #[error("The port command timed out before the hub reported a result")]
    CommandTimeout,
    #[error("{0}")]
    InvalidSetting(&'static str),
    #[error("The hub's settings storage is full. Unplug the devices briefly, then try again.")]
    SettingsFull,
    /// Firmware version mismatch. Identification and bootloader entry remain available.
    #[error("This hub's IasisOS doesn't work with this version of Iasis. Update the hub.")]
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
            serial,
            info,
            topology: Topology {
                bus: device.bus_id().to_owned(),
                port_chain: device.port_chain().to_vec(),
            },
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
        let name = protocol::HubName::new(name).map_err(Error::InvalidSetting)?;
        self.setting(protocol::Setting::Name(name))
    }

    pub fn brightness(&self, percent: u8) -> Result<(), Error> {
        if !(protocol::BRIGHTNESS_MIN..=protocol::BRIGHTNESS_MAX).contains(&percent) {
            return Err(Error::InvalidSetting(
                "Brightness must be between 10% and 100%",
            ));
        }
        self.setting(protocol::Setting::Brightness(percent))
    }

    fn setting(&self, change: protocol::Setting) -> Result<(), Error> {
        let result = self.write(protocol::SETTINGS, &change);
        if matches!(
            result,
            Err(Error::Transfer(nusb::transfer::TransferError::Stall))
        ) && self.status().is_ok_and(|status| status.settings_full)
        {
            return Err(Error::SettingsFull);
        }
        result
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
    let ask = || interface.control_in(request, TIMEOUT).wait();
    // A transfer an earlier holder abandoned can cost the next one its reply.
    Ok(ask().or_else(|_| ask())?)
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
    fn a_usb_error_is_named_once_in_a_context_chain() {
        let usb = nusb::transfer::TransferError::Cancelled;
        let named = usb.to_string();
        let error = anyhow::Error::from(Error::Transfer(usb)).context("session report failed");
        assert_eq!(format!("{error:#}").matches(&named).count(), 1);
    }
}
