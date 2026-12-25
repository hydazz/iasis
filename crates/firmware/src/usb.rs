use core::cell::{Cell, RefCell};

use embassy_usb::{
    Handler,
    control::{InResponse, OutResponse, Recipient, Request, RequestType},
};
pub use iasis_firmware::host_session::Session;
use iasis_protocol::{self as protocol, Info, PortCommand, Status};

use crate::{hublink::Wanted, log::log};

pub struct Management<'a> {
    pub info: Info,
    pub status: &'a Cell<Status>,
    pub update: &'a Cell<bool>,
    pub configured: bool,
    pub suspended: bool,
    pub refused: Option<(protocol::PolicyChange, protocol::CommandError)>,
    pub settings: &'a RefCell<crate::SettingsStore>,
    pub ports: &'a crate::ports::Ports,
    pub session: &'a Session,
    /// Ask the policy loop to read the USB hub's registers.
    pub wanted: &'a Cell<Option<Wanted>>,
}

impl Management<'_> {
    /// This device sits on the USB hub's internal port. Its events don't show what the hub's
    /// upstream link or other ports did.
    fn read_hub_after(&self, event: &'static str) {
        self.wanted
            .set(Some(Wanted::after(self.wanted.get(), event)));
    }
}

fn matches(request: &Request) -> bool {
    request.request_type == RequestType::Vendor
        && request.recipient == Recipient::Interface
        && request.index == u16::from(protocol::INTERFACE)
}

impl Handler for Management<'_> {
    fn enabled(&mut self, enabled: bool) {
        if !enabled {
            self.reset();
        }
    }

    fn reset(&mut self) {
        // Losing the connection can hold the data lines low like a reset.
        log!(Info, "RP2354 USB reset or disconnect");
        self.read_hub_after("RP2354 USB reset or disconnect");
        self.session.disconnect();
        self.configured = false;
        self.suspended = false;
    }

    fn configured(&mut self, configured: bool) {
        log!(
            Info,
            "RP2354 USB {}",
            if configured {
                "configured"
            } else {
                "unconfigured"
            }
        );
        self.configured = configured;
        if !configured {
            self.session.disconnect();
        }
    }

    fn suspended(&mut self, suspended: bool) {
        self.suspended = suspended;
        if suspended {
            log!(Info, "RP2354 USB suspended");
            self.read_hub_after("RP2354 USB suspend");
            self.session.disconnect();
        } else {
            log!(Info, "RP2354 USB resumed");
        }
    }

    fn control_in<'a>(
        &'a mut self,
        request: Request,
        buffer: &'a mut [u8],
    ) -> Option<InResponse<'a>> {
        if !matches(&request) {
            return None;
        }
        let result = match request.request {
            protocol::GET_LOG => {
                let room = buffer.len().min(usize::from(request.length));
                let reply = crate::log::reply(request.value, &mut buffer[..room]);
                return Some(reply.map_or(InResponse::Rejected, InResponse::Accepted));
            }
            protocol::GET_INFO => protocol::encode(
                &Info {
                    name: self.settings.borrow().settings().name,
                    ..self.info
                },
                buffer,
            ),
            _ if request.value != protocol::VERSION => return Some(InResponse::Rejected),
            protocol::GET_STATUS => {
                let mut status = self.status.get();
                let store = self.settings.borrow();
                status.settings = store.settings();
                status.presets = store.presets();
                let now = embassy_time::Instant::now().as_millis();
                status.host = self.session.active(now);
                let session = status.host.map(|host| host.id);
                status.confirmed_restore = status
                    .confirmed_restore
                    .filter(|selection| Some(selection.session) == session);
                protocol::encode(&status, buffer)
            }
            protocol::POWER_POLICY => protocol::encode(&self.refused.take(), buffer),
            protocol::GET_TIMELINE => self.ports.timeline(buffer),
            _ => return Some(InResponse::Rejected),
        };
        Some(match result {
            Ok(data) => InResponse::Accepted(data),
            Err(_) => InResponse::Rejected,
        })
    }

    fn control_out(&mut self, request: Request, data: &[u8]) -> Option<OutResponse> {
        if !matches(&request) {
            return None;
        }
        if request.request == protocol::POWER_POLICY {
            self.refused = None;
        }
        if self.update.get() {
            return Some(OutResponse::Rejected);
        }
        match request.request {
            protocol::ENTER_BOOTLOADER if !self.ports.command_pending() => {
                self.session.disconnect();
                self.update.set(true);
                Some(OutResponse::Accepted)
            }
            _ if request.value != protocol::VERSION => Some(OutResponse::Rejected),
            protocol::HOST_REPORT if self.configured && !self.suspended => {
                let accepted = protocol::decode::<protocol::HostReport>(data).is_ok_and(|report| {
                    let now = embassy_time::Instant::now().as_millis();
                    if !self.session.report(report.session, now) {
                        return false;
                    }
                    self.ports.host(Some(report), true, now);
                    true
                });
                Some(if accepted {
                    OutResponse::Accepted
                } else {
                    OutResponse::Rejected
                })
            }
            protocol::HOST_CONTROL if self.configured && !self.suspended => {
                let accepted =
                    protocol::decode::<protocol::HostControl>(data).is_ok_and(|control| {
                        self.session.apply(
                            control,
                            &self.status.get(),
                            embassy_time::Instant::now().as_millis(),
                        )
                    });
                Some(if accepted {
                    OutResponse::Accepted
                } else {
                    OutResponse::Rejected
                })
            }
            protocol::POWER_POLICY => {
                let Ok(change) = protocol::decode(data) else {
                    return Some(OutResponse::Rejected);
                };
                Some(match self.ports.set_power_policy(change) {
                    Ok(()) => OutResponse::Accepted,
                    Err(error) => {
                        self.refused = Some((change, error));
                        OutResponse::Rejected
                    }
                })
            }
            protocol::SETTINGS => match protocol::decode::<protocol::Setting>(data) {
                Ok(change) if self.settings.borrow_mut().save(change) => {
                    Some(OutResponse::Accepted)
                }
                _ => Some(OutResponse::Rejected),
            },
            protocol::PRESETS => {
                let saved = protocol::decode(data)
                    .is_ok_and(|change| self.settings.borrow_mut().change_presets(change));
                Some(if saved {
                    OutResponse::Accepted
                } else {
                    OutResponse::Rejected
                })
            }
            protocol::PORT_COMMAND => Some(
                if protocol::decode::<PortCommand>(data)
                    .is_ok_and(|command| self.ports.command(command).is_some())
                {
                    OutResponse::Accepted
                } else {
                    OutResponse::Rejected
                },
            ),
            _ => Some(OutResponse::Rejected),
        }
    }
}
