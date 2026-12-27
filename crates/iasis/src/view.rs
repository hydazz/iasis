//! Combine firmware status, host USB observations and job state for clients.

use iasis_api::{
    self as api, AppleMode, AppleUsb, DeviceKind, DeviceMode, Diagnostics, HubView, JobKind,
    OperationRun, Pool, PortUsb, PortView, StepState, Supply, SupplyProfile, Usb, UsbDevice,
    UsbIdentity, UsbLink,
};
use iasis_protocol::{
    CableMarker, DebugActions, Info, Link, Observed, PORT_COUNT, Port, PortAction, PortState,
    PortStatus, Status,
};

use crate::{
    dfu,
    host::PortJob,
    identity::models::{DeviceModel, Models},
    identity::observe,
    images::Store,
    topology::{self, Snapshot, UsbDevice as Device},
};

pub(crate) const IDENTIFYING_MS: u64 = 12_000;
/// The name of an Apple device that no saved identity or USB descriptor names.
const APPLE_DEVICE: &str = "Apple Device";
/// The name of a Mac that nothing names yet.
const MAC: &str = "Mac";
/// The name of a hub with no name of its own.
const IASIS: &str = "Iasis";
/// Debug actions a Mac lists. iPads list most of these too, but add others such as `0x030a`.
const MAC_ACTIONS: [u16; 12] = [
    0x4606, 0x0606, 0x0206, 0x0301, 0x0306, 0x0106, 0x0109, 0x0105, 0x0303, 0x0803, 0x0809, 0x0103,
];

#[derive(Clone, Copy)]
pub(crate) struct Host<'a> {
    pub store: Option<&'a Store>,
    pub models: &'a Models,
}

fn feed(supply: iasis_protocol::Supply) -> Supply {
    match supply {
        iasis_protocol::Supply::External => Supply::External,
        iasis_protocol::Supply::HostPresence => Supply::Host,
        iasis_protocol::Supply::Off => Supply::Off,
    }
}

pub fn hub(serial: u64, info: &Info, status: &Status) -> HubView {
    let restore = status.restore_mask();
    let (firmware, update) = crate::update::offer(info);
    let mut hub = HubView {
        serial: format!("{serial:016X}"),
        name: status.settings.name.as_str().to_owned(),
        title: String::new(),
        session: status.host.map(|host| host.id),
        hardware: Some(info.hardware.to_string()),
        firmware,
        update,
        upstream_mbps: None,
        supply: feed(status.supply),
        supply_profiles: status
            .input_pdos
            .into_iter()
            .take_while(|&pdo| pdo != 0)
            .filter_map(iasis_pd::input::fixed_profile)
            .map(|(millivolts, milliamps)| SupplyProfile {
                millivolts,
                milliamps,
            })
            .collect(),
        supply_profile: status
            .ch224_current_50ma
            .filter(|_| status.supply == iasis_protocol::Supply::External)
            .map(|units| SupplyProfile {
                millivolts: status.input_requested_mv,
                milliamps: u16::from(units) * 50,
            }),
        host_allowance_ma: some(status.host_allowance_ma),
        host_limit_ma: some(status.host_limit_ma),
        measured_input_mw: status
            .power_monitors
            .and_then(|m| measured_mw(m.brick_input_mv, m.brick_input_ua)),
        measured_output_mw: None,
        shortage: shortage(status),
        has_power_monitors: status.power_monitors.is_some(),
        pool: (status.supply == iasis_protocol::Supply::External).then(|| Pool {
            budget_mw: status.power_budget_mw,
            reserved_mw: status.reserved_mw(),
        }),
        host: status.host.is_some(),
        restores: status.restore_session().is_some(),
        brightness: status.settings.brightness,
        presets: {
            let current = status.ports.map(|port| port.power_policy);
            let boot = status.presets.boot.map(usize::from);
            let saved = status.presets.slots.iter().enumerate();
            saved
                .filter_map(|(slot, preset)| {
                    let preset = preset.as_ref()?;
                    let name = preset.name.as_str();
                    Some(api::Preset::new(
                        name,
                        &preset.policies,
                        boot == Some(slot),
                        &current,
                    ))
                })
                .collect()
        },
        presets_full: status.presets.slots.iter().all(Option::is_some),
        ports: Port::ALL
            .map(|port| {
                let state = &status.ports[port.index()];
                let power = state.power();
                let label = status.settings.port_labels[port.index()].as_str();
                PortView {
                    number: port,
                    label: (!label.is_empty()).then(|| label.to_owned()),
                    generation: state.generation,
                    enabled: state.enabled,
                    occupied: state.occupied(),
                    status: api::PortStatus::Empty,
                    device: None,
                    kind: None,
                    downstream_hub: None,
                    usb_device: None,
                    connected_devices: vec![],
                    pd_partner: state.pd_identity.map(|[id, _, product]| {
                        let vendor_id = id as u16;
                        UsbIdentity {
                            vendor: usb_vendor(vendor_id),
                            vendor_id,
                            product_id: (product >> 16) as u16,
                            product: None,
                        }
                    }),
                    orientation: state.orientation.map(|cc| cc.to_string()),
                    cable: state.cable.and_then(cable),
                    measured_ua: state.current_ua,
                    model: None,
                    serial: None,
                    system: None,
                    ecid: state.ecid.map(|id| format!("{id:016x}")),
                    usb: port_usb(state),
                    mode: state.observed.and_then(|seen| match seen.usb {
                        iasis_protocol::Usb::Apple(mode) => device_mode(mode),
                        _ => None,
                    }),
                    // A link sample can outlive detach. Only use it on its own while occupied.
                    link: match state.link.filter(|_| state.enabled && state.occupied()) {
                        Some(Link::Usb2) => Some(UsbLink::Usb2),
                        Some(Link::Usb3) => Some(UsbLink::Usb3),
                        _ => None,
                    },
                    link_mbps: None,
                    debug_usb: false,
                    feed: feed(state.supply),
                    power,
                    switchable: false,
                    power_cycle: false,
                    power_policy: state.power_policy,
                    reserved_mw: state.reserved_mw,
                    measured_mw: port_mw(state),
                    fault: fault(state).map(str::to_owned),
                    dfu: None,
                    advance_setup: None,
                    restart: false,
                    restore: restore & (1 << port.index()) != 0,
                    job: None,
                    awaiting: None,
                    operations: vec![],
                    hint: None,
                    needs: None,
                    display: Default::default(),
                }
            })
            .into(),
        notice: None,
        display: Default::default(),
    };
    hub.measured_output_mw = output_mw(&hub.ports);
    hub
}

pub(crate) fn fault(port: &PortStatus) -> Option<&'static str> {
    port.error
        .map(|error| error.text())
        .or_else(|| (port.state == PortState::Fault).then_some("Port fault"))
}

/// The firmware reports an absent current as 0.
fn some(milliamps: u16) -> Option<u16> {
    (milliamps != 0).then_some(milliamps)
}

fn cable(marker: CableMarker) -> Option<api::Cable> {
    use iasis_pd::cable::UsbRating;
    let CableMarker::Identity(identity) = marker else {
        return None;
    };
    let rating = iasis_pd::Rating::read(identity)?;
    Some(api::Cable {
        active: rating.active,
        supported: rating.supported,
        milliamps: rating.milliamps,
        usb: rating.usb.map(|rating| match rating {
            UsbRating::Usb2Only => "USB 2.0 only".into(),
            UsbRating::Gen1 => "5 Gb/s (Gen 1)".into(),
            UsbRating::Gen2 => "10 Gb/s (Gen 2)".into(),
        }),
    })
}

/// Why attached devices go without power. A port still on host power keeps the limit after
/// the hub switches to a power supply.
pub(crate) fn shortage(status: &Status) -> Option<api::Shortage> {
    use iasis_protocol::Supply;
    let on_host = status
        .ports
        .iter()
        .any(|p| p.supply == Supply::HostPresence && p.occupied());
    match status.supply {
        _ if (status.host_power_short || status.host_limiter_fault)
            && (status.supply == Supply::HostPresence || on_host) =>
        {
            Some(api::Shortage::Limit)
        }
        Supply::Off
            if status.upstream_orientation.is_some()
                && status.host_allowance_ma == 0
                && status.upstream_error.is_none()
                && !status.input_fault
                && status
                    .ports
                    .iter()
                    .any(|p| p.state == PortState::WaitingPower && p.occupied()) =>
        {
            Some(api::Shortage::NoPower)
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
    let ready = status.ready_mask();
    for (port, row) in Port::ALL.into_iter().zip(&mut view.ports) {
        let slot = &status.ports[port.index()];
        row.switchable = status.host.is_some() && slot.can_switch(status.uptime_ms);
        row.power_cycle = status.host.is_some() && status.can_cycle(port);
        let connector = &snapshot.ports[port.index()];
        row.debug_usb = connector.debug_usb();
        if let Some(pid) = connector.unbound {
            row.usb = Some(Usb::InterfaceUnavailable);
            row.link = Some(UsbLink::Usb2);
            row.mode = None;
            row.ecid = None;
            row.restore = false;
            row.device = Some(unbound_name(pid).into());
            continue;
        }
        // A direct USB function can enumerate without CC or power from this port.
        // Only a settled report on the current attachment can authorize device actions.
        let seen = observe(snapshot, port);
        let active = slot.enabled && matches!(slot.state, PortState::Ready | PortState::Contract);
        let agreed = active && slot.observed == Some(seen);
        let known = slot.ecid.or_else(|| slot.observed?.identity(None));
        let keep_identity = active && (agreed || !crate::host::contradicts_target(seen, known));
        if !keep_identity {
            row.usb = None;
            row.mode = None;
            row.ecid = None;
        }
        let previous = if seen.dfu() { None } else { slot.ecid };
        let ecid = seen
            .identity(previous)
            .filter(|id| keep_identity && Some(*id) == slot.ecid);
        row.restore &= agreed;
        if agreed {
            let assessment = dfu::assess(port, status, snapshot);
            let actions = assessment.actions(slot, crate::native::mux::missing_for);
            row.restore &= host.store.is_some()
                && actions.restore.is_ok()
                && ecid.and_then(|id| host.models.restore_issue(id)).is_none();
            row.restart = actions.restart.is_ok();
            row.dfu = if assessment.signal == dfu::Signal::AlreadyDfu
                && ready & (1 << port.index()) != 0
            {
                Some(api::DfuAction::Complete)
            } else {
                actions.dfu.is_ok().then_some(api::DfuAction::Enter)
            };
            row.needs = actions.needs.map(|prerequisite| prerequisite.id);
        }
        let live = connector.target();
        let hub = (!row.debug_usb).then(|| connector.direct_hub()).flatten();
        if let Some(device) = live.or(hub) {
            row.usb_device = Some(usb_identity(device));
            row.usb = Some(usb_class(seen.usb));
            let link = usb_link(device);
            // A tunneled function needn't run at the rate of the connector itself.
            if row.link.is_none() || (connector.direct(device) && link != UsbLink::Usb) {
                row.link = Some(link);
            }
            if row.link == Some(link) {
                row.link_mbps = topology::mbps(device.speed);
            }
        } else if agreed && seen.usb != iasis_protocol::Usb::Absent {
            row.link.get_or_insert(UsbLink::Usb);
        }
        if let Some(child) = connector.hub().filter(|&id| id != serial) {
            row.downstream_hub = Some(format!("{child:016X}"));
            row.serial.clone_from(&row.downstream_hub);
            row.kind = Some(DeviceKind::Iasis);
            row.device = Some(IASIS.into());
            continue;
        }
        if let Some(hub) = hub {
            row.kind = Some(DeviceKind::UsbHub);
            row.device = Some(hub.product_name().unwrap_or("USB Hub").into());
            row.serial = hub.hardware_serial().map(str::to_owned);
            row.connected_devices = connector
                .devices
                .iter()
                .filter(|device| !connector.direct(device))
                .map(usb_identity)
                .collect();
            continue;
        }
        if !keep_identity && live.is_none() {
            // Debug USB can disappear before its child. Keep only the child's model name.
            if active
                && let [child] = connector.devices.as_slice()
                && !connector.direct(child)
                && let Some(name) = DeviceModel::read(child).name(host.store)
            {
                row.kind = apple_kind(Some(&name), None);
                row.device = Some(name);
            }
            continue;
        }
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
        .or_else(|| live?.hardware_serial().map(str::to_owned));
    row.device = known_name(ecid, live, host);
    let apple = apple(ecid, live, debug);
    if apple {
        row.kind = apple_kind(row.device.as_deref(), row.model.as_deref())
            .or_else(|| lists_mac_actions(debug).then_some(DeviceKind::Mac));
    }
    apple && row.device.is_none()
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

/// Prefer the saved identity for this ECID to the current USB product name. The same device
/// can report a generic product name after changing USB mode.
pub(crate) fn known_name(ecid: Option<u64>, live: Option<&Device>, host: &Host) -> Option<String> {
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

pub(crate) struct Context {
    pub identifying_ms: u64,
    pub uptime_ms: u64,
    pub restarting: bool,
    pub job: Option<JobKind>,
    pub supply: Supply,
}

/// Summarize what the port is doing, or the next step it needs. Allow time for USB
/// identification after attachment or restart.
pub(crate) fn status(row: &PortView, port: &PortStatus, context: &Context) -> api::PortStatus {
    use api::PortStatus as S;
    if !row.enabled {
        return S::Off;
    }
    if row.fault.is_some() {
        return S::Fault;
    }
    if row.awaiting.is_some() {
        return S::WaitingForImage;
    }
    let working = matches!(row.status, S::Working { .. } | S::Restarting) || context.job.is_some();
    if !working && let Some(request) = port.mode_request() {
        return match request.action {
            PortAction::Restart => S::Restarting,
            _ if request.pending(context.uptime_ms) => S::EnteringDfu,
            _ => S::DfuUnconfirmed,
        };
    }
    if !row.occupied && !row.has_usb() && !working && !context.restarting {
        return S::Empty;
    }
    if port.state == PortState::WaitingPower && row.occupied {
        return S::WaitingForPower;
    }
    if port.state == PortState::Supplying {
        use api::SupplyVoltage::*;
        let voltage = match port.vbus_mv {
            None => Unavailable,
            Some(_) if port.vbus_ok => AtSetpoint,
            Some(mv) if mv < port.contract_mv => Below,
            Some(_) => Above,
        };
        return S::Supplying { voltage };
    }
    if context.restarting {
        return S::Restarting;
    }
    if working && !matches!(row.status, S::Finished { .. }) {
        return match row.status {
            S::Working { .. } | S::Restarting => row.status,
            _ => S::Working {
                kind: context.job.unwrap_or(JobKind::Restore),
                percent: None,
                finish_at: None,
            },
        };
    }
    // Moving the cable starts a new attachment, so it comes before unlocking on this one.
    if port.dfu_on_another_port() {
        return S::NotDfuPort;
    }
    let starting = matches!(port.state, PortState::Debouncing | PortState::Starting)
        && port.power_policy.setpoint().is_none();
    let ready = matches!(port.state, PortState::Ready | PortState::Contract);
    if row.device.is_none()
        && row.mode != Some(DeviceMode::Dfu)
        && (starting || ready)
        && context.identifying_ms < IDENTIFYING_MS
    {
        return S::Identifying;
    }
    if ready && row.device.is_none() && row.ecid.is_none() {
        // Debug USB can stay up even when a Mac is shut down.
        if row.debug_usb
            && row.usb == Some(Usb::Apple)
            && port
                .observed
                .is_some_and(|seen| seen.usb == iasis_protocol::Usb::Apple(AppleMode::Kis))
        {
            return S::WaitingForDevice;
        }
        if port.supply != iasis_protocol::Supply::Off
            && row.usb == Some(Usb::Absent)
            && row.link.is_none()
            && matches!(port.debug_actions, DebugActions::Listed(_))
        {
            return S::WaitingForUsb;
        }
    }
    if matches!(row.status, S::Finished { .. }) {
        return row.status;
    }
    match row.mode {
        Some(DeviceMode::Dfu | DeviceMode::PortDfu) => S::Dfu,
        Some(DeviceMode::Recovery) => S::Recovery,
        _ => S::Idle,
    }
}

/// The mode a port shows. Debug USB is shown apart from the mode, as `debug_usb`, and DFU
/// through it is DFU.
fn device_mode(mode: AppleMode) -> Option<DeviceMode> {
    Some(match mode {
        AppleMode::Dfu | AppleMode::KisDfu => DeviceMode::Dfu,
        AppleMode::PortDfu => DeviceMode::PortDfu,
        AppleMode::Recovery => DeviceMode::Recovery,
        AppleMode::Restore => DeviceMode::Restore,
        AppleMode::Booted => DeviceMode::Booted,
        AppleMode::Kis => return None,
    })
}

/// The job a run belongs to, from its first step.
pub(crate) fn job_kind(run: &OperationRun) -> JobKind {
    run.steps[0].kind.operation()
}

// An incomplete erase or installation takes precedence over subsequent setup.
fn primary(operations: &[api::OperationSummary]) -> usize {
    operations
        .iter()
        .position(|op| op.state != api::OperationState::Complete)
        .unwrap_or(0)
}

pub(crate) fn operations(
    run: &OperationRun,
    waiting_for_image: bool,
    unsaved: bool,
) -> Vec<api::OperationSummary> {
    let mut operations = run.operations();
    if waiting_for_image
        && let Some(operation) = operations
            .iter_mut()
            .find(|op| op.state == api::OperationState::Running)
    {
        operation.status = "Waiting for image".into();
    }
    if unsaved {
        let index = primary(&operations);
        if let Some(operation) = operations.get_mut(index) {
            operation.status.push_str(" (result not saved)");
        }
    }
    operations
}

pub(crate) fn describe_run(row: &mut PortView, run: &OperationRun, unsaved: bool) {
    row.operations = operations(run, row.awaiting.is_some(), unsaved);
    if run.finished() {
        let kind = row
            .operations
            .get(primary(&row.operations))
            .map_or_else(|| job_kind(run), |op| op.kind);
        row.status = api::PortStatus::Finished { kind };
    } else {
        let step = run
            .steps
            .iter()
            .find(|s| matches!(s.state, StepState::Active | StepState::Pending));
        row.status = if step.is_some_and(|s| s.restarting() && s.prompt.is_none()) {
            api::PortStatus::Restarting
        } else {
            api::PortStatus::Working {
                kind: step.map_or_else(|| job_kind(run), |s| s.kind.operation()),
                percent: step.and_then(|s| s.progress.as_ref().map(|p| p.percent)),
                finish_at: step.and_then(|s| s.estimated_completion_at),
            }
        };
    }
}

/// Allow CC debounce and the 500 ms discharge interval to finish. Starting can
/// already be driving VBUS, and WaitingPower has its own reason.
pub(crate) fn residual_vbus(port: &PortStatus, identifying_ms: u64) -> bool {
    port.state == PortState::Debouncing
        && identifying_ms >= 1000
        && port.orientation.is_some()
        && port.supply == iasis_protocol::Supply::Off
        && port.vbus_mv.is_some_and(|mv| mv >= 800)
}

/// Set the port's status and the device's kind. An Apple device that nothing names takes a
/// generic name only once it's no longer identifying: the hub reads debug actions about a
/// second before USB names the device.
pub(crate) fn present(row: &mut PortView, port: &PortStatus, context: &Context, unnamed: bool) {
    row.status = status(row, port, context);
    row.hint = if matches!(
        row.status,
        api::PortStatus::Identifying | api::PortStatus::Idle
    ) && context.supply != Supply::Off
        && residual_vbus(port, context.identifying_ms)
    {
        row.status = api::PortStatus::Idle;
        Some(api::Hint {
            title: "Residual VBUS".into(),
            detail: "The port is waiting for VBUS to fall below 0.8 V before turning on power."
                .into(),
        })
    } else {
        row.connection_hint(context.supply)
    };
    if row.status == api::PortStatus::Identifying {
        row.kind = None;
    } else if unnamed && row.device.is_none() {
        let mac = lists_mac_actions(port.debug_actions);
        row.device = Some(if mac { MAC } else { APPLE_DEVICE }.to_owned());
        row.kind = mac.then_some(DeviceKind::Mac);
    }
}

/// Only a Mac lists DFU through its debug actions without any action a Mac lacks.
fn lists_mac_actions(debug: DebugActions) -> bool {
    match debug {
        DebugActions::Listed(list) => {
            list.contains(&0x0803) && list.iter().all(|id| *id == 0 || MAC_ACTIONS.contains(id))
        }
        _ => false,
    }
}

/// Refine RestoreKit's family with the form factor shown in Apple's marketing name.
pub(crate) fn apple_kind(name: Option<&str>, model: Option<&str>) -> Option<DeviceKind> {
    use DeviceKind as K;
    fn classify(value: &str) -> Option<DeviceKind> {
        Some(match value {
            s if s.starts_with("MacBook") => K::MacBook,
            s if s.starts_with("Mac mini") || s.starts_with("Macmini") => K::MacMini,
            s if s.starts_with("Mac Studio") => K::MacStudio,
            s if s.starts_with("Mac Pro") || s.starts_with("MacPro") => K::MacPro,
            s if s.starts_with("iMac") => K::IMac,
            s if s.starts_with("HomePod mini") || s.starts_with("AudioAccessory5,") => {
                K::HomePodMini
            }
            s if s.starts_with("HomePod") => K::HomePod,
            s if s.starts_with("Apple TV") => K::AppleTv,
            s if s.starts_with("Apple Watch") => K::AppleWatch,
            s if s.starts_with("Apple Vision") => K::AppleVision,
            _ => match restorekit::device::kind(value) {
                "Mac" => K::Mac,
                "iPad" => K::IPad,
                "iPhone" => K::IPhone,
                "iPod" => K::IPod,
                "HomePod" => K::HomePod,
                "Apple TV" => K::AppleTv,
                "Apple Watch" => K::AppleWatch,
                "Apple Vision Pro" => K::AppleVision,
                _ => return None,
            },
        })
    }
    name.and_then(classify).or_else(|| model.and_then(classify))
}

pub(crate) fn describe_job(row: &mut PortView, job: &PortJob) -> Option<JobKind> {
    if !row.occupied || row.fault.is_some() {
        return None;
    }
    row.awaiting = job.download.as_ref().map(|download| download.image.clone());
    row.dfu = None;
    row.advance_setup = None;
    row.restart = false;
    row.restore = false;
    Some(job.status.kind)
}

/// Title each hub as clients show it, and name each port another hub is wired to after it.
/// Hubs that share a name, ignoring case, add the end of their serial, or all of it when that
/// isn't enough.
pub(crate) fn entitle(hubs: &mut [HubView]) {
    let base = |hub: &HubView| {
        if hub.name.is_empty() {
            IASIS.to_owned()
        } else {
            hub.name.clone()
        }
    };
    let bases: Vec<_> = hubs.iter().map(|hub| base(hub).to_lowercase()).collect();
    let tail = |serial: &str| serial[serial.len().saturating_sub(4)..].to_ascii_uppercase();
    let titles: Vec<_> = hubs
        .iter()
        .zip(&bases)
        .map(|(hub, key)| {
            let shared: Vec<_> = hubs
                .iter()
                .zip(&bases)
                .filter(|(other, other_key)| *other_key == key && other.serial != hub.serial)
                .map(|(other, _)| tail(&other.serial))
                .collect();
            if shared.is_empty() {
                base(hub)
            } else if shared.contains(&tail(&hub.serial)) {
                format!("{} · {}", base(hub), hub.serial.to_ascii_uppercase())
            } else {
                format!("{} · {}", base(hub), tail(&hub.serial))
            }
        })
        .collect();
    for (hub, title) in hubs.iter_mut().zip(&titles) {
        hub.title.clone_from(title);
    }
    let serials: Vec<_> = hubs.iter().map(|hub| hub.serial.clone()).collect();
    for port in hubs.iter_mut().flat_map(|hub| &mut hub.ports) {
        if let Some(child) = &port.downstream_hub
            && let Some(index) = serials.iter().position(|serial| serial == child)
        {
            port.device = Some(titles[index].clone());
        }
    }
}

/// Only current attachments contribute outcomes. History outlives the device that ran a job.
pub(crate) fn overall(hubs: &[HubView], updating: &[String], images: &api::Images) -> api::Overall {
    use api::PortStatus as S;

    let ports = || hubs.iter().flat_map(|hub| &hub.ports);
    if hubs.is_empty() && updating.is_empty() {
        api::Overall::Offline
    } else if hubs
        .iter()
        .any(|hub| hub.notice.is_some() || hub.shortage.is_some())
        || ports().any(|port| {
            port.fault.is_some()
                || match port.status {
                    S::Fault | S::DfuUnconfirmed | S::WaitingForPower => true,
                    S::Working { .. } => port.intervention().is_some(),
                    S::Finished {
                        kind: JobKind::Restore | JobKind::Revive,
                    } => port.operation().is_some_and(|op| {
                        matches!(
                            op.state,
                            api::OperationState::Failed | api::OperationState::Unconfirmed
                        )
                    }),
                    _ => false,
                }
        })
    {
        api::Overall::Attention
    } else if !updating.is_empty()
        || images.fetch.is_some()
        || ports().any(|port| {
            matches!(
                port.status,
                S::Working { .. } | S::WaitingForImage | S::Restarting | S::EnteringDfu
            )
        })
    {
        api::Overall::Busy
    } else {
        api::Overall::Ready
    }
}

pub fn port_usb(port: &PortStatus) -> Option<Usb> {
    Some(usb_class(port.observed?.usb))
}

fn usb_class(usb: iasis_protocol::Usb) -> Usb {
    match usb {
        iasis_protocol::Usb::Absent => Usb::Absent,
        iasis_protocol::Usb::Other => Usb::Other,
        iasis_protocol::Usb::Ambiguous => Usb::Ambiguous,
        iasis_protocol::Usb::Apple(_) => Usb::Apple,
    }
}

fn unbound_name(pid: u16) -> &'static str {
    if pid == restorekit::device::KIS_PID {
        "Apple Debug USB"
    } else {
        "Apple DFU"
    }
}

pub(crate) fn diagnostics(status: Status, snapshot: &Snapshot) -> Diagnostics {
    let ports = snapshot
        .ports
        .iter()
        .map(|slot| PortUsb {
            number: slot.port,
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
            dfu_refusal: dfu_refusal(slot.port, &status, snapshot),
        })
        .collect();
    Diagnostics {
        status,
        hub: snapshot.hub.clone(),
        upstream_mbps: snapshot.upstream_mbps,
        unmapped: snapshot.unmapped.clone(),
        ports,
    }
}

fn dfu_refusal(port: Port, status: &Status, snapshot: &Snapshot) -> Option<String> {
    dfu::assess(port, status, snapshot)
        .actions(&status.ports[port.index()], crate::native::mux::missing_for)
        .dfu
        .err()
}

fn usb_vendor(vid: u16) -> Option<String> {
    use usb_ids::FromId;
    usb_ids::Vendor::from_id(vid).map(|vendor| vendor.name().to_owned())
}

fn usb_link(device: &Device) -> UsbLink {
    use topology::Speed;
    match device.speed {
        Speed::Low | Speed::Full | Speed::High => UsbLink::Usb2,
        Speed::Super | Speed::SuperPlus => UsbLink::Usb3,
        Speed::Unknown => UsbLink::Usb,
    }
}

fn usb_identity(device: &Device) -> UsbIdentity {
    UsbIdentity {
        vendor: usb_vendor(device.vendor_id),
        vendor_id: device.vendor_id,
        product_id: device.product_id,
        product: device.product_name().map(str::to_owned),
    }
}

fn usb_device(device: &Device) -> UsbDevice {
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

pub(crate) fn port_mw(port: &PortStatus) -> Option<i32> {
    measured_mw(port.monitor_mv.map(u32::from), port.current_ua)
}

/// What the connectors deliver together, from the readings available.
fn output_mw(ports: &[PortView]) -> Option<i32> {
    let mut readings = ports.iter().filter_map(|port| port.measured_mw).peekable();
    readings.peek()?;
    Some(readings.sum())
}

/// Use the diagnostic sample for watts, voltage and current, including missing readings.
pub fn sample_power(hub: &mut HubView, status: &Status) {
    for row in &mut hub.ports {
        let port = Some(&status.ports[row.number.index()])
            .filter(|port| port.generation == row.generation);
        row.measured_ua = port.and_then(|port| port.current_ua);
        row.measured_mw = port.and_then(port_mw);
    }
    hub.measured_output_mw = output_mw(&hub.ports);
}

pub fn measured_mw(millivolts: Option<u32>, microamps: Option<i32>) -> Option<i32> {
    Some((i64::from(millivolts?) * i64::from(microamps?) / 1_000_000) as i32)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use api::{Operation, PortStatus as S};
    use iasis_protocol::{HardwareId, Observed, OperationPhase, OperationStatus};

    #[test]
    fn diagnostic_watts_follow_the_reading_and_attachment() {
        let mut status = Status {
            power_monitors: Some(Default::default()),
            ..Status::default()
        };
        status.ports[0].monitor_mv = Some(5000);
        status.ports[0].current_ua = Some(1_000_000);
        status.ports[1].monitor_mv = Some(9000);
        status.ports[1].current_ua = Some(500_000);
        let mut view = hub(1, &info(), &status);
        assert_eq!(view.ports[0].measured_mw, Some(5000));
        assert_eq!(view.measured_output_mw, Some(9500));
        for (current, watts) in [
            (Some(0), Some(0)),
            (None, None),
            (Some(-100_000), Some(-500)),
            (Some(400), Some(2)),
        ] {
            status.ports[0].current_ua = current;
            sample_power(&mut view, &status);
            assert_eq!(view.ports[0].measured_ua, current);
            assert_eq!(view.ports[0].measured_mw, watts);
            assert_eq!(view.measured_output_mw, Some(4500 + watts.unwrap_or(0)));
        }
        status.ports[0].generation += 1;
        sample_power(&mut view, &status);
        assert_eq!(view.ports[0].measured_mw, None);
        status.ports[1].monitor_mv = None;
        sample_power(&mut view, &status);
        assert_eq!(view.measured_output_mw, None);
    }

    pub(crate) fn info() -> Info {
        Info {
            protocol: iasis_protocol::VERSION,
            firmware: [0, 1, 0],
            build: iasis_protocol::Build([0; 20]),
            debug_assertions: false,
            name: iasis_protocol::Label::default(),
            hardware: HardwareId::V1_0_0,
        }
    }

    #[test]
    fn an_unavailable_store_keeps_live_identity_and_port_controls() {
        use crate::dfu::tests::{apple, snapshot, status};
        let mut usb = snapshot();
        let mut device = apple(AppleMode::Booted, 0x12a8, Some(42));
        device.apple.as_mut().unwrap().model = Some("iPad13,18".into());
        usb.ports[0].devices.push(device);
        let mut status = status();
        status.host = Some(iasis_protocol::HostSession {
            id: 1,
            restore_ready: false,
            internet_sharing: false,
            restore_remaining_secs: None,
        });
        status.ports[0].observed = Some(observe(&usb, Port::ALL[0]));
        status.ports[0].ecid = Some(42);
        status.ports[0].restore_access = iasis_protocol::RestoreAccess::EnterDfu;
        let host = Host {
            store: None,
            models: &Models::default(),
        };
        let mut overview = hub(1, &info(), &status);
        describe_devices(&mut overview, 1, &status, &usb, &host);
        let row = &overview.ports[0];
        assert_eq!(row.ecid.as_deref(), Some("000000000000002a"));
        assert!(row.dfu == Some(api::DfuAction::Enter) && row.restart);
        assert!(row.switchable && row.power_cycle);
        assert!(!row.restore && !overview.restores);
    }

    #[test]
    fn only_the_current_idle_dfu_attachment_can_be_skipped_in_a_batch() {
        use crate::dfu::tests::{apple, snapshot, status};
        let mut usb = snapshot();
        usb.ports[0]
            .devices
            .push(apple(AppleMode::Dfu, 0x1227, Some(42)));
        let mut status = status();
        let action = |status: &Status, usb: &Snapshot| {
            let mut overview = hub(1, &info(), status);
            describe_devices(
                &mut overview,
                1,
                status,
                usb,
                &Host {
                    store: None,
                    models: &Models::default(),
                },
            );
            overview.ports[0].dfu
        };
        status.ports[0].observed = Some(observe(&usb, Port::ALL[0]));
        assert_eq!(action(&status, &usb), Some(api::DfuAction::Complete));
        status.ports[0].pd_transition = true;
        assert_eq!(action(&status, &usb), None);
        status.ports[0].pd_transition = false;
        usb.ports[1]
            .devices
            .push(apple(AppleMode::Dfu, 0x1227, Some(42)));
        assert_eq!(action(&status, &usb), None);
        usb.ports[0].devices.clear();
        assert_eq!(action(&status, &usb), None);
    }

    #[test]
    fn windows_driver_provisioning_keeps_ports_visible_without_admitting_a_restore() {
        use crate::dfu::tests::{apple, snapshot, status};
        use crate::identity::AppleMode;
        use crate::images::tests::Shelf;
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
            Shelf::offline(),
            Default::default(),
        )
        .unwrap();
        let models = Models::open(dir.path().join("models.json"));
        let host = Host {
            store: Some(&store),
            models: &models,
        };
        let mut overview = hub(1, &info(), &status);
        describe_devices(&mut overview, 1, &status, &usb, &host);
        for i in 0..4 {
            let row = &overview.ports[i];
            assert_eq!(row.usb, Some(Usb::InterfaceUnavailable));
            assert!(
                row.ecid.is_none()
                    && row.mode.is_none()
                    && !row.restore
                    && row.dfu.is_none()
                    && !row.restart
            );
            let port = Port::ALL[i];
            assert_eq!(observe(&usb, port).identity(Some(42)), None);
            let assessment = dfu::assess(port, &status, &usb);
            let actions = assessment.actions(&status.ports[i], |_| None);
            assert!(actions.dfu.is_err() && actions.restore.is_err() && actions.restart.is_err());
        }
        // Windows publishes ordinary DFU before the three Debug USB drivers bind.
        let mut dfu = apple(AppleMode::Dfu, 0x1227, Some(77));
        dfu.topology = usb.ports[3].usb2.clone();
        usb.ports[3].devices.push(dfu);
        let usb = usb.with_pnp_ports(unbound);
        assert!(usb.ports[3].unbound.is_none());
        let ready = dfu::assess(Port::ALL[3], &status, &usb);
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
    fn power_distinguishes_a_usb_allowance_from_a_pd_contract() {
        use iasis_api::{PortPower, PowerAgreement};
        let mut port = PortStatus {
            state: PortState::Ready,
            supply: iasis_protocol::Supply::External,
            ..PortStatus::default()
        };
        // The port has a reservation before VBUS starts.
        port.reserved_mw = 4720;
        assert_eq!(port.power(), None);
        port.type_c_ma = 3_000;
        assert_eq!(
            port.power(),
            Some(PortPower {
                agreement: PowerAgreement::TypeC,
                millivolts: 5_000,
                milliamps: 3_000
            })
        );
        let reading = |port: &PortStatus| {
            port.power()
                .map(|power| crate::text::words::power(power, false))
        };
        assert_eq!(reading(&port).as_deref(), Some("USB-C 3A"));
        port.supply = iasis_protocol::Supply::HostPresence;
        port.contract_mv = 5_000;
        assert_eq!(port.power(), None);
        port.supply = iasis_protocol::Supply::External;
        port.contract_mv = 20_000;
        port.contract_ma = 780;
        assert_eq!(reading(&port).as_deref(), Some("PD 20V 780mA (15.6W)"));
        assert_eq!(
            port.power(),
            Some(PortPower {
                agreement: PowerAgreement::Pd,
                millivolts: 20_000,
                milliamps: 780
            })
        );
        port.state = PortState::Unattached;
        assert_eq!(port.power(), None);
    }

    #[test]
    fn a_supply_reports_its_setpoint_whatever_is_connected() {
        use iasis_protocol::{PowerPolicy, Setpoint, Supply};
        let mut status = Status::default();
        let port = &mut status.ports[0];
        port.enabled = true;
        port.power_policy = PowerPolicy::Supply(Setpoint {
            millivolts: 12_000,
            milliamps: 1500,
        });
        let shown = |status: &Status| {
            let row = &hub(1, &info(), status).ports[0];
            let context = Context {
                identifying_ms: 0,
                uptime_ms: 0,
                restarting: false,
                job: None,
                supply: api::Supply::External,
            };
            let power = row
                .power
                .map(|power| crate::text::words::power(power, false));
            (super::status(row, &status.ports[0], &context), power)
        };
        status.ports[0].state = PortState::WaitingPower;
        assert_eq!(shown(&status), (S::WaitingForPower, None));
        let port = &mut status.ports[0];
        port.state = PortState::Supplying;
        port.supply = Supply::External;
        (port.contract_mv, port.contract_ma) = (12_000, 1500);
        let power = Some("12V 1.5A limit".to_owned());
        use api::SupplyVoltage::*;
        for (mv, voltage) in [
            (Some(12_000), AtSetpoint),
            (Some(11_000), Below),
            (Some(13_000), Above),
            (None, Unavailable),
        ] {
            status.ports[0].vbus_ok = voltage == AtSetpoint;
            status.ports[0].vbus_mv = mv;
            assert_eq!(shown(&status), (S::Supplying { voltage }, power.clone()));
        }
    }

    #[test]
    fn the_hub_input_does_not_identify_each_ports_feed() {
        let mut status = Status {
            supply: iasis_protocol::Supply::External,
            ..Status::default()
        };
        status.ports[0].supply = iasis_protocol::Supply::HostPresence;
        status.ports[1].supply = iasis_protocol::Supply::External;
        let view = hub(1, &info(), &status);
        assert_eq!(view.supply, Supply::External);
        assert_eq!(view.ports[0].feed, Supply::Host);
        assert_eq!(view.ports[1].feed, Supply::External);
        assert_eq!(view.ports[2].feed, Supply::Off);
    }

    #[test]
    fn a_hub_reports_its_supply_and_host_power() {
        let profile = |millivolts, milliamps| SupplyProfile {
            millivolts,
            milliamps,
        };
        let mut status = Status {
            supply: iasis_protocol::Supply::External,
            // 5 V 3 A, a 3.3-21 V 5 A PPS profile, then 20 V 5 A.
            input_pdos: [0x0801_912c, 0xc1a4_2164, 0x0006_41f4, 0, 0, 0, 0],
            input_requested_mv: 20_000,
            // The cable carries 3 A.
            ch224_current_50ma: Some(60),
            power_monitors: Some(iasis_protocol::PowerMonitors {
                brick_input_mv: Some(20_100),
                brick_input_ua: Some(2_000_000),
                ..Default::default()
            }),
            host_allowance_ma: 3000,
            ..Status::default()
        };
        let view = hub(1, &info(), &status);
        assert_eq!(
            view.supply_profiles,
            [profile(5000, 3000), profile(20_000, 5000)]
        );
        assert_eq!(view.supply_profile, Some(profile(20_000, 3000)));
        assert_eq!(view.measured_input_mw, Some(40_200));
        assert_eq!(view.host_allowance_ma, Some(3000));
        assert_eq!(view.host_limit_ma, None);
        status.supply = iasis_protocol::Supply::HostPresence;
        assert_eq!(hub(1, &info(), &status).supply_profile, None);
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
            restarting: false,
            job: None,
            supply: Supply::Host,
        }
    }

    #[test]
    fn a_new_attachment_identifies_from_cc_until_usb_resolves_or_times_out() {
        use api::PortStatus as S;

        let mut board = Status::default();
        board.ports[0].enabled = true;
        let mut observe = |state, age| {
            board.ports[0].state = state;
            board.ports[0].orientation =
                (state != PortState::Unattached).then_some(iasis_protocol::Orientation::Cc1);
            let row = &hub(1, &info(), &board).ports[0];
            status(row, &board.ports[0], &context(age))
        };
        assert_eq!(observe(PortState::Unattached, 30_000), S::Empty);
        for state in [PortState::Debouncing, PortState::Starting] {
            assert_eq!(observe(state, 0), S::Identifying);
            assert_eq!(observe(state, IDENTIFYING_MS), S::Idle);
        }
        assert_eq!(observe(PortState::WaitingPower, 0), S::WaitingForPower);
        assert_eq!(observe(PortState::Ready, 0), S::Identifying);
        assert_eq!(observe(PortState::Contract, IDENTIFYING_MS), S::Idle);
    }

    #[test]
    fn debug_usb_reports_a_macs_identity_only_once_its_ecid_is_read() {
        use crate::dfu::tests::{apple, snapshot, status};
        use crate::topology::{Companion, Speed};
        use restorekit::device::KIS_PID;

        let sample = |usb: &Snapshot, ecid| {
            let mut status = status();
            let port = &mut status.ports[0];
            port.observed = Some(observe(usb, Port::ALL[0]));
            port.ecid = ecid;
            let host = Host {
                store: None,
                models: &Models::default(),
            };
            let mut overview = hub(1, &info(), &status);
            describe_devices(&mut overview, 1, &status, usb, &host);
            overview.ports.remove(0)
        };
        let mut usb = snapshot();
        usb.ports[0]
            .devices
            .push(apple(AppleMode::Kis, KIS_PID, None));
        let row = sample(&usb, None);
        assert!(row.debug_usb && row.mode.is_none() && row.ecid.is_none());

        // The running Mac can arrive through the tunnel or directly on SuperSpeed.
        for (model, link) in [("Mac17,5", UsbLink::Usb2), ("Mac15,12", UsbLink::Usb3)] {
            let mut mac = apple(AppleMode::Booted, 0x1905, Some(42));
            mac.apple.as_mut().unwrap().model = Some(model.into());
            mac.serial_number = Some("MAC".into());
            if link == UsbLink::Usb2 {
                mac.topology.port_chain.push(1);
            } else {
                let Companion::Mapped { topology } = &usb.ports[0].superspeed else {
                    unreachable!()
                };
                mac.topology = topology.clone();
                mac.speed = Speed::Super;
            }
            usb.ports[0].devices.push(mac);
            let row = sample(&usb, Some(42));
            assert!(row.debug_usb);
            assert_eq!(row.model.as_deref(), Some(model));
            assert_eq!(row.ecid.as_deref(), Some("000000000000002a"));
            usb.ports[0].devices.pop();
        }

        usb.ports[0].devices[0] = apple(AppleMode::KisDfu, KIS_PID, Some(42));
        let row = sample(&usb, Some(42));
        assert!(row.debug_usb);
        assert_eq!(row.mode, Some(DeviceMode::Dfu));
        assert_eq!(row.ecid.as_deref(), Some("000000000000002a"));
    }

    #[test]
    fn an_unidentified_setup_result_stays_with_its_attachment_and_a_restore_follows_its_ecid() {
        use crate::{identity::TargetTracker, job::Run};
        use iasis_api::Target;
        let mut status = Status::default();
        status.ports[0].state = PortState::Ready;
        status.ports[0].generation = 3;
        let run = Run::setup(
            1,
            Target {
                port: Port::ALL[0],
                generation: 3,
                ecid: None,
            },
            &api::SetupOptions::default(),
            Default::default(),
        );
        run.fail(&anyhow::anyhow!("Missing device identity"));
        let mut row = hub(1, &info(), &status).ports.remove(0);
        assert!(run.visible(&row, false).is_some());
        row.generation += 1;
        assert!(run.visible(&row, false).is_none());
        let tracker = TargetTracker {
            hub_serial: 1,
            port: Port::ALL[0],
            ecid: 42,
        };
        let run = Run::restore(&tracker, 3, Operation::Restore, None, Default::default());
        assert!(run.visible(&row, true).is_none());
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
        status.ports[0].enabled = true;
        status.ports[0].generation = 8;
        let job = PortJob {
            generation: 8,
            download: Some(crate::host::Download {
                image: "iPad.ipsw".into(),
                percent: 10,
            }),
            status: OperationStatus {
                kind: JobKind::Revive,
                phase: OperationPhase::Preparing,
                ecid: 42,
                progress: 0,
            },
        };
        let mut view = hub(1, &info(), &status);
        let seen = |ecid| Observed {
            usb: iasis_protocol::Usb::Apple(iasis_protocol::AppleMode::Booted),
            ecid,
        };
        let mut slot = crate::job::PortSlot::default();
        slot.worker = Some(job);
        assert!(slot.worker_on(9, seen(None)).is_none());
        assert!(slot.worker_on(8, seen(Some(77))).is_none());
        assert!(view.ports[0].awaiting.is_none());
        let described = describe_job(&mut view.ports[0], slot.worker_on(8, seen(None)).unwrap());
        assert_eq!(described, Some(JobKind::Revive));
        let row = &mut view.ports[0];
        assert_eq!(row.awaiting.as_deref(), Some("iPad.ipsw"));
        let working = Context {
            job: described,
            ..context(IDENTIFYING_MS)
        };
        assert_eq!(
            super::status(row, &status.ports[0], &working),
            S::WaitingForImage
        );
        row.awaiting = None;
        assert_eq!(
            super::status(row, &status.ports[0], &working),
            S::Working {
                kind: JobKind::Revive,
                percent: None,
                finish_at: None
            }
        );
    }

    #[test]
    fn a_finished_run_shows_its_outcome_until_the_device_continues() {
        use iasis_api::{OperationRun, OperationStep, StepKind};
        let mut status = Status::default();
        status.ports[0].state = PortState::Ready;
        status.ports[0].enabled = true;
        let mut row = hub(1, &info(), &status).ports.remove(0);
        let step = |kind, state| OperationStep {
            kind,
            state,
            installed_at: None,
            erase: None,
            system: None,
            language: None,
            prompt: None,
            progress: None,
            estimated_completion_at: None,
            error: None,
        };
        let mut run = OperationRun {
            ecid: None,
            steps: vec![
                step(StepKind::Restore, StepState::Complete),
                step(StepKind::SetRegion, StepState::Failed),
            ],
        };
        describe_run(&mut row, &run, true);
        assert!(row.operation().unwrap().status.contains("result not saved"));
        let port = &status.ports[0];
        let quiet = context(IDENTIFYING_MS);
        assert_eq!(
            super::status(&row, port, &quiet),
            S::Finished {
                kind: JobKind::AdvanceSetup
            }
        );
        run.steps[1].state = StepState::OnDevice;
        describe_run(&mut row, &run, false);
        assert_eq!(row.operations[0].state, api::OperationState::Complete);
        assert_eq!(row.operations[1].state, api::OperationState::Intervention);
        assert!(matches!(
            super::status(&row, port, &quiet),
            S::Finished {
                kind: JobKind::AdvanceSetup
            }
        ));
        run.steps[0].erase = Some(api::EraseVerdict::Unconfirmed);
        run.steps[1].state = StepState::Complete;
        describe_run(&mut row, &run, false);
        assert_eq!(
            row.operation().unwrap().state,
            api::OperationState::Unconfirmed
        );
        assert_eq!(row.operation().unwrap().kind, JobKind::Restore);
        run.steps[1].state = StepState::Active;
        describe_run(&mut row, &run, false);
        assert_eq!(
            super::status(&row, port, &quiet),
            S::Working {
                kind: JobKind::AdvanceSetup,
                percent: None,
                finish_at: None
            }
        );
    }

    #[test]
    fn a_pd_partner_and_its_cable_come_from_their_own_replies() {
        let mut status = crate::dfu::tests::status();
        status.ports[0].pd_identity = Some([0x17ef, 0, 0xa513_0912]);
        status.ports[0].cable = Some(CableMarker::Identity([3 << 27, 0, 0, 0x42]));
        status.ports[1].cable = Some(CableMarker::Silent);
        let ports = hub(1, &info(), &status).ports;
        let partner = ports[0].pd_partner.as_ref().unwrap();
        assert_eq!(partner.vendor.as_deref(), Some("Lenovo"));
        assert_eq!((partner.vendor_id, partner.product_id), (0x17ef, 0xa513));
        let cable = ports[0].cable.as_ref().unwrap();
        assert_eq!(cable.milliamps, Some(5000));
        assert_eq!(cable.usb.as_deref(), Some("10 Gb/s (Gen 2)"));
        assert_eq!(ports[1].cable, None);
    }

    #[test]
    fn a_direct_usb_device_can_outlive_port_power_and_cc() {
        let mut usb = crate::dfu::tests::snapshot();
        let connector = &mut usb.ports[1];
        connector.devices.push(Device {
            topology: connector.usb2.clone(),
            vendor_id: 0x0483,
            product_id: 0x5750,
            product: Some("ATORCH DL24 V1.1.0".into()),
            serial_number: Some("TEST42".into()),
            speed: topology::Speed::Full,
            apple: None,
            attachment: Default::default(),
            info: None,
        });
        let show = |usb: &Snapshot, enabled, link| {
            let mut status = Status::default();
            let port = PortStatus {
                enabled,
                state: if enabled {
                    PortState::Unattached
                } else {
                    PortState::Disabled
                },
                link,
                vbus_mv: Some(3081),
                ..PortStatus::default()
            };
            status.ports[1] = port;
            let mut view = hub(1, &info(), &status);
            let host = Host {
                store: None,
                models: &Models::default(),
            };
            let unnamed = describe_devices(&mut view, 1, &status, usb, &host);
            present(&mut view.ports[1], &port, &context(30_000), unnamed[1]);
            let mut state = api::State {
                hubs: vec![view],
                ..Default::default()
            };
            api::display::fill(&mut state);
            state.hubs[0].ports.remove(1)
        };
        for link in [None, Some(Link::Down), Some(Link::Usb2), Some(Link::Usb3)] {
            let row = show(&usb, true, link);
            assert_eq!(row.status, S::Idle);
            assert!(!row.occupied && row.hint.is_none() && row.power.is_none());
            assert_eq!(row.usb, Some(Usb::Other));
            assert_eq!(row.serial.as_deref(), Some("TEST42"));
            assert_eq!(row.display.name.unwrap().text, "ATORCH DL24 V1.1.0");
            assert_eq!(row.display.link.unwrap().help, "USB 2 (12 Mb/s)");
            assert!(row.display.power.is_none() && row.display.status.is_none());
            let details = row.display.details;
            assert_eq!(
                details
                    .connection
                    .iter()
                    .map(|f| f.label.as_str())
                    .collect::<Vec<_>>(),
                ["Port", "USB Link", "CC"]
            );
            assert_eq!(details.connection[2].value, "Unattached");
            assert_eq!(details.power.len(), 1);
            assert_eq!(details.power[0].live, Some(api::display::Reading::Voltage));
        }
        let off = show(&usb, false, None);
        assert_eq!(off.status, S::Off);
        assert!(off.display.name.is_some() && off.display.link.is_some());
        assert!(crate::text::commands(&off).is_empty());

        // The hub can still report the old link after the host has removed the device.
        usb.ports[1].devices.clear();
        let gone = show(&usb, true, Some(Link::Usb2));
        assert_eq!(gone.status, S::Empty);
        assert!(gone.device.is_none() && gone.link.is_none() && gone.usb_device.is_none());
    }

    #[test]
    fn residual_vbus_only_explains_a_stalled_start_after_cc_attach() {
        let show = |state, mv, age| {
            let mut board = Status::default();
            let port = PortStatus {
                enabled: true,
                state,
                orientation: Some(iasis_protocol::Orientation::Cc2),
                vbus_mv: mv,
                ..PortStatus::default()
            };
            board.ports[0] = port;
            let mut row = hub(1, &info(), &board).ports.remove(0);
            present(&mut row, &port, &context(age), false);
            row
        };
        let stalled = show(PortState::Debouncing, Some(2270), 82_000);
        assert_eq!(stalled.hint.unwrap().title, "Residual VBUS");
        assert_eq!(show(PortState::Debouncing, Some(800), 1000).status, S::Idle);
        assert_eq!(
            show(PortState::Debouncing, Some(2270), 400).status,
            S::Identifying
        );
        for mv in [None, Some(799)] {
            assert!(show(PortState::Debouncing, mv, 2000).hint.is_none());
        }
        assert!(show(PortState::Starting, Some(2270), 2000).hint.is_none());
        assert_eq!(
            show(PortState::WaitingPower, Some(2270), 2000).status,
            S::WaitingForPower
        );
    }

    #[test]
    fn a_manual_supply_can_carry_usb_data_without_a_restore_target() {
        use crate::dfu::tests::{apple, snapshot, status};
        let mut usb = snapshot();
        let mut serial = apple(AppleMode::Booted, 0x7523, None);
        serial.vendor_id = 0x1a86;
        serial.apple = None;
        serial.product = Some("USB Serial".into());
        serial.speed = topology::Speed::Full;
        usb.ports[0].devices.push(serial);
        let mut status = status();
        status.ports[0] = PortStatus {
            state: PortState::Supplying,
            enabled: true,
            link: Some(Link::Usb2),
            power_policy: iasis_protocol::PowerPolicy::Supply(iasis_protocol::Setpoint {
                millivolts: 4900,
                milliamps: 1000,
            }),
            ..PortStatus::default()
        };
        let host = Host {
            store: None,
            models: &Models::default(),
        };
        let show = |status: &Status, usb: &Snapshot| {
            let mut view = hub(1, &info(), status);
            describe_devices(&mut view, 1, status, usb, &host);
            view.ports.remove(0)
        };
        let row = show(&status, &usb);
        assert_eq!(row.link_mbps, Some(12));
        assert_eq!(row.device.as_deref(), Some("USB Serial"));
        assert_eq!(
            row.usb_device.unwrap().product.as_deref(),
            Some("USB Serial")
        );
        assert!(row.ecid.is_none() && row.dfu.is_none() && !row.restore && !row.restart);

        status.ports[0].link = Some(Link::Down);
        assert_eq!(show(&status, &usb).link_mbps, Some(12));
        status.ports[0].link = Some(Link::Usb2);
        usb.ports[0].devices[0].topology.port_chain.push(2);
        assert!(show(&status, &usb).usb_device.is_none());

        usb.ports[0].devices = vec![apple(AppleMode::Dfu, 0x1227, Some(42))];
        let actions = dfu::assess(Port::ALL[0], &status, &usb).actions(&status.ports[0], |_| None);
        assert_eq!(actions.restore.unwrap_err(), "power supply active");
        assert!(actions.dfu.is_err() && actions.restart.is_err());
        for state in [
            PortState::Supplying,
            PortState::Unattached,
            PortState::Disabled,
        ] {
            if state != PortState::Supplying {
                status.ports[0] = PortStatus {
                    state,
                    enabled: state != PortState::Disabled,
                    ..Default::default()
                };
            }
            let row = show(&status, &usb);
            assert!(row.has_usb() && row.ecid.is_none() && row.mode.is_none());
            assert!(crate::text::commands(&row).is_empty() && row.dfu.is_none());
        }
    }

    #[test]
    fn usb_product_strings_do_not_establish_apple_identity() {
        use crate::dfu::tests::{apple, snapshot, status};
        let mut usb = snapshot();
        let mut device = apple(AppleMode::Booted, 0x201c, None);
        device.vendor_id = 0x17ef;
        device.apple = None;
        usb.ports[0].devices.push(device);
        let mut status = status();
        status.ports[0].observed = Some(observe(&usb, Port::ALL[0]));
        let host = Host {
            store: None,
            models: &Models::default(),
        };
        for name in [
            "Iasis",
            "MacroPad",
            "MacBook Stand",
            "iPhone Cable",
            "Lenovo TB-X306F",
        ] {
            usb.ports[0].devices[0].product = Some(name.into());
            let mut overview = hub(1, &info(), &status);
            let unnamed = describe_devices(&mut overview, 1, &status, &usb, &host);
            let row = &mut overview.ports[0];
            present(row, &status.ports[0], &context(IDENTIFYING_MS), unnamed[0]);
            assert_eq!(
                (row.kind, row.mode, row.downstream_hub.as_ref()),
                (None, None, None)
            );
            assert!(!row.restore && row.dfu.is_none());
        }
        assert!(diagnostics(status, &usb).ports[0].dfu_refusal.is_some());
    }

    #[test]
    fn a_mixed_hub_shows_its_own_identity_without_selecting_a_child() {
        use crate::dfu::tests::{apple, snapshot, status};
        let mut usb = snapshot();
        let mut adapter = apple(AppleMode::Booted, 0x1234, None);
        adapter.vendor_id = 0x1234;
        adapter.apple = None;
        adapter.product = Some("Desk Hub".into());
        adapter.serial_number = Some("HUB42".into());
        let mut keyboard = adapter.clone();
        keyboard.topology.port_chain.push(1);
        keyboard.product = Some("USB Keyboard".into());
        let mut ipad = apple(AppleMode::Dfu, 0x1227, Some(42));
        ipad.topology.port_chain.push(2);
        ipad.product = Some("iPad".into());
        usb.ports[0].devices = vec![adapter, keyboard, ipad];

        let mut status = status();
        let seen = observe(&usb, Port::ALL[0]);
        assert_eq!(seen.usb, iasis_protocol::Usb::Ambiguous);
        assert!(usb.target(Port::ALL[0]).is_none());
        status.ports[0].observed = Some(seen);
        let host = Host {
            store: None,
            models: &Models::default(),
        };
        let mut view = hub(1, &info(), &status);
        describe_devices(&mut view, 1, &status, &usb, &host);
        let row = &view.ports[0];
        assert_eq!(row.downstream_hub, None);
        assert_eq!(
            (row.kind, row.ecid.as_ref()),
            (Some(DeviceKind::UsbHub), None)
        );
        assert!(!row.restore && row.dfu.is_none() && !row.restart && row.advance_setup.is_none());
        let names = |devices: &[UsbIdentity]| -> Vec<_> {
            devices
                .iter()
                .filter_map(|usb| usb.product.clone())
                .collect()
        };
        assert_eq!(names(row.usb_device.as_slice()), ["Desk Hub"]);
        assert_eq!(names(&row.connected_devices), ["USB Keyboard", "iPad"]);
        assert_eq!(diagnostics(status, &usb).ports[0].devices.len(), 3);

        status.ports[0] = PortStatus {
            enabled: true,
            state: PortState::Unattached,
            ..Default::default()
        };
        let mut view = hub(1, &info(), &status);
        describe_devices(&mut view, 1, &status, &usb, &host);
        let row = &view.ports[0];
        assert_eq!(row.device.as_deref(), Some("Desk Hub"));
        assert_eq!(names(&row.connected_devices), ["USB Keyboard", "iPad"]);
        assert!(row.ecid.is_none() && crate::text::commands(row).is_empty());
    }

    #[test]
    fn hubs_that_share_a_name_have_distinct_titles() {
        let named = |serial: &str, name: &str| HubView {
            name: name.into(),
            ..HubView::unreadable(serial.into(), String::new())
        };
        let mut hubs = vec![
            named("80000000a515000f", "Bench"),
            named("a0000000a5150010", "bench"),
            named("b0000000a5150010", "Bench"),
            named("c0000000a5150011", ""),
            named("d0000000a5150012", "Cart"),
        ];
        entitle(&mut hubs);
        let titles: std::collections::HashSet<_> = hubs.iter().map(|hub| &hub.title).collect();
        assert_eq!(titles.len(), hubs.len());
        assert_eq!(hubs[0].title, "Bench · 000F");
        assert_eq!(hubs[1].title, "bench · A0000000A5150010");
        assert_eq!(hubs[1].serial, "a0000000a5150010");
        assert_eq!(hubs[4].title, "Cart");
    }

    #[test]
    fn a_downstream_hub_has_port_controls_but_no_apple_device_actions() {
        use crate::dfu::tests::{snapshot, status};
        use crate::topology::Speed;
        let mut usb = snapshot();
        let port = &mut usb.ports[4];
        let function = |topology: &crate::Topology, (vendor_id, product_id), speed| Device {
            topology: topology.clone(),
            vendor_id,
            product_id,
            serial_number: None,
            product: None,
            speed,
            apple: None,
            attachment: Default::default(),
            info: None,
        };
        let crate::topology::Companion::Mapped {
            topology: superspeed,
        } = &port.superspeed
        else {
            unreachable!()
        };
        let mut management = port.usb2.clone();
        management.port_chain.push(6);
        port.devices = vec![
            function(&port.usb2, (0x0424, 0x4206), Speed::High),
            function(superspeed, (0x0424, 0x7206), Speed::SuperPlus),
            Device {
                product: Some("Iasis".into()),
                serial_number: Some("a0e012192cdfdb67".into()),
                ..function(&management, (0x1209, 0x0001), Speed::Full)
            },
        ];
        let mut status = status();
        status.host = Some(iasis_protocol::HostSession {
            id: 1,
            restore_ready: false,
            internet_sharing: false,
            restore_remaining_secs: None,
        });
        status.ports[4] = iasis_protocol::PortStatus {
            debug_actions: DebugActions::default(),
            link: Some(Link::Usb3),
            observed: Some(observe(&usb, Port::ALL[4])),
            ..status.ports[0]
        };
        let host = Host {
            store: None,
            models: &Models::default(),
        };
        let mut upstream = hub(1, &info(), &status);
        describe_devices(&mut upstream, 1, &status, &usb, &host);
        let row = &upstream.ports[4];
        assert_eq!(row.kind, Some(DeviceKind::Iasis));
        assert_eq!(row.downstream_hub.as_deref(), Some("A0E012192CDFDB67"));
        assert!(row.switchable && row.power_cycle);
        assert!(row.ecid.is_none() && !row.restore && row.dfu.is_none() && !row.restart);
    }

    #[test]
    fn a_fault_or_an_unsuccessful_erase_calls_for_attention() {
        use api::OperationState::*;
        use iasis_api::{Images, Overall};
        let mut status = Status::default();
        status.ports[0].enabled = true;
        let mut hubs = vec![hub(1, &info(), &status)];
        let images = Images::default();
        assert_eq!(overall(&[], &[], &images), Overall::Offline);
        assert_ne!(overall(&hubs, &[], &images), Overall::Attention);
        hubs[0].ports[1].fault = Some("Port fault".into());
        assert_eq!(overall(&hubs, &[], &images), Overall::Attention);
        hubs[0].ports[1].fault = None;
        for (state, expected) in [(Failed, true), (Unconfirmed, true), (Complete, false)] {
            let port = &mut hubs[0].ports[1];
            port.status = S::Finished {
                kind: JobKind::Restore,
            };
            port.operations = vec![api::OperationSummary {
                kind: JobKind::Restore,
                state,
                status: String::new(),
                detail: None,
            }];
            assert_eq!(overall(&hubs, &[], &images) == Overall::Attention, expected);
        }
    }
}
