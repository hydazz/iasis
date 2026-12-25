//! Each restore or revive job follows one target across hub sessions.

use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

mod run;
pub(crate) use run::{PortWork, Run};

use anyhow::{Context, Result, bail, ensure};
use iasis_api::{EraseVerdict, PairingPrompt, PortView, StepState, SystemVersion, Target};
use iasis_protocol::{
    self as protocol, CommandError, OperationPhase, OperationStatus, Port, PortAction, PortStatus,
    RestoreAccess,
};

use restorekit::PostRestoreAction;

use crate::{
    agent::Attendance,
    dfu,
    host::{CommandKind, Download, PortJob},
    identity::{
        AppleMode, Observation, TargetTracker,
        models::{DeviceModel, Models},
    },
    images::{Lease, Store},
    logging::hub_port,
    restore::{Failure, Operation, RestoreEngine, RestoreState, Timing, Worker},
    text::words::capitalised,
    topology::{Attachment, Snapshot},
    watch::Watch,
};

/// Allow a device to disappear temporarily while restarting into DFU or recovery.
const ABSENCE: Duration = Duration::from_secs(30);
const DFU_ENTRY: Duration = Duration::from_secs(30);
const RECOVERY_ENTRY: Duration = Duration::from_secs(120);
const LOOK: Duration = Duration::from_secs(1);
const HANDOFF_RETRIES: u32 = 3;

const BOOTED_UNREACHABLE: &str =
    "The host can't reach the running device. Unlock it or put it in recovery, then try again.";

/// Devices can take 45 seconds to reappear after a successful restore.
const RESTART: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(crate) struct PortSlot {
    pub command: bool,
    pub setting_supply: bool,
    /// A port command can finish while the hub is re-enumerating.
    last_command: (u32, u32, protocol::CommandResult),
    pub run: Option<PortWork>,
    pub worker: Option<PortJob>,
    /// The direct path still identifies this job behind an anonymous Debug USB function.
    carried: Option<u64>,
    restart: Option<Restart>,
    /// Shutdown applies only to the attachment that completed the erase.
    shutdown_generation: Option<u32>,
    /// A restart may transfer the result to a new attachment generation.
    generation: u32,
}

/// Keep identity across a restart until the device returns, a replacement appears or the wait
/// expires.
#[derive(Clone, Copy)]
struct Restart {
    ecid: u64,
    until: Instant,
    operation: bool,
    generation: u32,
}

impl PortSlot {
    pub fn new(run: PortWork) -> Self {
        Self {
            generation: run.generation,
            run: Some(run),
            ..Self::default()
        }
    }

    pub fn reported(&mut self, ecid: u64, generation: u32, after: PostRestoreAction, now: Instant) {
        self.generation = generation;
        self.shutdown_generation = (after == PostRestoreAction::Shutdown).then_some(generation);
        self.restart = (after == PostRestoreAction::Reboot).then_some(Restart {
            ecid,
            until: now + RESTART,
            operation: true,
            generation,
        });
    }

    pub fn signalled(&mut self, ecid: u64, generation: u32, now: Instant) {
        if self.restart.is_none_or(|restart| !restart.operation) {
            self.restart = Some(Restart {
                ecid,
                until: now + RESTART,
                operation: false,
                generation,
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

    fn matches(&self, generation: u32, current: u32, seen: protocol::Observed, ecid: u64) -> bool {
        // Without a live ECID, only the original attachment can match.
        seen.identity((generation == current).then_some(ecid)) == Some(ecid)
            || (seen.usb == protocol::Usb::Ambiguous
                && self.generation == current
                && self.carried == Some(ecid)
                && self.held() == Some(ecid))
    }

    pub fn worker_on(&self, current: u32, seen: protocol::Observed) -> Option<&PortJob> {
        self.worker
            .as_ref()
            .filter(|job| self.matches(job.generation, current, seen, job.status.ecid))
    }

    pub fn held_on(&self, current: u32, occupied: bool, seen: protocol::Observed) -> Option<u64> {
        let ecid = self.held()?;
        let generation = self
            .restart
            .map(|restart| restart.generation)
            .or_else(|| self.run.as_ref().map(|run| run.generation))?;
        // Keep the row while the restarting device is off USB.
        (self.matches(generation, current, seen, ecid)
            || ((!occupied || self.restarting()) && seen.usb == protocol::Usb::Absent))
            .then_some(ecid)
    }

    pub fn result(&self, command: &protocol::PortCommand) -> protocol::CommandResult {
        let (id, generation, result) = self.last_command;
        if id == command.id && generation == command.generation {
            result
        } else {
            protocol::CommandResult::Idle
        }
    }

    /// Update the restart state from a USB sample. Return whether the port view changed.
    pub fn observe(
        &mut self,
        port: Port,
        status: &PortStatus,
        snapshot: &Snapshot,
        now: Instant,
    ) -> bool {
        self.last_command = (
            status.command_id,
            status.command_generation,
            status.command_result,
        );
        let seen = crate::identity::observe(snapshot, port);
        let carried = if seen.usb == protocol::Usb::Ambiguous
            && status.occupied()
            && self.generation == status.generation
        {
            self.held().filter(|&id| {
                status.ecid.is_none_or(|known| known == id) && snapshot.carries(port, id)
            })
        } else {
            None
        };
        let mut changed = std::mem::replace(&mut self.carried, carried) != carried;
        if let Some(Restart { ecid, until, .. }) = self.restart {
            let live_ecid = seen.identity(None);
            // Only another identity ends the hold. A restarting Mac can briefly show other USB
            // functions on its connector, such as its Debug USB interface.
            let replaced = status.ecid.is_some_and(|id| id != ecid)
                || live_ecid.is_some_and(|id| id != ecid)
                || snapshot.ecid_elsewhere(port, ecid);
            // The pre-restart listing can outlive the acknowledgement. A restore OS
            // can also stay on USB after it reports success.
            let returned = live_ecid == Some(ecid)
                && status.mode_request().is_none()
                && !matches!(seen.usb, protocol::Usb::Apple(AppleMode::Restore))
                && status.occupied()
                && status.ecid == Some(ecid)
                && status.observed == Some(seen);
            if now < until && status.enabled && !replaced && !returned {
                return changed;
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
            log::info!(
                "{ecid:#X}: restart wait on port {} ended: {reason}",
                port.number()
            );
            self.restart = None;
            if returned && !replaced {
                self.generation = status.generation;
            } else if self.run.as_ref().is_some_and(|run| !run.busy()) {
                self.clear_run();
            }
            changed = true;
        }
        if let Some(run) = &self.run {
            let id = run.ecid();
            if run.busy() {
                if id.is_some() && id == seen.identity(None) && status.occupied() {
                    self.generation = status.generation;
                }
            } else if !status.occupied()
                || self.generation != status.generation
                || crate::host::contradicts_target(seen, id)
                || id.is_some_and(|id| {
                    status.ecid.is_some_and(|known| id != known)
                        || snapshot.ecid_elsewhere(port, id)
                })
            {
                self.clear_run();
                changed = true;
            }
        }
        changed
    }

    fn clear_run(&mut self) {
        self.run = None;
        self.worker = None;
    }

    /// The worker supplies installation progress only. The run owns all other phases,
    /// including the result after optional setup.
    pub fn feedback(&self, generation: u32, seen: protocol::Observed) -> Option<OperationStatus> {
        use OperationPhase as Phase;
        use protocol::StepKind;
        let run = self.run.as_ref()?;
        let state = run.snapshot();
        let ecid = state.device_ecid()?;
        // An iPad can renegotiate its USB-C attachment before USB returns. Only
        // the expected restart bridges this gap, never an old result.
        let restarting = self.restart.is_some_and(|r| r.operation);
        let waiting = restarting && seen.usb == protocol::Usb::Absent;
        if !waiting && !self.matches(self.generation, generation, seen, ecid) {
            return None;
        }
        if generation != self.generation && !self.restarting() && state.finished() {
            return None;
        }
        let phase = if let Some(prompt) = state.prompt() {
            match prompt {
                PairingPrompt::Trust => Phase::Trust,
                PairingPrompt::Unlock => Phase::Unlock,
            }
        } else if matches!(
            state.steps.first()?.erase,
            Some(EraseVerdict::Failed { .. })
        ) {
            Phase::EraseFailed
        } else if self.shutdown_generation == Some(generation)
            && state.installed()
            && matches!(state.steps[0].erase, Some(EraseVerdict::Confirmed { .. }))
        {
            Phase::ShuttingDown
        } else if restarting || state.steps[0].restarting() {
            Phase::Restarting
        } else if state.finished() && state.erase_unconfirmed() {
            Phase::Unconfirmed(StepKind::Restore)
        } else {
            state
                .steps
                .iter()
                .find_map(|step| {
                    Some(match step.state {
                        StepState::Pending | StepState::Active => match step.kind {
                            StepKind::Restore | StepKind::Revive => Phase::Preflight,
                            kind => Phase::Setup(kind),
                        },
                        StepState::NotStarted => Phase::NotStarted,
                        StepState::Failed => Phase::Failed(step.kind),
                        StepState::OnDevice => Phase::OnDevice(step.kind),
                        StepState::Unconfirmed => Phase::Unconfirmed(step.kind),
                        StepState::Skipped | StepState::Complete => return None,
                    })
                })
                .unwrap_or(Phase::Complete)
        };
        Some(OperationStatus {
            ecid,
            kind: run.kind,
            phase,
            progress: if phase.succeeded() { 100 } else { 0 },
        })
    }

    pub fn describe(&self, row: &mut PortView) {
        let held = self.busy() || self.restarting();
        let shown = self
            .run
            .as_ref()
            .and_then(|run| Some((run.id(), run.visible(row, held)?)));
        if let Some((id, record)) = shown {
            row.job = id;
            crate::view::describe_run(row, &record.run, record.unsaved());
        } else {
            row.job = None;
            row.operations.clear();
            row.status = iasis_api::PortStatus::Idle;
        }
        if self.busy() {
            row.restore = false;
            row.advance_setup = None;
            row.restart = false;
            row.dfu = None;
            // A fault offers Retry as well as Off. Only Off may overlap a supply edit.
            row.switchable &= row.enabled
                && row.fault.is_none()
                && self.busy_reason(CommandKind::Disable).is_none();
            row.power_cycle = false;
        }
    }

    fn busy_reason(&self, kind: CommandKind) -> Option<&'static str> {
        // Off may overlap a supply edit. Even a retry after renegotiation only
        // changes the setting on a disabled output.
        if self.command || (self.setting_supply && kind != CommandKind::Disable) {
            Some("is busy with a command")
        } else if self.run.as_ref().is_some_and(|run| run.busy()) {
            Some("has an active operation")
        } else if self.restart.is_some_and(|restart| restart.operation) {
            Some("has a restarting device")
        } else {
            None
        }
    }

    pub fn busy(&self) -> bool {
        self.busy_reason(CommandKind::Exclusive).is_some()
    }

    pub fn require_idle(&self, port: Port) -> Result<()> {
        self.require_available(port, CommandKind::Exclusive)
    }

    pub fn require_available(&self, port: Port, kind: CommandKind) -> Result<()> {
        if let Some(reason) = self.busy_reason(kind) {
            bail!("port {} {reason}", port.number());
        }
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

/// Post-erase steps apply only to their respective device families.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AfterErase {
    pub shutdown_macs: bool,
    pub setup: Option<iasis_api::SetupOptions>,
}

#[derive(Clone)]
pub(crate) struct Ask {
    pub from_button: bool,
    pub after: AfterErase,
    pub operation: Operation,
    pub release: crate::images::Choice,
}

/// Only automatic recovery of a running device needs pairing. Manual recovery
/// can disconnect USB before lockdown reports its last result.
pub(crate) fn prepare_recovery(
    host: &Host,
    link: &crate::host::Link,
    tracker: &TargetTracker,
    generation: u32,
    check: impl Fn() -> Result<()>,
    prompt: impl Fn(Option<PairingPrompt>),
) -> Result<u32> {
    check()?;
    let port = tracker.port;
    let serial = link.hub().serial();
    let (status, snapshot) = link.observe()?;
    ensure!(
        status.ports[port.index()].generation == generation,
        "The connection changed"
    );
    let assessment = dfu::assess(port, &status, &snapshot);
    if !matches!(
        assessment
            .actions(&status.ports[port.index()], crate::native::mux::missing_for)
            .restore,
        Ok(RestoreAccess::EnterRecovery)
    ) {
        return Ok(generation);
    }
    let pairing = crate::post_restore::with_session(
        || {
            check()?;
            let (status, snapshot) = link.sample().context("The hub disconnected")?;
            ensure!(
                link.alive()
                    && status.ports[port.index()].generation == generation
                    && matches!(
                        tracker.observe(serial, &snapshot),
                        Observation::Present {
                            mode: AppleMode::Booted
                        }
                    ),
                "The selected device or port changed"
            );
            Ok(Some(tracker.ecid))
        },
        &host.supervision,
        false,
        &prompt,
        |_| Ok(()),
    );
    let Err(error) = pairing else {
        return Ok(generation);
    };
    check()?;
    if crate::post_restore::error_state(&error) == StepState::OnDevice {
        return Err(error);
    }
    // Lockdown can fail just before the USB removal reaches the inventory.
    prompt(None);
    let mut seen = host.changes.count();
    let start = Instant::now();
    let mut left = false;
    loop {
        check()?;
        ensure!(link.alive(), "The hub disconnected");
        let (status, mut snapshot) = link.observe()?;
        if matches!(
            tracker.observe(serial, &snapshot),
            Observation::IdentityMissing {
                mode: AppleMode::Dfu | AppleMode::KisDfu | AppleMode::Recovery
            }
        ) {
            snapshot.query_port_identity(port);
        }
        let state = &status.ports[port.index()];
        let observation = tracker.observe(serial, &snapshot);
        if matches!(
            observation,
            Observation::Present {
                mode: AppleMode::Booted
            }
        ) {
            if left || state.generation != generation || start.elapsed() >= Duration::from_secs(1) {
                return Err(error);
            }
        } else {
            left = true;
            if recovery_return(tracker, &observation, &status, &snapshot)? {
                return Ok(state.generation);
            }
        }
        if start.elapsed() >= ABSENCE {
            return Err(error.context(recovery_timeout(&observation, state)));
        }
        seen = host.changes.wait(seen, Some(Instant::now() + LOOK));
    }
}

/// Establish an identity the host can resolve when the operator confirms erasure.
pub(crate) fn identify(
    host: &Host,
    hub: &Attendance,
    target: Target,
    check: impl Fn() -> Result<()>,
) -> Result<(TargetTracker, u32)> {
    let seen = enter(
        host,
        hub,
        target.port,
        target.generation,
        target.ecid,
        Purpose::Identify,
        check,
    )?;
    Ok((seen.tracker, seen.generation))
}

/// Start one independent restore or revive.
pub(crate) fn spawn(
    host: Host,
    hub: Arc<Attendance>,
    tracker: TargetTracker,
    ask: Ask,
    work: PortWork,
) {
    let mut job = Job {
        host,
        hub,
        tracker,
        generation: work.generation,
        ask,
        run: work.clone(),
    };
    let spawned = thread::Builder::new()
        .name(format!("job-{}", work.port.number()))
        .spawn(move || {
            if let Err(error) = job.run() {
                job.run.fail(&error);
                job.hub.work.job(&job.run, None);
            }
        });
    if let Err(error) = spawned {
        work.stop(
            StepState::NotStarted,
            format!("Could not start the operation: {error}"),
        );
    }
}

struct TargetImage {
    ipsw: Lease,
    chip: u32,
    after: PostRestoreAction,
}

struct Job {
    run: PortWork,
    host: Host,
    hub: Arc<Attendance>,
    tracker: TargetTracker,
    /// Current address for the hub's physical port reports.
    generation: u32,
    ask: Ask,
}

impl Job {
    fn run(&mut self) -> Result<()> {
        let taken = self.hub.work.take(self.tracker.port)?;
        // The hardware button has its own confirmation protocol.
        if self.ask.from_button {
            let link = self.hub.link().context("The hub disconnected")?;
            self.generation = prepare_recovery(
                &self.host,
                &link,
                &self.tracker,
                self.generation,
                || Ok(()),
                |prompt| self.run.prompt(prompt),
            )?;
        }
        self.preparing(None);
        let awake = crate::awake::hold("Preparing a restore");
        let (worker, image) = self.prepare()?;
        drop(awake);
        let job = self.follow(worker, &image);
        drop(taken);
        if let Some(erase) = &job.erase {
            self.run.erase(erase);
        }
        if job.state != RestoreState::RestoreReported {
            self.run.stop(
                if job.pid.is_none() {
                    StepState::NotStarted
                } else if job.state == RestoreState::Unconfirmed {
                    StepState::Unconfirmed
                } else {
                    StepState::Failed
                },
                job.message,
            );
            self.hub.work.job(&self.run, None);
            return Ok(());
        }
        if matches!(job.erase, Some(EraseVerdict::Failed { .. })) {
            self.run.installed();
            self.hub.work.job(&self.run, None);
            return Ok(());
        }
        self.hub.work.restore_reported(
            self.hub.link().as_deref(),
            self.tracker.port,
            self.tracker.ecid,
            self.generation,
            image.after,
        );
        self.run.installed();
        self.hub.work.job(&self.run, None);
        drop(image);
        if self.run.busy() {
            self.first_boot()?;
        }
        Ok(())
    }

    fn first_boot(&self) -> Result<()> {
        let tracker = &self.tracker;
        let booted = || {
            let Some(link) = self.hub.link() else {
                return Ok(None);
            };
            let Some((_, snapshot)) = link.sample() else {
                return Ok(None);
            };
            match tracker.observe(link.hub().serial(), &snapshot) {
                Observation::Present {
                    mode: AppleMode::Booted,
                } => Ok(snapshot.target(tracker.port).cloned()),
                Observation::Replaced { .. }
                | Observation::Moved { .. }
                | Observation::HubChanged
                | Observation::Ambiguous => bail!("the selected device or port changed"),
                _ => Ok(None),
            }
        };
        if self.ask.after.setup.is_none() {
            crate::post_restore::observe_startup(|| {
                Ok(booted()?.and_then(|device| device.serial_number))
            })?;
            self.run.complete();
            return Ok(());
        }
        crate::post_restore::advance(
            || Ok(booted()?.map(|_| tracker.ecid)),
            &self.host.supervision,
            &self.run,
            |step| {
                if let Some(link) = self.hub.link() {
                    link.setup_step_done(tracker.port, tracker.ecid, step);
                }
            },
        )
    }

    /// Fetch the image before interrupting the device if we already know its chip and board.
    fn prepare(&mut self) -> Result<(Worker, TargetImage)> {
        let model = match self
            .host
            .models
            .model(self.tracker.ecid)
            .filter(|model| model.hardware().is_some())
        {
            Some(model) => model,
            None => {
                let seen = self.enter(Purpose::Install, || Ok(()))?;
                self.preparing(None);
                seen.model
            }
        };
        let image = self.run.clone().acquire(|| self.obtain(&model))?;
        let worker = self.launch(&image, Purpose::Install)?;
        Ok((worker, image))
    }

    fn hub_port(&self) -> String {
        hub_port(self.tracker.hub_serial, self.tracker.port)
    }

    /// Lease the image for the duration of the job. Stop waiting if the device leaves.
    fn obtain(&mut self, model: &DeviceModel) -> Result<TargetImage> {
        let store = self.host.store.clone();
        let (chip, board) = model
            .hardware()
            .context("The device did not report its chip and board")?;
        let mut absent = None;
        let image = store.obtain(chip, board, &self.ask.release.clone(), |image, fetch| {
            self.run.check_acquisition()?;
            let here = if let Some(link) = self.hub.link()
                && let Some((status, mut snapshot)) = link.sample()
            {
                if matches!(
                    self.tracker.observe(link.hub().serial(), &snapshot),
                    Observation::IdentityMissing { .. }
                ) {
                    snapshot.query_port_identity(self.tracker.port);
                }
                match self.tracker.observe(link.hub().serial(), &snapshot) {
                    Observation::Present { .. } => {
                        self.generation = status.ports[self.tracker.port.index()].generation;
                        true
                    }
                    Observation::Replaced { .. } => bail!(replaced()),
                    Observation::Moved { port } => bail!(moved(port)),
                    Observation::Ambiguous => bail!("Multiple devices match this port"),
                    _ => false,
                }
            } else {
                false
            };
            if here {
                absent = None;
            } else {
                ensure!(
                    absent.get_or_insert_with(Instant::now).elapsed() < ABSENCE,
                    "The selected device is no longer on port {}",
                    self.tracker.port.number()
                );
            }
            let percent = fetch.map_or(0, |fetch| fetch.done * 100 / fetch.bytes.max(1));
            self.preparing(Some(Download {
                image: image.into(),
                percent: percent.min(100) as u8,
            }));
            Ok(())
        });
        let image = image?;
        self.preparing(None);
        let os = image.os;
        let setup = self
            .ask
            .after
            .setup
            .as_ref()
            .filter(|_| matches!(os, "iOS" | "iPadOS"));
        log::info!(
            "{}: using {os} {} ({}) for model {}, chip {chip:#x}, board {board:#x}",
            self.hub_port(),
            image.product_version,
            image.build_version,
            model.identifier().unwrap_or("unknown")
        );
        self.run
            .image(
                SystemVersion {
                    os: os.into(),
                    version: image.product_version.clone(),
                    build: image.build_version.clone(),
                },
                setup,
            )
            .context("Couldn't save the device and build before installation")?;
        Ok(TargetImage {
            ipsw: image,
            after: after(self.ask.operation, self.ask.after.shutdown_macs, os),
            chip,
        })
    }

    fn enter(&mut self, purpose: Purpose, check: impl Fn() -> Result<()>) -> Result<Located> {
        let seen = enter(
            &self.host,
            &self.hub,
            self.tracker.port,
            self.generation,
            Some(self.tracker.ecid),
            purpose,
            check,
        )?;
        self.generation = seen.generation;
        Ok(seen)
    }

    fn launch(&mut self, image: &TargetImage, purpose: Purpose) -> Result<Worker> {
        image.ipsw.check_unchanged()?;
        let seen = self.enter(purpose, || image.ipsw.check_metadata())?;
        // A Mac can still be running the iBoot that lost a command reply.
        // Even if USB identification was incomplete, never retry in that session.
        if purpose == Purpose::Retry && image.ipsw.os == "macOS" {
            ensure!(
                matches!(seen.mode, AppleMode::Dfu | AppleMode::KisDfu),
                "The Mac must return to DFU before trying again."
            );
        }
        ensure!(
            image.ipsw.restores(&seen.model),
            "This restore image doesn't support the selected device"
        );
        let sample = self.hub.link().and_then(|link| link.sample());
        let timing = Timing::new(
            self.ask.operation,
            image.ipsw.os == "macOS",
            image.chip,
            sample.as_ref().map(|(_, snapshot)| snapshot),
        );
        self.host.engine.start(
            &image.ipsw,
            timing,
            self.tracker.ecid,
            seen.mode,
            image.after,
        )
    }

    fn preparing(&self, download: Option<Download>) {
        self.report(
            OperationStatus {
                kind: self.run.kind,
                ecid: self.tracker.ecid,
                phase: OperationPhase::Preparing,
                progress: 0,
            },
            download,
        );
    }

    fn report(&self, status: OperationStatus, download: Option<Download>) {
        self.hub.work.job(
            &self.run,
            Some(PortJob {
                generation: self.generation,
                status,
                download,
            }),
        );
    }

    /// Follow a live worker across disconnects. Only a failed handoff can start another.
    fn follow(&mut self, mut worker: Worker, image: &TargetImage) -> crate::restore::RestoreStatus {
        let mut retries = 0;
        let mut disconnects = self.hub.disconnects();
        let mut previous_failure: Option<crate::restore::RestoreStatus> = None;
        let mut seen = self.host.changes.count();
        loop {
            let mut job = worker.status();
            if job.state != RestoreState::Starting
                && let Some(mut failure) = previous_failure.take()
                && job.pid.is_none()
            {
                log::warn!("{}: retry did not start: {}", self.hub_port(), job.message);
                retry_failed(&mut failure.message, &job.message);
                return failure;
            }
            self.run.observe_worker(&job);
            let link = self.hub.link();
            let sample = link.as_ref().and_then(|link| link.sample());
            let observed = sample
                .as_ref()
                .zip(link.as_ref())
                .map(|((status, snapshot), link)| {
                    let state = &status.ports[self.tracker.port.index()];
                    let observed = self.tracker.observe(link.hub().serial(), snapshot);
                    if matches!(observed, Observation::Present { .. }) {
                        self.generation = state.generation;
                    }
                    observed
                });
            // A retry belongs to the same job. Publishing Failed here would flash red
            // and release the port before the next attempt.
            if retry_handoff(job.state, job.erase.as_ref()) {
                // A cached USB observation can outlive the physical attachment.
                let attached = link
                    .as_ref()
                    .and_then(|link| link.hub().status().ok())
                    .is_none_or(|status| status.ports[self.tracker.port.index()].occupied());
                let retry = restart(observed.as_ref(), attached, retries)
                    .map_err(anyhow::Error::msg)
                    .and_then(|()| {
                        retries += 1;
                        log::warn!(
                            "{}: waiting for {:#X} in DFU or recovery to retry the handoff ({retries} of {HANDOFF_RETRIES})",
                            self.hub_port(), self.tracker.ecid
                        );
                        self.run.preparing();
                        self.preparing(None);
                        self.launch(image, Purpose::Retry)
                    });
                // USB removal can reach the inventory after the worker exits. Check
                // again after waiting for the retry, even if the hub is already back.
                let now = self.hub.disconnects();
                if now != disconnects {
                    retry_failed(
                        &mut job.message,
                        &interrupted(job.operation, image.ipsw.os, true),
                    );
                }
                match retry {
                    Ok(again) => {
                        disconnects = now;
                        previous_failure = Some(job);
                        worker = again;
                        continue;
                    }
                    Err(error) => {
                        log::warn!("{}: retry not started: {error:#}", self.hub_port());
                        if now == disconnects {
                            retry_failed(&mut job.message, &crate::post_restore::message(&error));
                        }
                    }
                }
            } else if job.state == RestoreState::Failed(Failure::Transport) {
                job.message = interrupted(
                    job.operation,
                    image.ipsw.os,
                    self.hub.disconnects() != disconnects,
                );
            }
            // Never follow a selected device to another port.
            let moved = matches!(
                observed,
                Some(Observation::Moved { .. } | Observation::Replaced { .. })
            );
            if moved {
                self.hub.work.job(&self.run, None);
            }
            if job.state.is_terminal() {
                return job;
            }
            if !moved {
                self.report(
                    OperationStatus {
                        kind: self.run.kind,
                        ecid: job.ecid,
                        phase: if job.state == RestoreState::Running {
                            OperationPhase::Running
                        } else {
                            OperationPhase::Preparing
                        },
                        progress: job.progress.percent.min(99),
                    },
                    None,
                );
            }
            seen = self.host.changes.wait(seen, Some(Instant::now() + LOOK));
        }
    }
}

/// A retry that never ran cannot supersede the worker's failure.
fn retry_failed(original: &mut String, reason: &str) {
    if !reason.is_empty() && original != reason {
        if !original.is_empty() {
            if !original.ends_with(['.', '!', '?']) {
                original.push('.');
            }
            original.push(' ');
        }
        original.push_str(reason);
    }
}

fn retry_handoff(state: RestoreState, erase: Option<&EraseVerdict>) -> bool {
    state == RestoreState::Failed(Failure::Handoff)
        && matches!(erase, None | Some(EraseVerdict::Unconfirmed))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Identify,
    Install,
    Retry,
}

struct Located {
    tracker: TargetTracker,
    mode: AppleMode,
    model: DeviceModel,
    generation: u32,
}

/// Use only the ECID of the USB target. Port DFU reports the controller's identity.
fn locate(
    hub: u64,
    port: Port,
    expected: Option<u64>,
    snapshot: &Snapshot,
) -> Result<Option<TargetTracker>> {
    use crate::identity::SelectionError;
    if expected.is_some_and(|ecid| snapshot.ecid_elsewhere(port, ecid)) {
        bail!("The selected device is no longer on port {}", port.number());
    }
    match TargetTracker::pin(hub, snapshot, port) {
        Ok(tracker) => {
            ensure!(
                expected.is_none_or(|id| id == tracker.ecid),
                "{}",
                replaced()
            );
            Ok(Some(tracker))
        }
        Err(error @ SelectionError::Ambiguous(_)) => Err(error.into()),
        Err(_) => Ok(None),
    }
}

struct ModeEntry {
    port: Port,
    generation: u32,
    expected: Option<u64>,
    purpose: Purpose,
    requested: Option<Requested>,
}

enum Requested {
    Dfu,
    DfuAfterUnmap(Attachment),
    Recovery,
}

enum Next {
    Wait,
    Ready(Located),
    Dfu { unmap: Option<Attachment> },
    Recovery(u64),
}

impl ModeEntry {
    /// Waiting can span many polls. Verify only when this observation would
    /// confirm the Mac, issue a command or start a worker.
    #[cfg(target_os = "linux")]
    fn verify_kis(
        &self,
        next: Next,
        snapshot: &Snapshot,
        verify: impl FnOnce(&crate::topology::UsbDevice, u64) -> Result<()>,
    ) -> Result<Next> {
        if !matches!(next, Next::Wait)
            && let Some(ecid) = self.expected
            && let Some(device) = snapshot.target(self.port).filter(|d| d.is_debug_usb())
        {
            verify(device, ecid)?;
        }
        Ok(next)
    }

    fn observe(
        &mut self,
        serial: u64,
        status: &protocol::Status,
        snapshot: &Snapshot,
        missing: impl Fn(AppleMode) -> Option<iasis_api::Prerequisite>,
    ) -> Result<Next> {
        let port = self.port;
        let state = &status.ports[port.index()];
        let generation = state.generation;
        // An unidentified target can re-enumerate after our mode change. Until then the
        // selected attachment is the only evidence that this is still the same device.
        let same = self.generation == generation;
        if self.expected.is_none() {
            ensure!(
                same || self.requested.is_some(),
                "The connection on port {} changed. Select the device again.",
                port.number()
            );
        }
        let device = snapshot.target(port);
        if let Some(requested) = &self.requested {
            let mode = device
                .and_then(|d| d.apple.as_ref())
                .map(|apple| apple.mode);
            let dfu = matches!(mode, Some(AppleMode::Dfu | AppleMode::KisDfu));
            let arrived = match requested {
                Requested::Dfu => dfu,
                Requested::DfuAfterUnmap(old) => {
                    dfu && device.is_some_and(|d| d.attachment != *old)
                }
                Requested::Recovery => mode == Some(AppleMode::Recovery),
            };
            if !arrived {
                return Ok(Next::Wait);
            }
        }
        let tracker = locate(serial, port, self.expected, snapshot)?;
        if !same && self.expected.is_some() && tracker.is_none() {
            return Ok(Next::Wait);
        }
        let assessment = dfu::assess(port, status, snapshot);
        if let Some(reason) = assessment.restore_issue {
            bail!(reason);
        }
        let located = |tracker| {
            let device = device.expect("a pinned USB device");
            Next::Ready(Located {
                tracker,
                mode: assessment.usb_mode.expect("an Apple device"),
                model: DeviceModel::read(device),
                generation,
            })
        };
        if self.purpose == Purpose::Identify {
            if let Some(tracker) = &tracker {
                self.expected = Some(tracker.ecid);
            }
            if crate::identity::confirmation_ecid(snapshot, port).is_some()
                && let Some(tracker) = tracker
            {
                let ready = assessment
                    .can_confirm(state, &missing)
                    .map_err(|reason| anyhow::anyhow!(capitalised(&reason)))?;
                return Ok(if ready { located(tracker) } else { Next::Wait });
            }
        } else if tracker.is_none() || state.ecid.is_some_and(|id| Some(id) != self.expected) {
            return Ok(Next::Wait);
        }
        if status.ready_mask() & (1 << port.index()) == 0 {
            return Ok(Next::Wait);
        }
        if self.purpose == Purpose::Retry && assessment.usb_mode == Some(AppleMode::Booted) {
            bail!("The device booted instead of returning to DFU or recovery.");
        }
        // Wait for this port to acknowledge preparation before signalling DFU again.
        if self.purpose == Purpose::Retry
            && self.requested.is_none()
            && !state.operation.is_some_and(|job| {
                job.phase == OperationPhase::Preparing && Some(job.ecid) == self.expected
            })
        {
            return Ok(Next::Wait);
        }
        let access = match assessment.actions(state, missing).restore {
            Ok(access) => access,
            Err(_) if self.requested.is_some() || assessment.signal == dfu::Signal::Settling => {
                return Ok(Next::Wait);
            }
            Err(reason) => bail!(capitalised(&reason)),
        };
        if matches!(access, RestoreAccess::InDfu | RestoreAccess::InRecovery)
            && let Some(tracker) = tracker
        {
            // On the M3 Air an explicit mapping keeps the Debug USB device on the
            // bus after iBSS. Releasing it drops DFU too, so require a fresh USB
            // enumeration with the selected ECID before starting the worker.
            if self.purpose != Purpose::Identify
                && state.debug_usb_mapped == Some(true)
                && assessment.usb_mode == Some(AppleMode::KisDfu)
                && let Some(device) = device
                && device.apple.as_ref().and_then(|a| a.model.as_deref()) == Some("Mac15,12")
            {
                ensure!(
                    !matches!(self.requested, Some(Requested::DfuAfterUnmap(_))),
                    "Debug USB is still mapped after entering DFU"
                );
                ensure!(
                    state.offers(PortAction::Dfu) && state.offers(PortAction::UnmapDebugUsb),
                    "The device can't re-enter DFU without Debug USB mapped"
                );
                return Ok(Next::Dfu {
                    unmap: Some(device.attachment.clone()),
                });
            }
            return Ok(located(tracker));
        }
        if self.requested.is_some() {
            return Ok(Next::Wait);
        }
        Ok(match access {
            RestoreAccess::EnterDfu => Next::Dfu { unmap: None },
            RestoreAccess::EnterRecovery => Next::Recovery(
                self.expected
                    .context("Recovery requires the device's ECID")?,
            ),
            _ => Next::Wait,
        })
    }
}

fn enter(
    host: &Host,
    hub: &Attendance,
    port: Port,
    generation: u32,
    expected: Option<u64>,
    purpose: Purpose,
    check: impl Fn() -> Result<()>,
) -> Result<Located> {
    let mut entry = ModeEntry {
        port,
        generation,
        expected,
        purpose,
        requested: None,
    };
    let mut deadline = Instant::now() + ABSENCE;
    let mut seen = host.changes.count();
    let mut last = "The device is unavailable";
    loop {
        check()?;
        if let Some(link) = hub.link()
            && let Ok((status, mut snapshot)) = link.observe()
        {
            if crate::identity::observe(&snapshot, port)
                .identity(None)
                .is_none()
            {
                snapshot.query_port_identity(port);
            }
            let next = entry.observe(
                hub.work.hub,
                &status,
                &snapshot,
                crate::native::mux::missing_for,
            )?;
            #[cfg(target_os = "linux")]
            let next = entry.verify_kis(next, &snapshot, |device, ecid| {
                link.verify_kis(port, status.ports[port.index()].generation, device, ecid)
            })?;
            match next {
                Next::Ready(located) => return Ok(located),
                Next::Dfu { unmap } => {
                    check()?;
                    let generation = status.ports[port.index()].generation;
                    if unmap.is_some() {
                        let result = link.command_for_generation(
                            port,
                            generation,
                            PortAction::UnmapDebugUsb,
                        )?;
                        ensure!(
                            result == protocol::CommandResult::Complete,
                            "The device didn't confirm that Debug USB was unmapped"
                        );
                    }
                    check()?;
                    match link.command_for_generation(port, generation, PortAction::Dfu) {
                        Ok(_) => {
                            entry.requested = Some(match unmap {
                                Some(old) => Requested::DfuAfterUnmap(old),
                                None => Requested::Dfu,
                            });
                            deadline = Instant::now() + DFU_ENTRY;
                            last = "The device did not enter DFU";
                        }
                        Err(error) if unmap.is_none() && stale(&error) => {}
                        Err(error) => return Err(error),
                    }
                }
                Next::Recovery(ecid) => {
                    check()?;
                    if host.engine.request_recovery(ecid)? {
                        log::info!(
                            "{}: asked {ecid:#X} to enter recovery",
                            hub_port(hub.work.hub, port)
                        );
                        entry.requested = Some(Requested::Recovery);
                        deadline = Instant::now() + RECOVERY_ENTRY;
                        last = "The device did not enter recovery";
                    } else {
                        last = BOOTED_UNREACHABLE;
                    }
                }
                Next::Wait => {}
            }
        }
        ensure!(Instant::now() < deadline, "Port {}: {last}", port.number());
        seen = host
            .changes
            .wait(seen, Some(deadline.min(Instant::now() + LOOK)));
    }
}

fn interrupted(operation: Operation, os: &str, hub_disconnected: bool) -> String {
    let mut message = if hub_disconnected {
        format!(
            "The hub disconnected from this computer. Check the host cable, then {operation} the device again."
        )
    } else {
        format!(
            "The USB connection was interrupted during the {operation}. Check power and the USB cable before trying again."
        )
    };
    // A Lightning device left in the restore OS can't take a recovery request over USB.
    if operation == Operation::Restore && matches!(os, "iOS" | "iPadOS") {
        message.push_str(" If Restore is unavailable, put the device in recovery mode first.");
    }
    message
}

fn recovery_timeout(observation: &Observation, port: &PortStatus) -> &'static str {
    if port.state == protocol::PortState::WaitingPower {
        "Not enough power to continue"
    } else if matches!(observation, Observation::Present { .. }) {
        "The device returned but the port wasn't ready"
    } else {
        "The device didn't return in recovery or DFU"
    }
}

fn recovery_return(
    tracker: &TargetTracker,
    observation: &Observation,
    status: &protocol::Status,
    snapshot: &Snapshot,
) -> Result<bool> {
    match observation {
        Observation::Present {
            mode: AppleMode::Dfu | AppleMode::KisDfu | AppleMode::Recovery,
        } => {
            let port = tracker.port;
            let state = &status.ports[port.index()];
            if state.ecid.is_some_and(|id| id != tracker.ecid) {
                bail!(replaced());
            }
            if status.ready_mask() & (1 << port.index()) == 0 {
                return Ok(false);
            }
            let actions =
                dfu::assess(port, status, snapshot).actions(state, crate::native::mux::missing_for);
            Ok(matches!(
                actions.restore,
                Ok(RestoreAccess::InRecovery | RestoreAccess::InDfu)
            ))
        }
        Observation::Missing | Observation::IdentityMissing { .. } => Ok(false),
        Observation::Replaced { .. } => bail!(replaced()),
        Observation::Moved { port } => bail!(moved(*port)),
        Observation::Ambiguous => bail!("Multiple devices match this port"),
        Observation::HubChanged => bail!("The hub changed"),
        Observation::Present { .. } => bail!("The device reconnected outside recovery or DFU"),
    }
}

fn replaced() -> String {
    "A different device is now on this port. Select the device again.".into()
}

fn moved(port: Port) -> String {
    format!(
        "The selected device moved to port {}. Select it again.",
        port.number()
    )
}

/// USB can disappear during a mode change. An empty connector ends the job.
fn restart(observed: Option<&Observation>, attached: bool, retries: u32) -> Result<(), String> {
    if !attached {
        return Err("The device disconnected. Check its cable and try again.".into());
    }
    if retries >= HANDOFF_RETRIES {
        return Err(format!(
            "The device lost its connection after {retries} retries. Check its cable and try again."
        ));
    }
    Err(match observed {
        Some(Observation::Moved { port }) => moved(*port),
        Some(Observation::Replaced { .. }) => replaced(),
        Some(Observation::HubChanged) => "The hub changed. Select the device again.".into(),
        Some(Observation::Present {
            mode: AppleMode::Booted,
        }) => "The device restarted. Check it before trying again.".into(),
        _ => return Ok(()),
    })
}

fn stale(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<crate::Error>(),
        Some(crate::Error::Command(CommandError::StaleAttachment))
    )
}

fn after(operation: Operation, shutdown_macs: bool, os: &str) -> PostRestoreAction {
    if operation == Operation::Restore && shutdown_macs && os == "macOS" {
        PostRestoreAction::Shutdown
    } else {
        PostRestoreAction::Reboot
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_recovery_requires_a_unique_powered_return() {
        use crate::dfu::tests::{apple, snapshot, status};
        let tracker = TargetTracker {
            hub_serial: 8,
            port: Port::ALL[0],
            ecid: 42,
        };
        let mut hub = status();
        let mut usb = snapshot();
        let returned = |hub: &protocol::Status, usb: &Snapshot| {
            recovery_return(&tracker, &tracker.observe(8, usb), hub, usb)
        };
        usb.ports[0].devices.clear();
        assert!(!returned(&hub, &usb).unwrap());
        hub.ports[0].generation += 1;
        for (mode, pid) in [(AppleMode::Recovery, 0x1281), (AppleMode::Dfu, 0x1227)] {
            usb.ports[0].devices = vec![apple(mode, pid, None)];
            assert!(!returned(&hub, &usb).unwrap());
            usb.ports[0].devices = vec![apple(mode, pid, Some(42))];
            assert!(returned(&hub, &usb).unwrap());
            let mut shed = hub;
            shed.ports[0].state = protocol::PortState::WaitingPower;
            shed.ports[0].vbus_ok = false;
            assert!(!returned(&shed, &usb).unwrap());
            assert_eq!(
                recovery_timeout(&tracker.observe(8, &usb), &shed.ports[0]),
                "Not enough power to continue"
            );
            usb.ports[1].devices = vec![apple(mode, pid, Some(42))];
            assert!(returned(&hub, &usb).is_err());
            usb.ports[0].devices.clear();
            assert!(returned(&hub, &usb).is_err());
            usb.ports[1].devices.clear();
            usb.ports[0].devices = vec![apple(mode, pid, Some(77))];
            assert!(returned(&hub, &usb).is_err());
        }
        usb.ports[0].devices = vec![apple(AppleMode::Booted, 0x12a8, Some(42))];
        assert!(returned(&hub, &usb).is_err());
    }

    #[test]
    fn only_an_interrupted_handoff_without_an_erase_result_can_start_another_worker() {
        for erase in [None, Some(&EraseVerdict::Unconfirmed)] {
            assert!(retry_handoff(RestoreState::Failed(Failure::Handoff), erase));
            assert!(!retry_handoff(
                RestoreState::Failed(Failure::Transport),
                erase
            ));
            assert!(!retry_handoff(RestoreState::Unconfirmed, erase));
        }
        for erase in [
            EraseVerdict::Confirmed {
                evidence: "erased".into(),
            },
            EraseVerdict::Failed {
                evidence: "couldn't erase".into(),
            },
        ] {
            assert!(!retry_handoff(
                RestoreState::Failed(Failure::Handoff),
                Some(&erase)
            ));
        }
    }

    #[test]
    fn only_an_erased_mac_powers_off_after_its_restore() {
        use PostRestoreAction::{Reboot, Shutdown};
        for (operation, shutdown_macs, os, expected) in [
            (Operation::Restore, false, "macOS", Reboot),
            (Operation::Restore, true, "macOS", Shutdown),
            (Operation::Revive, true, "macOS", Reboot),
            (Operation::Restore, true, "iPadOS", Reboot),
        ] {
            assert_eq!(after(operation, shutdown_macs, os), expected);
        }
    }

    #[test]
    fn a_t2_discovered_after_dfu_entry_cannot_be_confirmed_or_installed() {
        use crate::dfu::tests::{apple, snapshot, status};
        let mut usb = snapshot();
        let mut device = apple(AppleMode::Dfu, 0x1227, Some(42));
        device.apple.as_mut().unwrap().hardware = Some((0x8012, 0x0c));
        usb.ports[0].devices.push(device);
        for purpose in [Purpose::Identify, Purpose::Install, Purpose::Retry] {
            let mut entry = ModeEntry {
                port: Port::ALL[0],
                generation: 2,
                expected: Some(42),
                purpose,
                requested: Some(Requested::Dfu),
            };
            let err = entry.observe(8, &status(), &usb, |_| None).err().unwrap();
            assert!(err.to_string().contains("without installing macOS"));
        }
    }

    #[test]
    fn a_restore_os_serial_needs_a_dfu_path_before_confirmation() {
        use crate::dfu::tests::{dual_path_restore, status};
        let usb = dual_path_restore();
        let mut state = status();
        let mut entry = ModeEntry {
            generation: 2,
            port: Port::ALL[0],
            expected: None,
            purpose: Purpose::Identify,
            requested: None,
        };
        state.ports[0].debug_actions = protocol::DebugActions::Pending;
        assert!(matches!(
            entry.observe(8, &state, &usb, |_| None),
            Ok(Next::Wait)
        ));
        state.ports[0].state = protocol::PortState::Ready;
        let error = entry.observe(8, &state, &usb, |_| None).err().unwrap();
        assert!(error.to_string().contains("No PD contract"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cached_dfu_cannot_authorise_confirmation_unmap_or_a_worker() {
        use crate::dfu::tests::{apple, snapshot, status};
        use protocol::{DEBUG_USB, DebugActions};
        let mut status = status();
        let state = &mut status.ports[0];
        state.debug_actions =
            DebugActions::Listed([DEBUG_USB, 0x0606, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0]);
        state.debug_usb_mapped = Some(true);
        state.generation = 8;
        state.operation = Some(OperationStatus {
            kind: protocol::JobKind::Restore,
            ecid: 42,
            phase: OperationPhase::Preparing,
            progress: 0,
        });
        for (purpose, model) in [
            (Purpose::Identify, "Mac17,5"),
            (Purpose::Install, "Mac15,12"),
            (Purpose::Install, "Mac17,5"),
            (Purpose::Retry, "Mac17,5"),
        ] {
            let mut usb = snapshot();
            let mut mac = apple(AppleMode::KisDfu, 0x1881, Some(42));
            mac.apple.as_mut().unwrap().model = Some(model.into());
            usb.ports[0].devices.push(mac);
            let mut entry = ModeEntry {
                port: Port::ALL[0],
                generation: 7,
                expected: Some(42),
                purpose,
                requested: None,
            };
            let mut decide = |answer| {
                let next = entry.observe(8, &status, &usb, |_| None)?;
                entry.verify_kis(next, &usb, |_, expected| {
                    ensure!(answer == Some(expected), "unverified");
                    Ok(())
                })
            };
            for answer in [None, Some(43)] {
                assert_eq!(decide(answer).err().unwrap().to_string(), "unverified");
            }
            // The selected Mac may legitimately have re-enumerated before this check.
            if model == "Mac15,12" {
                assert!(matches!(decide(Some(42)), Ok(Next::Dfu { unmap: Some(_) })));
            } else {
                assert!(matches!(decide(Some(42)), Ok(Next::Ready(_))));
            }
            entry
                .verify_kis(Next::Wait, &usb, |_, _| panic!("poll"))
                .unwrap();
        }
    }

    #[test]
    fn a_mapped_m3_air_needs_a_new_dfu_device_only_for_installation() {
        use crate::dfu::tests::{apple, snapshot, status};
        use protocol::{DEBUG_USB, DebugActions};
        let mut status = status();
        status.ports[0].debug_actions =
            DebugActions::Listed([DEBUG_USB, 0x0606, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0]);
        status.ports[0].debug_usb_mapped = Some(true);
        let mut usb = snapshot();
        let mut mac = apple(AppleMode::KisDfu, 0x1881, Some(42));
        mac.apple.as_mut().unwrap().model = Some("Mac15,12".into());
        usb.ports[0].devices.push(mac);
        let mut entry = ModeEntry {
            generation: 2,
            port: Port::ALL[0],
            expected: Some(42),
            purpose: Purpose::Identify,
            requested: None,
        };
        let observe = |entry: &mut ModeEntry, status: &protocol::Status, usb: &Snapshot| {
            entry.observe(8, status, usb, |_| None)
        };
        assert!(matches!(
            observe(&mut entry, &status, &usb),
            Ok(Next::Ready(_))
        ));
        entry.purpose = Purpose::Install;
        let Next::Dfu { unmap: Some(old) } = observe(&mut entry, &status, &usb).unwrap() else {
            panic!("expected an unmap and fresh DFU request");
        };
        entry.requested = Some(Requested::DfuAfterUnmap(old));
        status.ports[0].debug_usb_mapped = Some(false);
        assert!(matches!(observe(&mut entry, &status, &usb), Ok(Next::Wait)));
        usb.ports[0].devices.clear();
        assert!(matches!(observe(&mut entry, &status, &usb), Ok(Next::Wait)));
    }

    #[test]
    fn ordinary_dfu_and_a_mapped_neo_can_start_without_another_dfu_request() {
        use crate::dfu::tests::{apple, snapshot, status};
        for (model, mapped, mode) in [
            ("Mac15,12", None, AppleMode::KisDfu),
            ("Mac15,12", Some(false), AppleMode::KisDfu),
            ("Mac15,12", Some(true), AppleMode::Dfu),
            ("Mac17,5", Some(true), AppleMode::KisDfu),
        ] {
            let mut status = status();
            status.ports[0].debug_usb_mapped = mapped;
            let mut usb = snapshot();
            let pid = if mode == AppleMode::Dfu {
                0x1227
            } else {
                0x1881
            };
            let mut mac = apple(mode, pid, Some(42));
            mac.apple.as_mut().unwrap().model = Some(model.into());
            usb.ports[0].devices.push(mac);
            let mut entry = ModeEntry {
                generation: 2,
                port: Port::ALL[0],
                expected: Some(42),
                purpose: Purpose::Install,
                requested: Some(Requested::Dfu),
            };
            assert!(matches!(
                entry.observe(8, &status, &usb, |_| None),
                Ok(Next::Ready(_))
            ));
        }
    }

    #[test]
    fn mode_entry_cannot_identify_or_signal_a_different_attachment() {
        use crate::dfu::tests::{apple, snapshot, status};
        let mut status = status();
        let mut usb = snapshot();
        let mut entry = ModeEntry {
            port: Port::ALL[0],
            generation: 2,
            expected: None,
            purpose: Purpose::Identify,
            requested: None,
        };
        status.ports[0].generation = 3;
        for (mode, ecid) in [(AppleMode::Kis, None), (AppleMode::Dfu, Some(43))] {
            usb.ports[0].devices = vec![apple(mode, 0x1881, ecid)];
            assert!(entry.observe(8, &status, &usb, |_| None).is_err());
            assert_eq!(entry.expected, None);
        }
    }

    #[test]
    fn identification_ends_at_an_ecid_and_installation_requires_the_authorized_device() {
        use crate::dfu::tests::{apple, snapshot, status};
        let mut status = status();
        let mut usb = snapshot();
        let port = Port::ALL[0];
        let mut entry = ModeEntry {
            generation: 2,
            port,
            expected: None,
            purpose: Purpose::Identify,
            requested: None,
        };
        let observed = |entry: &mut ModeEntry, status: &protocol::Status, usb: &Snapshot| {
            entry.observe(8, status, usb, |_| None)
        };
        // Identification can finish after the USB connection and port generation change.
        usb.ports[0].devices = vec![apple(AppleMode::Kis, 0x1881, None)];
        assert!(matches!(
            observed(&mut entry, &status, &usb),
            Ok(Next::Dfu { unmap: None })
        ));
        entry.requested = Some(Requested::Dfu);
        status.ports[0].generation += 1;
        usb.ports[0].devices.clear();
        assert!(matches!(
            observed(&mut entry, &status, &usb),
            Ok(Next::Wait)
        ));
        usb.ports[0].devices = vec![apple(AppleMode::Dfu, 0x1227, Some(42))];
        status.ports[0].pd_transition = true;
        let Next::Ready(confirmed) = observed(&mut entry, &status, &usb).unwrap() else {
            panic!("the ECID is available before the chip and board");
        };
        assert_eq!(confirmed.tracker.ecid, 42);
        assert_eq!(confirmed.model.hardware(), None);
        let mut entry = ModeEntry {
            port: confirmed.tracker.port,
            generation: confirmed.generation,
            expected: Some(confirmed.tracker.ecid),
            purpose: Purpose::Install,
            requested: None,
        };
        status.ports[0].generation += 1;
        status.ports[0].ecid = Some(42);
        assert!(matches!(
            observed(&mut entry, &status, &usb),
            Ok(Next::Wait)
        ));
        status.ports[0].pd_transition = false;
        usb.ports[0].devices[0].apple.as_mut().unwrap().hardware = Some((0x8103, 0x26));
        let Next::Ready(seen) = observed(&mut entry, &status, &usb).unwrap() else {
            panic!("the confirmed device returned in DFU");
        };
        assert_eq!(seen.generation, status.ports[0].generation);
        assert_eq!(seen.tracker.ecid, 42);
        assert_eq!(seen.model.hardware(), Some((0x8103, 0x26)));
        status.ports[0].ecid = None;
        assert!(
            matches!(observed(&mut entry, &status, &usb), Ok(Next::Ready(seen)) if seen.tracker.ecid == 42)
        );
        status.ports[0].ecid = Some(43);
        assert!(matches!(
            observed(&mut entry, &status, &usb),
            Ok(Next::Wait)
        ));
        status.ports[0].ecid = Some(42);
        for mode in [AppleMode::Booted, AppleMode::Dfu] {
            usb.ports[0].devices = vec![apple(mode, 0x1227, Some(43))];
            assert!(observed(&mut entry, &status, &usb).is_err());
        }
        usb.ports[0].devices = vec![apple(AppleMode::Kis, 0x1881, None)];
        assert!(matches!(
            observed(&mut entry, &status, &usb),
            Ok(Next::Wait)
        ));
        usb.ports[1].devices = vec![apple(AppleMode::Dfu, 0x1227, Some(42))];
        assert!(observed(&mut entry, &status, &usb).is_err());
    }

    #[test]
    fn booted_ipads_can_be_confirmed_before_entering_recovery() {
        use crate::dfu::tests::{apple, snapshot, status};
        let mut status = status();
        let mut usb = snapshot();
        for slot in &mut usb.ports {
            let port = slot.port;
            let mut device = apple(AppleMode::Booted, 0x12ab, Some(u64::from(port.number())));
            device.topology = slot.usb2.clone();
            slot.devices.push(device);
            status.ports[port.index()] = protocol::PortStatus {
                state: protocol::PortState::Ready,
                debug_actions: protocol::DebugActions::Silent,
                ..status.ports[0]
            };
        }
        for port in Port::ALL {
            let mut entry = ModeEntry {
                generation: status.ports[port.index()].generation,
                port,
                expected: None,
                purpose: Purpose::Identify,
                requested: None,
            };
            let Next::Ready(seen) = entry.observe(8, &status, &usb, |_| None).unwrap() else {
                panic!("The USB serial identifies the iPad before pairing")
            };
            let ecid = u64::from(port.number());
            assert_eq!(seen.tracker.ecid, ecid);
            entry.purpose = Purpose::Install;
            assert!(matches!(
                entry.observe(8, &status, &usb, |_| None),
                Ok(Next::Recovery(id)) if id == ecid
            ));
        }
    }

    #[test]
    fn confirmation_uses_a_reported_ecid_and_waits_for_any_requested_mode() {
        use crate::dfu::tests::{apple, snapshot, status};
        let status = status();
        let mut usb = snapshot();
        let port = Port::ALL[0];
        let mut entry = ModeEntry {
            generation: 2,
            port,
            expected: None,
            purpose: Purpose::Identify,
            requested: None,
        };
        let mut mac = apple(AppleMode::Booted, 0x1905, Some(42));
        mac.apple.as_mut().unwrap().identity = crate::identity::Identity::Known {
            ecid: 42,
            source: crate::identity::IdentitySource::Bos,
        };
        usb.ports[0].devices = vec![mac];
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Dfu { unmap: None })
        ));
        assert_eq!(entry.expected, Some(42));
        entry.requested = Some(Requested::Dfu);
        usb.ports[0].devices = vec![apple(AppleMode::Recovery, 0x1281, Some(42))];
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Wait)
        ));
        let mut child = usb.ports[0].devices[0].clone();
        child.topology.port_chain.push(1);
        usb.ports[0].devices = vec![child];
        assert!(usb.target(port).is_none());
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Wait)
        ));
        usb.ports[0].devices = vec![apple(AppleMode::Kis, 0x1881, None)];
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Wait)
        ));
        usb.ports[0].devices = vec![apple(AppleMode::KisDfu, 0x1881, Some(43))];
        assert!(entry.observe(8, &status, &usb, |_| None).is_err());
        usb.ports[0].devices = vec![apple(AppleMode::KisDfu, 0x1881, Some(42))];
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Ready(_))
        ));
        usb.ports[0].devices = vec![apple(AppleMode::Booted, 0x12ab, Some(24))];
        entry.expected = None;
        entry.requested = None;
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Ready(_))
        ));
        entry.requested = Some(Requested::Recovery);
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Wait)
        ));
        usb.ports[0].devices = vec![apple(AppleMode::Recovery, 0x1281, Some(24))];
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Ready(_))
        ));
    }

    #[test]
    fn each_retry_waits_for_its_own_preparing_report_before_signalling_dfu() {
        use crate::dfu::tests::{apple, snapshot, status};
        use iasis_firmware::request::check_device_action;
        use protocol::PortCommand;

        let mut hub = status();
        hub.ports[1] = hub.ports[0];
        let mut usb = snapshot();
        let mut entries = [0, 1].map(|i| {
            let port = Port::ALL[i];
            let ecid = 42 + i as u64;
            let state = &mut hub.ports[i];
            state.ecid = Some(ecid);
            state.operation = Some(OperationStatus {
                kind: iasis_protocol::JobKind::Restore,
                ecid,
                phase: OperationPhase::Running,
                progress: 18,
            });
            let mut device = apple(AppleMode::Restore, 0x12ac, Some(ecid));
            device.topology = usb.ports[i].usb2.clone();
            usb.ports[i].devices.push(device);
            ModeEntry {
                generation: state.generation,
                port,
                expected: Some(ecid),
                purpose: Purpose::Retry,
                requested: None,
            }
        });
        let command = |i: usize| PortCommand {
            port: Port::ALL[i],
            generation: 2,
            id: 1,
            action: PortAction::Dfu,
        };
        for (i, entry) in entries.iter_mut().enumerate() {
            let state = &mut hub.ports[i];
            assert_eq!(
                check_device_action(state, command(i)),
                Err(CommandError::Busy)
            );
            // Older hubs expose the held job as Unconfirmed after five seconds,
            // while still checking commands against Running.
            state.operation.as_mut().unwrap().phase =
                OperationPhase::Unconfirmed(iasis_protocol::StepKind::Restore);
            assert!(matches!(
                entry.observe(8, &hub, &usb, |_| None),
                Ok(Next::Wait)
            ));
            let held = hub.ports[i].operation.take().unwrap();
            assert!(matches!(
                entry.observe(8, &hub, &usb, |_| None),
                Ok(Next::Wait)
            ));
            hub.ports[i].operation = Some(OperationStatus {
                kind: iasis_protocol::JobKind::Restore,
                ecid: 99,
                phase: OperationPhase::Preparing,
                progress: 0,
            });
            assert!(matches!(
                entry.observe(8, &hub, &usb, |_| None),
                Ok(Next::Wait)
            ));
            hub.ports[i].operation = Some(held);
        }
        for i in [1, 0] {
            let state = &mut hub.ports[i];
            let job = state.operation.as_mut().unwrap();
            job.phase = OperationPhase::Preparing;
            job.progress = 0;
            assert_eq!(check_device_action(state, command(i)), Ok(()));
            assert!(matches!(
                entries[i].observe(8, &hub, &usb, |_| None),
                Ok(Next::Dfu { unmap: None })
            ));
            if i == 1 {
                assert!(matches!(
                    entries[0].observe(8, &hub, &usb, |_| None),
                    Ok(Next::Wait)
                ));
            }
        }
        // A replacement behind an active cable needn't change the generation.
        usb.ports[0].devices[0] = apple(AppleMode::Restore, 0x12ac, Some(44));
        assert!(entries[0].observe(8, &hub, &usb, |_| None).is_err());
    }

    #[test]
    fn a_retry_uses_mobile_recovery_but_returns_a_mac_to_dfu() {
        use crate::dfu::tests::{apple, snapshot, status};
        let mut status = status();
        status.ports[0].ecid = Some(42);
        let mut usb = snapshot();
        usb.ports[0].devices = vec![apple(AppleMode::Recovery, 0x1281, Some(42))];
        let mut entry = ModeEntry {
            generation: 2,
            port: Port::ALL[0],
            expected: Some(42),
            purpose: Purpose::Retry,
            requested: None,
        };
        // On reconnect the hub can still be protecting the previous attempt.
        status.ports[0].operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 42,
            phase: OperationPhase::Running,
            progress: 18,
        });
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Wait)
        ));
        status.ports[0].operation.as_mut().unwrap().phase = OperationPhase::Preparing;
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Ready(_))
        ));
        usb.ports[0].devices[0].apple.as_mut().unwrap().hardware = Some((0x8103, 0x26));
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Dfu { unmap: None })
        ));
        entry.requested = Some(Requested::Dfu);
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Wait)
        ));
        usb.ports[0].devices = vec![apple(AppleMode::Dfu, 0x1227, Some(42))];
        assert!(matches!(
            entry.observe(8, &status, &usb, |_| None),
            Ok(Next::Ready(_))
        ));
    }

    #[test]
    fn a_handoff_retry_requires_the_same_target_and_has_a_limit() {
        let recovery = Observation::Present {
            mode: AppleMode::Recovery,
        };
        for retries in 0..HANDOFF_RETRIES {
            for observed in [None, Some(&Observation::Missing), Some(&recovery)] {
                assert_eq!(restart(observed, true, retries), Ok(()));
                assert!(restart(observed, false, retries).is_err());
            }
        }
        assert!(restart(Some(&recovery), true, HANDOFF_RETRIES).is_err());
        for gone in [
            Observation::Moved { port: Port::ALL[1] },
            Observation::Replaced { ecid: 43 },
            Observation::HubChanged,
            Observation::Present {
                mode: AppleMode::Booted,
            },
        ] {
            assert!(restart(Some(&gone), true, 0).is_err(), "{gone:?}");
        }
    }
}
