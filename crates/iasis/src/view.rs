//! Combine firmware status, host USB observations and job state for clients.

use iasis_api::{
    self as api, AppleMode, AppleUsb, DeviceKind, DeviceMode, Diagnostics, HubView, JobKind,
    OperationRun, Pool, PortPower, PortUsb, PortView, PowerAgreement, StepKind, StepState, Supply,
    Usb, UsbDevice, UsbLink,
};
use iasis_protocol::{
    DebugActions, Info, Link, Observed, PORT_COUNT, Port, PortAction, PortState, PortStatus, Status,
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

pub fn hub(serial: u64, info: &Info, status: &Status) -> HubView {
    let restore = status.restore_mask();
    let (firmware, update) = crate::update::offer(info.firmware, &info.build, false);
    HubView {
        serial: format!("{serial:016x}"),
        name: status.settings.name.as_str().to_owned(),
        title: String::new(),
        session: status.host.map(|host| host.id),
        firmware,
        update,
        upstream_mbps: None,
        supply: match status.supply {
            iasis_protocol::Supply::Brick => Supply::Brick,
            iasis_protocol::Supply::HostPresence => Supply::Host,
            iasis_protocol::Supply::Off => Supply::Off,
        },
        shortage: shortage(status),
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
                    number: port,
                    generation: state.generation,
                    enabled: state.enabled,
                    occupied: state.occupied(),
                    status: api::PortStatus::Empty,
                    device: None,
                    kind: None,
                    downstream_hub: None,
                    model: None,
                    serial: None,
                    system: None,
                    ecid: state.ecid.map(|id| format!("{id:016x}")),
                    usb: port_usb(state),
                    mode: state.observed.and_then(|seen| match seen.usb {
                        iasis_protocol::Usb::Apple(mode) => device_mode(mode),
                        _ => None,
                    }),
                    light: status.light(port),
                    link: match state.link.filter(|_| state.occupied()) {
                        Some(Link::Usb2) => Some(UsbLink::Usb2),
                        Some(Link::Usb3) => Some(UsbLink::Usb3),
                        _ => None,
                    },
                    link_mbps: None,
                    debug_usb: false,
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
                    job: None,
                    awaiting: None,
                    run: None,
                    needs: None,
                }
            })
            .into(),
        notice: None,
    }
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
                && !status.brick_input_fault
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
    for (port, row) in Port::ALL.into_iter().zip(&mut view.ports) {
        let slot = &status.ports[port.index()];
        let actions = dfu::assess(serial, port, status, snapshot, None)
            .actions(slot, crate::native::mux::missing_for);
        row.restore &= host.store.is_some() && actions.restore.is_ok();
        row.dfu = actions.dfu.is_ok();
        row.reboot = actions.reboot.is_ok();
        if !row.occupied {
            continue;
        }
        row.debug_usb = snapshot.ports[port.index()].debug_usb();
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
        if ecid.and_then(|id| host.models.restore_issue(id)).is_some() {
            row.restore = false;
        }
        if agreed {
            row.needs = actions.needs.map(|prerequisite| prerequisite.id);
        }
        let connector = &snapshot.ports[port.index()];
        let live = connector.target().filter(|_| agreed);
        let hub = if agreed && !row.debug_usb {
            connector.direct_hub()
        } else {
            None
        };
        let attached = live.or(hub);
        if row.link.is_none() && agreed && seen.usb != iasis_protocol::Usb::Absent {
            use crate::topology::Speed;
            row.link = Some(match attached.map(|device| device.speed) {
                Some(Speed::Low | Speed::Full | Speed::High) => UsbLink::Usb2,
                Some(Speed::Super | Speed::SuperPlus) => UsbLink::Usb3,
                _ => UsbLink::Usb,
            });
        }
        // The hub reports only the USB generation. The host knows the rate.
        if let (Some(link), Some(device)) = (row.link, attached)
            && (link == UsbLink::Usb3) == crate::topology::is_superspeed(device.speed)
        {
            row.link_mbps = crate::topology::mbps(device.speed);
        }
        if let Some(child) = connector.hub().filter(|&id| id != serial) {
            row.downstream_hub = Some(format!("{child:016x}"));
            row.serial.clone_from(&row.downstream_hub);
            row.kind = Some(DeviceKind::Iasis);
            row.device = Some(IASIS.into());
            continue;
        }
        if let Some(hub) = hub {
            row.device = Some(hub.product_name().unwrap_or("USB Hub").into());
            row.serial = hub.hardware_serial().map(str::to_owned);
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

pub(crate) struct Context {
    pub identifying_ms: u64,
    pub uptime_ms: u64,
    pub busy: bool,
    pub restarting: bool,
    pub job: Option<JobKind>,
    /// The hub reports [`api::Shortage::NoPower`], so the hub, not the port, waits for power.
    pub unpowered: bool,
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
    let working = context.busy || context.job.is_some();
    if !working && let Some(request) = port.request {
        return match request.action {
            PortAction::Reboot => S::Restarting,
            _ if request.pending(context.uptime_ms) => S::EnteringDfu,
            _ => S::DfuUnconfirmed,
        };
    }
    if context.restarting {
        return S::Restarting;
    }
    if !row.occupied {
        return S::Empty;
    }
    if port.state == PortState::WaitingPower && !context.unpowered {
        return S::WaitingForPower;
    }
    if working && row.run.as_ref().is_none_or(|run| !run.finished()) {
        return working_on(row, context.job);
    }
    // Moving the cable starts a new attachment, so it comes before unlocking on this one.
    if port.dfu_on_another_port() {
        return S::NotDfuPort;
    }
    let unnamed =
        row.device.is_none() && matches!(port.state, PortState::Ready | PortState::Contract);
    if unnamed && context.identifying_ms < IDENTIFYING_MS && row.mode != Some(DeviceMode::Dfu) {
        return S::Identifying;
    }
    if unnamed && row.ecid.is_none() {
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
    if let Some(run) = row.run.as_ref().filter(|run| run.finished()) {
        if run
            .steps
            .iter()
            .any(|step| step.state == StepState::OnDevice)
        {
            return S::ContinueOnDevice;
        }
        if let Some(outcome) = run.outcome() {
            return S::Finished {
                kind: job_kind(run),
                outcome,
            };
        }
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
    match run.steps.first().map(|step| step.kind) {
        Some(StepKind::Restore) => JobKind::Restore,
        Some(StepKind::Revive) => JobKind::Revive,
        _ => JobKind::AdvanceSetup,
    }
}

/// The step under way, from the run when the port shows one.
fn working_on(row: &PortView, job: Option<JobKind>) -> api::PortStatus {
    let step = row.run.as_ref().and_then(|run| {
        run.steps
            .iter()
            .find(|step| matches!(step.state, StepState::Active | StepState::Pending))
    });
    api::PortStatus::Working {
        step: step.map_or(
            match job {
                Some(JobKind::Revive) => StepKind::Revive,
                Some(JobKind::AdvanceSetup) => StepKind::CheckSetup,
                _ => StepKind::Restore,
            },
            |step| step.kind,
        ),
        percent: step.and_then(|step| Some(step.progress.as_ref()?.percent)),
        finish_at: step.and_then(|step| step.estimated_completion_at),
    }
}

/// Set the port's status and the device's kind. An Apple device that nothing names takes a
/// generic name only once it's no longer identifying: the hub reads debug actions about a
/// second before USB names the device.
pub(crate) fn present(row: &mut PortView, port: &PortStatus, context: &Context, unnamed: bool) {
    row.status = status(row, port, context);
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

pub(crate) fn catalog_model(device: crate::images::Device) -> api::CatalogModel {
    api::CatalogModel {
        kind: apple_kind(Some(&device.name), Some(&device.identifier)),
        identifier: device.identifier,
        name: device.name,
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

/// The hub's job on this port, if it's for the device there now.
pub(crate) fn describe_job(
    row: &mut PortView,
    job: &PortJob,
    generation: u32,
    seen: Observed,
) -> Option<JobKind> {
    if !crate::job::same_target(job.generation, generation, seen, job.status.ecid)
        || !row.occupied
        || row.fault.is_some()
    {
        return None;
    }
    row.awaiting = job.download.as_ref().map(|download| download.image.clone());
    row.dfu = false;
    row.advance_setup = None;
    row.reboot = false;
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
    let tail = |serial: &str| serial[serial.len().saturating_sub(4)..].to_owned();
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
                format!("{} · {}", base(hub), hub.serial)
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
                    S::Fault | S::DfuUnconfirmed | S::ContinueOnDevice => true,
                    S::Finished { outcome, .. } => outcome != api::Outcome::Succeeded,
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
            ) || port.run.as_ref().is_some_and(|run| !run.finished())
        })
    {
        api::Overall::Busy
    } else {
        api::Overall::Ready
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
            assessment: dfu_assessment(serial, slot.port, &status, snapshot),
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

fn dfu_assessment(serial: u64, port: Port, status: &Status, snapshot: &Snapshot) -> Option<String> {
    let assessment = dfu::assess(serial, port, status, snapshot, None);
    if assessment.signal == dfu::Signal::DifferentDevice {
        return None;
    }
    let actions = assessment.actions(&status.ports[port.index()], crate::native::mux::missing_for);
    Some(match actions.needs {
        Some(needs) => format!("{} {}", assessment.describe(), needs.reason),
        None => assessment.describe(),
    })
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
            agreement: PowerAgreement::Pd,
            millivolts: port.contract_mv,
            milliamps: port.contract_ma,
        });
    }
    (port.type_c_ma > 0).then_some(PortPower {
        agreement: PowerAgreement::TypeC,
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
    use api::{Operation, PortStatus as S};
    use iasis_protocol::{Observed, OperationPhase, OperationStatus};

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
    fn an_unavailable_store_keeps_live_identity_and_port_controls() {
        use crate::dfu::tests::{apple, snapshot, status};
        let mut usb = snapshot();
        let mut device = apple(AppleMode::Booted, 0x12a8, Some(42));
        device.apple.as_mut().unwrap().model = Some("iPad13,18".into());
        usb.ports[0].devices.push(device);
        let mut status = status();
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
        assert_eq!(row.model.as_deref(), Some("iPad13,18"));
        assert_eq!(row.device.as_deref(), Some("iPad (10th gen, WiFi)"));
        assert!(row.dfu && row.reboot);
        assert!(!row.restore && !overview.restores);
    }

    #[test]
    fn an_apple_name_does_not_require_a_downloadable_image() {
        let t2 = DeviceModel::of(None, Some((0x8012, 0x0c)));
        let name = t2.name(None).unwrap();
        assert!(name.starts_with("MacBook Pro"));
        assert_eq!(apple_kind(Some(&name), None), Some(DeviceKind::MacBook));
        let unknown = DeviceModel::of(Some("iPad99,99"), None);
        assert_eq!(unknown.name(None).as_deref(), Some("iPad99,99"));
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
            store: Some(&store),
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
    fn the_host_limit_lasts_while_any_attached_port_shares_it() {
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
        assert_eq!(shortage(&status), None);
        // The flag clears once the hub switches a port off, but the limit still applies.
        status.host_power_short = true;
        assert_eq!(shortage(&status), Some(api::Shortage::Limit));
        status.host_power_short = false;
        status.host_limiter_fault = true;
        assert_eq!(shortage(&status), Some(api::Shortage::Limit));

        status.supply = Supply::Brick;
        for port in &mut status.ports[1..] {
            port.supply = Supply::Brick;
        }
        assert_eq!(shortage(&status), Some(api::Shortage::Limit));
        status.ports[0].supply = Supply::Brick;
        assert_eq!(shortage(&status), None);
    }

    #[test]
    fn without_power_for_any_port_the_hub_waits_and_its_ports_show_what_is_attached() {
        use iasis_protocol::{Hue, Orientation};
        let mut status = Status {
            upstream_orientation: Some(Orientation::Cc2),
            ..Status::default()
        };
        status.ports[0].enabled = true;
        status.ports[0].state = PortState::WaitingPower;
        assert_eq!(hub(1, &info(), &status).shortage, None);
        status.ports[0].orientation = Some(Orientation::Cc1);
        let view = hub(1, &info(), &status);
        assert_eq!(view.shortage, Some(api::Shortage::NoPower));
        let row = &view.ports[0];
        assert!(row.occupied && row.fault.is_none() && row.light.hue == Hue::Amber);
        let unpowered = Context {
            unpowered: true,
            ..context(IDENTIFYING_MS)
        };
        assert_eq!(super::status(row, &status.ports[0], &unpowered), S::Idle);
        status.supply = iasis_protocol::Supply::Brick;
        assert_eq!(hub(1, &info(), &status).shortage, None);
    }

    #[test]
    fn a_port_short_of_host_power_waits_while_the_hub_reports_the_limit() {
        use iasis_protocol::{Orientation, Supply};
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
        assert_eq!(view.shortage, Some(api::Shortage::Limit));
        let waiting = super::status(&view.ports[0], &status.ports[0], &context(IDENTIFYING_MS));
        assert_eq!(waiting, S::WaitingForPower);
        // A supply that's already connected is too small instead.
        status.supply = Supply::Brick;
        assert_eq!(hub(1, &info(), &status).shortage, None);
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
                agreement: PowerAgreement::TypeC,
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
                agreement: PowerAgreement::Pd,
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
            job: None,
            unpowered: false,
        }
    }

    #[test]
    fn discovery_ends_with_a_name_a_fault_or_a_silent_attachment() {
        let mut status = Status::default();
        status.ports[0].state = PortState::Ready;
        status.ports[0].enabled = true;
        let port = &status.ports[0];
        let mut row = hub(1, &info(), &status).ports.remove(0);
        assert_eq!(super::status(&row, port, &context(0)), S::Identifying);
        row.link = Some(UsbLink::Usb3);
        assert_eq!(super::status(&row, port, &context(4_000)), S::Identifying);
        assert_eq!(super::status(&row, port, &context(12_000)), S::Idle);
        row.device = Some("MacBook Air".into());
        assert_eq!(super::status(&row, port, &context(2_000)), S::Idle);
        row.device = None;
        row.fault = Some("Protection tripped".into());
        assert_eq!(super::status(&row, port, &context(100)), S::Fault);
    }

    #[test]
    fn an_apple_device_takes_the_generic_name_once_identification_ends() {
        let mut status = Status::default();
        status.ports[0].state = PortState::Ready;
        status.ports[0].enabled = true;
        let port = &status.ports[0];
        let mut row = hub(1, &info(), &status).ports.remove(0);
        present(&mut row, port, &context(2_000), true);
        assert_eq!((row.status, row.device.as_deref()), (S::Identifying, None));
        present(&mut row, port, &context(IDENTIFYING_MS), true);
        assert_eq!(
            (row.status, row.device.as_deref()),
            (S::Idle, Some(APPLE_DEVICE))
        );
        assert_eq!(row.kind, None);
        row.device = None;
        present(&mut row, port, &context(IDENTIFYING_MS), false);
        assert_eq!(row.device, None);
    }

    #[test]
    fn debug_usb_alone_waits_for_the_device_after_the_identification_window() {
        use crate::dfu::tests::{apple, snapshot, status};
        use crate::topology::{Companion, Speed};
        use restorekit::device::KIS_PID;

        let sample = |usb: &Snapshot, ecid, ms| {
            let mut status = status();
            let port = &mut status.ports[0];
            port.observed = Some(observe(usb, Port::ALL[0]));
            port.ecid = ecid;
            // A locked M3 and a sleeping Neo report the same actions.
            port.debug_actions = DebugActions::Listed([
                0x4606, 0x0606, 0x0206, 0x0306, 0x0106, 0x0105, 0x0303, 0x0803, 0x0809, 0x0103, 0,
                0,
            ]);
            let host = Host {
                store: None,
                models: &Models::default(),
            };
            let mut overview = hub(1, &info(), &status);
            let unnamed = describe_devices(&mut overview, 1, &status, usb, &host);
            let mut row = overview.ports.remove(0);
            present(&mut row, &status.ports[0], &context(ms), unnamed[0]);
            row
        };
        let mut usb = snapshot();
        usb.ports[0]
            .devices
            .push(apple(AppleMode::Kis, KIS_PID, None));
        let row = sample(&usb, None, IDENTIFYING_MS - 1);
        assert_eq!(
            (row.status, row.device, row.kind),
            (S::Identifying, None, None)
        );
        for ms in [IDENTIFYING_MS, 1_800_000] {
            let row = sample(&usb, None, ms);
            assert_eq!(
                (row.status, row.device.as_deref(), row.kind),
                (S::WaitingForDevice, Some(MAC), Some(DeviceKind::Mac))
            );
            assert!(row.debug_usb && row.mode.is_none());
            assert_eq!(row.link_mbps, Some(480));
        }
        assert_eq!(sample(&usb, Some(42), IDENTIFYING_MS).status, S::Idle);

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
            let row = sample(&usb, Some(42), 0);
            assert!(row.debug_usb);
            assert_eq!((row.status, row.link), (S::Idle, Some(link)));
            assert_eq!(row.model.as_deref(), Some(model));
            assert_eq!(row.ecid.as_deref(), Some("000000000000002a"));
            usb.ports[0].devices.pop();
        }

        usb.ports[0].devices[0] = apple(AppleMode::KisDfu, KIS_PID, Some(42));
        let row = sample(&usb, Some(42), 0);
        assert!(row.debug_usb);
        assert_eq!((row.status, row.mode), (S::Dfu, Some(DeviceMode::Dfu)));
        assert_eq!(row.kind, Some(DeviceKind::Mac));
    }

    #[test]
    fn a_silent_apple_target_can_restore_while_waiting_for_usb() {
        let mut status = Status::default();
        status.ports[0].state = PortState::Ready;
        status.ports[0].enabled = true;
        status.ports[0].supply = iasis_protocol::Supply::Brick;
        let mut row = hub(1, &info(), &status).ports.remove(0);
        row.usb = Some(Usb::Absent);
        row.dfu = true;
        row.restore = true;
        let waiting = context(IDENTIFYING_MS);
        assert_eq!(super::status(&row, &status.ports[0], &waiting), S::Idle);
        status.ports[0].debug_actions = DebugActions::Listed([0; iasis_protocol::MAX_ACTIONS]);
        let port = &status.ports[0];
        assert_eq!(
            super::status(&row, port, &context(IDENTIFYING_MS - 1)),
            S::Identifying
        );
        assert_eq!(super::status(&row, port, &waiting), S::WaitingForUsb);
        assert!(row.dfu && row.restore);

        row.usb = None; // The hub and the host have not agreed on the new enumeration.
        assert_eq!(super::status(&row, port, &waiting), S::Idle);
        row.usb = Some(Usb::Apple);
        assert_eq!(super::status(&row, port, &waiting), S::Idle);
        row.usb = Some(Usb::Absent);
        row.ecid = Some("000000000000002a".into());
        assert_eq!(super::status(&row, port, &waiting), S::Idle);
    }

    #[test]
    fn a_locked_mac_moves_to_its_dfu_port_before_it_is_unlocked() {
        let mut status = Status::default();
        status.ports[0].state = PortState::Contract;
        status.ports[0].enabled = true;
        status.ports[0].supply = iasis_protocol::Supply::Brick;
        let mut row = hub(1, &info(), &status).ports.remove(0);
        row.usb = Some(Usb::Absent);
        // An M5 Air and a MacBook Neo both list these on their other port.
        let mut list = [0; iasis_protocol::MAX_ACTIONS];
        list[..7].copy_from_slice(&[0x4606, 0x0106, 0x0105, 0x0303, 0x0803, 0x0809, 0x0103]);
        status.ports[0].debug_actions = DebugActions::Listed(list);
        for identifying_ms in [0, IDENTIFYING_MS] {
            assert_eq!(
                super::status(&row, &status.ports[0], &context(identifying_ms)),
                S::NotDfuPort
            );
        }
        let mut unlocked = row.clone();
        unlocked.usb = Some(Usb::Apple);
        assert_eq!(
            super::status(&unlocked, &status.ports[0], &context(0)),
            S::NotDfuPort
        );

        list[7] = iasis_protocol::DFU_USB;
        status.ports[0].debug_actions = DebugActions::Listed(list);
        assert_eq!(
            super::status(&row, &status.ports[0], &context(IDENTIFYING_MS)),
            S::WaitingForUsb
        );
        // Nothing names a locked Mac, but its debug actions show what it is.
        present(&mut row, &status.ports[0], &context(IDENTIFYING_MS), true);
        assert_eq!(
            (row.device.as_deref(), row.kind),
            (Some(MAC), Some(DeviceKind::Mac))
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
            super::status(&row, &status.ports[0], &quiet),
            S::EnteringDfu
        );
        assert_eq!(
            super::status(
                &row,
                &status.ports[0],
                &Context {
                    uptime_ms: iasis_protocol::REQUEST_MS,
                    ..quiet
                }
            ),
            S::DfuUnconfirmed
        );
        assert_eq!(
            super::status(&row, &status.ports[0], &busy),
            S::Working {
                step: StepKind::Restore,
                percent: None,
                finish_at: None
            }
        );
        status.ports[0].state = PortState::WaitingPower;
        assert_eq!(
            super::status(&row, &status.ports[0], &busy),
            S::WaitingForPower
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
        assert_eq!(super::status(&row, port, &quiet), S::NotDfuPort);
        assert_eq!(
            super::status(
                &row,
                port,
                &Context {
                    restarting: true,
                    ..quiet
                }
            ),
            S::Restarting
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
        assert!(describe_job(&mut view.ports[0], &job, 9, seen(None)).is_none());
        assert!(describe_job(&mut view.ports[0], &job, 8, seen(Some(77))).is_none());
        assert!(view.ports[0].awaiting.is_none());
        let described = describe_job(&mut view.ports[0], &job, 8, seen(None));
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
                step: StepKind::Revive,
                percent: None,
                finish_at: None
            }
        );
    }

    #[test]
    fn a_finished_run_shows_its_outcome_until_the_device_continues() {
        use iasis_api::{OperationRun, OperationStep, Outcome};
        let mut status = Status::default();
        status.ports[0].state = PortState::Ready;
        status.ports[0].enabled = true;
        let mut row = hub(1, &info(), &status).ports.remove(0);
        let step = |kind, state| OperationStep {
            kind,
            state,
            erase: None,
            system: None,
            language: None,
            prompt: None,
            progress: None,
            estimated_completion_at: None,
            error: None,
        };
        row.run = Some(OperationRun {
            ecid: None,
            steps: vec![
                step(StepKind::Restore, StepState::Complete),
                step(StepKind::SetRegion, StepState::Failed),
            ],
        });
        let port = &status.ports[0];
        let quiet = context(IDENTIFYING_MS);
        assert_eq!(
            super::status(&row, port, &quiet),
            S::Finished {
                kind: JobKind::Restore,
                outcome: Outcome::Partial
            }
        );
        row.run.as_mut().unwrap().steps[1].state = StepState::OnDevice;
        assert_eq!(super::status(&row, port, &quiet), S::ContinueOnDevice);
        row.run.as_mut().unwrap().steps[1].state = StepState::Active;
        assert_eq!(
            super::status(
                &row,
                port,
                &Context {
                    busy: true,
                    ..quiet
                }
            ),
            S::Working {
                step: StepKind::SetRegion,
                percent: None,
                finish_at: None
            }
        );
    }

    #[test]
    fn usb_product_strings_do_not_establish_apple_identity() {
        use crate::dfu::tests::{apple, snapshot, status};
        let mut usb = snapshot();
        let mut device = apple(AppleMode::Booted, 0x201c, None);
        device.vendor_id = 0x17ef;
        device.apple = None;
        device.serial_number = Some("  ABC123 ".into());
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
            assert_eq!(row.device.as_deref(), Some(name));
            assert_eq!(row.serial.as_deref(), Some("ABC123"));
            assert_eq!(row.downstream_hub, None);
            assert_eq!(row.kind, None);
        }
        assert_eq!(diagnostics(1, status, &usb).ports[0].assessment, None);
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
        assert_eq!(row.device.as_deref(), Some("Desk Hub"));
        assert_eq!(row.serial.as_deref(), Some("HUB42"));
        assert_eq!(row.link_mbps, Some(480));
        assert_eq!(row.downstream_hub, None);
        assert_eq!((row.kind, row.ecid.as_ref()), (None, None));
        assert!(!row.restore && !row.dfu && !row.reboot && row.advance_setup.is_none());
        assert_eq!(diagnostics(1, status, &usb).ports[0].devices.len(), 3);
    }

    #[test]
    fn a_device_kind_follows_its_name_then_its_model() {
        assert_eq!(
            apple_kind(Some("MacBook Air (M1, 2020)"), None),
            Some(DeviceKind::MacBook)
        );
        let model = catalog_model(crate::images::Device {
            identifier: "Mac16,10".into(),
            name: "Mac mini (2024)".into(),
            hardware: Vec::new(),
        });
        assert_eq!(model.kind, Some(DeviceKind::MacMini));
        assert_eq!(
            apple_kind(Some("Apple Device"), Some("iPad13,18")),
            Some(DeviceKind::IPad)
        );
        assert_eq!(
            apple_kind(None, Some("AudioAccessory5,1")),
            Some(DeviceKind::HomePodMini)
        );
        assert_eq!(apple_kind(None, Some("Mac17,3")), Some(DeviceKind::Mac));
        assert_eq!(apple_kind(Some("USB Keyboard"), None), None);
    }

    #[test]
    fn only_a_mac_lists_no_debug_action_beyond_a_macs() {
        let listed = |ids: &[u16]| {
            let mut list = [0; iasis_protocol::MAX_ACTIONS];
            list[..ids.len()].copy_from_slice(ids);
            DebugActions::Listed(list)
        };
        let mac = [0x4606, 0x0106, 0x0105, 0x0303, 0x0803, 0x0809, 0x0103];
        assert!(lists_mac_actions(listed(&mac)));
        assert!(!lists_mac_actions(listed(&[0x0803, 0x030a])));
        assert!(!lists_mac_actions(listed(&[0x0106, 0x0105])));
        assert!(!lists_mac_actions(DebugActions::default()));
    }

    #[test]
    fn hubs_that_share_a_name_add_their_serial() {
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
        let titles: Vec<_> = hubs.iter().map(|hub| hub.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Bench · 000f",
                "bench · a0000000a5150010",
                "Bench · b0000000a5150010",
                "Iasis",
                "Cart"
            ]
        );
    }

    #[test]
    fn a_hub_on_a_port_takes_its_title() {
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
        let unnamed = describe_devices(&mut upstream, 1, &status, &usb, &host);
        present(
            &mut upstream.ports[4],
            &status.ports[4],
            &context(0),
            unnamed[4],
        );
        let downstream = HubView {
            name: "Display Hub".into(),
            ..HubView::unreadable("a0e012192cdfdb67".into(), String::new())
        };
        let mut hubs = [upstream, downstream];
        entitle(&mut hubs);

        let row = &hubs[0].ports[4];
        assert_eq!(row.status, S::Idle);
        assert_eq!(
            (row.device.as_deref(), row.kind, row.serial.as_deref()),
            (
                Some("Display Hub"),
                Some(DeviceKind::Iasis),
                Some("a0e012192cdfdb67")
            )
        );
        assert_eq!((row.usb, row.link_mbps), (Some(Usb::Other), Some(10_000)));
        assert!(!row.restore && !row.dfu && !row.reboot);
        assert_eq!(row.downstream_hub.as_deref(), Some("a0e012192cdfdb67"));

        hubs[0].ports[4].kind = None;
        hubs[0].ports[0].device = Some("Iasis".into());
        hubs[0].ports[0].kind = Some(DeviceKind::Iasis);
        hubs[0].ports[0].serial = Some(hubs[1].serial.clone());
        hubs[1].name = "Cart".into();
        entitle(&mut hubs);
        assert_eq!(hubs[0].ports[4].device.as_deref(), Some("Cart"));
        assert_eq!(hubs[0].ports[0].device.as_deref(), Some("Iasis"));
    }

    #[test]
    fn attention_comes_before_work_in_the_overall_state() {
        use iasis_api::{Images, Overall};
        let mut status = Status::default();
        status.ports[0].enabled = true;
        let mut hubs = vec![hub(1, &info(), &status)];
        let images = Images::default();
        assert_eq!(overall(&[], &[], &images), Overall::Offline);
        assert_eq!(overall(&[], &["1".into()], &images), Overall::Busy);
        assert_eq!(overall(&hubs, &[], &images), Overall::Ready);
        hubs[0].ports[0].light.pulse = true;
        hubs[0].ports[0].light.hue = iasis_protocol::Hue::Red;
        assert_eq!(overall(&hubs, &[], &images), Overall::Ready);
        hubs[0].ports[0].light.pulse = false;
        hubs[0].ports[0].light.hue = iasis_protocol::Hue::Green;
        hubs[0].ports[0].status = S::EnteringDfu;
        assert_eq!(overall(&hubs, &[], &images), Overall::Busy);
        hubs[0].ports[1].fault = Some("Port fault".into());
        assert_eq!(overall(&hubs, &[], &images), Overall::Attention);
        hubs[0].ports[1].fault = None;
        for status in [S::ContinueOnDevice, S::DfuUnconfirmed] {
            hubs[0].ports[1].status = status;
            assert_eq!(overall(&hubs, &[], &images), Overall::Attention);
        }
        for outcome in [
            api::Outcome::Failed,
            api::Outcome::Partial,
            api::Outcome::Unconfirmed,
        ] {
            hubs[0].ports[1].status = S::Finished {
                kind: JobKind::Restore,
                outcome,
            };
            assert_eq!(overall(&hubs, &[], &images), Overall::Attention);
        }
        hubs[0].ports[1].status = S::Finished {
            kind: JobKind::Restore,
            outcome: api::Outcome::Succeeded,
        };
        assert_eq!(overall(&hubs, &[], &images), Overall::Busy);
        hubs[0].ports[0].status = S::Idle;
        assert_eq!(overall(&hubs, &[], &images), Overall::Ready);
        hubs[0].notice = Some("The hub declined the restore request".into());
        assert_eq!(overall(&hubs, &[], &images), Overall::Attention);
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
