//! One host session reports USB identities and restore jobs to a hub. Periodic reports renew
//! the lease even when no device has changed.

#[cfg(target_os = "linux")]
mod kis;

use std::{
    hash::{BuildHasher, RandomState},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use iasis_api::StepKind;
use iasis_protocol::{
    AppleMode, CommandError, CommandResult, DEBUG_USB, DFU_USB, DebugActions, HostControl,
    HostReport, HostSession, IDENTIFY_MS, Observed, OperationPhase, OperationStatus, PORT_COUNT,
    PolicyChange, Port, PortAction, PortCommand, PortReport, PortState, PortStatus, RestoreAccess,
    RestoreSelection, Status, Usb,
};
use nusb::transfer::TransferError;

use crate::{
    Error, Events, Hub, STALLED, dfu, history,
    identity::{AppleDevice, models::Models, observe},
    inventory::Inventory,
    job::{PortSlot, PortSlots},
    logging::hub_port,
    post_restore::SetupRead,
    topology::{self, Attachment, Functions, Snapshot, UsbDevice},
    watch::Watch,
};

/// Leave room for 2 missed reports before the lease expires.
const HEARTBEAT: Duration = Duration::from_secs(1);
const REPORT_GAP: Duration = Duration::from_millis(100);
/// Poll measurements as well as changes that missed their interrupt.
const HEALTH: Duration = Duration::from_secs(1);
const COALESCE: Duration = Duration::from_millis(20);
/// Read the hub's log at most this often, however fast its status changes.
const LOG_GAP: Duration = Duration::from_millis(100);
/// Abandon a persistently unreachable session before its lease expires.
const UNREACHABLE: Duration = Duration::from_secs(2);
const PLACE_RETRY: Duration = Duration::from_secs(1);
const AGREE: Duration = Duration::from_millis(250);
const IDENTIFY_INTERVAL: Duration = Duration::from_secs(2);
const TRUSTED_INTERVAL: Duration = Duration::from_secs(15);
/// The Neo relies on Debug USB for identification. Match its action list narrowly, though other
/// Macs list the same actions. Mapping Debug USB on an iPad hides its normal USB interface until
/// power is cycled.
const DEBUG_USB_ONLY: [u16; 10] = [
    DEBUG_USB, DFU_USB, 0x0206, 0x0306, 0x0106, 0x0105, 0x0303, 0x0803, 0x0809, 0x0103,
];

/// Port jobs and image downloads survive a lost hub session.
pub(crate) struct Work {
    pub hub: u64,
    pub ports: PortSlots,
    /// Keep each port's command IDs in order even across USB sessions.
    commands: [Mutex<()>; PORT_COUNT],
    unreported: AtomicBool,
    changes: Arc<Watch>,
    taken: [AtomicBool; PORT_COUNT],
    #[cfg(target_os = "linux")]
    tunnelled: [AtomicBool; PORT_COUNT],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommandKind {
    Exclusive,
    SetSupply,
    Disable,
}

impl CommandKind {
    fn set(self, slot: &mut PortSlot, active: bool) {
        match self {
            Self::SetSupply => slot.setting_supply = active,
            Self::Exclusive | Self::Disable => slot.command = active,
        }
    }
}

pub(crate) struct CommandPort {
    kind: CommandKind,
    pub work: Arc<Work>,
    pub port: Port,
}

impl Drop for CommandPort {
    fn drop(&mut self) {
        self.kind.set(
            &mut self.work.ports.lock().unwrap()[self.port.index()],
            false,
        );
        self.work.changes.changed();
    }
}

pub(crate) struct Taken {
    work: Arc<Work>,
    port: Port,
}

impl Drop for Taken {
    fn drop(&mut self) {
        self.work.taken[self.port.index()].store(false, Ordering::SeqCst);
    }
}

#[cfg(target_os = "linux")]
pub(crate) struct Tunnelled {
    work: Arc<Work>,
    port: Port,
}

#[cfg(target_os = "linux")]
impl Drop for Tunnelled {
    fn drop(&mut self) {
        self.work.tunnelled[self.port.index()].store(false, Ordering::SeqCst);
    }
}

impl Work {
    pub(crate) fn new(hub: u64, changes: Arc<Watch>) -> Self {
        Self {
            hub,
            ports: PortSlots::default(),
            commands: Default::default(),
            unreported: AtomicBool::new(false),
            changes,
            taken: Default::default(),
            #[cfg(target_os = "linux")]
            tunnelled: Default::default(),
        }
    }

    pub(crate) fn reserve_command(self: &Arc<Self>, port: Port) -> Result<CommandPort> {
        self.reserve(port, CommandKind::Exclusive)
    }

    pub(crate) fn reserve(self: &Arc<Self>, port: Port, kind: CommandKind) -> Result<CommandPort> {
        let mut slots = self.ports.lock().unwrap();
        let slot = &mut slots[port.index()];
        slot.require_available(port, kind)?;
        kind.set(slot, true);
        drop(slots);
        self.changes.changed();
        Ok(CommandPort {
            kind,
            work: self.clone(),
            port,
        })
    }

    /// Wait for the tunnel to close before the restore worker takes the device. The lease
    /// covers worker retries.
    pub(crate) fn take(self: &Arc<Self>, port: Port) -> Result<Taken> {
        self.taken[port.index()].store(true, Ordering::SeqCst);
        let held = Taken {
            work: self.clone(),
            port,
        };
        #[cfg(target_os = "linux")]
        {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !self.job_has_device(port) {
                if Instant::now() >= deadline {
                    bail!(
                        "{}: the Debug USB tunnel still has the device",
                        hub_port(self.hub, port)
                    );
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
        Ok(held)
    }

    /// A request stops the tunnel. Identification must also wait for its last read.
    #[cfg(target_os = "linux")]
    fn job_has_device(&self, port: Port) -> bool {
        self.taken(port) && !self.tunnelled[port.index()].load(Ordering::SeqCst)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn taken(&self, port: Port) -> bool {
        self.taken[port.index()].load(Ordering::SeqCst)
    }

    /// Publish the tunnel claim before checking for a job. The job uses the same ordering so
    /// at least one side observes the other.
    #[cfg(target_os = "linux")]
    pub(crate) fn tunnel(self: &Arc<Self>, port: Port) -> Option<Tunnelled> {
        // A new attachment's thread can start before its predecessor has stopped.
        if self.tunnelled[port.index()].swap(true, Ordering::SeqCst) {
            return None;
        }
        let held = Tunnelled {
            work: self.clone(),
            port,
        };
        (!self.taken(port)).then_some(held)
    }

    pub(crate) fn restore_reported(
        &self,
        link: Option<&Link>,
        port: Port,
        ecid: u64,
        generation: u32,
        after: restorekit::PostRestoreAction,
    ) {
        // The USB return can reach the host before the worker reports success.
        let view = link.map(|link| link.shared.view.lock().unwrap());
        let mut ports = self.ports.lock().unwrap();
        let slot = &mut ports[port.index()];
        let now = Instant::now();
        slot.reported(ecid, generation, after, now);
        if let Some((status, snapshot)) = view.as_ref().and_then(|view| view.sample.as_ref()) {
            slot.observe(port, &status.ports[port.index()], snapshot, now);
        }
    }

    pub(crate) fn signalled(&self, port: Port, ecid: u64, generation: u32) {
        self.ports.lock().unwrap()[port.index()].signalled(ecid, generation, Instant::now());
    }

    pub(crate) fn job(&self, run: &crate::job::PortWork, job: Option<PortJob>) {
        let mut slots = self.ports.lock().unwrap();
        let slot = &mut slots[run.port.index()];
        if slot
            .run
            .as_ref()
            .is_some_and(|owner| Arc::ptr_eq(owner, run))
            && slot.worker != job
        {
            slot.worker = job;
            drop(slots);
            self.report_changed();
        }
    }

    fn restoring(&self) -> [bool; PORT_COUNT] {
        self.ports.lock().unwrap().each_ref().map(|slot| {
            slot.worker
                .as_ref()
                .is_some_and(|job| job.status.phase == OperationPhase::Running)
        })
    }

    fn restore_remaining_secs(&self, now: DateTime<Utc>) -> Option<u32> {
        let ports = self.ports.lock().unwrap();
        let estimates = ports.iter().filter_map(|port| {
            port.run
                .as_ref()?
                .snapshot()
                .active_restore()
                .map(|step| step.estimated_completion_at)
        });
        iasis_api::restore_remaining_secs(estimates, now)
    }

    fn report_changed(&self) {
        self.unreported.store(true, Ordering::Relaxed);
        self.changes.changed();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PortJob {
    pub generation: u32,
    pub status: OperationStatus,
    pub download: Option<Download>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Download {
    pub image: String,
    pub percent: u8,
}

pub type Seen = [Option<(u32, Observed)>; PORT_COUNT];

pub(crate) fn contradicts_target(seen: Observed, ecid: Option<u64>) -> bool {
    matches!(seen.usb, Usb::Other | Usb::Ambiguous)
        || seen
            .identity(None)
            .zip(ecid)
            .is_some_and(|(seen, known)| seen != known)
}

#[cfg(unix)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Medium {
    /// A physical device's IOKit registry entry or Linux attachment ID.
    Usb(u64),
    #[cfg(target_os = "linux")]
    Tunnel(Arc<crate::tunnel::Session>),
}

/// Debounce USB observations for [`AGREE`]. A hub can report reattachment before the OS stops
/// listing the previous USB mode.
#[derive(Default)]
struct Observer {
    last: Seen,
    since: [Option<Instant>; PORT_COUNT],
    /// Hub uptime at power-up or when identification last restarted.
    identify_from_ms: [u64; PORT_COUNT],
    stable: Seen,
}

impl Observer {
    fn sample(&mut self, status: &Status, snapshot: &Snapshot, at: Instant) -> Seen {
        for port in Port::ALL {
            let index = port.index();
            let state = &status.ports[index];
            let now = matches!(state.state, PortState::Ready | PortState::Contract)
                .then(|| (state.generation, observe(snapshot, port)));
            if now.map(|(generation, _)| generation)
                != self.last[index].map(|(generation, _)| generation)
            {
                self.stable[index] = None;
                self.identify_from_ms[index] = status.uptime_ms;
            }
            // Residual VBUS can keep an attachment waiting before USB discovery starts.
            if matches!(state.state, PortState::Debouncing | PortState::Starting) {
                let age = (status.uptime_ms as u32).wrapping_sub(state.attached_ms);
                self.identify_from_ms[index] = status.uptime_ms.saturating_sub(u64::from(age));
            }
            if now != self.last[index] {
                if self.stable[index].is_some()
                    && now != self.stable[index]
                    && let Some((_, seen)) = now
                    && seen.usb != Usb::Absent
                {
                    // USB appearing after an unlock can drop out before it comes back.
                    self.identify_from_ms[index] = status.uptime_ms;
                    let known =
                        self.stable[index].and_then(|(_, settled)| settled.identity(state.ecid));
                    if contradicts_target(seen, known) {
                        self.stable[index] = None;
                    }
                }
                self.last[index] = now;
                self.since[index] = Some(at);
            } else if now != self.stable[index]
                && self.since[index].is_some_and(|since| at.duration_since(since) >= AGREE)
            {
                if self.stable[index].is_some()
                    && now.is_some_and(|(_, seen)| seen.usb == Usb::Absent)
                {
                    self.identify_from_ms[index] = status.uptime_ms;
                }
                self.stable[index] = now;
            }
        }
        self.stable
    }

    fn settles_at(&self) -> Option<Instant> {
        (0..PORT_COUNT)
            .filter(|index| self.last[*index] != self.stable[*index])
            .filter_map(|index| self.since[index])
            .map(|since| since + AGREE)
            .min()
    }
}

/// Debug USB can reappear before the restarting Mac identifies itself. Keep the
/// target's name with the spinner, without granting the new attachment its ECID.
fn restarting_target(
    row: &mut iasis_api::PortView,
    state: &PortStatus,
    seen: Observed,
    target: Option<u64>,
    host: &crate::view::Host,
) -> bool {
    let Some(target) = target else { return false };
    if state.ecid.is_some_and(|id| id != target)
        || seen.identity(None).is_some_and(|id| id != target)
        || (row.occupied || seen.usb != Usb::Absent)
            && !matches!(seen.usb, Usb::Apple(AppleMode::Kis | AppleMode::Booted))
        || row.downstream_hub.is_some()
    {
        return false;
    }
    if row.device.is_none() {
        row.device = crate::view::known_name(Some(target), None, host);
        row.kind = crate::view::apple_kind(row.device.as_deref(), None);
    }
    true
}

/// Cache identities by enumeration so a reconnected target is probed again.
type Identified = [Option<(Attachment, AppleDevice)>; PORT_COUNT];

fn unidentified_usb(snapshot: &Snapshot, port: Port) -> Option<&UsbDevice> {
    snapshot.target(port).filter(|device| {
        device
            .apple
            .as_ref()
            .is_some_and(|apple| matches!(apple.mode, AppleMode::Kis | AppleMode::Booted))
    })
}

/// A retry belongs to one USB enumeration. Other devices changing must neither
/// bring it forward nor postpone it.
fn probe_due(
    retry: &mut Option<(Attachment, Instant)>,
    target: Option<&Attachment>,
    now: Instant,
) -> bool {
    let Some(target) = target else {
        *retry = None;
        return false;
    };
    !retry
        .as_ref()
        .is_some_and(|(seen, at)| seen == target && now < *at)
}

/// Try Debug USB once per idle attachment that may need it for identification.
fn presentable(
    state: &PortStatus,
    seen: Option<(u32, Observed)>,
    looked_ms: u64,
    presented: Option<u32>,
) -> bool {
    let silent = seen.is_some_and(|(generation, seen)| {
        generation == state.generation && seen.usb == Usb::Absent
    });
    // The M5 does not acknowledge a Debug USB request on its other port.
    let debug_usb_only = match state.debug_actions {
        DebugActions::Listed(list) => {
            list.contains(&DFU_USB)
                && list
                    .iter()
                    .all(|id| *id == 0 || DEBUG_USB_ONLY.contains(id))
        }
        _ => false,
    };
    silent
        && looked_ms >= u64::from(IDENTIFY_MS)
        && presented != Some(state.generation)
        && state.request.is_none()
        && !state.operating()
        && state.offers(PortAction::MapDebugUsb)
        && debug_usb_only
}

enum Unsent {
    /// A stall. The hub stalls reports that aren't from its current session.
    Refused,
    Unreachable(anyhow::Error),
}

fn refused() -> anyhow::Error {
    anyhow!("The host session report {STALLED}")
}

#[derive(Default)]
struct View {
    observer: Observer,
    power_due: Option<Instant>,
    power_pending: bool,
    /// The devices last logged for each port.
    listed: [Vec<String>; PORT_COUNT],
    unmapped: Option<String>,
    /// A fall in hub uptime identifies a restart.
    uptime_ms: u64,
    sample: Option<(Status, Snapshot)>,
    /// Last attachment with an automatic or manual Debug USB request on each port.
    presented: [Option<u32>; PORT_COUNT],
}

impl View {
    /// Coalesce current readings between health reads. An unrelated job or USB change
    /// can publish an intermediate reading, so a return to the old value counts too.
    fn power_changed(&mut self, previous: Option<&Status>, status: &Status, now: Instant) -> bool {
        self.power_pending |= previous.is_some_and(|old| {
            old.ports
                .iter()
                .zip(&status.ports)
                .any(|(a, b)| a.current_ua != b.current_ua)
        });
        if self.power_due.is_some_and(|due| now < due) {
            return false;
        }
        self.power_due = Some(now + HEALTH);
        std::mem::take(&mut self.power_pending)
    }

    fn presentation_candidate(&self, port: Port) -> Option<u32> {
        let (status, snapshot) = self.sample.as_ref()?;
        let index = port.index();
        let state = &status.ports[index];
        let looked_ms = status
            .uptime_ms
            .saturating_sub(self.observer.identify_from_ms[index]);
        // A new USB target can be visible before the settled observation catches up.
        (observe(snapshot, port).usb == Usb::Absent
            && presentable(
                state,
                self.observer.stable[index],
                looked_ms,
                self.presented[index],
            ))
        .then_some(state.generation)
    }

    fn record_presentation(&mut self, port: Port, generation: u32) {
        self.presented[port.index()] = Some(generation);
        self.observer.identify_from_ms[port.index()] = self.uptime_ms;
    }

    /// Log changes to the devices matched to each port. If the ports can't be found, their
    /// devices haven't necessarily gone.
    fn log_usb(&mut self, hub: u64, snapshot: &Snapshot) {
        if self.unmapped != snapshot.unmapped {
            self.unmapped = snapshot.unmapped.clone();
            match &self.unmapped {
                Some(error) => {
                    log::warn!("Hub {hub:016X}: can't match USB devices to ports: {error}");
                }
                None => log::info!("Hub {hub:016X}: USB devices matched to ports again"),
            }
        }
        if self.unmapped.is_some() {
            return;
        }
        for (slot, before) in snapshot.ports.iter().zip(&mut self.listed) {
            let now: Vec<_> = slot.devices.iter().map(UsbDevice::to_string).collect();
            if now == *before {
                continue;
            }
            let port = hub_port(hub, slot.port);
            if now.is_empty() {
                log::info!("{port}: no matching USB device");
            }
            for device in &now {
                log::info!("{port}: USB device {device}");
            }
            *before = now;
        }
    }
}

/// Health reads advance the hub clock without changing its revision. Wake
/// subscribers when a decision changes, not every second a request is retained.
fn aged(before: &Status, now: &Status, from: &[u64; PORT_COUNT]) -> bool {
    Port::ALL.into_iter().any(|port| {
        let i = port.index();
        let state = &now.ports[i];
        let was = before.uptime_ms.saturating_sub(from[i]);
        let age = now.uptime_ms.saturating_sub(from[i]);
        let crossed = |at| was < at && age >= at;
        state
            .request
            .is_some_and(|r| r.pending(before.uptime_ms) != r.pending(now.uptime_ms))
            || state.occupied()
                && (crossed(u64::from(IDENTIFY_MS)) || crossed(crate::view::IDENTIFYING_MS))
            || crate::view::residual_vbus(&before.ports[i], was)
                != crate::view::residual_vbus(state, age)
    })
}

fn remember_models(snapshot: &Snapshot, models: &Models) {
    for port in Port::ALL {
        if let Some(ecid) = observe(snapshot, port).identity(None)
            && let Some(device) = snapshot.target(port)
        {
            models.remember(ecid, device);
        }
    }
}

/// The next step known for a device. While the host's mux keeps setup from being read,
/// offer the check, which says so.
fn setup_action(
    read: Option<&SetupRead>,
    enroll: bool,
    unreadable: impl FnOnce() -> bool,
) -> Option<iasis_api::SetupAction> {
    read.and_then(|read| read.action(enroll))
        .or_else(|| unreadable().then_some(iasis_api::SetupAction::Check))
}

/// A job can confirm a step before discovery has read the device.
fn finish_step(
    known: &mut Option<(Attachment, SetupRead)>,
    attachment: &Attachment,
    step: StepKind,
) {
    let (_, read) = match known {
        Some(known) if &known.0 == attachment => known,
        _ => known.insert((attachment.clone(), SetupRead::default())),
    };
    read.finished(step);
}

fn compose(
    seen: &Seen,
    access: [RestoreAccess; PORT_COUNT],
    slots: &[PortSlot; PORT_COUNT],
) -> [Option<PortReport>; PORT_COUNT] {
    std::array::from_fn(|index| {
        let (generation, observed) = seen[index]?;
        let job = slots[index].worker_on(generation, observed);
        Some(PortReport {
            generation,
            observed,
            restore_access: access[index],
            operation: job
                .map(|job| job.status)
                .or_else(|| slots[index].feedback(generation, observed)),
            fetch: job
                .and_then(|job| job.download.as_ref())
                .map(|download| download.percent),
        })
    })
}

struct Shared {
    hub: Hub,
    session: u32,
    work: Arc<Work>,
    models: Arc<Models>,
    inventory: Arc<Inventory>,
    changes: Arc<Watch>,
    restore_ready: AtomicBool,
    internet_sharing: AtomicBool,
    alive: AtomicBool,
    stop: AtomicBool,
    view: Mutex<View>,
    /// Keep lease reports independent of the view lock and slow USB reads.
    reported: Mutex<(Seen, [RestoreAccess; PORT_COUNT])>,
    identified: Mutex<Identified>,
    settings: Arc<crate::restore_settings::Settings>,
    trusted: Mutex<[Option<(Attachment, SetupRead)>; PORT_COUNT]>,
    identified_version: AtomicU64,
    failure: Mutex<Option<String>>,
    #[cfg(target_os = "linux")]
    tunnels: crate::tunnel::Tunnels,
}

impl Shared {
    /// Restore planning can see a new attachment before the inventory refreshes.
    /// Update the model cache from either source before using the snapshot.
    fn resolve(&self, snapshot: Snapshot) -> Snapshot {
        let mut snapshot = self.present(snapshot);
        let identified = self.identified.lock().unwrap();
        for port in Port::ALL {
            let Some((enumeration, apple)) = &identified[port.index()] else {
                continue;
            };
            if let Some(device) = snapshot.ports[port.index()].target_mut()
                && device.attachment == *enumeration
            {
                device.apple = Some(apple.clone());
            }
        }
        drop(identified);
        remember_models(&snapshot, &self.models);
        snapshot
    }

    fn observe(&self) -> Result<(Status, Snapshot)> {
        let status = self.hub.status()?;
        let snapshot = topology::discover(self.hub.topology())?;
        Ok((status, self.resolve(snapshot)))
    }

    fn present(
        &self,
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))] mut snapshot: Snapshot,
    ) -> Snapshot {
        #[cfg(target_os = "linux")]
        self.tunnels.present(&mut snapshot);
        snapshot
    }

    fn identity_changed(&self) {
        self.identified_version.fetch_add(1, Ordering::Relaxed);
        self.changes.changed();
    }

    fn usb_version(&self) -> u64 {
        #[cfg(target_os = "linux")]
        let tunnels = self.tunnels.version();
        #[cfg(not(target_os = "linux"))]
        let tunnels = 0;
        self.inventory.version() + self.identified_version.load(Ordering::Relaxed) + tunnels
    }

    /// Map the OS USB tree outside the view and lease locks.
    fn place(&self) -> Result<Snapshot, topology::Error> {
        let snapshot = self.inventory.locate(self.hub.topology())?;
        #[cfg(target_os = "linux")]
        self.tunnels.follow(&snapshot);
        Ok(self.resolve(snapshot))
    }

    /// On a mapping failure, clear the old identities before the next report.
    fn unplaced(&self, error: &topology::Error) -> Snapshot {
        Snapshot {
            unmapped: Some(error.to_string()),
            ..Snapshot::vacant(self.hub.topology())
        }
    }

    fn refresh(&self, read: Option<Status>, placed: Option<Snapshot>) -> Result<()> {
        let mut view = self.view.lock().unwrap();
        let (was, usb) = view.sample.take().unzip();
        let usb_moved = placed.is_some();
        let (Some(status), Some(snapshot)) = (read.or(was), placed.or(usb)) else {
            return Ok(());
        };
        let state_moved = was.is_none_or(|was| was.state() != status.state());
        let restarted = status.uptime_ms < view.uptime_ms;
        if restarted {
            for slot in self.work.ports.lock().unwrap().iter_mut() {
                slot.worker = None;
                if !slot.busy() {
                    *slot = PortSlot::default();
                }
            }
            drop(view);
            self.fail(anyhow!("the hub restarted"));
            bail!("the hub restarted");
        }
        view.uptime_ms = status.uptime_ms;
        if usb_moved {
            view.log_usb(self.hub.serial(), &snapshot);
        }
        let now = Instant::now();
        let mut slot_changed = false;
        for (port, slot) in Port::ALL
            .into_iter()
            .zip(self.work.ports.lock().unwrap().iter_mut())
        {
            slot_changed |= slot.observe(port, &status.ports[port.index()], &snapshot, now);
        }
        let seen = view.observer.sample(&status, &snapshot, now);
        let access = Port::ALL.map(|port| {
            let slot = &status.ports[port.index()];
            if seen[port.index()] != Some((slot.generation, observe(&snapshot, port))) {
                return RestoreAccess::Unavailable;
            }
            dfu::assess(port, &status, &snapshot)
                .actions(slot, crate::native::mux::missing_for)
                .restore
                .unwrap_or_default()
        });
        let report = (seen, access);
        let unreported = std::mem::replace(&mut *self.reported.lock().unwrap(), report) != report;
        let aged = read.is_some()
            && was
                .as_ref()
                .is_some_and(|old| aged(old, &status, &view.observer.identify_from_ms));
        let power_changed = read.is_some() && view.power_changed(was.as_ref(), &status, now);
        view.sample = Some((status, snapshot));
        drop(view);
        if unreported || slot_changed {
            self.work.report_changed();
        } else if state_moved || usb_moved || aged || power_changed {
            self.changes.changed();
        }
        Ok(())
    }

    fn send(&self) -> Result<(), Unsent> {
        let (seen, access) = *self.reported.lock().unwrap();
        let report = HostReport {
            session: HostSession {
                id: self.session,
                restore_ready: self.restore_ready.load(Ordering::Relaxed),
                internet_sharing: self.internet_sharing.load(Ordering::Relaxed),
                restore_remaining_secs: self.work.restore_remaining_secs(Utc::now()),
            },
            ports: compose(&seen, access, &self.work.ports.lock().unwrap()),
        };
        match self.hub.host_report(&report) {
            Ok(()) => Ok(()),
            Err(crate::Error::Transfer(TransferError::Stall)) => Err(Unsent::Refused),
            Err(crate::Error::Transfer(TransferError::Disconnected)) => Err(Unsent::Unreachable(
                anyhow!("the hub disconnected from USB"),
            )),
            Err(error) => Err(Unsent::Unreachable(error.into())),
        }
    }

    fn fail(&self, error: anyhow::Error) {
        self.failure
            .lock()
            .unwrap()
            .get_or_insert_with(|| format!("{error:#}"));
        self.alive.store(false, Ordering::Relaxed);
        self.stop.store(true, Ordering::Relaxed);
        self.changes.changed();
    }

    /// Retry transient USB failures during a restore. Lease renewal must never wait on device
    /// enumeration or a slow client.
    fn report(&self) {
        let mut reached = Instant::now();
        let mut missed = None;
        let mut sent = reached;
        let mut seen = self.changes.count();
        while !self.stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            let changed = self.work.unreported.load(Ordering::Relaxed) && now >= sent + REPORT_GAP;
            if changed || now >= sent + HEARTBEAT {
                self.work.unreported.store(false, Ordering::Relaxed);
                sent = now;
                match self.send() {
                    Ok(()) => {
                        reached = now;
                        if let Some(since) = missed.take() {
                            log::info!(
                                "Hub {:016X}: session reports work again after {:.3}s",
                                self.hub.serial(),
                                Instant::elapsed(&since).as_secs_f64()
                            );
                        }
                    }
                    Err(Unsent::Refused) => {
                        return self.fail(refused());
                    }
                    Err(Unsent::Unreachable(error)) => {
                        if missed.replace(missed.unwrap_or(now)).is_none() {
                            log::warn!(
                                "Hub {:016X}: session report failed: {error:#}",
                                self.hub.serial()
                            );
                        }
                        if reached.elapsed() >= UNREACHABLE {
                            return self.fail(error.context("session reports kept failing"));
                        }
                        self.work.unreported.store(true, Ordering::Relaxed);
                    }
                }
            }
            let mut until = sent + HEARTBEAT;
            if self.work.unreported.load(Ordering::Relaxed) {
                until = until.min(sent + REPORT_GAP);
            }
            seen = self.changes.wait(seen, Some(until));
        }
    }

    fn settles_at(&self) -> Option<Instant> {
        let held = self.view.lock().unwrap().observer.settles_at();
        self.work
            .ports
            .lock()
            .unwrap()
            .iter()
            .filter_map(PortSlot::restart_deadline)
            .chain(held)
            .min()
    }

    /// Refresh connector mappings when the USB tree or a device identity changes. Retry
    /// unresolved paths after [`PLACE_RETRY`].
    fn place_until_stopped(&self, mut placed: Option<u64>) {
        let mut retry = placed.is_none().then(|| Instant::now() + PLACE_RETRY);
        let mut seen = self.changes.count();
        while !self.stop.load(Ordering::Relaxed) {
            let version = self.usb_version();
            let now = Instant::now();
            let held = self.settles_at();
            let refreshed = if placed != Some(version) && retry.is_none_or(|at| now >= at) {
                match self.place() {
                    Ok(snapshot) => {
                        placed = Some(version);
                        retry = None;
                        self.refresh(None, Some(snapshot))
                    }
                    Err(error) => {
                        let vacant = retry.is_none().then(|| self.unplaced(&error));
                        retry = Some(now + PLACE_RETRY);
                        self.refresh(None, vacant)
                    }
                }
            } else if held.is_some_and(|at| now >= at) {
                self.refresh(None, None)
            } else {
                Ok(())
            };
            if refreshed.is_err() {
                return;
            }
            let held = self.settles_at();
            let until = match (held, retry) {
                (Some(held), Some(retry)) => Some(held.min(retry)),
                (held, retry) => held.or(retry),
            };
            seen = self.changes.wait(seen, until);
        }
    }

    /// Read changes on interrupt and fall back to polling every [`HEALTH`].
    fn follow(&self, mut events: Option<Events>) {
        let mut read = Instant::now();
        let mut logged = read;
        let mut attached = None;
        #[cfg(windows)]
        let mut serials = 0;
        while !self.stop.load(Ordering::Relaxed) {
            if let Some(early) = COALESCE.checked_sub(read.elapsed()) {
                thread::sleep(early);
            }
            match &mut events {
                Some(announcements) => {
                    if announcements.next(HEALTH).is_err() {
                        events = None;
                    }
                }
                None => {
                    thread::sleep(HEALTH);
                    events = self.hub.events().ok();
                }
            }
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            // The mux can learn or lose a serial between USB arrivals.
            #[cfg(windows)]
            {
                let version = restorekit::device::usb_serial_version();
                if version != serials {
                    serials = version;
                    self.identity_changed();
                }
            }
            read = Instant::now();
            if logged.elapsed() >= LOG_GAP {
                history::follow(&self.hub);
                logged = Instant::now();
                // Both requests can time out.
                if self.stop.load(Ordering::Relaxed) {
                    return;
                }
            }
            let Ok(status) = self.hub.status() else {
                continue;
            };
            let now = status.ports.map(|port| (port.generation, port.occupied()));
            if attached.replace(now).is_some_and(|before| before != now) {
                self.inventory.reconcile();
            }
            if self.refresh(Some(status), None).is_err() {
                return;
            }
        }
    }

    fn wait_until(&self, ready: impl Fn(&Status) -> bool, deadline: Instant) -> bool {
        let mut seen = self.changes.count();
        while self.alive.load(Ordering::Relaxed) {
            let done = self
                .view
                .lock()
                .unwrap()
                .sample
                .as_ref()
                .is_some_and(|(status, _)| ready(status));
            if done {
                return true;
            }
            if Instant::now() >= deadline {
                break;
            }
            seen = self.changes.wait(seen, Some(deadline));
        }
        false
    }

    /// Accept probe results only for the same enumeration.
    fn identify(
        &self,
        restoring: [bool; PORT_COUNT],
        retry: &mut [Option<(Attachment, Instant)>; PORT_COUNT],
    ) -> Result<()> {
        // Identities already given must not hide the modes they were asked in.
        let mut snapshot = self.present(self.inventory.locate(self.hub.topology())?);
        let known = self.identified.lock().unwrap().clone();
        let mut asked: [Option<Attachment>; PORT_COUNT] = Default::default();
        let mut mask = 0;
        for port in Port::ALL {
            let index = port.index();
            let target = unidentified_usb(&snapshot, port);
            let enumeration = target.map(|device| device.attachment.clone());
            let settled = matches!(
                (&known[index], &enumeration),
                (Some((seen, apple)), Some(now)) if seen == now && apple.ecid().is_some()
            );
            // The Linux tunnel or the job holding the port owns all KIS reads.
            // A background claim can interrupt the job's identity check.
            #[cfg(target_os = "linux")]
            let settled = settled
                || target.is_some_and(|device| {
                    device.is_debug_usb() || self.tunnels.session(device).is_some()
                });
            // Probing a target during a restore can interrupt its worker.
            let candidate = enumeration
                .as_ref()
                .filter(|_| !settled && !restoring[index]);
            if probe_due(&mut retry[index], candidate, Instant::now()) {
                mask |= 1 << index;
            }
            asked[index] = enumeration;
        }
        if mask != 0 {
            snapshot.query_port_identities(mask);
        }
        let again = Instant::now() + IDENTIFY_INTERVAL;
        let mut identified = self.identified.lock().unwrap();
        let before = identified.clone();
        for port in Port::ALL {
            let index = port.index();
            let Some(enumeration) = asked[index].take() else {
                identified[index] = None;
                continue;
            };
            if mask & (1 << index) == 0 {
                continue;
            }
            let apple = snapshot
                .target(port)
                .and_then(|device| device.apple.clone());
            retry[index] = apple
                .as_ref()
                .and_then(AppleDevice::ecid)
                .is_none()
                .then(|| (enumeration.clone(), again));
            identified[index] = apple.map(|apple| (enumeration, apple));
        }
        if *identified != before {
            drop(identified);
            self.identity_changed();
        }
        Ok(())
    }

    /// Read paired devices on a separate thread so a slow one can't delay identification.
    fn read_trusted_until_stopped(&self) {
        let mut asked = [const { None }; PORT_COUNT];
        let mut seen = self.changes.count();
        while !self.stop.load(Ordering::Relaxed) {
            let sample = self.view.lock().unwrap().sample.clone();
            let next = sample.and_then(|(status, snapshot)| {
                let reachable = std::cell::OnceCell::new();
                for port in Port::ALL {
                    self.read_trusted(
                        port,
                        &status,
                        &snapshot,
                        &mut asked[port.index()],
                        &reachable,
                    );
                }
                asked.iter().flatten().map(|(_, again)| *again).min()
            });
            seen = self.changes.wait(seen, next);
        }
    }

    /// Read a device as soon as it is idle, then every [`TRUSTED_INTERVAL`] until its details
    /// are known and no setup steps are left. Finishing a step on the device does not
    /// re-enumerate it.
    fn read_trusted(
        &self,
        port: Port,
        status: &Status,
        snapshot: &Snapshot,
        asked: &mut Option<(Attachment, Instant)>,
        reachable: &std::cell::OnceCell<Vec<restorekit::recovery::RunningDevice>>,
    ) {
        let i = port.index();
        let target = snapshot.target(port);
        let known = {
            let known = &mut self.trusted.lock().unwrap()[i];
            if known.as_ref().is_some_and(|(attachment, _)| {
                target.is_none_or(|device| &device.attachment != attachment)
            }) {
                *known = None;
            }
            known.clone()
        };
        let last = known
            .as_ref()
            .map(|(_, read)| read)
            .cloned()
            .unwrap_or_default();
        let seen = observe(snapshot, port);
        let enroll = self.settings.get().setup.enroll;
        let readable = target.filter(|device| {
            last.needs_read(enroll)
                && !self.work.ports.lock().unwrap()[i].busy()
                && crate::view::setup_ready(&status.ports[i], seen, Some(device), &self.models)
        });
        let Some((device, udid, ecid)) =
            readable.and_then(|d| Some((d, d.serial_number.as_ref()?, seen.ecid?)))
        else {
            *asked = None;
            return;
        };
        if asked.as_ref().is_some_and(|(attachment, again)| {
            attachment == &device.attachment && Instant::now() < *again
        }) {
            return;
        }
        let running = || {
            reachable
                .get_or_init(|| restorekit::recovery::devices().unwrap_or_default())
                .iter()
                .find(|d| d.ecid == ecid)
        };
        let read = crate::post_restore::read(udid, &last, enroll, || running().is_some());
        // Lockdown can report the board without pairing. Reuse discovery on
        // retries so repeated setup checks don't probe other devices.
        if (known.is_none()
            || reachable.get().is_some()
            || (last.system.is_none() && read.system.is_some()))
            && self.models.model(ecid).and_then(|m| m.hardware()).is_none()
            && let Some(identity) = running().and_then(|d| d.identity.as_ref())
        {
            self.models
                .remember_board(device, identity.cpid, identity.bdid);
        }
        if let Some(serial) = &read.serial {
            self.models.remember_serial(ecid, serial);
        }
        let read = Some((device.attachment.clone(), read));
        let mut trusted = self.trusted.lock().unwrap();
        // Keep any step a run finished during this read.
        if trusted[i] == known && trusted[i] != read {
            trusted[i] = read;
            drop(trusted);
            self.changes.changed();
        }
        *asked = Some((device.attachment.clone(), Instant::now() + TRUSTED_INTERVAL));
    }

    fn identify_until_stopped(&self) {
        let mut asked = None;
        let mut retry = [const { None }; PORT_COUNT];
        let mut next = None;
        let mut seen = self.changes.count();
        while !self.stop.load(Ordering::Relaxed) {
            // Only USB changes and port ownership affect identity probes.
            let held = self
                .view
                .lock()
                .unwrap()
                .sample
                .as_ref()
                .map(|(status, _)| {
                    let busy = self.work.restoring();
                    std::array::from_fn(|i| busy[i] || status.ports[i].restoring())
                });
            if let Some(held) = held {
                let key = (self.usb_version(), held);
                if asked != Some(key) || next.is_some_and(|at| Instant::now() >= at) {
                    asked = Some(key);
                    next = match self.identify(held, &mut retry) {
                        Ok(()) => retry.iter().flatten().map(|(_, at)| *at).min(),
                        Err(_) => Some(Instant::now() + IDENTIFY_INTERVAL),
                    };
                }
            }
            seen = self.changes.wait(seen, next);
        }
    }
}

pub(crate) struct TimelineBatch {
    pub next: Instant,
    pub trace: iasis_protocol::Timeline<Vec<iasis_protocol::PowerSample>>,
    pub status: Option<Status>,
}

pub struct Link {
    timeline: Mutex<Option<Arc<TimelineBatch>>>,
    shared: Arc<Shared>,
    threads: Vec<thread::JoinHandle<()>>,
}

impl Link {
    /// Start the exclusive host session on a claimed hub.
    pub(crate) fn open(
        hub: Hub,
        work: Arc<Work>,
        models: Arc<Models>,
        inventory: Arc<Inventory>,
        settings: Arc<crate::restore_settings::Settings>,
    ) -> Result<Self> {
        let session = (RandomState::new().hash_one(hub.serial()) as u32).max(1);
        let shared = Arc::new(Shared {
            hub,
            session,
            #[cfg(target_os = "linux")]
            tunnels: crate::tunnel::Tunnels::new(inventory.changes().clone(), work.clone()),
            work,
            models,
            changes: inventory.changes().clone(),
            inventory,
            restore_ready: AtomicBool::new(false),
            internet_sharing: AtomicBool::new(false),
            alive: AtomicBool::new(true),
            stop: AtomicBool::new(false),
            view: Mutex::default(),
            reported: Mutex::default(),
            identified: Mutex::default(),
            settings,
            trusted: Mutex::default(),
            identified_version: AtomicU64::new(0),
            failure: Mutex::default(),
        });
        shared.hub.current()?;
        // Listening starts before the first read, so no change after it is missed.
        let events = shared.hub.events();
        if let Err(error) = &events {
            log::warn!(
                "Hub {:016X}: reading every {HEALTH:?} without its announcements: {error}",
                shared.hub.serial()
            );
        }
        let version = shared.usb_version();
        let (placed, snapshot) = match shared.place() {
            Ok(snapshot) => (Some(version), snapshot),
            Err(error) => (None, shared.unplaced(&error)),
        };
        shared.refresh(Some(shared.hub.status()?), Some(snapshot))?;
        match shared.send() {
            Ok(()) => {}
            Err(Unsent::Refused) => {
                bail!(
                    "The first host session report {STALLED}. The hub may have another session. Check for another running agent."
                )
            }
            Err(Unsent::Unreachable(error)) => return Err(error),
        }
        let follow = {
            let shared = shared.clone();
            thread::spawn(move || shared.follow(events.ok()))
        };
        let place = {
            let shared = shared.clone();
            thread::spawn(move || shared.place_until_stopped(placed))
        };
        let threads = [
            Shared::report as fn(&Shared),
            Shared::identify_until_stopped,
            Shared::read_trusted_until_stopped,
        ]
        .map(|work| {
            let shared = shared.clone();
            thread::spawn(move || work(&shared))
        });
        Ok(Self {
            timeline: Mutex::default(),
            shared,
            threads: threads.into_iter().chain([follow, place]).collect(),
        })
    }

    pub fn changes(&self) -> &Arc<Watch> {
        &self.shared.changes
    }

    // A settings write can be acknowledged before the next status reaches the agent.
    pub fn wait_for_setting(&self, shown: impl Fn(&iasis_protocol::Status) -> bool) -> Result<()> {
        let deadline = Instant::now() + HEALTH + COALESCE;
        if !self.shared.wait_until(shown, deadline) {
            bail!("The hub accepted the change but did not report the new setting");
        }
        Ok(())
    }

    /// One transfer covers every port for about 250 ms. The first subscriber due
    /// refreshes it for everyone. Socket writes never hold the acquisition lock.
    pub(crate) fn timeline(&self) -> Result<Arc<TimelineBatch>> {
        let mut last = self.timeline.lock().unwrap();
        if let Some(batch) = &*last
            && Instant::now() < batch.next
        {
            return Ok(batch.clone());
        }
        let batch = Arc::new(TimelineBatch {
            status: self.status(),
            trace: self.hub().timeline()?,
            next: Instant::now() + Duration::from_millis(50),
        });
        *last = Some(batch.clone());
        Ok(batch)
    }

    pub fn hub(&self) -> &Hub {
        &self.shared.hub
    }

    pub fn session(&self) -> u32 {
        self.shared.session
    }

    pub fn alive(&self) -> bool {
        self.shared.alive.load(Ordering::Relaxed)
    }

    pub fn failure(&self) -> anyhow::Error {
        anyhow!(
            "{}",
            self.shared
                .failure
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "host session lost".into())
        )
    }

    pub(crate) fn functions(&self) -> Option<Functions> {
        let view = self.shared.view.lock().unwrap();
        let (_, snapshot) = view.sample.as_ref()?;
        Some(snapshot.functions.clone())
    }

    #[cfg(unix)]
    pub(crate) fn sharing_targets(&self) -> Vec<(Port, Medium)> {
        let view = self.shared.view.lock().unwrap();
        let Some((status, snapshot)) = &view.sample else {
            return Vec::new();
        };
        Port::ALL
            .into_iter()
            .filter_map(|port| {
                let device = crate::sharing::apple::target(status, snapshot, port)?;
                #[cfg(target_os = "linux")]
                if let Some(session) = self.shared.tunnels.session(device) {
                    return session.network().then_some((port, Medium::Tunnel(session)));
                }
                Some((port, Medium::Usb(device.attachment.id()?)))
            })
            .collect()
    }

    pub fn set_internet_sharing(&self, active: bool) {
        if self.shared.internet_sharing.swap(active, Ordering::Relaxed) != active {
            self.shared.work.report_changed();
        }
    }

    pub fn restore_ready(&self, ready: bool) -> Result<()> {
        self.shared.restore_ready.store(ready, Ordering::Relaxed);
        self.check()
    }

    /// Send the report immediately and propagate a lost lease or USB error.
    pub fn check(&self) -> Result<()> {
        let started = Instant::now();
        loop {
            if !self.alive() {
                return Err(self.failure());
            }
            match self.shared.send() {
                Ok(()) => return Ok(()),
                Err(Unsent::Refused) => {
                    self.shared.fail(refused());
                }
                Err(Unsent::Unreachable(error)) if started.elapsed() >= UNREACHABLE => {
                    return Err(error);
                }
                Err(Unsent::Unreachable(_)) => thread::sleep(REPORT_GAP),
            }
        }
    }

    /// Record a finished setup step. The device can stop trusting this host before its next
    /// read.
    pub(crate) fn setup_step_done(&self, port: Port, ecid: u64, step: StepKind) {
        let Some((_, snapshot)) = self.sample() else {
            return;
        };
        if let Some(device) = snapshot.target(port)
            && observe(&snapshot, port).ecid == Some(ecid)
        {
            let known = &mut self.shared.trusted.lock().unwrap()[port.index()];
            finish_step(known, &device.attachment, step);
        }
    }

    /// Recompute available actions when the host's restore dependencies change.
    #[cfg(windows)]
    pub(crate) fn reassess(&self) {
        let _ = self.shared.refresh(None, None);
    }

    pub(crate) fn hub_view(
        &self,
        store: Option<&crate::images::Store>,
        enroll: bool,
    ) -> Option<iasis_api::HubView> {
        let view = self.shared.view.lock().unwrap();
        let (status, snapshot) = view.sample.as_ref()?;
        let host = crate::view::Host {
            store,
            models: &self.shared.models,
        };
        let mut hub = crate::view::hub(self.hub().serial(), self.hub().info(), status);
        let mut unnamed =
            crate::view::describe_devices(&mut hub, self.hub().serial(), status, snapshot, &host);
        let slots = self.shared.work.ports.lock().unwrap();
        let trusted = self.shared.trusted.lock().unwrap();
        for (index, row) in hub.ports.iter_mut().enumerate() {
            let port = Port::ALL[index];
            let read = trusted[index]
                .as_ref()
                .filter(|(attachment, _)| {
                    snapshot
                        .target(port)
                        .is_some_and(|d| &d.attachment == attachment)
                })
                .map(|(_, read)| read);
            let state = &status.ports[index];
            let seen = observe(snapshot, port);
            if crate::view::setup_ready(state, seen, snapshot.target(port), host.models) {
                row.advance_setup =
                    setup_action(read, enroll, || crate::native::mux::missing().is_some());
            }
            let ecid = seen.identity(state.ecid);
            let slot = &slots[index];
            let held = slot
                .held_on(state.generation, row.occupied, seen)
                .filter(|held| ecid.is_none_or(|id| id == *held));
            let hub_job = slot
                .worker_on(state.generation, seen)
                .filter(|job| ecid.is_none_or(|id| id == job.status.ecid))
                .and_then(|job| crate::view::describe_job(row, job));
            // Keep the device identity through an operation and its restart unless another
            // device appears.
            if row.ecid.is_none()
                && !seen.dfu()
                && let Some(ecid) = held
            {
                let live = snapshot.target(port);
                unnamed[index] =
                    crate::view::identify(row, Some(ecid), live, state.debug_actions, &host);
            }
            if let Some(read) = read {
                row.serial = row.serial.take().or_else(|| read.serial.clone());
                row.system = read.system.clone();
            }
            slot.describe(row);
            let context = crate::view::Context {
                identifying_ms: status
                    .uptime_ms
                    .saturating_sub(view.observer.identify_from_ms[index]),
                uptime_ms: status.uptime_ms,
                restarting: slot.restarting()
                    && (held.is_some() || restarting_target(row, state, seen, slot.held(), &host)),
                job: hub_job,
                supply: hub.supply,
            };
            crate::view::present(row, state, &context, unnamed[index]);
        }
        Some(hub)
    }

    pub(crate) fn unpresented(&self) -> Vec<(Port, u32)> {
        let view = self.shared.view.lock().unwrap();
        Port::ALL
            .into_iter()
            .filter_map(|port| {
                view.presentation_candidate(port)
                    .map(|generation| (port, generation))
            })
            .collect()
    }

    /// Recheck USB after reserving the port. A standalone restart keeps the identity
    /// while Debug USB reconnects. Only a job needs exclusive use of the port.
    pub(crate) fn begin_presentation(&self, command: &CommandPort, generation: u32) -> bool {
        let port = command.port;
        let mut view = self.shared.view.lock().unwrap();
        if view.presentation_candidate(port) != Some(generation) {
            return false;
        }
        view.record_presentation(port, generation);
        drop(view);
        self.shared.changes.changed();
        true
    }

    /// Read live hub and USB diagnostics with identities from the matching enumerations.
    pub(crate) fn observe(&self) -> Result<(Status, Snapshot)> {
        self.shared.observe()
    }

    /// Latest hub status and connector mappings, including known device identities.
    pub(crate) fn sample(&self) -> Option<(Status, Snapshot)> {
        self.shared.view.lock().unwrap().sample.clone()
    }

    pub fn status(&self) -> Option<Status> {
        self.shared
            .view
            .lock()
            .unwrap()
            .sample
            .as_ref()
            .map(|(status, _)| *status)
    }

    pub(crate) fn set_power_policy(&self, change: PolicyChange) -> Result<(), Error> {
        // Serialize each write with Off, leaving the switch free while peers
        // renegotiate. Firmware refuses edits until the switch finishes opening.
        let _turns = Port::ALL.map(|port| {
            change.0[port.index()]
                .is_some_and(|policy| policy.setpoint().is_some())
                .then(|| self.shared.work.commands[port.index()].lock().unwrap())
        });
        self.hub().set_power_policy(change)
    }

    /// Acknowledgement confirms PD delivery. Only USB enumeration confirms DFU.
    pub fn command(&self, port: Port, action: PortAction) -> Result<CommandResult> {
        let generation = self.hub().status()?.ports[port.index()].generation;
        // A manual setting takes precedence for the rest of this attachment.
        if matches!(action, PortAction::MapDebugUsb | PortAction::UnmapDebugUsb) {
            self.shared
                .view
                .lock()
                .unwrap()
                .record_presentation(port, generation);
            self.shared.changes.changed();
        }
        self.command_for_generation(port, generation, action)
    }

    pub fn command_for_generation(
        &self,
        port: Port,
        generation: u32,
        action: PortAction,
    ) -> Result<CommandResult> {
        let result = self.run_command(port, generation, action);
        let port = hub_port(self.hub().serial(), port);
        match &result {
            Ok(result) => log::info!("{port}: {action} command: {result}"),
            Err(error)
                if matches!(
                    error.downcast_ref::<Error>(),
                    Some(Error::Command(CommandError::ReallocatingPower))
                ) => {}
            Err(error) => log::warn!("{port}: {action} command: {error:#}"),
        }
        result
    }

    fn run_command(
        &self,
        port: Port,
        generation: u32,
        action: PortAction,
    ) -> Result<CommandResult> {
        let hub = self.hub();
        // Enabling an empty port is independent of its preceding attachment.
        let attachment = !matches!(action, PortAction::Enable(_));
        let turn = &self.shared.work.commands[port.index()];
        let _turn = if action == PortAction::Disable {
            turn.lock().unwrap()
        } else {
            turn.try_lock()
                .map_err(|_| Error::Command(CommandError::Busy))?
        };
        let before = hub.status()?.ports[port.index()];
        if before.command_result == CommandResult::Pending {
            return Err(Error::Command(CommandError::Busy).into());
        }
        if attachment && before.generation != generation {
            return Err(Error::Command(CommandError::StaleAttachment).into());
        }
        let command = PortCommand {
            port,
            generation,
            id: before.next_command_id(),
            action,
        };
        hub.port_command(&command)?;
        // A cycle includes discharge, CC detection and confirmation of valid VBUS.
        let timeout = if action == PortAction::PowerCycle {
            5
        } else {
            3
        };
        let deadline = Instant::now() + Duration::from_secs(timeout);
        // The management interface can disappear between opening the switch
        // and reporting completion. Observe the same command after reconnect.
        let work = &self.shared.work;
        let mut seen = work.changes.count();
        loop {
            let result = work.ports.lock().unwrap()[port.index()].result(&command);
            match result {
                CommandResult::Failed(error) => return Err(Error::Command(error).into()),
                CommandResult::Idle | CommandResult::Pending => {}
                _ => return Ok(result),
            }
            if Instant::now() >= deadline {
                if !self.alive() {
                    return Err(self.failure());
                }
                return Err(Error::CommandTimeout.into());
            }
            seen = work.changes.wait(seen, Some(deadline));
        }
    }

    pub fn identified(&self, selection: RestoreSelection) -> Result<()> {
        self.shared
            .hub
            .host_control(HostControl::Identified(selection))
            .context("sending identified devices to the hub")
    }
}

impl Link {
    /// Release the session without waiting for its lease to expire.
    pub fn end(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        let _ = self
            .shared
            .hub
            .host_control(HostControl::End(self.shared.session));
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.changes.changed();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        let _ = self
            .shared
            .hub
            .host_control(HostControl::End(self.shared.session));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Topology;
    use crate::{
        identity::{Identity, IdentitySource, TargetTracker},
        topology::{Companion, PortDevices, Speed},
    };
    use iasis_protocol::Orientation;

    #[test]
    fn steady_health_reads_wake_subscribers_only_at_decision_boundaries() {
        use iasis_protocol::{REQUEST_MS, Request};
        let from = [500; PORT_COUNT];
        let mut state = Status::default();
        state.ports[0].state = PortState::Contract;
        state.ports[0].request = Some(Request {
            action: PortAction::Dfu,
            at_ms: 500,
        });
        let at = |elapsed| Status {
            uptime_ms: elapsed + 500,
            ..state
        };
        for deadline in [
            u64::from(IDENTIFY_MS),
            crate::view::IDENTIFYING_MS,
            REQUEST_MS,
        ] {
            assert!(!aged(&at(deadline - 1000), &at(deadline - 1), &from));
            assert!(aged(&at(deadline - 1), &at(deadline), &from));
            assert!(!aged(&at(deadline), &at(deadline + 1000), &from));
        }
        let mut waiting = at(600);
        waiting.ports[0] = PortStatus {
            state: PortState::Debouncing,
            orientation: Some(Orientation::Cc1),
            vbus_mv: Some(3500),
            ..Default::default()
        };
        let mut residual = waiting;
        residual.uptime_ms += 500;
        assert!(aged(&waiting, &residual, &from));
        let mut drained = residual;
        drained.ports[0].vbus_mv = Some(775);
        assert!(aged(&residual, &drained, &from));
    }

    #[test]
    fn an_unresolved_device_waits_for_its_own_retry_unless_released() {
        let current = Attachment::default();
        let now = Instant::now();
        let mut retry = Some((current.clone(), now + IDENTIFY_INTERVAL));
        assert!(!probe_due(&mut retry, Some(&current), now));
        assert!(probe_due(
            &mut retry,
            Some(&current),
            now + IDENTIFY_INTERVAL
        ));
        assert!(!probe_due(&mut retry, None, now));
        assert!(probe_due(&mut retry, Some(&current), now));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_replacement_tunnel_waits_for_the_previous_read_and_yields_to_a_job() {
        let work = Arc::new(Work::new(1, Arc::default()));
        let port = Port::ALL[1];
        let old = work.tunnel(port).unwrap();
        assert!(work.tunnel(port).is_none());
        drop(old);
        let replacement = work.tunnel(port).unwrap();

        let job = {
            let work = work.clone();
            thread::spawn(move || work.take(port))
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        while !work.taken(port) {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(!work.job_has_device(port));
        assert!(work.tunnel(port).is_none());
        drop(replacement);
        let held = job.join().unwrap().unwrap();
        assert!(work.job_has_device(port));
        assert!(work.tunnel(port).is_none());
        drop(held);
        assert!(work.tunnel(port).is_some());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_tunnel_read_past_the_deadline_blocks_the_job_and_allows_a_retry() {
        let work = Arc::new(Work::new(1, Arc::default()));
        let port = Port::ALL[1];
        let peer = Port::ALL[0];
        let read = work.tunnel(port).unwrap();
        let peer_job = work.take(peer).unwrap();
        assert!(work.take(port).is_err());
        assert!(!work.taken(port));
        assert!(work.tunnel(port).is_none());
        assert!(work.job_has_device(peer));
        drop(read);
        let retry = work.take(port).unwrap();
        assert!(work.job_has_device(port));
        assert!(work.job_has_device(peer));
        drop((retry, peer_job));
        assert!(work.tunnel(port).is_some());
    }

    #[test]
    fn a_cycle_reports_against_its_original_attachment_after_reconnect() {
        let mut slot = PortSlot::default();
        let port = Port::ALL[3];
        let command = PortCommand {
            id: 7,
            port,
            generation: 22,
            action: PortAction::PowerCycle,
        };
        let mut status = iasis_protocol::PortStatus {
            command_generation: command.generation,
            command_id: command.id,
            generation: command.generation,
            command_result: CommandResult::Pending,
            ..Default::default()
        };
        slot.observe(port, &status, &snapshot(), Instant::now());
        assert_eq!(slot.result(&command), CommandResult::Pending);
        status.generation += 2;
        status.command_result = CommandResult::Complete;
        slot.observe(port, &status, &snapshot(), Instant::now());
        assert_eq!(slot.result(&command), CommandResult::Complete);
        assert_eq!(
            slot.result(&PortCommand { id: 8, ..command }),
            CommandResult::Idle
        );
        assert_eq!(
            slot.result(&PortCommand {
                generation: 24,
                ..command
            }),
            CommandResult::Idle
        );
    }

    fn snapshot() -> Snapshot {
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

    fn device(port: Port, vendor: u16, product: u16, ecid: Option<u64>) -> UsbDevice {
        let serial = ecid.map(|ecid| format!("CPID:8103 BDID:22 ECID:{ecid:016X} IBFL:3C"));
        descriptor(port, vendor, product, 0, None, serial.as_deref())
    }

    fn descriptor(
        port: Port,
        vendor: u16,
        product: u16,
        release: u16,
        name: Option<&str>,
        serial: Option<&str>,
    ) -> UsbDevice {
        let topology = Topology {
            bus: "1".into(),
            port_chain: vec![3, port.number()],
        };
        UsbDevice {
            #[cfg(target_os = "macos")]
            attachment: Attachment::default(),
            #[cfg(not(target_os = "macos"))]
            attachment: Attachment::presented(&topology, 1),
            topology,
            vendor_id: vendor,
            product_id: product,
            serial_number: serial.map(str::to_owned),
            product: name.map(str::to_owned),
            speed: Speed::High,
            apple: AppleDevice::from_usb(vendor, product, release, serial),
            info: None,
        }
    }

    fn attached(generations: [Option<u32>; PORT_COUNT]) -> Status {
        let mut status = Status::default();
        for (port, generation) in status.ports.iter_mut().zip(generations) {
            if let Some(generation) = generation {
                port.enabled = true;
                port.state = PortState::Contract;
                port.orientation = Some(Orientation::Cc1);
                port.generation = generation;
            }
        }
        status
    }

    fn reported(after: restorekit::PostRestoreAction, now: Instant) -> PortSlot {
        let run = crate::job::Run::restore(
            &TargetTracker {
                hub_serial: 1,
                port: Port::ALL[0],
                ecid: 42,
            },
            29,
            iasis_api::Operation::Restore,
            None,
            Default::default(),
        );
        run.start();
        let mut slot = PortSlot::new(run.clone());
        slot.reported(42, 29, after, now);
        run.installed();
        slot
    }

    #[test]
    fn each_hub_counts_down_to_its_last_active_restore() {
        let work = Work::new(1, Default::default());
        let start = |hub: &Work, port: Port| {
            let run = crate::job::Run::restore(
                &TargetTracker {
                    hub_serial: hub.hub,
                    port,
                    ecid: hub.hub * 5 + u64::from(port.number()),
                },
                1,
                iasis_api::Operation::Restore,
                None,
                Default::default(),
            );
            hub.ports.lock().unwrap()[port.index()] = PortSlot::new(run.clone());
            run.start();
            run
        };
        let at = |s| DateTime::from_timestamp_secs(s).unwrap();
        let predict = |run: &crate::job::Run, finish| {
            run.progress(&iasis_api::Progress::default(), Some(at(finish)));
        };
        let other_hub = Work::new(2, Default::default());
        let other = start(&other_hub, Port::ALL[0]);
        predict(&other, 2_000);
        let first = start(&work, Port::ALL[0]);
        predict(&first, 1_241);
        assert_eq!(work.restore_remaining_secs(at(1_000)), Some(241));
        let later = start(&work, Port::ALL[4]);
        assert_eq!(work.restore_remaining_secs(at(1_030)), None);
        assert_eq!(other_hub.restore_remaining_secs(at(1_030)), Some(970));
        predict(&later, 1_753);
        assert_eq!(work.restore_remaining_secs(at(1_030)), Some(723));
        predict(&first, 1_779);
        assert_eq!(work.restore_remaining_secs(at(1_030)), Some(749));
        assert_eq!(work.restore_remaining_secs(at(1_753)), None);
        assert!(later.busy());
        later.complete();
        assert_eq!(work.restore_remaining_secs(at(1_753)), Some(26));
        first.complete();
        assert_eq!(work.restore_remaining_secs(at(1_754)), None);
        assert_eq!(other_hub.restore_remaining_secs(at(1_754)), Some(246));
    }

    fn restarting(slot: &PortSlot, row: &iasis_api::PortView, port: &PortStatus) -> bool {
        let context = crate::view::Context {
            identifying_ms: crate::view::IDENTIFYING_MS,
            uptime_ms: 0,
            restarting: slot.restarting(),
            job: None,
            supply: iasis_api::Supply::Host,
        };
        crate::view::status(row, port, &context) == iasis_api::PortStatus::Restarting
    }

    #[test]
    fn a_restarting_device_keeps_its_place_until_it_returns() {
        let now = Instant::now();
        let port = Port::ALL[0];
        let mut slot = reported(restorekit::PostRestoreAction::Reboot, now);
        assert!(slot.require_idle(port).is_err());
        let absent = Observed {
            usb: Usb::Absent,
            ecid: None,
        };
        assert_eq!(slot.held_on(30, false, absent), Some(42));
        assert_eq!(
            slot.held_on(
                30,
                true,
                Observed {
                    usb: Usb::Apple(AppleMode::Booted),
                    ecid: None
                }
            ),
            None
        );
        let mut usb = snapshot();
        let mut status = attached([Some(29), None, None, None, None]);
        status.ports[0].enabled = true;
        for (generation, seconds, state) in [
            (30, 4, PortState::Unattached),
            (31, 5, PortState::Ready),
            (32, 13, PortState::Unattached),
            (33, 14, PortState::Ready),
            (35, 40, PortState::Ready),
        ] {
            status.ports[0].generation = generation;
            status.ports[0].state = state;
            assert!(!slot.observe(
                port,
                &status.ports[0],
                &usb,
                now + Duration::from_secs(seconds)
            ));
            let mut row = crate::view::hub(1, &crate::view::tests::info(), &status)
                .ports
                .remove(0);
            assert!(row.ecid.is_none());
            row.ecid = slot
                .held_on(row.generation, row.occupied, observe(&usb, port))
                .map(|ecid| format!("{ecid:016x}"));
            row.dfu = Some(iasis_api::DfuAction::Enter);
            row.switchable = true;
            row.power_cycle = true;
            slot.describe(&mut row);
            assert!(row.operations.last().unwrap().state == iasis_api::OperationState::Complete);
            assert!(row.dfu.is_none() && !row.restore && !row.restart);
            assert!(!row.switchable && !row.power_cycle);
            assert!(restarting(&slot, &row, &status.ports[0]));
        }
        let mut target = device(port, 0x05ac, 0x1281, Some(42));
        target.apple.as_mut().unwrap().mode = AppleMode::Booted;
        usb.ports[0].devices.push(target);
        let back = now + Duration::from_secs(45);
        assert!(!slot.observe(port, &status.ports[0], &usb, back));
        status.ports[0].ecid = Some(42);
        status.ports[0].observed = Some(observe(&usb, port));
        assert!(slot.observe(port, &status.ports[0], &usb, back));
        assert!(slot.run.is_some() && slot.held().is_none());
        assert!(slot.require_idle(port).is_ok());
        let mut row = crate::view::hub(1, &crate::view::tests::info(), &status)
            .ports
            .remove(0);
        slot.describe(&mut row);
        assert!(!row.operations.is_empty() && !restarting(&slot, &row, &status.ports[0]));
    }

    #[test]
    fn only_a_confirmed_shutdown_arms_the_attachment_that_finished() {
        use iasis_api::EraseVerdict;
        use restorekit::PostRestoreAction::{Reboot, Shutdown};

        let now = Instant::now();
        let absent = Observed {
            usb: Usb::Absent,
            ecid: None,
        };
        let confirmed = EraseVerdict::Confirmed {
            evidence: "0x61F".into(),
        };
        let slot = reported(Shutdown, now);
        let run = slot.run.as_ref().unwrap();
        let phase = || slot.feedback(29, absent).unwrap().phase;
        assert_ne!(phase(), OperationPhase::ShuttingDown);
        run.erase(&EraseVerdict::Unconfirmed);
        assert_ne!(phase(), OperationPhase::ShuttingDown);
        run.erase(&confirmed);
        let result = slot.feedback(29, absent).unwrap();
        assert_eq!(result.phase, OperationPhase::ShuttingDown);
        assert_eq!(result.progress, 100);
        assert!(!result.phase.active());
        let seen = |id| Observed {
            usb: Usb::Apple(AppleMode::Restore),
            ecid: Some(id),
        };
        assert!(slot.feedback(30, seen(42)).is_none());
        assert!(slot.feedback(29, seen(43)).is_none());
        run.erase(&EraseVerdict::Failed {
            evidence: "failed".into(),
        });
        assert_eq!(phase(), OperationPhase::EraseFailed);

        let reboot = reported(Reboot, now);
        reboot.run.as_ref().unwrap().erase(&confirmed);
        assert_eq!(
            reboot.feedback(29, absent).unwrap().phase,
            OperationPhase::Restarting
        );
    }

    #[test]
    fn a_restart_ends_on_another_identity_or_expiry_and_a_shutdown_has_none() {
        use restorekit::PostRestoreAction::{Reboot, Shutdown};
        let now = Instant::now();
        let port = Port::ALL[0];
        let mut status = attached([Some(29), None, None, None, None]);
        status.ports[0].enabled = true;
        let state = &status.ports[0];
        let mut usb = snapshot();
        let mut slot = reported(Reboot, now);
        assert!(!slot.observe(port, state, &usb, now));
        let end = slot.restart_deadline().unwrap();
        assert!(!slot.observe(port, state, &usb, end - Duration::from_millis(1)));
        assert!(slot.observe(port, state, &usb, end));
        assert!(slot.restart_deadline().is_none() && slot.run.is_none());
        assert!(reported(Shutdown, now).restart_deadline().is_none());
        let mut slot = reported(Reboot, now);
        usb.ports[0].devices = vec![device(port, 0x05ac, 0x1281, Some(43))];
        assert!(slot.observe(port, state, &usb, now));
        assert!(slot.restart_deadline().is_none());
        // A device without an identity, such as a restarting Mac's Debug USB interface, leaves
        // the hold to its deadline.
        let mut slot = reported(Reboot, now);
        usb.ports[0].devices = vec![device(port, 0xabcd, 1, None)];
        assert!(!slot.observe(port, state, &usb, now));
        assert!(slot.restart_deadline().is_some());
    }

    #[test]
    fn one_report_covers_trust_installation_setup_and_a_separate_retry() {
        use OperationPhase as Phase;
        use iasis_api::{
            JobKind, OperationState, PairingPrompt, SetupLanguage, SetupOptions, StepState, Target,
        };
        let target = Target {
            port: Port::ALL[0],
            generation: 7,
            ecid: Some(42),
        };
        let setup = SetupOptions {
            region: SetupLanguage {
                language: "en".into(),
                locale: "en_AU".into(),
            },
            enroll: false,
        };
        let seen = Observed {
            usb: Usb::Apple(AppleMode::Booted),
            ecid: target.ecid,
        };
        let mut observations = [None; PORT_COUNT];
        observations[0] = Some((7, seen));
        let mut slots = Port::ALL.map(|_| PortSlot::default());
        let run = crate::job::Run::restore(
            &TargetTracker {
                hub_serial: 1,
                port: target.port,
                ecid: target.ecid.unwrap(),
            },
            target.generation,
            iasis_api::Operation::Restore,
            Some(&setup),
            Default::default(),
        );
        slots[0] = PortSlot::new(run.clone());
        let feedback = |slots: &[PortSlot; PORT_COUNT]| {
            compose(&observations, Default::default(), slots)[0]
                .unwrap()
                .operation
                .unwrap()
        };
        assert_eq!(feedback(&slots).phase, Phase::Preflight);
        for (message, phase) in [
            (PairingPrompt::Unlock, Phase::Unlock),
            (PairingPrompt::Trust, Phase::Trust),
        ] {
            run.prompt(Some(message));
            assert_eq!(feedback(&slots).phase, phase);
            assert!(run.busy() && run.snapshot().active_restore().is_none());
        }
        run.prompt(None);
        run.image(
            iasis_api::SystemVersion {
                os: "iPadOS".into(),
                version: "27.3".into(),
                build: "24C69".into(),
            },
            Some(&setup),
        )
        .unwrap();
        run.progress(
            &iasis_api::Progress {
                percent: 99,
                name: "Installing".into(),
            },
            None,
        );
        let now = Instant::now();
        slots[0].reported(42, 7, restorekit::PostRestoreAction::Reboot, now);
        run.installed();
        assert_eq!(feedback(&slots).phase, Phase::Restarting);
        let absent = Observed {
            usb: Usb::Absent,
            ecid: None,
        };
        assert_eq!(
            slots[0].feedback(8, absent).unwrap().phase,
            Phase::Restarting
        );
        assert!(
            slots[0]
                .feedback(
                    8,
                    Observed {
                        ecid: Some(43),
                        ..seen
                    }
                )
                .is_none()
        );
        let mut usb = snapshot();
        let mut ipad = device(target.port, 0x05ac, 0x1281, Some(42));
        ipad.apple.as_mut().unwrap().mode = AppleMode::Booted;
        usb.ports[0].devices.push(ipad);
        let mut port = attached([Some(7), None, None, None, None]).ports[0];
        port.enabled = true;
        port.ecid = target.ecid;
        port.observed = Some(seen);
        assert!(slots[0].observe(target.port, &port, &usb, now));
        assert!(!slots[0].restarting());
        assert_eq!(feedback(&slots).phase, Phase::Restarting);
        assert!(slots[0].require_idle(target.port).is_err());
        let mut status = Status::default();
        status.ports[0] = port;
        status.ports[0].operation = Some(feedback(&slots));
        assert!(!status.ports[0].restoring());
        #[cfg(unix)]
        assert!(crate::sharing::apple::target(&status, &usb, target.port).is_some());
        let mut row = crate::view::hub(1, &crate::view::tests::info(), &status)
            .ports
            .remove(0);
        slots[0].describe(&mut row);
        assert!(restarting(&slots[0], &row, &port));
        assert!(!row.restore && row.advance_setup.is_none() && !row.restart && row.dfu.is_none());
        run.complete();
        slots[0].describe(&mut row);
        assert!(!restarting(&slots[0], &row, &port));
        assert_eq!(feedback(&slots).phase, Phase::Setup(StepKind::CheckSetup));
        run.start();
        run.checked_setup(&[StepKind::SetRegion]);
        run.start();
        assert_eq!(feedback(&slots).phase, Phase::Setup(StepKind::Activate));
        assert!(slots[0].require_idle(target.port).is_err());
        run.stop(StepState::Failed, "Activation failed".into());
        assert_eq!(feedback(&slots).phase, Phase::Failed(StepKind::Activate));
        assert!(slots[0].require_idle(target.port).is_ok());
        let retry = crate::job::Run::setup(1, target, &setup, Default::default());
        slots[0] = PortSlot::new(retry.clone());
        retry.start();
        assert_eq!(feedback(&slots).kind, JobKind::AdvanceSetup);
        retry.checked_setup(&StepKind::SETUP);
        assert_eq!(
            retry.snapshot().operations()[0].state,
            OperationState::Complete
        );
        assert!(slots[0].require_idle(target.port).is_ok());
        assert!(!slots[0].observe(target.port, &port, &usb, now + Duration::from_secs(86_400)));
        assert_eq!(feedback(&slots).phase, Phase::Complete);
        assert_eq!(run.snapshot().operations()[1].state, OperationState::Failed);
    }

    #[test]
    fn results_last_until_detach_or_replacement() {
        let now = Instant::now();
        let port = Port::ALL[0];
        let status = attached([Some(29), None, None, None, None]);
        let usb = snapshot();
        let observe = |slot: &mut PortSlot, millis| {
            let at = now + Duration::from_millis(millis);
            slot.observe(port, &status.ports[0], &usb, at)
        };
        let mut done = reported(restorekit::PostRestoreAction::Shutdown, now);
        assert!(!observe(&mut done, 0));
        assert!(!observe(&mut done, 3_600_000));
        assert!(done.run.is_some() && done.require_idle(port).is_ok());
        let mut replaced = snapshot();
        replaced.ports[0]
            .devices
            .push(device(port, 0x05ac, 0x1281, Some(43)));
        assert!(done.observe(port, &status.ports[0], &replaced, now));
        assert!(done.run.is_none());

        let mut done = reported(restorekit::PostRestoreAction::Shutdown, now);
        let mut new = attached([Some(30), None, None, None, None]);
        new.ports[0].ecid = Some(42);
        assert!(done.observe(port, &new.ports[0], &usb, now));
        assert!(done.run.is_none());

        let mut failed = reported(restorekit::PostRestoreAction::Shutdown, now);
        let run = crate::job::Run::setup(
            1,
            iasis_api::Target {
                port,
                generation: 29,
                ecid: Some(42),
            },
            &iasis_api::SetupOptions {
                region: iasis_api::SetupLanguage {
                    language: "en-AU".into(),
                    locale: "en_AU".into(),
                },
                enroll: false,
            },
            Default::default(),
        );
        assert!(!observe(&mut failed, 0));
        // An accepted job supersedes the previous result.
        failed = PortSlot::new(run.clone());
        let empty = Status::default();
        assert!(!failed.observe(port, &empty.ports[0], &usb, now));
        assert!(!observe(&mut failed, 5_000));
        run.stop(iasis_api::StepState::Failed, "Activation failed".into());
        assert!(!observe(&mut failed, 3_600_000));
        assert!(failed.run.is_some());

        // Plugging the same ECID back in must not resurrect a previous failure.
        assert!(failed.observe(port, &empty.ports[0], &usb, now + Duration::from_secs(3601)));
        let mut back = attached([Some(30), None, None, None, None]);
        back.ports[0].ecid = Some(42);
        assert!(!failed.observe(port, &back.ports[0], &usb, now + Duration::from_secs(3602)));
        assert!(failed.run.is_none());
        assert!(run.finished_at().is_some());
    }

    #[test]
    fn a_host_that_cannot_read_setup_offers_the_check() {
        use iasis_api::SetupAction::{Check, Complete};
        // Discovery records an empty read when it fails.
        let empty = SetupRead::default();
        assert_eq!(setup_action(None, false, || true), Some(Check));
        assert_eq!(setup_action(Some(&empty), false, || true), Some(Check));
        assert_eq!(setup_action(Some(&empty), false, || false), None);
        let mut done = SetupRead::default();
        for step in StepKind::SETUP {
            done.finished(step);
        }
        assert_eq!(setup_action(Some(&done), true, || true), Some(Complete));
    }

    #[test]
    fn finished_steps_do_not_guess_what_else_is_left() {
        use StepKind::{Activate, RequestEnrollment, SetRegion};
        let attachment = device(Port::ALL[0], 0x05ac, 0x12ab, Some(42)).attachment;
        let mut known = None;
        finish_step(&mut known, &attachment, SetRegion);
        assert_eq!(known.as_ref().unwrap().1.action(false), None);
        finish_step(&mut known, &attachment, Activate);
        let read = &known.as_ref().unwrap().1;
        assert_eq!(read.action(false), Some(iasis_api::SetupAction::Complete));
        assert_eq!(read.action(true), None);
        finish_step(&mut known, &attachment, RequestEnrollment);
        assert_eq!(
            known.unwrap().1.action(true),
            Some(iasis_api::SetupAction::Complete)
        );
    }

    #[test]
    fn a_restart_does_not_finish_on_the_old_usb_listing() {
        let now = Instant::now();
        let port = Port::ALL[0];
        let mut slot = PortSlot::default();
        slot.signalled(42, 29, now);
        let mut state = attached([Some(29), None, None, None, None]).ports[0];
        state.enabled = true;
        state.ecid = Some(42);
        let mut usb = snapshot();
        let mut mac = device(port, 0x05ac, 0x1905, Some(42));
        mac.apple.as_mut().unwrap().mode = AppleMode::Booted;
        usb.ports[0].devices.push(mac);
        state.observed = Some(observe(&usb, port));
        state.request = Some(iasis_protocol::Request {
            action: PortAction::Restart,
            at_ms: 0,
        });
        assert!(!slot.observe(port, &state, &usb, now));
        assert_eq!(slot.held(), Some(42));

        state.generation += 2;
        state.request = None;
        let back = now + Duration::from_secs(25);
        assert!(slot.observe(port, &state, &usb, back));
        assert!(slot.held().is_none());
    }

    #[test]
    fn a_requested_restart_holds_the_identity_but_not_the_port() {
        let now = Instant::now();
        let port = Port::ALL[0];
        let mut slot = PortSlot::default();
        slot.signalled(42, 29, now);
        assert_eq!(slot.held(), Some(42));
        assert!(!slot.busy());
        assert!(slot.require_idle(port).is_ok());
        let mut operation = reported(restorekit::PostRestoreAction::Reboot, now);
        operation.signalled(43, 29, now);
        assert_eq!(operation.held(), Some(42));
        assert!(operation.busy());
        assert!(operation.require_idle(port).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn sharing_prepares_only_booted_candidates_directly_on_an_idle_occupied_port() {
        let sharing_target = |status: &Status, snapshot: &Snapshot, port| {
            crate::sharing::apple::target(status, snapshot, port)?
                .attachment
                .id()
        };
        let port = Port::ALL[0];
        let mut status = attached([Some(6), None, None, None, None]);
        let mut usb = snapshot();
        usb.ports[0]
            .devices
            .push(device(port, 0x05ac, 0x12ab, None));
        let expected = usb.ports[0].devices[0].attachment.id().unwrap();
        #[cfg(target_os = "linux")]
        assert_eq!(expected, topology::linux_usb_id(1, 1, &[3, 1]).unwrap());
        assert_eq!(sharing_target(&status, &usb, port), Some(expected));
        let apple = usb.ports[0].devices[0].apple.as_mut().unwrap();
        apple.mode = AppleMode::Restore;
        assert_eq!(sharing_target(&status, &usb, port), None);
        usb.ports[0].devices[0].apple.as_mut().unwrap().mode = AppleMode::Booted;
        status.ports[0].operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 42,
            phase: OperationPhase::Running,
            progress: 0,
        });
        assert_eq!(sharing_target(&status, &usb, port), None);
        status.ports[0].operation = None;
        usb.ports[0].devices[0].topology.port_chain.push(2);
        assert_eq!(sharing_target(&status, &usb, port), None);
        usb.ports[0].devices[0] = device(port, 0x05ac, 0x1905, None);
        assert_eq!(sharing_target(&Status::default(), &usb, port), None);
        assert_eq!(sharing_target(&status, &usb, port), Some(expected));
        usb.ports[0].devices[0].vendor_id = 0x17ef;
        assert_eq!(sharing_target(&status, &usb, port), None);
        for product in [0x1227, 0x1281, 0x1881, 0xffff] {
            usb.ports[0].devices[0] = device(port, 0x05ac, product, None);
            assert_eq!(sharing_target(&status, &usb, port), None);
        }
    }

    #[test]
    fn a_conflicting_usb_model_waits_for_the_board_and_cannot_replace_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("device-models.json");
        let port = Port::ALL[0];
        let booted = descriptor(
            port,
            0x05ac,
            0x12ab,
            0x0711,
            Some("iPad"),
            Some("00008020000000000000002A"),
        );
        let mut usb = snapshot();
        usb.ports[0].devices.push(booted.clone());
        assert_eq!(crate::identity::confirmation_ecid(&usb, port), Some(42));
        let stale = |hardware: Option<(u16, u8)>| {
            serde_json::json!({
                "000000000000002a": {"identifier": "iPad7,11", "hardware": hardware}
            })
        };
        for cache in [
            serde_json::json!({}),
            stale(None),
            stale(Some((0x8010, 0x1c))),
        ] {
            std::fs::write(&path, cache.to_string()).unwrap();
            let models = Models::open(path.clone());
            remember_models(&usb, &models);
            let host = crate::view::Host {
                store: None,
                models: &models,
            };
            let name = crate::view::known_name(Some(42), Some(&booted), &host);
            assert_eq!(name.as_deref(), Some("iPad"));
            assert!(models.supports_setup(Some(42), Some(&booted)));
            assert_eq!(models.model(42).unwrap().hardware(), None);
            let saved = Models::open(path.clone()).model(42).unwrap();
            assert_eq!(saved.chip(), Some(0x8020));
            assert_eq!(saved.identifier(), None);
        }

        let models = Models::open(path.clone());
        models.remember_board(&booted, 0x8010, 0x1c);
        assert_eq!(models.model(42).unwrap().hardware(), None);
        models.remember_board(&booted, 0x8020, 0x24);
        remember_models(&usb, &models);
        let running = Models::open(path.clone()).model(42).unwrap();
        assert_eq!(running.identifier(), Some("iPad11,6"));
        assert_eq!(running.hardware(), Some((0x8020, 0x24)));

        // Older agents could also save the USB name alongside the real board.
        let mixed = serde_json::json!({
            "000000000000002a": {"identifier":"iPad7,11", "hardware":[0x8020, 0x26]}
        });
        std::fs::write(&path, mixed.to_string()).unwrap();
        let known = Models::open(path.clone()).model(42).unwrap();
        assert_eq!(known.identifier(), Some("iPad11,7"));

        for (board, identifier) in [(0x24, "iPad11,6"), (0x26, "iPad11,7")] {
            let serial = format!("CPID:8020 BDID:{board:02X} ECID:2A");
            let recovery = descriptor(port, 0x05ac, 0x1281, 0, None, Some(&serial));
            usb.ports[0].devices = vec![recovery];
            remember_models(&usb, &Models::open(path.clone()));
            usb.ports[0].devices = vec![booted.clone()];
            let models = Models::open(path.clone());
            remember_models(&usb, &models);
            let model = models.model(42).unwrap();
            assert_eq!(model.identifier(), Some(identifier));
            assert_eq!(model.hardware(), Some((0x8020, board)));
        }
    }

    #[test]
    fn a_target_keeps_its_identity_while_its_attachment_lasts() {
        use crate::images::{Store, tests::Shelf};
        use iasis_api::PortView;
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("cache")).unwrap();
        std::fs::write(dir.path().join("cache/index.json"), r#"{"images":[],"models":[],"devices":[{"identifier":"iPad13,18","name":"iPad (10th generation)","hardware":[]}]}"#).unwrap();
        let store = Store::open(
            dir.path().join("cache"),
            dir.path(),
            Shelf::offline(),
            Arc::default(),
        )
        .unwrap();
        let info = crate::view::tests::info();
        let path = dir.path().join("device-models.json");
        let models = Models::open(path.clone());
        let one = Port::ALL[0];
        let render = |status: &Status, usb: &Snapshot, models: &Models| -> PortView {
            let mut hub = crate::view::hub(1, &info, status);
            let unnamed = crate::view::describe_devices(
                &mut hub,
                1,
                status,
                usb,
                &crate::view::Host {
                    store: Some(&store),
                    models,
                },
            );
            let mut row = hub.ports.remove(0);
            // As shown once identification has had its time.
            let settled = crate::view::Context {
                identifying_ms: crate::view::IDENTIFYING_MS,
                uptime_ms: 0,
                restarting: false,
                job: None,
                supply: hub.supply,
            };
            crate::view::present(&mut row, &status.ports[0], &settled, unnamed[0]);
            row
        };
        let sample = |status: &mut Status, usb: &Snapshot, models: &Models| {
            remember_models(usb, models);
            let seen = observe(usb, one);
            status.ports[0].observed = Some(seen);
            status.ports[0].ecid = seen.identity(status.ports[0].ecid);
            render(status, usb, models)
        };
        let mut status = attached([Some(5), None, None, None, None]);
        let mut usb = snapshot();
        let apple = |ecid, model: &str| {
            let mut device = device(one, 0x05ac, 0x12ab, None);
            let apple = device.apple.as_mut().unwrap();
            apple.identity = Identity::Known {
                ecid,
                source: IdentitySource::UsbSerial,
            };
            apple.model = Some(model.into());
            device
        };
        let unknown = sample(&mut status, &usb, &models);
        assert!(unknown.device.is_none() && unknown.ecid.is_none());

        status.ports[0].debug_actions = DebugActions::Listed([0; iasis_protocol::MAX_ACTIONS]);
        let apple_pd = sample(&mut status, &usb, &models);
        assert_eq!(apple_pd.device.as_deref(), Some("Apple Device"));
        assert!(apple_pd.ecid.is_none());
        status.ports[0].debug_actions = DebugActions::Silent;

        for (vendor, name) in [(0x05ac, "Apple Device"), (0x045e, "Controller")] {
            let mut other = device(one, vendor, 0x12ab, None);
            other.product = Some("Controller".into());
            usb.ports[0].devices = vec![other];
            assert_eq!(
                sample(&mut status, &usb, &models).device.as_deref(),
                Some(name)
            );
        }
        usb.ports[0].devices.clear();

        let mut ipad = apple(42, "iPad13,18");
        ipad.apple.as_mut().unwrap().serial = Some("TESTSERIAL".into());
        usb.ports[0].devices.push(ipad);
        // The identifier arrives after the descriptor but before the hub echoes it.
        status.ports[0].observed = Some(Observed {
            usb: Usb::Apple(AppleMode::Booted),
            ecid: None,
        });
        let naming = render(&status, &usb, &models);
        assert_eq!(naming.device.as_deref(), Some("iPad (10th generation)"));
        assert!(
            naming.ecid.is_none() && !naming.restart && !naming.restore && naming.dfu.is_none()
        );

        let row = sample(&mut status, &usb, &models);
        assert_eq!(row.device.as_deref(), Some("iPad (10th generation)"));
        assert_eq!(row.ecid.as_deref(), Some("000000000000002a"));
        assert_eq!(row.mode, Some(iasis_api::DeviceMode::Booted));
        assert_eq!(
            (row.link, row.link_mbps),
            (Some(iasis_api::UsbLink::Usb2), Some(480))
        );
        // An older link sample cannot override the direct device's enumerated rate.
        status.ports[0].link = Some(iasis_protocol::Link::Usb3);
        let superspeed = sample(&mut status, &usb, &models);
        assert_eq!(
            (superspeed.link, superspeed.link_mbps),
            (Some(iasis_api::UsbLink::Usb2), Some(480))
        );
        status.ports[0].link = None;

        usb.ports[0].devices[0].topology.port_chain.push(1);
        let leaving = render(&status, &usb, &models);
        assert_eq!((&leaving.device, leaving.kind), (&row.device, row.kind));
        assert!(leaving.ecid.is_none() && leaving.serial.is_none() && leaving.mode.is_none());
        assert!(!leaving.restore && !leaving.restart && leaving.dfu.is_none());

        usb.ports[0].devices.clear();
        let gap = render(&status, &usb, &models);
        assert_eq!(gap.device, row.device);
        assert_eq!(gap.mode, row.mode);
        assert_eq!(gap.usb, row.usb);
        assert!(!gap.restore && gap.dfu.is_none() && !gap.restart && gap.advance_setup.is_none());
        usb.ports[0].devices.push(apple(77, "iPad13,18"));
        let replacement = render(&status, &usb, &models);
        assert!(replacement.ecid.is_none() && replacement.mode.is_none());
        assert_eq!(replacement.usb, Some(iasis_api::Usb::Apple));
        assert!(replacement.usb_device.is_some() && replacement.serial.is_none());
        assert!(!replacement.restore && replacement.dfu.is_none() && !replacement.restart);
        usb.ports[0].devices.clear();
        let silent = sample(&mut status, &usb, &models);
        assert_eq!(silent.device, row.device);
        assert_eq!(silent.ecid, row.ecid);
        assert!(silent.mode.is_none());

        let recovery =
            |pid| descriptor(one, 0x05ac, pid, 0, None, Some("CPID:8101 BDID:14 ECID:2A"));
        usb.ports[0].devices.push(recovery(0x1227));
        let dfu = sample(&mut status, &usb, &models);
        assert_eq!(dfu.device, row.device);
        assert_eq!(dfu.serial.as_deref(), Some("TESTSERIAL"));
        assert_eq!(dfu.mode, Some(iasis_api::DeviceMode::Dfu));

        // A cable that holds its own attachment can change devices.
        usb.ports[0].devices = vec![apple(99, "iPhone16,1")];
        let swapped = sample(&mut status, &usb, &models);
        assert_eq!(swapped.model.as_deref(), Some("iPhone16,1"));
        assert_eq!(swapped.device.as_deref(), Some("iPhone 15 Pro"));
        assert!(swapped.serial.is_none());
        assert_eq!(swapped.ecid.as_deref(), Some("0000000000000063"));

        status = attached([Some(6), None, None, None, None]);
        usb.ports[0].devices.clear();
        let reattached = sample(&mut status, &usb, &models);
        assert!(reattached.device.is_none() && reattached.ecid.is_none());
        let host = crate::view::Host {
            store: Some(&store),
            models: &models,
        };
        for (usb, ecid, expected) in [
            (Usb::Apple(AppleMode::Kis), None, true),
            (Usb::Apple(AppleMode::Booted), None, true),
            (Usb::Apple(AppleMode::Booted), Some(77), false),
            (Usb::Apple(AppleMode::Dfu), None, false),
            (Usb::Other, None, false),
            (Usb::Ambiguous, None, false),
        ] {
            let mut shown = reattached.clone();
            let restarting = restarting_target(
                &mut shown,
                &status.ports[0],
                Observed { usb, ecid },
                Some(42),
                &host,
            );
            assert_eq!(restarting, expected);
            assert_eq!(
                shown.device.as_ref(),
                expected.then_some(row.device.as_ref().unwrap())
            );
            assert_eq!(shown.ecid, None);
            assert_eq!(shown.serial, None);
        }
        let mut detached = reattached.clone();
        detached.occupied = false;
        let other = Observed {
            usb: Usb::Other,
            ecid: None,
        };
        assert!(!restarting_target(
            &mut detached,
            &PortStatus::default(),
            other,
            Some(42),
            &host
        ));
        assert!(detached.device.is_none());
        usb.ports[0].devices.push(recovery(0x1281));
        let later = sample(&mut status, &usb, &Models::open(path));
        assert_eq!(later.device, row.device);
        assert!(later.serial.is_none());
    }

    #[test]
    fn identity_ends_with_another_device_and_ignores_port_dfu() {
        let seen = |usb, ecid| Observed { usb, ecid };
        let dfu = seen(Usb::Apple(AppleMode::Dfu), Some(42));
        assert_eq!(dfu.identity(None), Some(42));
        assert_eq!(seen(Usb::Absent, None).identity(Some(42)), Some(42));
        assert_eq!(
            seen(Usb::Apple(AppleMode::Booted), None).identity(Some(42)),
            Some(42)
        );
        assert_eq!(
            seen(Usb::Apple(AppleMode::PortDfu), Some(7)).identity(Some(42)),
            Some(42)
        );
        assert_eq!(seen(Usb::Other, None).identity(Some(42)), None);
        assert_eq!(seen(Usb::Ambiguous, None).identity(Some(42)), None);
    }

    #[test]
    fn a_connector_reports_the_mode_of_the_one_device_directly_on_it() {
        let [one, two, three, four, five] = Port::ALL;
        let mut usb = snapshot();
        let absent = Observed {
            usb: Usb::Absent,
            ecid: None,
        };
        assert_eq!(observe(&usb, one), absent);
        usb.ports[0]
            .devices
            .push(device(one, 0x05ac, 0x1227, Some(42)));
        usb.ports[1].devices.push(device(two, 0x05ac, 0x1881, None));
        usb.ports[2]
            .devices
            .push(device(three, 0x05ac, 0x12ab, None));
        usb.ports[3]
            .devices
            .push(device(four, 0x045e, 0x0b12, None));
        usb.ports[4]
            .devices
            .push(device(five, 0x05ac, 0x1281, Some(7)));
        let mode = |usb: &Snapshot, port| observe(usb, port).usb;
        assert_eq!(
            observe(&usb, one),
            Observed {
                usb: Usb::Apple(AppleMode::Dfu),
                ecid: Some(42)
            }
        );
        assert_eq!(mode(&usb, two), Usb::Apple(AppleMode::Kis));
        assert_eq!(mode(&usb, three), Usb::Apple(AppleMode::Booted));
        assert_eq!(mode(&usb, four), Usb::Other);
        assert_eq!(mode(&usb, five), Usb::Apple(AppleMode::Recovery));
        usb.ports[1].devices[0].apple = Some(AppleDevice {
            model: None,
            mode: AppleMode::KisDfu,
            identity: Identity::Known {
                ecid: 9,
                source: IdentitySource::Kis,
            },
            serial_chip: None,
            hardware: Some((0x8142, 0x24)),
            serial: None,
        });
        assert!(observe(&usb, two).dfu());
        assert_eq!(observe(&usb, two).ecid, Some(9));

        // A hub, multiple devices or a duplicate ECID makes the target ambiguous.
        usb.ports[3]
            .devices
            .push(device(four, 0x05ac, 0x1227, Some(5)));
        assert_eq!(mode(&usb, four), Usb::Ambiguous);
        usb.ports[2].devices[0].topology.port_chain.push(1);
        assert_eq!(mode(&usb, three), Usb::Ambiguous);
        usb.ports[4].devices[0] = device(five, 0x05ac, 0x1227, Some(42));
        assert_eq!(mode(&usb, one), Usb::Ambiguous);
        assert_eq!(mode(&usb, five), Usb::Ambiguous);
    }

    #[test]
    fn a_session_timeout_keeps_power_protected_until_the_new_host_reconciles_the_attachment() {
        use iasis_firmware::host_session::{Session, power_requirements};
        use iasis_protocol::HOST_SESSION_MS;

        let session = Session::default();
        let mut status = attached([Some(7), None, None, None, None]);
        let port = &mut status.ports[0];
        let running = OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 42,
            phase: OperationPhase::Running,
            progress: 40,
        };
        let mut slots = Port::ALL.map(|_| PortSlot::default());
        slots[0].worker = Some(PortJob {
            generation: 7,
            status: running,
            download: None,
        });
        let mut seen: Seen = [None; PORT_COUNT];
        let absent = Observed {
            usb: Usb::Absent,
            ecid: None,
        };
        seen[0] = Some((7, absent));
        let report = |seen: &Seen, slots: &[PortSlot; PORT_COUNT]| HostReport {
            session: HostSession {
                id: 2,
                restore_ready: true,
                internet_sharing: false,
                restore_remaining_secs: None,
            },
            ports: compose(seen, Default::default(), slots),
        };
        let apply = |port: &mut PortStatus, report: HostReport, now| {
            let entry = session
                .active(now)
                .filter(|host| *host == report.session)
                .and_then(|_| iasis_firmware::host_session::entry(&report, 0, port));
            port.observed = entry.map(|entry| entry.observed);
            if let Some(entry) = entry {
                port.ecid = entry.observed.identity(port.ecid);
                port.operation = iasis_firmware::host_session::feedback(port.ecid, entry);
            }
        };
        let mut first = report(&seen, &slots);
        first.session.id = 1;
        assert!(session.report(first.session, 0));
        apply(port, first, 0);
        assert!(port.live_operation());
        assert_eq!(port.operation, Some(running));

        let after_timeout = HOST_SESSION_MS + 1;
        assert_eq!(session.active(after_timeout), None);
        assert!(!session.report(first.session, after_timeout));
        apply(port, first, after_timeout);
        assert!(!port.live_operation());
        let held = power_requirements(port);
        assert!(held.keep_host_feed && held.protect_contract);

        let resumed = report(&seen, &slots);
        assert!(session.report(resumed.session, after_timeout));
        apply(port, resumed, after_timeout);
        assert!(port.live_operation());
        assert_eq!(power_requirements(port), held);
        seen[0] = Some((
            7,
            Observed {
                usb: Usb::Apple(AppleMode::Dfu),
                ecid: Some(42),
            },
        ));
        apply(port, report(&seen, &slots), after_timeout);
        assert_eq!(port.operation, Some(running));

        // A replacement can appear behind the same active cable.
        seen[0] = Some((
            7,
            Observed {
                usb: Usb::Apple(AppleMode::Booted),
                ecid: Some(43),
            },
        ));
        apply(port, report(&seen, &slots), after_timeout);
        assert_eq!(port.ecid, Some(43));
        assert_eq!(power_requirements(port), Default::default());
        assert_eq!(port.operation, None);

        port.operation = Some(running);
        seen[0] = Some((
            7,
            Observed {
                usb: Usb::Other,
                ecid: None,
            },
        ));
        apply(port, report(&seen, &slots), after_timeout);
        assert!(
            port.operation.is_none(),
            "an observed replacement releases the hold"
        );
        port.operation = Some(running);
        slots[0].worker = None;
        seen[0] = Some((7, absent));
        apply(port, report(&seen, &slots), after_timeout);
        assert!(!port.operating());
    }

    #[test]
    fn late_worker_cleanup_cannot_clear_a_new_restore_on_the_same_port() {
        let work = Work::new(1, Default::default());
        let port = Port::ALL[0];
        let start = || {
            let run = crate::job::Run::restore(
                &TargetTracker {
                    hub_serial: 1,
                    port,
                    ecid: 42,
                },
                7,
                iasis_api::Operation::Restore,
                None,
                Default::default(),
            );
            work.ports.lock().unwrap()[0] = PortSlot::new(run.clone());
            run
        };
        let old = start();
        old.stop(iasis_api::StepState::Failed, "Disconnected".into());
        let new = start();
        work.job(
            &new,
            Some(PortJob {
                generation: 7,
                status: OperationStatus {
                    kind: iasis_protocol::JobKind::Restore,
                    ecid: 42,
                    phase: OperationPhase::Running,
                    progress: 40,
                },
                download: None,
            }),
        );
        work.job(&old, None);
        assert!(work.restoring()[port.index()]);

        // A refresh can retire a completed run before its worker sends the final clear.
        new.stop(iasis_api::StepState::Failed, "Disconnected".into());
        work.ports.lock().unwrap()[0].observe(
            port,
            &PortStatus::default(),
            &snapshot(),
            Instant::now(),
        );
        work.job(&new, None);
        assert!(!work.restoring()[port.index()]);
        let slots = work.ports.lock().unwrap();
        assert!(slots[0].run.is_none() && slots[0].worker.is_none());
    }

    #[test]
    fn debug_usb_keeps_power_for_the_running_restore_only() {
        use iasis_firmware::host_session::{entry, feedback, power_requirements};
        let one = Port::ALL[0];
        let ecid = 0x000E_0000_A515_0015;
        let mut usb = snapshot();
        let debug = device(one, 0x05ac, 0x1881, None);
        let mut anonymous = descriptor(one, 0x05ac, 0x12ac, 0x1705, None, None);
        anonymous.topology.port_chain.push(1);
        let mut direct = descriptor(
            one,
            0x05ac,
            0x12ac,
            0x1705,
            None,
            Some("00008140-000E0000A5150015"),
        );
        direct.speed = Speed::SuperPlus;
        direct.topology.port_chain[0] = 4;
        usb.ports[0].superspeed = Companion::Mapped {
            topology: direct.topology.clone(),
        };
        usb.ports[0].devices = vec![debug, anonymous, direct.clone()];
        let mut status = attached([Some(7), None, None, None, None]);
        let run = crate::job::Run::restore(
            &TargetTracker {
                hub_serial: 1,
                port: one,
                ecid,
            },
            7,
            iasis_api::Operation::Restore,
            None,
            Default::default(),
        );
        let mut slots = Port::ALL.map(|_| PortSlot::default());
        slots[0] = PortSlot::new(run.clone());
        slots[0].worker = Some(PortJob {
            generation: 7,
            status: OperationStatus {
                kind: iasis_protocol::JobKind::Restore,
                ecid,
                phase: OperationPhase::Running,
                progress: 40,
            },
            download: None,
        });
        let mut observer = Observer::default();
        let mut now = Instant::now();
        let mut check = |usb: &Snapshot, generation, protected: bool| {
            status.ports[0].generation = generation;
            slots[0].observe(one, &status.ports[0], usb, now);
            observer.sample(&status, usb, now);
            now += AGREE;
            let seen = observer.sample(&status, usb, now);
            let report = HostReport {
                ports: compose(&seen, Default::default(), &slots),
                session: HostSession {
                    id: 1,
                    restore_ready: true,
                    internet_sharing: false,
                    restore_remaining_secs: None,
                },
            };
            let port = &mut status.ports[0];
            let entry = entry(&report, 0, port).unwrap();
            assert_eq!(entry.observed.usb, Usb::Ambiguous);
            assert_eq!(entry.restore_access, RestoreAccess::Unavailable);
            assert!(usb.target(one).is_none());
            port.ecid = entry.observed.identity(port.ecid);
            port.operation = feedback(port.ecid, entry);
            let power = power_requirements(port);
            assert_eq!(power.keep_host_feed, protected);
            assert_eq!(power.protect_contract, protected);
            assert_eq!(
                slots[0].held_on(generation, true, entry.observed),
                protected.then_some(ecid)
            );
        };
        check(&usb, 7, true);
        usb.ports[1].devices.push(direct.clone());
        check(&usb, 7, false);
        usb.ports[1].devices.clear();
        usb.ports[0].devices[2].apple = descriptor(
            one,
            0x05ac,
            0x12ac,
            0x1705,
            None,
            Some("00008140-000E0000A5150016"),
        )
        .apple;
        check(&usb, 7, false);
        usb.ports[0].devices[2] = direct;
        check(&usb, 8, false);
        check(&usb, 7, true);
        run.fail(&anyhow!("interrupted"));
        check(&usb, 7, false);
    }

    #[test]
    fn worker_progress_follows_the_same_device_through_a_restart() {
        let job = |phase| OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 42,
            phase,
            progress: 50,
        };
        let seen = |ecid| Observed {
            usb: Usb::Apple(AppleMode::Booted),
            ecid,
        };
        let on = |generation, phase| PortJob {
            generation,
            status: job(phase),
            download: (phase == OperationPhase::Preparing).then(|| Download {
                image: "iPad.ipsw".into(),
                percent: 40,
            }),
        };
        let mut slots = Port::ALL.map(|_| PortSlot::default());
        slots[0].worker = Some(on(3, OperationPhase::Preparing));
        slots[1].worker = Some(on(2, OperationPhase::Running));
        let view: Seen = [
            Some((3, seen(None))),
            Some((4, seen(None))),
            None,
            None,
            None,
        ];
        let report = compose(&view, Default::default(), &slots);
        assert_eq!(
            report[0].unwrap().operation,
            Some(job(OperationPhase::Preparing))
        );
        assert_eq!(report[0].unwrap().fetch, Some(40));
        assert_eq!(report[1].unwrap().operation, None);
        assert_eq!(report[1].unwrap().fetch, None);
        let mut returned = view;
        returned[1] = Some((4, seen(Some(42))));
        let report = compose(&returned, Default::default(), &slots);
        assert_eq!(
            report[1].unwrap().operation,
            Some(job(OperationPhase::Running))
        );
        assert_eq!(report[1].unwrap().fetch, None);
        slots[1].worker = Some(on(2, OperationPhase::Preparing));
        let report = compose(&returned, Default::default(), &slots);
        assert_eq!(report[1].unwrap().fetch, Some(40));
        let replaced: Seen = [
            Some((3, seen(Some(8)))),
            Some((4, seen(Some(7)))),
            None,
            None,
            None,
        ];
        let report = compose(&replaced, Default::default(), &slots);
        assert_eq!(report[0].unwrap().operation, None);
        assert_eq!(report[0].unwrap().fetch, None);
        assert_eq!(report[1].unwrap().operation, None);
    }

    #[test]
    fn current_readings_are_coalesced_between_health_reads() {
        let mut view = View::default();
        let mut status = Status::default();
        let now = Instant::now();
        status.ports[0].current_ua = Some(500_000);
        assert!(!view.power_changed(None, &status, now));
        let before = status;
        status.ports[0].current_ua = Some(510_000);
        assert!(!view.power_changed(Some(&before), &status, now + HEALTH / 2));
        assert!(view.power_changed(Some(&status), &status, now + HEALTH));
        assert!(!view.power_changed(Some(&status), &status, now + HEALTH * 2));
    }

    #[test]
    fn a_port_is_reported_once_two_samples_agree_on_its_attachment() {
        let one = Port::ALL[0];
        let mut observer = Observer::default();
        let mut usb = snapshot();
        usb.ports[0].devices.push(device(one, 0x05ac, 0x12ab, None));
        let booted = Observed {
            usb: Usb::Apple(AppleMode::Booted),
            ecid: None,
        };
        let dfu = Observed {
            usb: Usb::Apple(AppleMode::Dfu),
            ecid: Some(42),
        };
        let start = Instant::now();
        let mut at = start;
        // Samples are spaced by AGREE unless specified otherwise.
        let mut look = |observer: &mut Observer, status: &Status, usb: &Snapshot, wait| {
            at += wait;
            observer.sample(status, usb, at)
        };
        let status = attached([Some(3), None, None, None, None]);
        assert_eq!(look(&mut observer, &status, &usb, AGREE)[0], None);
        assert_eq!(look(&mut observer, &status, &usb, AGREE / 2)[0], None);
        assert_eq!(
            observer.settles_at(),
            Some(start + AGREE + AGREE),
            "the view is due once it has held"
        );
        assert_eq!(
            look(&mut observer, &status, &usb, AGREE / 2),
            [Some((3, booted)), None, None, None, None]
        );
        assert_eq!(observer.settles_at(), None);

        // The OS can still list a detached target after the hub reports its replacement.
        let status = attached([Some(5), None, None, None, None]);
        assert_eq!(look(&mut observer, &status, &usb, AGREE)[0], None);
        usb.ports[0].devices[0] = device(one, 0x05ac, 0x1227, Some(42));
        assert_eq!(look(&mut observer, &status, &usb, AGREE)[0], None);
        assert_eq!(look(&mut observer, &status, &usb, AGREE)[0], Some((5, dfu)));

        // A change on the same attachment keeps the last agreed view until
        // the new one has held.
        usb.ports[0].devices.clear();
        assert_eq!(look(&mut observer, &status, &usb, AGREE)[0], Some((5, dfu)));
        assert_eq!(
            look(&mut observer, &status, &usb, AGREE)[0],
            Some((
                5,
                Observed {
                    usb: Usb::Absent,
                    ecid: None
                }
            ))
        );
        let status = attached([None; PORT_COUNT]);
        assert_eq!(
            look(&mut observer, &status, &usb, AGREE),
            [None; PORT_COUNT]
        );
    }

    #[test]
    fn a_silent_target_reached_only_through_debug_usb_is_asked_once_per_attachment() {
        let listed = |ids: &[u16]| {
            let mut list = [0; iasis_protocol::MAX_ACTIONS];
            list[..ids.len()].copy_from_slice(ids);
            let mut state = attached([Some(3), None, None, None, None]).ports[0];
            state.debug_actions = DebugActions::Listed(list);
            state
        };
        let neo = listed(&[
            0x4606, 0x0606, 0x0206, 0x0306, 0x0106, 0x0105, 0x0303, 0x0803, 0x0809, 0x0103,
        ]);
        let seen = |generation, usb| Some((generation, Observed { usb, ecid: None }));
        let silent = seen(3, Usb::Absent);
        let looked = u64::from(IDENTIFY_MS);
        assert!(presentable(&neo, silent, looked, None));

        let port = Port::ALL[0];
        let mut status = Status {
            uptime_ms: looked,
            ..Status::default()
        };
        status.ports[0] = neo;
        let mut view = View {
            sample: Some((status, snapshot())),
            ..View::default()
        };
        view.observer.stable[0] = silent;
        assert_eq!(view.presentation_candidate(port), Some(3));
        view.sample.as_mut().unwrap().1.ports[0]
            .devices
            .push(device(port, 0x05ac, 0x1227, Some(42)));
        assert_eq!(view.presentation_candidate(port), None);
        view.sample.as_mut().unwrap().1.ports[0].devices.clear();
        view.record_presentation(port, 3);
        assert_eq!(view.presentation_candidate(port), None);

        // The Neo's other connector advertises the same actions as the M5's.
        let other = listed(&[0x4606, 0x0106, 0x0105, 0x0303, 0x0803, 0x0809, 0x0103]);
        assert!(!presentable(&other, silent, looked, None));
        assert!(!presentable(&neo, silent, looked, Some(3)));
        assert!(presentable(&neo, silent, looked, Some(2)));
        assert!(!presentable(&neo, silent, looked - 1, None));
        let booted = seen(3, Usb::Apple(AppleMode::Booted));
        assert!(!presentable(&neo, booted, looked, None));
        assert!(!presentable(&neo, seen(2, Usb::Absent), looked, None));
        let mut requested = neo;
        requested.request = Some(iasis_protocol::Request {
            action: PortAction::Dfu,
            at_ms: 0,
        });
        assert!(!presentable(&requested, silent, looked, None));
        requested.request.as_mut().unwrap().action = PortAction::Restart;
        assert!(!presentable(&requested, silent, looked, None));
        let mut restored = neo;
        restored.operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 1,
            phase: OperationPhase::Complete,
            progress: 100,
        });
        assert!(presentable(&restored, silent, looked, None));
        let mut waiting = neo;
        waiting.state = PortState::Ready;
        assert!(!presentable(&waiting, silent, looked, None));
        // Direct USB is available on the M1 and M5. Mapping Debug USB hides an iPad's normal
        // USB interface.
        for ids in [
            &[
                0x4606, 0x0606, 0x0206, 0x0301, 0x0306, 0x0106, 0x0105, 0x0303, 0x0803, 0x0809,
                0x0103,
            ][..],
            &[
                0x4606, 0x0606, 0x0206, 0x0306, 0x0106, 0x0109, 0x0105, 0x0303, 0x0803, 0x0809,
                0x0103,
            ],
            &[
                0x4606, 0x0206, 0x0306, 0x0606, 0x030a, 0x0b11, 0x0106, 0x0105, 0x0303, 0x0803,
                0x0809, 0x0103,
            ],
            &[
                0x4606, 0x0206, 0x0306, 0x0606, 0x0607, 0x0410, 0x030a, 0x0106, 0x0105,
            ],
            &[
                0x0206, 0x0306, 0x0606, 0x0d06, 0x0b05, 0x0106, 0x0105, 0x0303, 0x0803, 0x0809,
                0x0103,
            ],
        ] {
            assert!(
                !presentable(&listed(ids), silent, looked, None),
                "{ids:04x?}"
            );
        }
        for actions in [DebugActions::Pending, DebugActions::Silent] {
            let mut quiet = neo;
            quiet.debug_actions = actions;
            assert!(!presentable(&quiet, silent, looked, None));
        }
    }

    #[test]
    fn a_port_waiting_for_vbus_uses_the_attachment_time_until_power_up() {
        let mut observer = Observer::default();
        let mut status = attached([Some(5), None, None, None, None]);
        let usb = snapshot();
        let now = Instant::now();
        let attached = u64::from(u32::MAX) - 10;
        status.ports[0].attached_ms = attached as u32;
        status.ports[0].state = PortState::Debouncing;
        status.uptime_ms = attached + 50;
        observer.sample(&status, &usb, now);
        assert_eq!(observer.identify_from_ms[0], attached);
        status.uptime_ms += crate::view::IDENTIFYING_MS;
        observer.sample(&status, &usb, now);
        assert_eq!(observer.identify_from_ms[0], attached);
        status.ports[0].state = PortState::Ready;
        observer.sample(&status, &usb, now);
        assert_eq!(observer.identify_from_ms[0], status.uptime_ms);
    }

    #[test]
    fn discovery_starts_at_power_up_and_survives_a_brief_usb_gap() {
        let one = Port::ALL[0];
        let mut status = attached([Some(5), None, None, None, None]);
        let mut usb = snapshot();
        let mut observer = Observer::default();
        let start = Instant::now();
        let mut sample = |ms, state, usb: &Snapshot| {
            status.uptime_ms = ms;
            status.ports[0].state = state;
            let seen = observer.sample(&status, usb, start + Duration::from_millis(ms))[0];
            (seen, observer.identify_from_ms[0])
        };

        assert_eq!(sample(1_000, PortState::WaitingPower, &usb), (None, 0));
        assert_eq!(sample(10_000, PortState::Ready, &usb), (None, 10_000));
        let ipad = device(one, 0x05ac, 0x12ab, Some(42));
        usb.ports[0].devices.push(ipad.clone());
        sample(10_100, PortState::Contract, &usb);
        let found = sample(10_350, PortState::Contract, &usb);
        assert_eq!(found, (Some((5, observe(&usb, one))), 10_000));
        usb.ports[0].devices.clear();
        assert_eq!(sample(10_485, PortState::Contract, &usb), found);
        usb.ports[0].devices.push(ipad);
        assert_eq!(sample(10_498, PortState::Contract, &usb), found);
        usb.ports[0].devices[0] = device(one, 0x05ac, 0x12ab, Some(77));
        assert_eq!(sample(10_600, PortState::Contract, &usb), (None, 10_600));
        assert_eq!(
            sample(10_850, PortState::Contract, &usb).0,
            Some((5, observe(&usb, one)))
        );
    }
}
