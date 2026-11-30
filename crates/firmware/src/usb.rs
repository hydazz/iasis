use core::{
    cell::{Cell, RefCell},
    future::Future,
};

use embassy_futures::select::{Either, select};
use embassy_time::{Duration, Instant, Timer};
use embassy_usb::{
    Handler,
    control::{InResponse, OutResponse, Recipient, Request, RequestType},
};
use embassy_usb_driver::{
    ControlPipe, Driver, EndpointAddress, EndpointAllocError, EndpointError, EndpointType,
};
pub use iasis_firmware::host_session::Session;
use iasis_protocol::{self as protocol, Info, PortCommand, Status};

use crate::{hublink::Wanted, log::log};

/// Allow several USB frames for each stage, including host scheduling delays.
const STAGE: Duration = Duration::from_millis(50);

/// Bound each EP0 stage. The RP2 driver can wait indefinitely after a host process exits
/// mid-transfer and may leave the old reply armed for the next SETUP.
pub struct Attentive<D>(pub D);

impl<'d, D: Driver<'d>> Driver<'d> for Attentive<D> {
    type EndpointOut = D::EndpointOut;
    type EndpointIn = D::EndpointIn;
    type ControlPipe = Pipe<D::ControlPipe>;
    type Bus = D::Bus;

    fn alloc_endpoint_out(
        &mut self,
        ep_type: EndpointType,
        ep_addr: Option<EndpointAddress>,
        max_packet_size: u16,
        interval_ms: u8,
    ) -> Result<Self::EndpointOut, EndpointAllocError> {
        self.0
            .alloc_endpoint_out(ep_type, ep_addr, max_packet_size, interval_ms)
    }

    fn alloc_endpoint_in(
        &mut self,
        ep_type: EndpointType,
        ep_addr: Option<EndpointAddress>,
        max_packet_size: u16,
        interval_ms: u8,
    ) -> Result<Self::EndpointIn, EndpointAllocError> {
        self.0
            .alloc_endpoint_in(ep_type, ep_addr, max_packet_size, interval_ms)
    }

    fn start(self, control_max_packet_size: u16) -> (Self::Bus, Self::ControlPipe) {
        let (bus, pipe) = self.0.start(control_max_packet_size);
        (bus, Pipe(pipe))
    }
}

pub struct Pipe<P>(P);

fn setup_received() -> bool {
    embassy_rp::pac::USB.sie_status().read().setup_rec()
}

async fn stage<T>(stage: impl Future<Output = T>) -> Option<T> {
    let started = Instant::now();
    let abandoned = async {
        while !setup_received() && started.elapsed() < STAGE {
            Timer::after_millis(1).await;
        }
    };
    match select(stage, abandoned).await {
        Either::First(done) => Some(done),
        Either::Second(()) => {
            let buffers = embassy_rp::pac::USB_DPRAM;
            buffers
                .ep_in_buffer_control(0)
                .modify(|w| w.set_available(0, false));
            buffers
                .ep_out_buffer_control(0)
                .modify(|w| w.set_available(0, false));
            None
        }
    }
}

impl<P: ControlPipe> ControlPipe for Pipe<P> {
    fn max_packet_size(&self) -> usize {
        self.0.max_packet_size()
    }

    async fn setup(&mut self) -> [u8; 8] {
        self.0.setup().await
    }

    async fn data_out(
        &mut self,
        buf: &mut [u8],
        first: bool,
        last: bool,
    ) -> Result<usize, EndpointError> {
        if setup_received() {
            return Err(EndpointError::Disabled);
        }
        stage(self.0.data_out(buf, first, last))
            .await
            .unwrap_or(Err(EndpointError::Disabled))
    }

    async fn data_in(&mut self, data: &[u8], first: bool, last: bool) -> Result<(), EndpointError> {
        if setup_received() {
            return Err(EndpointError::Disabled);
        }
        stage(self.0.data_in(data, first, last))
            .await
            .unwrap_or(Err(EndpointError::Disabled))
    }

    async fn accept(&mut self) {
        stage(self.0.accept()).await;
    }

    async fn reject(&mut self) {
        self.0.reject().await;
    }

    async fn accept_set_address(&mut self, addr: u8) {
        self.0.accept_set_address(addr).await;
    }
}

pub struct Management<'a> {
    pub info: Info,
    pub status: &'a Cell<Status>,
    pub update: &'a Cell<bool>,
    pub command: &'a Cell<Option<PortCommand>>,
    pub configured: bool,
    pub suspended: bool,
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
                    name: self.settings.borrow().settings.name,
                    ..self.info
                },
                buffer,
            ),
            _ if request.value != protocol::VERSION => return Some(InResponse::Rejected),
            protocol::GET_STATUS => {
                let mut status = self.status.get();
                let store = self.settings.borrow();
                status.settings = store.settings;
                status.settings_full = store.full();
                let now = embassy_time::Instant::now().as_millis();
                status.host = self.session.active(now);
                let session = status.host.map(|host| host.id);
                status.restore_decision = status
                    .restore_decision
                    .filter(|decision| Some(decision.arm().session) == session);
                protocol::encode(&status, buffer)
            }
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
        if self.update.get() {
            return Some(OutResponse::Rejected);
        }
        match request.request {
            protocol::ENTER_BOOTLOADER if self.command.get().is_none() => {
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
            protocol::SETTINGS => match protocol::decode::<protocol::Setting>(data) {
                Ok(change) if self.settings.borrow_mut().save(change) => {
                    Some(OutResponse::Accepted)
                }
                _ => Some(OutResponse::Rejected),
            },
            protocol::PORT_COMMAND if self.command.get().is_none() => {
                match protocol::decode::<PortCommand>(data) {
                    Ok(command)
                        if command.id != 0
                            && self.status.get().ports[command.port.index()].command_result
                                != protocol::CommandResult::Pending =>
                    {
                        self.command.set(Some(command));
                        Some(OutResponse::Accepted)
                    }
                    _ => Some(OutResponse::Rejected),
                }
            }
            _ => Some(OutResponse::Rejected),
        }
    }
}
