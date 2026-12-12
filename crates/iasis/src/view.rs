//! Combine firmware status, host USB observations and job state for clients.

use iasis_api::{
    AppleUsb, Diagnostics, Hint, HubView, Job, Operation, Pool, PortPower, PortUsb, PortView,
    PowerSource, StepKind, StepState, Supply, Usb, UsbDevice, UsbLink,
};
use iasis_protocol::{
    DebugActions, Info, Link, Observed, PORT_COUNT, Port, PortAction, PortState, PortStatus,
    RestorePhase, Status,
};

use crate::{
    dfu,
    host::{PortJob, observe},
    identity::models::{DeviceModel, Models},
    images::Store,
    topology::{self, Snapshot, UsbDevice as Device},
};

pub(crate) const IDENTIFYING_MS: u64 = 12_000;
/// The name of an Apple device that no saved identity or USB descriptor names.
const APPLE_DEVICE: &str = "Apple Device";

#[derive(Clone, Copy)]
pub(crate) struct Host<'a> {
    pub store: &'a Store,
    pub models: &'a Models,
}

pub fn hub(serial: u64, info: &Info, status: &Status) -> HubView {
    let restore = status.gesture_mask(iasis_protocol::Gesture::Restore);
    let (firmware, update) = crate::update::offer(info.firmware, &info.build, false);
    HubView {
        serial: format!("{serial:016x}"),
        name: status.settings.name.as_str().to_owned(),
        session: status.host.map(|host| host.id),
        firmware,
        update,
        upstream_mbps: None,
        supply: match status.supply {
            iasis_protocol::Supply::Brick => Supply::Brick,
            iasis_protocol::Supply::HostPresence => Supply::Host,
            iasis_protocol::Supply::Off => Supply::Off,
        },
        restore_power_warning: restore_power_warning(status).map(str::to_owned),
        pool: (status.supply == iasis_protocol::Supply::Brick).then(|| Pool {
            budget_mw: status.charging_budget_mw,
            allocated_mw: status.allocated_mw(),
        }),
        host: status.host.is_some(),
        restores: status.restore_session().is_some(),
        brightness: status.settings.brightness,
        ports: Port::ALL
            .map(|port| {
                let state = &status.ports[port.index()];
                PortView {
                    number: port.number(),
                    generation: state.generation,
                    occupied: state.occupied(),
                    device: None,
                    model: None,
                    serial: None,
                    system: None,
                    ecid: state.ecid.map(|id| format!("{id:016x}")),
                    usb: port_usb(state),
                    mode: state.observed.and_then(|seen| match seen.usb {
                        iasis_protocol::Usb::Apple(mode) => Some(mode),
                        _ => None,
                    }),
                    light: status.light(port),
                    hint: None,
                    link: match state.link.filter(|_| state.occupied()) {
                        Some(Link::Usb2) => Some(UsbLink::Usb2),
                        Some(Link::Usb3) => Some(UsbLink::Usb3),
                        _ => None,
                    },
                    link_mbps: None,
                    power: port_power(state),
                    allocated_mw: state.allocated_mw,
                    fault: state
                        .error
                        .map(|error| error.text().to_owned())
                        .or_else(|| (state.state == PortState::Fault).then(|| "Port fault".into())),
                    dfu: false,
                    advance_setup: None,
                    reboot: false,
                    restore: restore & (1 << port.index()) != 0,
                    enabled: state.enabled,
                    job: state.restore.map(|job| Job {
                        operation: Operation::Restore,
                        phase: job.phase,
                    }),
                    awaiting: None,
                    run: None,
                    needs: None,
                }
            })
            .into(),
        notice: power_shortage(status).map(|signal| signal.description().to_owned()),
    }
}

fn power_shortage(status: &Status) -> Option<dfu::Signal> {
    match status.supply {
        iasis_protocol::Supply::HostPresence if status.host_power_short => {
            Some(dfu::Signal::HostPowerShort)
        }
        iasis_protocol::Supply::Off
            if status.upstream_orientation.is_some()
                && status.host_allowance_ma == 0
                && status.upstream_error.is_none()
                && !status.brick_input_fault
                && status
                    .ports
                    .iter()
                    .any(|p| p.state == PortState::WaitingPower && p.occupied()) =>
        {
            Some(dfu::Signal::NoTargetPower)
        }
        _ => None,
    }
}

/// Match host identities and available actions to the physical port. Returns the ports with
/// an Apple device that nothing names yet.
pub(crate) fn describe_devices(
    view: &mut HubView,
    serial: u64,
    status: &Status,
    snapshot: &Snapshot,
    host: &Host,
) -> [bool; PORT_COUNT] {
    let mut unnamed = [false; PORT_COUNT];
    view.upstream_mbps = snapshot.upstream_mbps;
    for (port, row) in Port::ALL.into_iter().zip(&mut view.ports) {
        let slot = &status.ports[port.index()];
        let actions = dfu::assess(serial, port, status, snapshot, None)
            .actions(slot, crate::native::mux::missing_for);
        row.dfu = actions.dfu.is_ok();
        row.reboot = actions.reboot.is_ok();
        if !row.occupied {
            continue;
        }
        if let Some(pid) = snapshot.ports[port.index()].unbound {
            row.usb = Some(Usb::InterfaceUnavailable);
            row.link = Some(UsbLink::Usb2);
            row.mode = None;
            row.ecid = None;
            row.restore = false;
            row.device = Some(unbound_name(pid).into());
            continue;
        }
        // The displayed USB mode comes from the settled report. Actions need a current match.
        let seen = observe(snapshot, port);
        let agreed = slot.observed == Some(seen);
        if !agreed {
            row.dfu = false;
            row.reboot = false;
            row.restore = false;
            let known = slot.ecid.or_else(|| slot.observed?.identity(None));
            if crate::host::contradicts_target(seen, known) {
                row.usb = None;
                row.mode = None;
                row.ecid = None;
                continue;
            }
        }
        // A different USB target can arrive before the hub echoes the report.
        let previous = if seen.dfu() { None } else { slot.ecid };
        let ecid = seen.identity(previous).filter(|id| Some(*id) == slot.ecid);
        if agreed {
            row.needs = actions.needs.map(|prerequisite| prerequisite.id);
        }
        let live = snapshot.target(port).filter(|_| agreed);
        if row.link.is_none() && agreed && seen.usb != iasis_protocol::Usb::Absent {
            use crate::topology::Speed;
            row.link = Some(match live.map(|device| device.speed) {
                Some(Speed::Low | Speed::Full | Speed::High) => UsbLink::Usb2,
                Some(Speed::Super | Speed::SuperPlus) => UsbLink::Usb3,
                _ => UsbLink::Usb,
            });
        }
        // The hub reports only the USB generation. The host knows the rate.
        if let (Some(link), Some(device)) = (row.link, live)
            && (link == UsbLink::Usb3) == crate::topology::is_superspeed(device.speed)
        {
            row.link_mbps = crate::topology::mbps(device.speed);
        }
        row.advance_setup =
            setup_ready(slot, seen, live, host.models).then(|| StepKind::SETUP.into());
        unnamed[port.index()] = identify(row, ecid, live, slot.debug_actions, host);
    }
    unnamed
}

/// Fill in the device's identity. Returns whether it's an Apple device that nothing names.
pub(crate) fn identify(
    row: &mut PortView,
    ecid: Option<u64>,
    live: Option<&Device>,
    debug: DebugActions,
    host: &Host,
) -> bool {
    let known = ecid.and_then(|ecid| host.models.model(ecid));
    let read = live.map(DeviceModel::read);
    let either = |field: fn(&DeviceModel) -> Option<&str>| {
        known
            .as_ref()
            .and_then(field)
            .or_else(|| read.as_ref().and_then(field))
            .map(str::to_owned)
    };
    row.ecid = ecid.map(|id| format!("{id:016x}"));
    row.model = either(DeviceModel::identifier);
    row.serial = ecid
        .and_then(|id| host.models.serial(id))
        .or_else(|| live.and_then(|device| device.apple.as_ref()?.serial.clone()));
    row.device = known_name(ecid, live, host);
    row.device.is_none() && apple(ecid, live, debug)
}

pub(crate) fn setup_ready(
    port: &PortStatus,
    seen: Observed,
    device: Option<&Device>,
    models: &Models,
) -> bool {
    port.occupied()
        && port.enabled
        && port.error.is_none()
        && port.state != PortState::Fault
        && port.request.is_none()
        && !port.restoring()
        && port.observed == Some(seen)
        && seen.usb == iasis_protocol::Usb::Apple(iasis_protocol::AppleMode::Booted)
        && seen.ecid.is_some_and(|id| id != 0 && Some(id) == port.ecid)
        && models.supports_setup(seen.ecid, device)
}

pub(crate) fn name(
    ecid: Option<u64>,
    live: Option<&Device>,
    debug: DebugActions,
    host: &Host,
) -> Option<String> {
    known_name(ecid, live, host)
        .or_else(|| apple(ecid, live, debug).then(|| APPLE_DEVICE.to_owned()))
}

/// Prefer the saved identity for this ECID to the current USB product name. The same device
/// can report a generic product name after changing USB mode.
fn known_name(ecid: Option<u64>, live: Option<&Device>, host: &Host) -> Option<String> {
    let Host { store, models } = *host;
    ecid.and_then(|ecid| models.name(ecid, store))
        .or_else(|| live.and_then(|device| DeviceModel::read(device).name(store)))
        .or_else(|| live.and_then(Device::product_name).map(str::to_owned))
}

/// An ECID, Apple's vendor ID or debug actions show an Apple device.
fn apple(ecid: Option<u64>, live: Option<&Device>, debug: DebugActions) -> bool {
    ecid.is_some()
        || live.map_or(matches!(debug, DebugActions::Listed(_)), |device| {
            device.vendor_id == restorekit::device::APPLE_VID
        })
}

pub(crate) fn restore_power_warning(status: &Status) -> Option<&'static str> {
    ((status.host_limiter_fault || status.host_power_short)
        && status
            .ports
            .iter()
            .any(|p| p.supply == iasis_protocol::Supply::HostPresence && p.occupied()))
    .then(|| dfu::Signal::HostPowerShort.description())
}

pub(crate) struct Context {
    pub identifying_ms: u64,
    pub uptime_ms: u64,
    pub busy: bool,
    pub restarting: bool,
}

/// Show what the port is doing, or the next step it needs. Allow time for USB identification
/// after attachment or restart.
pub(crate) fn hint(row: &PortView, port: &PortStatus, context: &Context) -> Option<Hint> {
    if !row.enabled || row.fault.is_some() {
        return None;
    }
    if row.awaiting.is_some() {
        return Some(Hint::WaitingForImage);
    }
    let working = context.busy
        || row.job.is_some_and(|job| {
            matches!(job.phase, RestorePhase::Preparing | RestorePhase::Running)
        });
    if !working && let Some(request) = port.request {
        return Some(match request.action {
            PortAction::Reboot => Hint::Restarting,
            _ if request.pending(context.uptime_ms) => Hint::EnteringDfu,
            _ => Hint::DfuNotConfirmed,
        });
    }
    if context.restarting {
        return Some(Hint::Restarting);
    }
    if row.run.as_ref().is_some_and(|run| {
        run.finished()
            && run
                .steps
                .iter()
                .any(|step| step.state == StepState::OnDevice)
    }) {
        return Some(Hint::ContinueOnDevice);
    }
    if !row.occupied {
        return None;
    }
    if port.state == PortState::WaitingPower {
        return Some(Hint::WaitingForPower);
    }
    if working {
        return None;
    }
    // Moving the cable starts a new attachment, so it comes before unlocking on this one.
    if port.dfu_on_another_port() {
        return Some(Hint::NotDfuPort);
    }
    let ready = matches!(port.state, PortState::Ready | PortState::Contract);
    if ready && context.identifying_ms < IDENTIFYING_MS {
        return row.device.is_none().then_some(Hint::Identifying);
    }
    let powered = ready && port.supply != iasis_protocol::Supply::Off && port.error.is_none();
    (powered
        && row.usb == Some(Usb::Absent)
        && row.link.is_none()
        && row.ecid.is_none()
        && matches!(port.debug_actions, DebugActions::Listed(_)))
    .then_some(Hint::Unlock)
}

/// Set the port's hint. An Apple device that nothing names takes the generic name only once
/// it's no longer identifying: the hub reads debug actions about a second before USB names
/// the device.
pub(crate) fn present(row: &mut PortView, port: &PortStatus, context: &Context, unnamed: bool) {
    row.hint = hint(row, port, context);
    if unnamed && row.device.is_none() && row.hint != Some(Hint::Identifying) {
        row.device = Some(APPLE_DEVICE.to_owned());
    }
}

pub(crate) fn describe_job(row: &mut PortView, job: &PortJob, generation: u32, seen: Observed) {
    if !crate::job::same_target(job.generation, generation, seen, job.status.ecid)
        || !row.occupied
        || row.fault.is_some()
    {
        return;
    }
    row.awaiting = job.download.as_ref().map(|download| download.image.clone());
    row.job = Some(Job {
        phase: job.status.phase,
        operation: job.operation,
    });
    if matches!(
        job.status.phase,
        RestorePhase::Preparing | RestorePhase::Running
    ) {
        row.dfu = false;
        row.advance_setup = None;
        row.reboot = false;
        row.restore = false;
    }
}

pub fn port_usb(port: &PortStatus) -> Option<Usb> {
    Some(match port.observed?.usb {
        iasis_protocol::Usb::Absent => Usb::Absent,
        iasis_protocol::Usb::Other => Usb::Other,
        iasis_protocol::Usb::Ambiguous => Usb::Ambiguous,
        iasis_protocol::Usb::Apple(_) => Usb::Apple,
    })
}

fn unbound_name(pid: u16) -> &'static str {
    if pid == restorekit::device::KIS_PID {
        "Apple Debug USB"
    } else {
        "Apple DFU"
    }
}

pub(crate) fn diagnostics(serial: u64, status: Status, snapshot: &Snapshot) -> Diagnostics {
    let ports = snapshot
        .ports
        .iter()
        .map(|slot| PortUsb {
            number: slot.port.number(),
            usb2: slot.usb2.clone(),
            superspeed: slot.superspeed.clone(),
            devices: slot
                .devices
                .iter()
                .map(usb_device)
                .chain(slot.unbound.map(|pid| UsbDevice {
                    topology: slot.usb2.clone(),
                    vendor_id: restorekit::device::APPLE_VID,
                    product_id: pid,
                    product: Some(unbound_name(pid).into()),
                    serial_number: None,
                    speed: topology::Speed::Unknown,
                    apple: None,
                }))
                .collect(),
            assessment: {
                let assessment = dfu::assess(serial, slot.port, &status, snapshot, None);
                let actions = assessment.actions(
                    &status.ports[slot.port.index()],
                    crate::native::mux::missing_for,
                );
                // Host prerequisites are reported separately from hardware faults.
                match actions.needs {
                    Some(needs) => format!("{} {}", assessment.describe(), needs.reason),
                    None => assessment.describe(),
                }
            },
        })
        .collect();
    Diagnostics {
        status,
        hub: snapshot.hub.clone(),
        upstream_mbps: snapshot.upstream_mbps,
        ports,
    }
}

fn usb_device(device: &topology::UsbDevice) -> UsbDevice {
    UsbDevice {
        topology: device.topology.clone(),
        vendor_id: device.vendor_id,
        product_id: device.product_id,
        serial_number: device.serial_number.clone(),
        product: device.product.clone(),
        speed: device.speed,
        apple: device.apple.as_ref().map(|apple| AppleUsb {
            mode: apple.mode,
            model: apple.model.clone(),
            ecid: apple.ecid().map(|ecid| format!("{ecid:016x}")),
        }),
    }
}

/// PD contracts on host power can specify 0 mA while still allowing Apple signalling.
fn port_power(port: &PortStatus) -> Option<PortPower> {
    if !port.occupied() || port.supply != iasis_protocol::Supply::Brick {
        return None;
    }
    if port.contract_mv > 0 {
        return Some(PortPower {
            source: PowerSource::Pd,
            millivolts: port.contract_mv,
            milliamps: port.contract_ma,
        });
    }
    (port.type_c_ma > 0).then_some(PortPower {
        source: PowerSource::Usb,
        millivolts: 5000,
        milliamps: port.type_c_ma,
    })
}

/// Invert the NCU18XH103 resistance curve from Murata's [NTC model library].
///
/// [NTC model library]: https://www.murata.com/en-us/tool/data/librarydata/library-ltspice
pub fn temperature(ratio_ppm: u32) -> Option<f64> {
    if !(1..1_000_000).contains(&ratio_ppm) {
        return None;
    }
    let model = |celsius: f64| {
        let inverse_k = (celsius + 273.15).recip();
        -13.4216650868196
            + inverse_k
                * (4776.99089973359 + inverse_k * (-263775.610373273 + inverse_k * 9623280.8300004))
    };
    // Anchor the fitted curve at the part's nominal 10 kΩ at 25 °C.
    let log_ratio = (f64::from(ratio_ppm) / f64::from(1_000_000 - ratio_ppm)).ln() + model(25.0);
    let (mut cold, mut hot) = (-40.0, 125.0);
    if !(model(hot)..=model(cold)).contains(&log_ratio) {
        return None;
    }
    for _ in 0..20 {
        let mid = (cold + hot) / 2.0;
        if model(mid) > log_ratio {
            cold = mid;
        } else {
            hot = mid;
        }
    }
    Some((cold + hot) / 2.0)
}

pub fn die_temperature(mc: Option<i32>) -> String {
    mc.map_or_else(
        || "unavailable".into(),
        |mc| format!("{:.1} °C", f64::from(mc) / 1000.0),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use iasis_protocol::{Observed, RestoreStatus};

    pub(crate) fn info() -> Info {
        Info {
            protocol: iasis_protocol::VERSION,
            firmware: [0, 1, 0],
            build: iasis_protocol::Build([0; 20]),
            debug_assertions: false,
            name: iasis_protocol::HubName::default(),
        }
    }

    #[test]
    fn windows_driver_provisioning_keeps_ports_visible_without_admitting_a_restore() {
        use crate::dfu::tests::{apple, snapshot, status};
        use crate::identity::AppleMode;
        use crate::images::Network;
        let mut usb = snapshot();
        let mut status = status();
        let occupied = status.ports[0];
        status.ports[..4].fill(occupied);
        for port in &mut status.ports[..4] {
            port.ecid = Some(42);
            port.observed = Some(Observed {
                usb: iasis_protocol::Usb::Apple(AppleMode::Dfu),
                ecid: Some(42),
            });
        }
        let unbound = [Some(0x1881), Some(0x1881), Some(0x1881), Some(0x1227), None];
        usb = usb.with_pnp_ports(unbound);
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(
            dir.path().join("cache"),
            dir.path(),
            Network::new().unwrap(),
            Default::default(),
        )
        .unwrap();
        let models = Models::open(dir.path().join("models.json"));
        let host = Host {
            store: &store,
            models: &models,
        };
        let mut overview = hub(1, &info(), &status);
        describe_devices(&mut overview, 1, &status, &usb, &host);
        let ports = diagnostics(1, status, &usb).ports;
        for (i, pid) in unbound.into_iter().flatten().enumerate() {
            let row = &overview.ports[i];
            assert_eq!(row.usb, Some(Usb::InterfaceUnavailable));
            assert_eq!(row.link, Some(UsbLink::Usb2));
            assert!(
                row.ecid.is_none() && row.mode.is_none() && !row.restore && !row.dfu && !row.reboot
            );
            let port = Port::ALL[i];
            assert_eq!(observe(&usb, port).identity(Some(42)), None);
            let assessment = dfu::assess(1, port, &status, &usb, None);
            let actions = assessment.actions(&status.ports[i], |_| None);
            assert!(actions.dfu.is_err() && actions.restore.is_err() && actions.reboot.is_err());
            let device = &ports[i].devices[0];
            assert_eq!((device.vendor_id, device.product_id), (0x05ac, pid));
            assert_eq!(device.topology, usb.ports[i].usb2);
            assert!(device.serial_number.is_none() && device.apple.is_none());
        }
        assert!(ports[4].devices.is_empty());
        // Windows publishes ordinary DFU before the three Debug USB drivers bind.
        let mut dfu = apple(AppleMode::Dfu, 0x1227, Some(77));
        dfu.topology = usb.ports[3].usb2.clone();
        usb.ports[3].devices.push(dfu);
        let usb = usb.with_pnp_ports(unbound);
        assert!(usb.ports[3].unbound.is_none());
        let ready = dfu::assess(1, Port::ALL[3], &status, &usb, None);
        assert_eq!(ready.ecid, Some(77));
        assert!(ready.actions(&status.ports[3], |_| None).restore.is_ok());
        assert_eq!(usb.ports[2].unbound, Some(0x1881));
    }

    #[test]
    fn setup_requires_a_live_mobile_identity_on_this_attachment() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("models.json");
        std::fs::write(
            &file,
            r#"{"000000000000002a":{"identifier":"iPad12,1"},"000000000000002b":{"identifier":"Mac17,3"}}"#,
        )
        .unwrap();
        let models = Models::open(file);
        let check = |attached, observed| {
            let seen = Observed {
                usb: iasis_protocol::Usb::Apple(iasis_protocol::AppleMode::Booted),
                ecid: observed,
            };
            let port = PortStatus {
                enabled: true,
                state: PortState::Ready,
                ecid: attached,
                observed: Some(seen),
                ..Default::default()
            };
            setup_ready(&port, seen, None, &models)
        };
        assert!(check(Some(42), Some(42)));
        assert!(!check(Some(43), Some(43)));
        assert!(!check(Some(42), None));
        assert!(!check(Some(43), Some(42)));
    }

    #[test]
    fn restore_advice_follows_the_active_limiter_on_host_powered_ports() {
        use iasis_protocol::Supply;
        let mut status = Status {
            supply: Supply::HostPresence,
            host_allowance_ma: 1500,
            host_limiter_assertions: 1,
            ..Status::default()
        };
        for port in &mut status.ports {
            port.state = PortState::Ready;
            port.supply = Supply::HostPresence;
        }
        assert!(restore_power_warning(&status).is_none());
        // The flag clears once the hub switches a port off, but the limit still applies.
        status.host_power_short = true;
        assert!(restore_power_warning(&status).is_some());
        status.host_power_short = false;
        status.host_limiter_fault = true;
        assert!(restore_power_warning(&status).is_some());

        status.supply = Supply::Brick;
        for port in &mut status.ports[1..] {
            port.supply = Supply::Brick;
        }
        assert!(restore_power_warning(&status).is_some());
        status.ports[0].supply = Supply::Brick;
        assert!(restore_power_warning(&status).is_none());
    }

    #[test]
    fn idle_default_usb_only_prompts_for_power_with_a_waiting_target() {
        use iasis_protocol::Orientation;
        let mut status = Status {
            upstream_orientation: Some(Orientation::Cc2),
            ..Status::default()
        };
        status.ports[0].state = PortState::WaitingPower;
        assert!(hub(1, &info(), &status).notice.is_none());
        status.ports[0].orientation = Some(Orientation::Cc1);
        assert!(hub(1, &info(), &status).notice.is_some());
        status.supply = iasis_protocol::Supply::Brick;
        assert!(hub(1, &info(), &status).notice.is_none());
    }

    #[test]
    fn a_host_power_shortage_asks_for_a_power_supply_and_faults_no_port() {
        use iasis_protocol::{Hue, Orientation, Supply};
        let mut status = Status {
            supply: Supply::HostPresence,
            host_allowance_ma: 1500,
            host_power_short: true,
            ..Status::default()
        };
        status.ports[0].enabled = true;
        status.ports[0].state = PortState::WaitingPower;
        status.ports[0].orientation = Some(Orientation::Cc1);
        let view = hub(1, &info(), &status);
        let notice = view.notice.unwrap();
        let row = &view.ports[0];
        assert!(row.occupied && row.fault.is_none() && row.light.hue == Hue::Amber);
        let waiting = hint(row, &status.ports[0], &context(IDENTIFYING_MS));
        assert_eq!(waiting, Some(Hint::WaitingForPower));

        // The notice lasts while the hub tries the port again.
        status.ports[0].state = PortState::Starting;
        assert_eq!(hub(1, &info(), &status).notice, Some(notice));
        status.host_power_short = false;
        assert!(hub(1, &info(), &status).notice.is_none());
        // A supply that's already connected is too small instead.
        status.host_power_short = true;
        status.supply = Supply::Brick;
        assert!(hub(1, &info(), &status).notice.is_none());
    }

    #[test]
    fn power_distinguishes_a_usb_allowance_from_a_pd_contract() {
        let mut port = PortStatus {
            state: PortState::Ready,
            supply: iasis_protocol::Supply::Brick,
            ..PortStatus::default()
        };
        // The port is charging, but VBUS hasn't started.
        port.allocated_mw = 4720;
        assert_eq!(port_power(&port), None);
        port.type_c_ma = 3_000;
        assert_eq!(
            port_power(&port),
            Some(PortPower {
                source: PowerSource::Usb,
                millivolts: 5_000,
                milliamps: 3_000
            })
        );
        port.supply = iasis_protocol::Supply::HostPresence;
        port.contract_mv = 5_000;
        assert_eq!(port_power(&port), None);
        port.supply = iasis_protocol::Supply::Brick;
        port.contract_mv = 20_000;
        port.contract_ma = 780;
        assert_eq!(
            port_power(&port),
            Some(PortPower {
                source: PowerSource::Pd,
                millivolts: 20_000,
                milliamps: 780
            })
        );
        port.state = PortState::Unattached;
        assert_eq!(port_power(&port), None);
    }

    #[test]
    fn a_fault_without_a_reason_is_a_port_fault() {
        let mut status = Status::default();
        status.ports[0].state = PortState::Fault;
        assert!(hub(1, &info(), &status).ports[0].fault.is_some());
    }

    fn context(identifying_ms: u64) -> Context {
        Context {
            identifying_ms,
            uptime_ms: 0,
            busy: false,
            restarting: false,
        }
    }

    #[test]
    fn discovery_ends_with_a_name_a_fault_or_a_silent_attachment() {
        let mut status = Status::default();
        status.ports[0].state = PortState::Ready;
        status.ports[0].enabled = true;
        let port = &status.ports[0];
        let mut row = hub(1, &info(), &status).ports.remove(0);
        assert_eq!(hint(&row, port, &context(0)), Some(Hint::Identifying));
        row.link = Some(UsbLink::Usb3);
        assert_eq!(hint(&row, port, &context(4_000)), Some(Hint::Identifying));
        assert_eq!(hint(&row, port, &context(12_000)), None);
        row.device = Some("MacBook Air".into());
        assert_eq!(hint(&row, port, &context(2_000)), None);
        row.device = None;
        row.fault = Some("Protection tripped".into());
        assert_eq!(hint(&row, port, &context(100)), None);
    }

    #[test]
    fn an_apple_device_takes_the_generic_name_once_identification_ends() {
        let mut status = Status::default();
        status.ports[0].state = PortState::Ready;
        status.ports[0].enabled = true;
        let port = &status.ports[0];
        let mut row = hub(1, &info(), &status).ports.remove(0);
        present(&mut row, port, &context(2_000), true);
        assert_eq!(
            (row.hint, row.device.as_deref()),
            (Some(Hint::Identifying), None)
        );
        present(&mut row, port, &context(IDENTIFYING_MS), true);
        assert_eq!(
            (row.hint, row.device.as_deref()),
            (None, Some(APPLE_DEVICE))
        );
        row.device = None;
        present(&mut row, port, &context(IDENTIFYING_MS), false);
        assert_eq!(row.device, None);
    }

    #[test]
    fn a_silent_apple_target_can_restore_while_waiting_for_usb() {
        let mut status = Status::default();
        status.ports[0].state = PortState::Ready;
        status.ports[0].enabled = true;
        status.ports[0].supply = iasis_protocol::Supply::Brick;
        let mut row = hub(1, &info(), &status).ports.remove(0);
        row.usb = Some(Usb::Absent);
        row.device = Some("Apple Device".into());
        row.dfu = true;
        row.restore = true;
        let waiting = context(IDENTIFYING_MS);
        assert_eq!(hint(&row, &status.ports[0], &waiting), None);
        status.ports[0].debug_actions = DebugActions::Listed([0; iasis_protocol::MAX_ACTIONS]);
        let port = &status.ports[0];
        assert_eq!(hint(&row, port, &context(IDENTIFYING_MS - 1)), None);
        assert_eq!(hint(&row, port, &waiting), Some(Hint::Unlock));
        assert!(row.dfu && row.restore);

        row.usb = None; // The hub and the host have not agreed on the new enumeration.
        assert_eq!(hint(&row, port, &waiting), None);
        row.usb = Some(Usb::Apple);
        assert_eq!(hint(&row, port, &waiting), None);
        row.usb = Some(Usb::Absent);
        row.ecid = Some("000000000000002a".into());
        assert_eq!(hint(&row, port, &waiting), None);
    }

    #[test]
    fn a_locked_mac_moves_to_its_dfu_port_before_it_is_unlocked() {
        let mut status = Status::default();
        status.ports[0].state = PortState::Contract;
        status.ports[0].enabled = true;
        status.ports[0].supply = iasis_protocol::Supply::Brick;
        let mut row = hub(1, &info(), &status).ports.remove(0);
        row.device = Some("Apple Device".into());
        row.usb = Some(Usb::Absent);
        // An M5 Air and a MacBook Neo both list these on their other port.
        let mut list = [0; iasis_protocol::MAX_ACTIONS];
        list[..7].copy_from_slice(&[0x4606, 0x0106, 0x0105, 0x0303, 0x0803, 0x0809, 0x0103]);
        status.ports[0].debug_actions = DebugActions::Listed(list);
        for identifying_ms in [0, IDENTIFYING_MS] {
            assert_eq!(
                hint(&row, &status.ports[0], &context(identifying_ms)),
                Some(Hint::NotDfuPort)
            );
        }
        let mut unlocked = row.clone();
        unlocked.usb = Some(Usb::Apple);
        assert_eq!(
            hint(&unlocked, &status.ports[0], &context(0)),
            Some(Hint::NotDfuPort)
        );

        list[7] = iasis_protocol::DFU_USB;
        status.ports[0].debug_actions = DebugActions::Listed(list);
        assert_eq!(
            hint(&row, &status.ports[0], &context(IDENTIFYING_MS)),
            Some(Hint::Unlock)
        );
    }

    #[test]
    fn a_running_operation_speaks_for_itself_but_not_for_power() {
        use iasis_protocol::Request;
        let mut status = Status::default();
        status.ports[0].state = PortState::Ready;
        status.ports[0].enabled = true;
        status.ports[0].request = Some(Request {
            action: PortAction::Dfu,
            at_ms: 0,
        });
        let row = hub(1, &info(), &status).ports.remove(0);
        let quiet = context(IDENTIFYING_MS);
        let busy = Context {
            busy: true,
            ..context(IDENTIFYING_MS)
        };
        assert_eq!(
            hint(&row, &status.ports[0], &quiet),
            Some(Hint::EnteringDfu)
        );
        assert_eq!(
            hint(
                &row,
                &status.ports[0],
                &Context {
                    uptime_ms: iasis_protocol::REQUEST_MS,
                    ..quiet
                }
            ),
            Some(Hint::DfuNotConfirmed)
        );
        assert_eq!(hint(&row, &status.ports[0], &busy), None);
        status.ports[0].state = PortState::WaitingPower;
        assert_eq!(
            hint(&row, &status.ports[0], &busy),
            Some(Hint::WaitingForPower)
        );

        // A Mac's other ports list reboot but not DFU USB.
        status.ports[0] = PortStatus {
            state: PortState::Ready,
            enabled: true,
            debug_actions: DebugActions::Listed([0x0105; iasis_protocol::MAX_ACTIONS]),
            ..PortStatus::default()
        };
        let mut row = hub(1, &info(), &status).ports.remove(0);
        row.device = Some("MacBook Air".into());
        let port = &status.ports[0];
        assert_eq!(hint(&row, port, &quiet), Some(Hint::NotDfuPort));
        assert_eq!(
            hint(
                &row,
                port,
                &Context {
                    restarting: true,
                    ..quiet
                }
            ),
            Some(Hint::Restarting)
        );
    }

    #[test]
    fn an_unidentified_run_stays_with_its_attachment_until_it_learns_the_ecid() {
        use crate::job::Run;
        use iasis_api::Target;
        let mut status = Status::default();
        status.ports[0].state = PortState::Ready;
        status.ports[0].generation = 3;
        let run = Run::restore(
            1,
            Target {
                port: Port::ALL[0],
                generation: 3,
                ecid: None,
            },
            Operation::Restore,
            None,
            Default::default(),
        );
        let mut row = hub(1, &info(), &status).ports.remove(0);
        assert!(run.visible(&row, false).is_some());
        row.generation += 1;
        assert!(run.visible(&row, false).is_none());
        run.identify(42);
        row.ecid = Some(format!("{:016x}", 42));
        assert!(run.visible(&row, false).is_some());
        row.occupied = false;
        assert!(run.visible(&row, false).is_none());
        assert!(run.visible(&row, true).is_some());
        row.ecid = Some(format!("{:016x}", 43));
        assert!(run.visible(&row, true).is_none());
    }

    #[test]
    fn the_hub_job_describes_only_its_attachment() {
        let mut status = Status::default();
        status.ports[0].state = PortState::Contract;
        status.ports[0].generation = 8;
        let job = PortJob {
            generation: 8,
            operation: Operation::Revive,
            download: Some(crate::host::Download {
                image: "iPad.ipsw".into(),
                percent: 10,
            }),
            status: RestoreStatus {
                phase: RestorePhase::Preparing,
                ecid: 42,
                progress: 0,
            },
        };
        let mut view = hub(1, &info(), &status);
        let seen = |ecid| Observed {
            usb: iasis_protocol::Usb::Apple(iasis_protocol::AppleMode::Booted),
            ecid,
        };
        describe_job(&mut view.ports[0], &job, 9, seen(None));
        assert!(view.ports[0].job.is_none());
        describe_job(&mut view.ports[0], &job, 8, seen(Some(77)));
        assert!(view.ports[0].job.is_none());
        assert!(view.ports[0].awaiting.is_none());
        describe_job(&mut view.ports[0], &job, 8, seen(None));
        assert_eq!(view.ports[0].job.unwrap().operation, Operation::Revive);
        assert_eq!(view.ports[0].awaiting.as_deref(), Some("iPad.ipsw"));
    }

    #[test]
    fn thermistor_matches_nominal_divider_and_rejects_rails() {
        assert!((temperature(500_000).unwrap() - 25.0).abs() < 0.1);
        assert!((temperature(293_900).unwrap() - 50.0).abs() < 0.2);
        assert!((temperature(89_050).unwrap() - 100.0).abs() < 0.1);
        assert_eq!(temperature(0), None);
        assert_eq!(temperature(1_000_000), None);
    }
}
