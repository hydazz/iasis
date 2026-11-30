//! Each restore or revive job follows one target across hub sessions.

use std::{
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

mod run;
pub(crate) use run::{PortWork, Run};

use anyhow::{Context, Result, bail, ensure};
use iasis_api::{PortView, StepState, SystemVersion, Target};
use iasis_protocol::{
    self as protocol, CommandError, CommandResult, DebugActions, Gesture, Port, PortAction,
    PortStatus, RestoreAccess, RestoreArm, RestoreDecision, RestorePhase, RestoreStatus, Status,
};

use restorekit::PostRestoreAction;

use crate::{
    agent::Attendance,
    dfu::{self, Attempt, Outcome, Signal},
    history::{Explained, Reason, Token, history, private, reason},
    host::{Awaiting, Link, PortJob},
    identity::{
        AppleMode, Observation, TargetTracker,
        models::{DeviceModel, Models},
    },
    images::{Lease, Store},
    restore::{Operation, PreparedIpsw, RestoreEngine, RestoreState, Timing, Worker},
    topology::Snapshot,
    watch::Watch,
};

/// Allow a device to disappear temporarily while restarting into DFU or recovery.
const ABSENCE: Duration = Duration::from_secs(30);
const DFU_ENTRY: Duration = Duration::from_secs(30);
const RECOVERY_ENTRY: Duration = Duration::from_secs(120);
const LOOK: Duration = Duration::from_secs(1);
/// Retry transport failures that leave the target in a restorable mode.
const RELAUNCHES: u32 = 3;

const BOOTED_UNREACHABLE: &str =
    "The host can't reach the running device. Unlock it or put it in recovery, then try again.";

/// Devices can take 45 seconds to reappear after a successful restore.
const RESTART: Duration = Duration::from_secs(60);
/// Setup can finish in a fraction of a second. Leave time to read the result.
const RESULT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct PortSlot {
    pub run: Option<PortWork>,
    restart: Option<Restart>,
    /// When a successful run can leave the port. A restart can hold it longer.
    leaves: Option<Instant>,
}

/// Keep identity across a restart until the device returns, a replacement appears or the wait
/// expires.
#[derive(Clone, Copy)]
struct Restart {
    ecid: u64,
    until: Instant,
    operation: bool,
}

impl PortSlot {
    pub fn new(run: PortWork) -> Self {
        Self {
            run: Some(run),
            ..Self::default()
        }
    }

    pub fn reported(&mut self, ecid: u64, after: PostRestoreAction, now: Instant) {
        self.restart = (after == PostRestoreAction::Reboot).then_some(Restart {
            ecid,
            until: now + RESTART,
            operation: true,
        });
        self.run.as_ref().expect("a reserved restore").complete();
    }

    pub fn signalled(&mut self, ecid: u64, now: Instant) {
        if self.restart.is_none_or(|restart| !restart.operation) {
            self.restart = Some(Restart {
                ecid,
                until: now + RESTART,
                operation: false,
            });
        }
    }

    pub fn restart_deadline(&self) -> Option<Instant> {
        self.restart.map(|restart| restart.until)
    }

    pub fn restarting(&self) -> bool {
        self.restart.is_some()
    }

    pub fn held(&self) -> Option<u64> {
        self.restart.map(|restart| restart.ecid).or_else(|| {
            self.run
                .as_ref()
                .filter(|run| run.busy())
                .and_then(|run| run.ecid())
        })
    }

    /// Update the restart state from a USB sample. Return whether the port view changed.
    pub fn observe(
        &mut self,
        port: Port,
        status: &PortStatus,
        snapshot: &Snapshot,
        now: Instant,
    ) -> bool {
        let mut changed = false;
        if self.leaves.is_none() && self.run.as_ref().is_some_and(|run| run.succeeded()) {
            self.leaves = Some(now + RESULT);
        }
        if let Some(Restart { ecid, until, .. }) = self.restart {
            let seen = crate::host::observe(snapshot, port);
            let live_ecid = seen.identity(None);
            // Only another identity ends the hold. A restarting Mac can briefly show other USB
            // functions on its connector, such as its Debug USB interface.
            let replaced = status.ecid.is_some_and(|id| id != ecid)
                || live_ecid.is_some_and(|id| id != ecid)
                || snapshot.ecid_elsewhere(port, ecid);
            // The restore OS can stay on USB after it reports success.
            let returned = live_ecid == Some(ecid)
                && !matches!(seen.usb, protocol::Usb::Apple(AppleMode::Restore))
                && status.occupied()
                && status.ecid == Some(ecid)
                && status.observed == Some(seen);
            if now < until && status.enabled && !replaced && !returned {
                return false;
            }
            let reason = if replaced {
                "another device appeared, or this one is on another port"
            } else if returned {
                "the device is listed"
            } else if !status.enabled {
                "the port was turned off"
            } else {
                "the wait expired"
            };
            log::info!("Port {}: restart hold ended: {reason}", port.number());
            history!(
                Info,
                "{} {} restart wait ended: {}",
                self.run.as_ref().and_then(|run| run.hub()),
                port,
                reason
            );
            self.restart = None;
            changed = true;
        }
        if self.leaves.is_some_and(|at| now >= at) {
            self.run = None;
            self.leaves = None;
            changed = true;
        }
        changed
    }

    pub fn describe(&self, row: &mut PortView, session: Option<u32>) {
        let held = self.busy() || self.restarting();
        row.run = self
            .run
            .as_ref()
            .and_then(|run| run.visible(row, session, held));
        if self.busy() || self.restart.is_some_and(|restart| restart.operation) {
            row.restore = false;
            row.advance_setup = None;
            row.reboot = false;
            row.dfu = false;
        }
    }

    pub fn busy(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.busy())
    }

    pub fn require_idle(&self, port: Port) -> Result<()> {
        ensure!(
            !self.busy(),
            "port {} has an active operation",
            port.number()
        );
        ensure!(
            self.restart.is_none_or(|restart| !restart.operation),
            "the device on port {} is restarting",
            port.number()
        );
        Ok(())
    }
}

pub(crate) type PortSlots = Mutex<[PortSlot; protocol::PORT_COUNT]>;

#[derive(Clone)]
pub(crate) struct Host {
    pub supervision: Arc<crate::supervision::Supervision>,
    pub engine: RestoreEngine,
    pub store: Store,
    pub models: Arc<Models>,
    pub changes: Arc<Watch>,
}

#[derive(Clone)]
pub(crate) struct Ask {
    pub after: iasis_api::AfterErase,
    pub operation: Operation,
    pub latest: bool,
}

/// Record completion in `work`. A button job waits for its batch's erase confirmation at
/// `ticket`.
pub(crate) fn spawn(
    host: Host,
    hub: Arc<Attendance>,
    target: Target,
    ask: Ask,
    work: PortWork,
    ticket: Option<Ticket>,
) {
    let port = target.port;
    let mut job = Job {
        host,
        hub: hub.clone(),
        port,
        generation: target.generation,
        ecid: target.ecid,
        ask,
        started: Instant::now(),
        run: work.clone(),
    };
    let spawned = thread::Builder::new()
        .name(format!("job-{}", port.number()))
        .spawn(move || {
            if let Err(error) = job.run(ticket) {
                job.hub.work.awaiting(port, None);
                log::warn!("Port {}: {error:#}", port.number());
                let state = crate::post_restore::error_state(&error);
                job.hub.work.end(
                    port,
                    if state == StepState::Unconfirmed {
                        RestorePhase::Unconfirmed
                    } else {
                        RestorePhase::Failed
                    },
                );
                job.run.fail(&error);
            }
        });
    if let Err(error) = spawned {
        work.stop(
            StepState::Failed,
            format!("Could not start the operation: {error}"),
            Reason::of(&error),
        );
    }
}

struct TargetImage {
    ipsw: Lease,
    timing: Timing,
}

struct Job {
    started: Instant,
    run: PortWork,
    host: Host,
    hub: Arc<Attendance>,
    port: Port,
    /// Generations can change during mode switches. Pin the device by ECID as soon as it is
    /// known.
    generation: u32,
    ecid: Option<u64>,
    ask: Ask,
}

impl Job {
    fn run(&mut self, ticket: Option<Ticket>) -> Result<()> {
        let known = self.ecid.and_then(|ecid| self.host.models.model(ecid));
        let timing = self.host.engine.timing(
            known.as_ref().and_then(DeviceModel::hardware),
            self.ask.operation,
            known
                .as_ref()
                .and_then(DeviceModel::identifier)
                .and_then(crate::images::system)
                == Some("macOS"),
            self.started,
        );
        self.run.start_restore(timing.initial_finish());
        let taken = self.hub.work.take(self.port);
        if let Some(ecid) = self.ecid {
            self.report(ecid, RestorePhase::Preparing);
        }
        let awake = crate::awake::hold("Preparing a restore");
        let (worker, tracker, image) = self.prepare(ticket)?;
        drop(awake);
        let job = self.follow(worker, &tracker, &image);
        drop(taken);
        if job.state != RestoreState::RestoreReported {
            self.run.stop(
                if job.state == RestoreState::Unconfirmed {
                    StepState::Unconfirmed
                } else {
                    StepState::Failed
                },
                job.message,
                job.reason,
            );
            return Ok(());
        }
        self.hub.work.restore_reported(
            self.hub.link().as_deref(),
            self.port,
            tracker.ecid,
            self.after(&image.ipsw),
        );
        drop(image);
        if self.run.busy() {
            self.setup_device(&tracker)?;
        }
        Ok(())
    }

    fn after(&self, image: &PreparedIpsw) -> PostRestoreAction {
        after(
            self.ask.operation,
            self.ask.after.shutdown_macs,
            &image.product_types,
        )
    }

    fn setup_device(&self, tracker: &TargetTracker) -> Result<()> {
        crate::post_restore::advance(
            || {
                let Some(link) = self.hub.link() else {
                    return Ok(None);
                };
                let Some((_, snapshot)) = link.sample() else {
                    return Ok(None);
                };
                match tracker.observe(link.hub().serial(), &snapshot) {
                    Observation::Present {
                        mode: AppleMode::Booted,
                    } => Ok(Some(tracker.ecid)),
                    Observation::Replaced { .. }
                    | Observation::Moved { .. }
                    | Observation::HubChanged
                    | Observation::Ambiguous => bail!("the selected device or port changed"),
                    _ => Ok(None),
                }
            },
            &self.host.supervision,
            &self.run,
            |step| {
                if let Some(link) = self.hub.link() {
                    link.setup_step_done(self.port, tracker.ecid, step);
                }
            },
        )
    }

    /// Fetch the image before interrupting a known device. An unidentified device must enter
    /// recovery or DFU first.
    fn prepare(&mut self, ticket: Option<Ticket>) -> Result<(Worker, TargetTracker, TargetImage)> {
        let image = match self.model_before()? {
            Some(model) => Some(self.obtain(&model)?),
            None => None,
        };
        let tracker = self.enter()?;
        self.run.identify(tracker.ecid);
        self.report(tracker.ecid, RestorePhase::Preparing);
        let image = match image {
            Some(image) => image,
            // Recovery and DFU expose the chip and board identifiers needed to choose an
            // IPSW.
            None => {
                let model = self.model_in_dfu(&tracker)?;
                self.obtain(&model)?
            }
        };
        if let Some(ticket) = ticket
            && let Err(mut error) = ticket.arrive(self.port, tracker.ecid)
        {
            // A cancelled erase leaves no outcome on the port.
            self.hub.work.job(self.port, None);
            error.cancelled = true;
            bail!(error);
        }
        let worker = self.launch(&tracker, &image)?;
        Ok((worker, tracker, image))
    }

    fn link(&self) -> Result<Arc<Link>> {
        self.hub
            .link()
            .context("The agent is not connected to this hub")
    }

    /// Prefer the saved model for this ECID, then the DFU or recovery descriptor.
    fn model_before(&mut self) -> Result<Option<DeviceModel>> {
        self.still_here(&mut None)?;
        if let Some(model) = self.ecid.and_then(|ecid| self.host.models.model(ecid)) {
            return Ok(Some(model));
        }
        let Some((_, snapshot)) = self.hub.link().and_then(|link| link.sample()) else {
            return Ok(None);
        };
        Ok(snapshot
            .target(self.port)
            .filter(|device| {
                device
                    .apple
                    .as_ref()
                    .is_some_and(|apple| RestoreEngine::starts_from(apple.mode))
            })
            .map(DeviceModel::read)
            .filter(|model| model.hardware().is_some() || model.identifier().is_some()))
    }

    fn model_in_dfu(&self, tracker: &TargetTracker) -> Result<DeviceModel> {
        let (_, snapshot) = self.link()?.observe()?;
        present(tracker, &snapshot)
            .map(|(_, model)| model)
            .context("the target left DFU or recovery")
    }

    /// Lease the image for the duration of the job. Stop waiting if the device leaves.
    fn obtain(&mut self, model: &DeviceModel) -> Result<TargetImage> {
        let store = self.host.store.clone();
        let (chip, board) = store.hardware_for(model)?;
        let mut absent = None;
        let mut waited_for_image = false;
        let image = store.obtain(chip, board, self.ask.latest, |image, fetch| {
            if !waited_for_image {
                self.run.wait_for_image();
                waited_for_image = true;
            }
            self.still_here(&mut absent)?;
            let percent = fetch.map_or(0, |fetch| fetch.done * 100 / fetch.bytes.max(1));
            self.hub.work.awaiting(
                self.port,
                Some(Awaiting {
                    generation: self.generation,
                    image: image.into(),
                    percent: percent.min(100) as u8,
                }),
            );
            Ok(())
        });
        self.hub.work.awaiting(self.port, None);
        let image = image?;
        let os = model
            .identifier()
            .and_then(crate::images::system)
            .or_else(|| {
                image
                    .product_types
                    .iter()
                    .find_map(|kind| crate::images::system(kind))
            })
            .unwrap_or("OS");
        let setup = self
            .ask
            .after
            .setup
            .as_ref()
            .filter(|_| matches!(os, "iOS" | "iPadOS"));
        if waited_for_image {
            self.started = Instant::now();
        }
        let timing = self.host.engine.timing(
            Some((chip, board)),
            self.ask.operation,
            os == "macOS",
            self.started,
        );
        self.run.start_restore(timing.initial_finish());
        history!(
            Info,
            "{} {} device model {}",
            self.hub.label,
            self.port,
            model.identifier().and_then(Token::model)
        );
        self.run.image(
            SystemVersion {
                os: os.into(),
                version: image.product_version.clone(),
                build: image.build_version.clone(),
            },
            setup,
        );
        Ok(TargetImage {
            ipsw: image,
            timing,
        })
    }

    /// Follow the same ECID across generations and allow temporary absence during a restart.
    fn still_here(&mut self, absent: &mut Option<Instant>) -> Result<()> {
        let status = self.hub.link().and_then(|link| link.status());
        let port = self.port;
        let here = match status.map(|status| status.ports[self.port.index()]) {
            Some(state) if state.generation == self.generation && state.occupied() => {
                self.ecid = self.ecid.or(state.ecid);
                true
            }
            Some(state) => match (self.ecid, state.ecid) {
                (Some(ecid), Some(now)) if ecid == now => {
                    self.generation = state.generation;
                    true
                }
                (Some(_), Some(_)) => bail!(reason!("another device is on {}", port)),
                (None, _) if state.occupied() => {
                    bail!(reason!(
                        "the attachment on {} changed before the device was identified",
                        port
                    ))
                }
                _ => false,
            },
            None => false,
        };
        if here {
            *absent = None;
        } else {
            let since = absent.get_or_insert_with(Instant::now);
            ensure!(
                since.elapsed() < ABSENCE,
                reason!("no matching device seen on {} for {}", port, ABSENCE)
            );
        }
        Ok(())
    }

    /// Enter the required restore mode and verify the ECID there.
    fn enter(&mut self) -> Result<TargetTracker> {
        let (port, index) = (self.port, self.port.index());
        let deadline = Instant::now() + ABSENCE;
        let mut seen = self.host.changes.count();
        let mut absent = None;
        let mut last = "the port was not ready for a command";
        loop {
            self.still_here(&mut absent)?;
            if let Ok(link) = self.link()
                && let Ok((status, mut snapshot)) = link.observe()
                && status.ports[index].generation == self.generation
                && status.ready_mask() & (1 << index) != 0
            {
                snapshot.query_port_identity(port);
                if let Some(tracker) = self.enter_from(link, status, snapshot)? {
                    return Ok(tracker);
                }
                last = BOOTED_UNREACHABLE;
            }
            ensure!(
                Instant::now() < deadline,
                Explained::new(last, format!("Port {}: {last}", port.number()))
            );
            seen = self
                .host
                .changes
                .wait(seen, Some((Instant::now() + LOOK).min(deadline)));
        }
    }

    /// A booted device can enumerate before usbmuxd can reach it.
    fn enter_from(
        &mut self,
        link: Arc<Link>,
        status: Status,
        snapshot: Snapshot,
    ) -> Result<Option<TargetTracker>> {
        let port = self.port;
        let serial = link.hub().serial();
        let state = &status.ports[port.index()];
        let assessment = dfu::assess(serial, port, &status, &snapshot, None);
        let engine = &self.host.engine;
        let access = assessment
            .actions(state, crate::native::mux::missing_for)
            .restore?;
        let expected = self.ecid.or(state.ecid);
        if let Some(expected) = expected {
            ensure!(
                state.ecid.is_none_or(|id| id == expected)
                    && assessment.ecid.is_none_or(|id| id == expected)
                    && !snapshot.ecid_elsewhere(port, expected),
                reason!("the selected device is no longer on {}", port)
            );
        }
        self.ecid = expected.or(assessment.ecid);
        let (attempt, acknowledged, entry, deadline) = match access {
            RestoreAccess::InDfu | RestoreAccess::InRecovery => {
                return Ok(Some(TargetTracker::pin(serial, &snapshot, port)?));
            }
            RestoreAccess::EnterDfu => {
                let result = link.command_for_generation(port, self.generation, PortAction::Dfu)?;
                log::info!("Port {} DFU signalling: {result:?}", port.number());
                (
                    Attempt::new(serial, port, &assessment, &snapshot, result),
                    result == CommandResult::Acknowledged,
                    Entry::Dfu,
                    DFU_ENTRY,
                )
            }
            RestoreAccess::EnterRecovery => {
                let ecid = assessment.ecid.with_context(|| assessment.refusal())?;
                if !engine.request_recovery(ecid)? {
                    return Ok(None);
                }
                log::info!("Port {} entering recovery", port.number());
                history!(
                    Info,
                    "{} {} recovery requested from the running device",
                    self.hub.label,
                    port
                );
                // Verify the ECID after the restart into recovery.
                (
                    Attempt::new(
                        serial,
                        port,
                        &assessment,
                        &snapshot,
                        CommandResult::Acknowledged,
                    ),
                    true,
                    Entry::Recovery,
                    RECOVERY_ENTRY,
                )
            }
            RestoreAccess::Unavailable => bail!(assessment.refusal()),
        };
        drop(link);
        let deadline = Instant::now() + deadline;
        let mut seen = self.host.changes.count();
        loop {
            ensure!(
                Instant::now() < deadline,
                "Timed out waiting to identify the device in DFU or recovery"
            );
            if let Ok(link) = self.link()
                && let Ok((status, snapshot)) = link.observe()
                && let Some(tracker) =
                    self.entered(serial, &status, &snapshot, &attempt, acknowledged, entry)?
            {
                return Ok(Some(tracker));
            }
            seen = self
                .host
                .changes
                .wait(seen, Some((Instant::now() + LOOK).min(deadline)));
        }
    }

    fn entered(
        &mut self,
        serial: u64,
        status: &Status,
        snapshot: &Snapshot,
        attempt: &Attempt,
        acknowledged: bool,
        entry: Entry,
    ) -> Result<Option<TargetTracker>> {
        let port = self.port;
        let current = status.ports[port.index()].generation;
        // A known ECID identifies a device across reattachment. For an unidentified device,
        // require an acknowledged restart command before following the new generation.
        ensure!(
            current == self.generation || self.ecid.is_some() || acknowledged,
            "The USB connection changed while entering DFU"
        );
        let assessment = dfu::assess(serial, port, status, snapshot, Some(attempt));
        if acknowledged && assessment.unclear() {
            return Ok(None);
        }
        if matches!(
            assessment.signal,
            Signal::Ambiguous | Signal::DifferentDevice | Signal::Fault
        ) || (assessment.signal == Signal::Restoring
            && dfu::job_in_progress(&status.ports[port.index()]))
            || matches!(
                assessment.outcome,
                Some(Outcome::IdentityChanged | Outcome::HubRestarted | Outcome::TargetUnclear)
            )
        {
            bail!(assessment.refusal());
        }
        // Ignore the old recovery enumeration while waiting for DFU.
        let arrived = match entry {
            Entry::Dfu => matches!(
                assessment.usb_mode,
                Some(AppleMode::Dfu | AppleMode::KisDfu)
            ),
            Entry::Recovery => assessment.usb_mode.is_some_and(RestoreEngine::starts_from),
        };
        if arrived
            && assessment.outcome != Some(Outcome::IdentityUnverified)
            && let Ok(tracker) = TargetTracker::pin(serial, snapshot, port)
        {
            ensure!(
                self.ecid.is_none_or(|ecid| ecid == tracker.ecid),
                "Another device replaced the selected device"
            );
            self.ecid = Some(tracker.ecid);
            self.generation = current;
            return Ok(Some(tracker));
        }
        Ok(None)
    }

    fn launch(&mut self, tracker: &TargetTracker, image: &TargetImage) -> Result<Worker> {
        let mut entered = false;
        let mut deadline = Instant::now() + ABSENCE;
        let mut seen = self.host.changes.count();
        let index = self.port.index();
        let mut last = "Timed out waiting for the device to be ready for a restore";
        loop {
            if let Ok(link) = self.link()
                && let Ok((status, snapshot)) = link.observe()
            {
                let state = &status.ports[index];
                let ready =
                    state.ecid == Some(tracker.ecid) && status.ready_mask() & (1 << index) != 0;
                match tracker.observe(link.hub().serial(), &snapshot) {
                    Observation::Present { mode } if RestoreEngine::starts_from(mode) => {
                        let model = present(tracker, &snapshot).map(|(_, model)| model);
                        ensure!(
                            model.is_none_or(|model| image.ipsw.restores(&model)),
                            "This restore image doesn't support the selected device"
                        );
                        if ready {
                            self.generation = state.generation;
                            self.report(tracker.ecid, RestorePhase::Running);
                            let worker = self.host.engine.start(
                                &image.ipsw,
                                image.timing.starting_at(self.started),
                                tracker.ecid,
                                mode,
                                self.after(&image.ipsw),
                            );
                            return worker;
                        }
                        last = "Timed out waiting for the port to be ready";
                    }
                    Observation::Present {
                        mode: AppleMode::Booted,
                    } => {
                        ensure!(
                            !entered,
                            "The device restarted before installation. Put it in DFU or recovery and try again."
                        );
                        if ready {
                            self.generation = state.generation;
                            if self
                                .enter_from(link, status, snapshot)
                                .context(
                                    "Put the device in DFU or recovery on this port and try again",
                                )?
                                .is_some()
                            {
                                entered = true;
                                deadline = Instant::now() + ABSENCE;
                                continue;
                            }
                            last = BOOTED_UNREACHABLE;
                        } else {
                            last = "The device is running but its port isn't ready. Check the cable and try again.";
                        }
                    }
                    Observation::Ambiguous => {
                        bail!(
                            "Multiple devices match the selection. Check the connections and retry."
                        )
                    }
                    Observation::Replaced { ecid } => return Err(replaced(ecid)),
                    Observation::Moved { port } => return Err(moved(port)),
                    Observation::HubChanged => bail!("the hub changed"),
                    Observation::IdentityMissing { .. } => {
                        last = "Iasis couldn't identify the device. Reconnect it and try again.";
                    }
                    _ => {
                        last = "The selected device is unavailable. Put it in DFU or recovery on this port and retry."
                    }
                }
            }
            ensure!(Instant::now() < deadline, last);
            seen = self
                .host
                .changes
                .wait(seen, Some((Instant::now() + LOOK).min(deadline)));
        }
    }

    /// Retry through DFU when available. A Mac left in recovery past iBEC cannot resume
    /// installation there.
    fn relaunch(&mut self, tracker: &TargetTracker, image: &TargetImage) -> Result<Worker> {
        let index = self.port.index();
        let mut deadline = Instant::now() + ABSENCE;
        let mut signalled = false;
        let mut seen = self.host.changes.count();
        loop {
            if let Ok(link) = self.link()
                && let Ok((status, snapshot)) = link.observe()
            {
                let state = &status.ports[index];
                if state.ecid == Some(tracker.ecid) {
                    self.generation = state.generation;
                }
                let observed = tracker.observe(link.hub().serial(), &snapshot);
                let ready = status.ready_mask() & (1 << index) != 0;
                match again(&observed, state, tracker.ecid, ready, signalled)? {
                    Again::Launch => break,
                    Again::Signal => {
                        match link.command_for_generation(
                            self.port,
                            self.generation,
                            PortAction::Dfu,
                        ) {
                            Ok(result) => {
                                log::info!(
                                    "Port {} DFU signalling to restore again: {result:?}",
                                    self.port.number()
                                );
                                signalled = true;
                                deadline = Instant::now() + DFU_ENTRY;
                            }
                            // Recheck the ECID before signalling a device whose attachment
                            // changed.
                            Err(error) if stale(&error) => log::info!(
                                "Port {} changed before the DFU request. Waiting for the device.",
                                self.port.number()
                            ),
                            Err(error) => return Err(error),
                        }
                    }
                    Again::Wait => {}
                }
            }
            ensure!(
                Instant::now() < deadline,
                if signalled {
                    "The device did not enter DFU for another restore attempt"
                } else {
                    "The device did not return to DFU or recovery for another restore attempt"
                }
            );
            seen = self
                .host
                .changes
                .wait(seen, Some((Instant::now() + LOOK).min(deadline)));
        }
        self.launch(tracker, image)
    }

    /// Tell the hub where the job stands before its worker reports.
    fn report(&self, ecid: u64, phase: RestorePhase) {
        self.hub.work.job(
            self.port,
            Some(PortJob {
                generation: self.generation,
                status: RestoreStatus {
                    ecid,
                    phase,
                    progress: 0,
                },
                operation: self.ask.operation,
            }),
        );
    }

    /// Report progress against the current attachment. Retry transport failures at most
    /// [`RELAUNCHES`] times.
    fn follow(
        &mut self,
        mut worker: Worker,
        tracker: &TargetTracker,
        image: &TargetImage,
    ) -> crate::restore::RestoreStatus {
        let mut relaunches = 0;
        let mut seen = self.host.changes.count();
        loop {
            let job = worker.status();
            self.run
                .progress(&job.progress, job.estimated_completion_at);
            let link = self.hub.link();
            let sample = link.as_ref().and_then(|link| link.sample());
            let observed = sample
                .as_ref()
                .zip(link.as_ref())
                .map(|((status, snapshot), link)| {
                    let state = &status.ports[self.port.index()];
                    if state.ecid == Some(tracker.ecid) {
                        self.generation = state.generation;
                    }
                    tracker.observe(link.hub().serial(), snapshot)
                });
            // Never follow a selected device to another port.
            let moved = matches!(
                observed,
                Some(Observation::Moved { .. } | Observation::Replaced { .. })
            );
            self.hub.work.job(
                self.port,
                (!moved).then(|| PortJob {
                    generation: self.generation,
                    status: RestoreStatus {
                        ecid: job.ecid,
                        phase: phase(job.state),
                        progress: job.progress.percent,
                    },
                    operation: job.operation,
                }),
            );
            if job.state.is_terminal() {
                // Wait until the hub has received the failure before attempting another
                // recovery.
                if job.state == RestoreState::TransportLost {
                    match restart(observed.as_ref(), relaunches) {
                        Ok(()) => {
                            relaunches += 1;
                            history!(
                                Warning,
                                "{} {} restore failed: {}; waiting to retry ({} of {})",
                                self.hub.label,
                                self.port,
                                job.reason,
                                relaunches,
                                RELAUNCHES
                            );
                            log::info!(
                                "Port {} restore failed for {:016x}. Waiting for DFU or recovery before retry {relaunches} of {RELAUNCHES}.",
                                self.port.number(),
                                tracker.ecid
                            );
                            self.started = Instant::now();
                            self.run.start_restore(
                                image.timing.starting_at(self.started).initial_finish(),
                            );
                            match self.relaunch(tracker, image) {
                                Ok(again) => {
                                    worker = again;
                                    continue;
                                }
                                Err(error) => {
                                    log::warn!("Port {}: {error:#}", self.port.number());
                                    history!(
                                        Warning,
                                        "{} {} retry not started: {}",
                                        self.hub.label,
                                        self.port,
                                        Reason::from(&error)
                                    );
                                }
                            }
                        }
                        Err(reason) => {
                            log::info!("Port {}: not restarting: {reason}", self.port.number());
                            history!(
                                Warning,
                                "{} {} restore won't be retried: {}",
                                self.hub.label,
                                self.port,
                                reason
                            );
                        }
                    }
                }
                return job;
            }
            seen = self.host.changes.wait(seen, Some(Instant::now() + LOOK));
        }
    }
}

#[derive(Clone, Copy)]
enum Entry {
    Dfu,
    Recovery,
}

#[derive(Debug, PartialEq)]
enum Again {
    Launch,
    Signal,
    Wait,
}

/// Select the next retry action from the observed mode and whether DFU was already requested.
fn again(
    observed: &Observation,
    state: &PortStatus,
    ecid: u64,
    ready: bool,
    signalled: bool,
) -> Result<Again> {
    Ok(match observed {
        Observation::Present {
            mode: AppleMode::Dfu | AppleMode::KisDfu,
        } => Again::Launch,
        Observation::Present {
            mode: AppleMode::Booted,
        } => bail!("the target left DFU or recovery"),
        Observation::Present { .. } if !signalled && state.lists(PortAction::Dfu) => {
            // Recheck the ECID after PD renegotiation changes the attachment generation.
            if ready && state.offers(PortAction::Dfu) && state.ecid == Some(ecid) {
                Again::Signal
            } else {
                Again::Wait
            }
        }
        Observation::Present {
            mode: AppleMode::Recovery,
        } if !signalled => match state.debug_actions {
            DebugActions::Pending => Again::Wait,
            _ => Again::Launch,
        },
        Observation::Replaced { ecid } => return Err(replaced(*ecid)),
        Observation::Moved { port } => return Err(moved(*port)),
        Observation::HubChanged => bail!("the hub changed"),
        _ => Again::Wait,
    })
}

fn replaced(ecid: u64) -> anyhow::Error {
    private!("another device ({ecid:016x}) took the target's place").into()
}

fn moved(port: Port) -> anyhow::Error {
    reason!("the target moved to {}", port).into()
}

/// Only retry the selected device on its original port while it is still in DFU or recovery.
fn restart(observed: Option<&Observation>, relaunches: u32) -> Result<(), Reason> {
    if relaunches >= RELAUNCHES {
        return Err(reason!("all {} restore retries have been used", relaunches));
    }
    Err(match observed {
        Some(Observation::Moved { port }) => reason!("the target moved to {}", *port),
        Some(Observation::Replaced { .. }) => "another device took the target's place".into(),
        Some(Observation::HubChanged) => "the hub changed".into(),
        Some(Observation::Present {
            mode: AppleMode::Booted,
        }) => "the target booted".into(),
        _ => return Ok(()),
    })
}

fn stale(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<crate::Error>(),
        Some(crate::Error::Command(CommandError::StaleAttachment))
    )
}

fn phase(state: RestoreState) -> RestorePhase {
    match state {
        RestoreState::Starting => RestorePhase::Running,
        RestoreState::Running => RestorePhase::Running,
        RestoreState::RestoreReported => RestorePhase::Reported,
        RestoreState::Failed | RestoreState::TransportLost => RestorePhase::Failed,
        RestoreState::Unconfirmed => RestorePhase::Unconfirmed,
    }
}

fn present(tracker: &TargetTracker, snapshot: &Snapshot) -> Option<(AppleMode, DeviceModel)> {
    let device = snapshot.target(tracker.port)?;
    match tracker.observe(tracker.hub_serial, snapshot) {
        Observation::Present { mode } if RestoreEngine::starts_from(mode) => {
            Some((mode, DeviceModel::read(device)))
        }
        _ => None,
    }
}

fn after(operation: Operation, shutdown_macs: bool, product_types: &[String]) -> PostRestoreAction {
    let mac = !product_types.is_empty()
        && product_types
            .iter()
            .all(|kind| crate::images::system(kind) == Some("macOS"));
    if operation == Operation::Restore && shutdown_macs && mac {
        PostRestoreAction::Shutdown
    } else {
        PostRestoreAction::Reboot
    }
}

/// Resolve a button selection within the session that received the event.
pub(crate) fn next_hold(link: &Link) -> Result<Vec<Target>> {
    let read = || link.status().context("the hub has not been read");
    let mut seen = link.changes().count();
    let mut last = read()?.button.map_or(0, |event| event.id);
    loop {
        ensure!(link.alive(), link.failure());
        let status = read()?;
        if let Some(event) = status.button
            && event.id != last
        {
            last = event.id;
            if event.session == Some(link.session()) && event.gesture == Gesture::Restore {
                return Ok(Port::ALL
                    .into_iter()
                    .filter(|port| event.ports & (1 << port.index()) != 0)
                    .map(|port| {
                        let generation = event.generations[port.index()];
                        let held = &status.ports[port.index()];
                        Target {
                            port,
                            generation,
                            ecid: held.ecid.filter(|_| held.generation == generation),
                        }
                    })
                    .collect());
            }
        }
        seen = link.changes().wait(seen, None);
    }
}

/// A batch waits until every remaining target is prepared. One fresh hold confirms the entire
/// erase.
pub(crate) struct Gate {
    state: Mutex<Gathering>,
    moved: Condvar,
}

struct Gathering {
    pending: usize,
    ready: Vec<(Port, u64)>,
    verdict: Option<Result<(), Explained>>,
}

/// Dropping a ticket removes a failed preparation from the batch.
pub(crate) struct Ticket(Option<Arc<Gate>>);

impl Gate {
    pub(crate) fn new(jobs: usize) -> (Arc<Self>, Vec<Ticket>) {
        let gate = Arc::new(Self {
            state: Mutex::new(Gathering {
                pending: jobs,
                ready: Vec::new(),
                verdict: None,
            }),
            moved: Condvar::new(),
        });
        let tickets = (0..jobs).map(|_| Ticket(Some(gate.clone()))).collect();
        (gate, tickets)
    }

    pub(crate) fn gathered(&self) -> Vec<(Port, u64)> {
        let state = self
            .moved
            .wait_while(self.state.lock().unwrap(), |state| state.pending > 0)
            .unwrap();
        state.ready.clone()
    }

    pub(crate) fn decide(&self, verdict: Result<(), Explained>) {
        self.state.lock().unwrap().verdict = Some(verdict);
        self.moved.notify_all();
    }
}

impl Ticket {
    fn arrive(mut self, port: Port, ecid: u64) -> Result<(), Explained> {
        let gate = self.0.take().expect("a ticket is used once");
        let mut state = gate.state.lock().unwrap();
        state.ready.push((port, ecid));
        state.pending -= 1;
        gate.moved.notify_all();
        let state = gate
            .moved
            .wait_while(state, |state| state.verdict.is_none())
            .unwrap();
        state.verdict.clone().expect("the gate decided")
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(gate) = self.0.take() {
            gate.state.lock().unwrap().pending -= 1;
            gate.moved.notify_all();
        }
    }
}

/// Bound confirmation retries when PD renegotiation changes an attachment.
const REARMS: usize = 3;

/// Collect a fresh 3-second hold. If renegotiation changes the generation, re-arm only for
/// the same ECIDs.
pub(crate) fn confirm_erase(link: &Link, ready: &[(Port, u64)]) -> Result<()> {
    ensure!(
        !ready.is_empty(),
        "No device was ready to erase. The erase was cancelled."
    );
    let hub = link.hub();
    let mut arms = 0;
    loop {
        // The hub must see each ECID and its restore mode before it can arm an erase.
        let deadline = Instant::now() + Duration::from_millis(protocol::HOST_SESSION_MS);
        let (draft, status) = loop {
            let status = hub.status()?;
            ensure!(
                status.restore_session() == Some(link.session()),
                "The hub session changed. The erase was cancelled."
            );
            if let Some(draft) = arm_for(link.session(), ready, &status)?
                && draft.prepared(&status)
            {
                break (draft, status);
            }
            ensure!(
                Instant::now() < deadline,
                "The hub couldn't confirm that the selected devices were in DFU or recovery"
            );
            ensure!(link.alive(), link.failure());
            link.changed_after(status.revision, deadline);
        };
        let arm = link.arm(
            draft.ports,
            draft.generations,
            status.uptime_ms + protocol::RESTORE_ARM_MS,
        )?;
        arms += 1;
        log::info!(
            "Waiting for button confirmation to erase port mask {:05b}",
            arm.ports
        );
        // The firmware owns the deadline. This timeout covers a hub that stops responding.
        let deadline = Instant::now() + Duration::from_millis(protocol::RESTORE_ARM_MS + 2000);
        let held = loop {
            ensure!(
                link.alive(),
                "The hub lost its host connection. The erase was cancelled."
            );
            let status = hub.status()?;
            if let Some(held) = decision(arm, &status)? {
                break held;
            }
            ensure!(
                Instant::now() < deadline,
                "Timed out waiting for the hub to confirm or cancel the erase"
            );
            link.changed_after(status.revision, deadline);
        };
        match held {
            Held::Confirmed => break,
            Held::Changed(port) if arms <= REARMS => log::info!(
                "Port {} reconnected before the button hold. Requesting erase confirmation again.",
                port.number()
            ),
            Held::Changed(port) => bail!(reason!(
                "The erase was cancelled because {} was no longer ready.",
                port
            )),
        }
    }
    // Losing the session invalidates a confirmation.
    link.check()
        .context("The hub lost its host connection. The erase was cancelled.")?;
    Ok(())
}

/// A reattached device cannot be armed until its new generation reports its ECID.
fn arm_for(session: u32, ready: &[(Port, u64)], status: &Status) -> Result<Option<RestoreArm>> {
    let mut arm = RestoreArm {
        session,
        id: 0,
        ports: 0,
        generations: [0; protocol::PORT_COUNT],
        expires: 0,
    };
    for &(port, ecid) in ready {
        let state = &status.ports[port.index()];
        match state.ecid {
            Some(now) if now == ecid => {}
            Some(_) => bail!(reason!(
                "A different device is on {}. The erase was cancelled.",
                port
            )),
            None => return Ok(None),
        }
        arm.ports |= 1 << port.index();
        arm.generations[port.index()] = state.generation;
    }
    Ok(Some(arm))
}

#[derive(Debug, PartialEq)]
enum Held {
    Confirmed,
    Changed(Port),
}

fn decision(arm: RestoreArm, status: &Status) -> Result<Option<Held>> {
    match status
        .restore_decision
        .filter(|decision| decision.arm() == arm)
    {
        Some(RestoreDecision::Confirmed(_)) => Ok(Some(Held::Confirmed)),
        Some(RestoreDecision::Cancelled(_)) => bail!("erase cancelled"),
        Some(RestoreDecision::Expired(_)) => bail!("The erase confirmation expired"),
        Some(RestoreDecision::Changed { port, .. }) => Ok(Some(Held::Changed(port))),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iasis_protocol::PortState;

    #[test]
    fn a_hold_waits_for_every_job_and_one_verdict() {
        let (gate, mut tickets) = Gate::new(3);
        let stopped = tickets.pop().unwrap();
        let waiting: Vec<_> = tickets
            .into_iter()
            .zip(Port::ALL)
            .map(|(ticket, port)| thread::spawn(move || ticket.arrive(port, 42)))
            .collect();
        drop(stopped);
        let ready = gate.gathered();
        assert_eq!(ready.len(), 2);
        gate.decide(Err("erase cancelled".into()));
        for job in waiting {
            assert_eq!(job.join().unwrap(), Err("erase cancelled".into()));
        }
    }

    fn prepared(generation: u32) -> Status {
        let mut status = Status::default();
        let port = &mut status.ports[2];
        port.generation = generation;
        port.restore_access = RestoreAccess::InDfu;
        port.ecid = Some(42);
        port.observed = Some(iasis_protocol::Observed {
            usb: iasis_protocol::Usb::Apple(iasis_protocol::AppleMode::Dfu),
            ecid: Some(42),
        });
        port.state = PortState::Contract;
        status
    }

    #[test]
    fn only_the_exact_prepared_targets_can_confirm_erase() {
        let arm = RestoreArm {
            session: 7,
            id: 1,
            ports: 4,
            generations: [0, 0, 12, 0, 0],
            expires: 20_000,
        };
        let mut status = prepared(12);
        assert_eq!(decision(arm, &status).unwrap(), None);
        for other in [
            RestoreArm { session: 6, ..arm },
            RestoreArm { id: 2, ..arm },
            RestoreArm { ports: 5, ..arm },
            RestoreArm {
                generations: [0; 5],
                ..arm
            },
            RestoreArm {
                expires: 25_000,
                ..arm
            },
        ] {
            status.restore_decision = Some(RestoreDecision::Confirmed(other));
            assert_eq!(decision(arm, &status).unwrap(), None);
        }
        for ended in [
            RestoreDecision::Cancelled(arm),
            RestoreDecision::Expired(arm),
        ] {
            status.restore_decision = Some(ended);
            assert!(decision(arm, &status).is_err());
        }
        status.restore_decision = Some(RestoreDecision::Confirmed(arm));
        assert_eq!(decision(arm, &status).unwrap(), Some(Held::Confirmed));
    }

    #[test]
    fn an_erase_follows_its_targets_to_a_new_attachment() {
        let ready = [(Port::ALL[2], 42)];
        // PD renegotiated in DFU after the target was prepared.
        let first = arm_for(7, &ready, &prepared(13)).unwrap().unwrap();
        assert_eq!((first.ports, first.generations[2]), (4, 13));
        let first = RestoreArm {
            id: 1,
            expires: 20_000,
            ..first
        };
        let mut moved = prepared(15);
        let port = Port::ALL[2];
        assert_eq!(first.changed(&moved), Some(port));
        moved.restore_decision = Some(RestoreDecision::Changed { arm: first, port });
        assert_eq!(decision(first, &moved).unwrap(), Some(Held::Changed(port)));
        moved.ports[2].ecid = None;
        assert_eq!(arm_for(7, &ready, &moved).unwrap(), None);
        moved.ports[2].ecid = Some(42);
        let again = arm_for(7, &ready, &moved).unwrap().unwrap();
        assert_eq!(again.generations[2], 15);
        assert!(again.prepared(&moved));
        moved.ports[2].ecid = Some(43);
        assert!(arm_for(7, &ready, &moved).is_err());
    }

    #[test]
    fn only_an_erased_mac_powers_off_after_its_restore() {
        let mac = ["Mac16,1".to_owned(), "MacBookAir10,1".to_owned()];
        let ipad = ["iPad13,18".to_owned()];
        assert_eq!(
            after(Operation::Restore, false, &mac),
            PostRestoreAction::Reboot
        );
        assert_eq!(
            after(Operation::Restore, true, &mac),
            PostRestoreAction::Shutdown
        );
        assert_eq!(
            after(Operation::Revive, true, &mac),
            PostRestoreAction::Reboot
        );
        assert_eq!(
            after(Operation::Restore, true, &ipad),
            PostRestoreAction::Reboot
        );
        assert_eq!(
            after(Operation::Revive, true, &ipad),
            PostRestoreAction::Reboot
        );
    }

    #[test]
    fn a_failed_mac_left_in_recovery_goes_to_dfu_before_it_restores_again() {
        let present = |mode| Observation::Present { mode };
        let mut mac = PortStatus {
            state: PortState::Contract,
            ecid: Some(42),
            debug_actions: DebugActions::Listed([
                0x0106, 0x0606, 0x0206, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ]),
            ..PortStatus::default()
        };
        assert!(mac.lists(PortAction::Dfu));
        let recovery = present(AppleMode::Recovery);
        // Wait for the port to accept commands again, then require DFU after signalling it.
        assert_eq!(
            again(&recovery, &mac, 42, false, false).unwrap(),
            Again::Wait
        );
        assert_eq!(
            again(&recovery, &mac, 42, true, false).unwrap(),
            Again::Signal
        );
        let moved = PortStatus { ecid: None, ..mac };
        assert_eq!(
            again(&recovery, &moved, 42, true, false).unwrap(),
            Again::Wait
        );
        assert_eq!(again(&recovery, &mac, 42, true, true).unwrap(), Again::Wait);
        for mode in [AppleMode::Dfu, AppleMode::KisDfu] {
            assert_eq!(
                again(&present(mode), &mac, 42, true, true).unwrap(),
                Again::Launch
            );
        }
        assert_eq!(
            again(&Observation::Missing, &mac, 42, true, true).unwrap(),
            Again::Wait
        );
        let restore_os = present(AppleMode::Restore);
        assert_eq!(
            again(&restore_os, &mac, 42, true, false).unwrap(),
            Again::Signal
        );
        assert_eq!(
            again(&restore_os, &mac, 42, true, true).unwrap(),
            Again::Wait
        );
        let mut lightning = PortStatus {
            debug_actions: DebugActions::Silent,
            ..mac
        };
        assert_eq!(
            again(&recovery, &lightning, 42, true, false).unwrap(),
            Again::Launch
        );
        lightning.debug_actions = DebugActions::Pending;
        assert_eq!(
            again(&recovery, &lightning, 42, true, false).unwrap(),
            Again::Wait
        );
        mac.debug_actions = DebugActions::Listed([0x0106, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            again(&recovery, &mac, 42, true, false).unwrap(),
            Again::Launch
        );
        assert!(again(&present(AppleMode::Booted), &mac, 42, true, false).is_err());
        assert!(again(&Observation::Replaced { ecid: 43 }, &mac, 42, true, false).is_err());
    }

    #[test]
    fn a_failed_restore_starts_again_after_each_drop_until_its_limit() {
        let recovery = Observation::Present {
            mode: AppleMode::Recovery,
        };
        for relaunches in 0..RELAUNCHES {
            for observed in [None, Some(&Observation::Missing), Some(&recovery)] {
                assert_eq!(restart(observed, relaunches), Ok(()));
            }
        }
        assert!(restart(Some(&recovery), RELAUNCHES).is_err());
        let port = Port::ALL[1];
        let booted = AppleMode::Booted;
        for (gone, reason) in [
            (Observation::Moved { port }, "the target moved to port 2"),
            (
                Observation::Replaced { ecid: 43 },
                "another device took the target's place",
            ),
            (Observation::HubChanged, "the hub changed"),
            (Observation::Present { mode: booted }, "the target booted"),
        ] {
            let refused = restart(Some(&gone), 0).unwrap_err();
            assert_eq!(refused.to_string(), reason);
        }
    }
}
