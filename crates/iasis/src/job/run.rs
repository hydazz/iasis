//! A target's requested steps and results, retained by the agent.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use iasis_api::{
    EraseVerdict, JobKind, Operation, OperationRun, OperationStep, PairingPrompt, PortView,
    Progress, SetupLanguage, SetupOptions, StepKind, StepState, SystemVersion, Target,
};
use log::Level;
use serde::{Deserialize, Serialize};

use crate::{identity::models::Models, logging::hub_port, watch::Watch};

pub(crate) type PortWork = Arc<Run>;

const SAVE_RETRY: Duration = Duration::from_secs(2);

/// Job IDs name independent files so workers never have to lock one another to save a result.
#[derive(Serialize, Deserialize)]
struct Saved {
    hub: u64,
    port: iasis_protocol::Port,
    generation: u32,
    started_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
    run: OperationRun,
    #[serde(skip_serializing_if = "Option::is_none")]
    serial: Option<String>,
}

struct Registration {
    id: u64,
    path: PathBuf,
    models: Arc<Models>,
    saved_serial: Option<String>,
}

pub(crate) struct Run {
    pub hub: u64,
    pub port: iasis_protocol::Port,
    pub(crate) generation: u32,
    pub kind: JobKind,
    /// Assigned once the agent accepts the job.
    registration: OnceLock<Registration>,
    pub started_at: DateTime<Utc>,
    // Only writers wait for file I/O. Hub reports read the last published state.
    writer: Mutex<()>,
    state: Mutex<Published>,
    changes: Arc<Watch>,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Acquisition {
    #[default]
    Closed,
    Waiting,
    Cancelled,
}

#[derive(Clone)]
pub(crate) struct Published {
    pub run: OperationRun,
    pub finished_at: Option<DateTime<Utc>>,
    retry_at: Option<Instant>,
    acquisition: Acquisition,
}

impl Published {
    pub fn unsaved(&self) -> bool {
        self.retry_at.is_some()
    }

    pub fn can_cancel(&self) -> bool {
        self.acquisition == Acquisition::Waiting
    }
}

fn step(kind: StepKind) -> OperationStep {
    OperationStep {
        kind,
        state: StepState::Pending,
        installed_at: None,
        erase: None,
        system: None,
        language: None,
        prompt: None,
        progress: None,
        estimated_completion_at: None,
        error: None,
    }
}

fn setup_steps(settings: &SetupOptions) -> Vec<OperationStep> {
    let mut steps = vec![
        step(StepKind::CheckSetup),
        OperationStep {
            language: Some(settings.region.clone()),
            ..step(StepKind::SetRegion)
        },
        step(StepKind::Activate),
    ];
    if settings.enroll {
        steps.push(step(StepKind::RequestEnrollment));
    }
    steps
}

impl Run {
    fn new(
        hub: u64,
        target: Target,
        kind: JobKind,
        steps: Vec<OperationStep>,
        changes: Arc<Watch>,
    ) -> PortWork {
        let hub_port = hub_port(hub, target.port);
        let ecid = target.ecid.map(|id| format!("{id:016x}"));
        let kinds: Vec<_> = steps.iter().map(|step| step.kind.to_string()).collect();
        log::info!(
            "{hub_port}: requested for {}: {}",
            ecid.as_deref().unwrap_or("an unidentified device"),
            kinds.join(", ")
        );
        Arc::new(Self {
            hub,
            port: target.port,
            generation: target.generation,
            kind,
            registration: OnceLock::new(),
            started_at: Utc::now(),
            changes,
            writer: Mutex::new(()),
            state: Mutex::new(Published {
                retry_at: None,
                acquisition: Acquisition::Closed,
                run: OperationRun { ecid, steps },
                finished_at: None,
            }),
        })
    }

    pub fn restore(
        hub: u64,
        target: Target,
        operation: Operation,
        setup: Option<&SetupOptions>,
        changes: Arc<Watch>,
    ) -> PortWork {
        let (kind, first) = match operation {
            Operation::Restore => (JobKind::Restore, StepKind::Restore),
            Operation::Revive => (JobKind::Revive, StepKind::Revive),
        };
        let mut steps = vec![step(first)];
        if let Some(setup) = setup {
            steps.extend(setup_steps(setup));
        }
        Self::new(hub, target, kind, steps, changes)
    }

    pub fn setup(
        hub: u64,
        target: Target,
        settings: &SetupOptions,
        changes: Arc<Watch>,
    ) -> PortWork {
        Self::new(
            hub,
            target,
            JobKind::AdvanceSetup,
            setup_steps(settings),
            changes,
        )
    }

    pub fn snapshot(&self) -> OperationRun {
        self.state.lock().unwrap().run.clone()
    }

    pub fn record(&self) -> Published {
        self.state.lock().unwrap().clone()
    }

    /// Closing the cancellation window and accepting cancellation take the same
    /// lock. A successful cancel always wins, even if the image just became ready.
    pub fn acquire<T>(&self, obtain: impl FnOnce() -> Result<T>) -> Result<T> {
        self.state.lock().unwrap().acquisition = Acquisition::Waiting;
        self.changes.changed();
        let image = obtain();
        let end = std::mem::take(&mut self.state.lock().unwrap().acquisition);
        self.changes.changed();
        ensure!(
            end != Acquisition::Cancelled,
            "Cancelled before installation. The device may be in recovery."
        );
        image
    }

    pub fn cancel(&self) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        ensure!(state.can_cancel(), "This job isn't waiting for an image");
        state.acquisition = Acquisition::Cancelled;
        drop(state);
        self.changes.changed();
        Ok(())
    }

    pub fn check_acquisition(&self) -> Result<()> {
        ensure!(
            self.state.lock().unwrap().acquisition != Acquisition::Cancelled,
            "Cancelled"
        );
        Ok(())
    }

    pub fn busy(&self) -> bool {
        self.finished_at().is_none()
    }

    pub fn finished_at(&self) -> Option<DateTime<Utc>> {
        self.state.lock().unwrap().finished_at
    }

    pub fn id(&self) -> Option<u64> {
        self.registration.get().map(|job| job.id)
    }

    // Recovery can reveal the hardware serial partway through a restore. Keep it with
    // the job without using historical records to identify live devices.
    pub fn serial(&self, ecid: u64) -> Option<String> {
        let job = self.registration.get()?;
        job.saved_serial.clone().or_else(|| job.models.serial(ecid))
    }

    pub fn assign(&self, id: u64, path: PathBuf, models: Arc<Models>) -> Result<()> {
        self.registration
            .set(Registration {
                id,
                path,
                models,
                saved_serial: None,
            })
            .unwrap_or_else(|_| panic!("a job is registered once"));
        let record = self.record();
        self.save(&record.run, record.finished_at)
    }

    fn save(&self, state: &OperationRun, finished_at: Option<DateTime<Utc>>) -> Result<()> {
        let Some(Registration { path, .. }) = self.registration.get() else {
            return Ok(());
        };
        let dir = path.parent().expect("job directory");
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(
            file.as_file_mut(),
            &Saved {
                hub: self.hub,
                port: self.port,
                generation: self.generation,
                started_at: self.started_at,
                finished_at,
                run: state.clone(),
                serial: state.device_ecid().and_then(|ecid| self.serial(ecid)),
            },
        )?;
        file.persist(path)?;
        Ok(())
    }

    pub fn reopen(id: u64, path: &Path, models: Arc<Models>) -> Result<PortWork> {
        let saved: Saved = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(
            !saved.run.steps.is_empty() && saved.run.finished() == saved.finished_at.is_some(),
            "inconsistent job result"
        );
        let work = Arc::new(Self {
            hub: saved.hub,
            port: saved.port,
            generation: saved.generation,
            kind: crate::view::job_kind(&saved.run),
            started_at: saved.started_at,
            registration: OnceLock::from(Registration {
                id,
                path: path.to_owned(),
                models,
                saved_serial: saved.serial,
            }),
            writer: Mutex::new(()),
            state: Mutex::new(Published {
                retry_at: None,
                acquisition: Acquisition::Closed,
                run: saved.run,
                finished_at: saved.finished_at,
            }),
            changes: Arc::default(),
        });
        Ok(work)
    }

    /// The worker dies with the agent. Never resume an operation from a saved record.
    pub fn interrupt(&self) {
        let run = self.snapshot();
        let Some(next) = run
            .steps
            .iter()
            .find(|s| matches!(s.state, StepState::Active | StepState::Pending))
        else {
            return;
        };
        let message = match next.kind {
            StepKind::Restore if next.restarting() => {
                "Installation complete. The agent stopped during restart. Check the device."
            }
            StepKind::Restore => {
                "The Iasis agent stopped during the restore. Check the device before restoring it again."
            }
            StepKind::Revive => {
                "The Iasis agent stopped during the revive. Check the device before reviving it again."
            }
            _ => "The Iasis agent stopped during setup. Check the device before continuing setup.",
        };
        self.stop(StepState::Unconfirmed, message.into());
    }

    pub fn ecid(&self) -> Option<u64> {
        self.state.lock().unwrap().run.device_ecid()
    }

    /// Include admitted jobs before the worker starts, but exclude setup after an erase.
    pub fn restoring_ecid(&self) -> Option<u64> {
        let run = &self.state.lock().unwrap().run;
        let step = run.steps.first()?;
        if matches!(step.kind, StepKind::Restore | StepKind::Revive)
            && step.installed_at.is_none()
            && matches!(step.state, StepState::Pending | StepState::Active)
        {
            run.device_ecid()
        } else {
            None
        }
    }

    /// Keep the run visible while the same device restarts.
    pub fn visible(&self, port: &PortView, held: bool) -> Option<Published> {
        let state = self.state.lock().unwrap();
        let same = match (&state.run.ecid, &port.ecid) {
            (Some(expected), Some(actual)) => expected == actual && (port.occupied || held),
            (Some(_), None) => false,
            _ => port.occupied && self.generation == port.generation,
        };
        same.then(|| state.clone())
    }

    fn update(&self, edit: impl FnOnce(&mut OperationRun)) {
        let _ = self.change(Level::Error, edit);
    }

    /// Log each step whose state changes. `stopped` is the level for one that can't go on.
    fn change(&self, stopped: Level, edit: impl FnOnce(&mut OperationRun)) -> Result<()> {
        let _writer = self.writer.lock().unwrap();
        let Published {
            run: before,
            finished_at,
            retry_at,
            ..
        } = self.record();
        let mut state = before.clone();
        edit(&mut state);
        // A stalled worker can keep reporting the same verdict indefinitely.
        // Retry its failed write without hitting the disk on every progress tick.
        let retry = retry_at.is_some_and(|at| Instant::now() >= at);
        if state == before && !retry {
            ensure!(retry_at.is_none(), "The job record could not be saved");
            return Ok(());
        }
        let mut save = retry
            || state.ecid != before.ecid
            || state.steps[0].system != before.steps[0].system
            || state.steps[0].erase != before.steps[0].erase;
        for (index, step) in state.steps.iter().enumerate() {
            let previous = before.steps.get(index);
            if step.state != previous.map_or(StepState::Pending, |s| s.state)
                || step.installed_at != previous.and_then(|s| s.installed_at)
            {
                save = true;
                let level = match step.state {
                    StepState::Failed
                    | StepState::NotStarted
                    | StepState::Unconfirmed
                    | StepState::OnDevice => stopped,
                    _ => Level::Info,
                };
                log::log!(level, "{}: {step}", hub_port(self.hub, self.port));
            }
        }
        let finished_at = finished_at.or_else(|| state.finished().then(Utc::now));
        let result = if save {
            self.save(&state, finished_at)
        } else {
            Ok(())
        };
        if let Err(error) = &result {
            log::error!(
                "{}: couldn't save job result: {error:#}",
                hub_port(self.hub, self.port)
            );
        }
        // Once the result is visible, pruning may remove its file.
        let mut published = self.state.lock().unwrap();
        published.run = state;
        published.finished_at = finished_at;
        if save {
            published.retry_at = result.is_err().then(|| Instant::now() + SAVE_RETRY);
        }
        drop(published);
        self.changes.changed();
        result
    }

    pub fn identify(&self, ecid: u64) {
        if self.ecid() != Some(ecid) {
            log::info!(
                "{}: device identified as {ecid:#X}",
                hub_port(self.hub, self.port)
            );
        }
        self.update(|run| run.ecid = Some(format!("{ecid:016x}")));
    }

    /// The last mandatory save before a worker can start installation.
    pub fn image(&self, system: SystemVersion, setup: Option<&SetupOptions>) -> Result<()> {
        self.change(Level::Error, |run| {
            run.steps[0].system = Some(system);
            // A device first identified in recovery gets its setup plan with its image.
            run.steps.truncate(1);
            if let Some(setup) = setup {
                run.steps.extend(setup_steps(setup));
            }
        })
    }

    /// Capture wipe evidence even if the installation stalls. Absence of a
    /// checkpoint is meaningful only after the last attempt returns.
    pub fn observe_worker(&self, job: &crate::restore::RestoreStatus) {
        use crate::restore::RestoreState;

        if let Some(verdict @ (EraseVerdict::Confirmed { .. } | EraseVerdict::Failed { .. })) =
            &job.erase
        {
            self.erase(verdict);
        }
        if job.pid.is_some()
            && !matches!(
                job.state,
                RestoreState::Starting | RestoreState::RestoreReported
            )
        {
            self.progress(&job.progress, job.estimated_completion_at);
        }
    }

    pub fn progress(&self, progress: &Progress, estimated_completion_at: Option<DateTime<Utc>>) {
        self.update(|run| {
            let step = &mut run.steps[0];
            step.state = StepState::Active;
            step.progress = Some(progress.clone());
            step.estimated_completion_at = estimated_completion_at;
        });
    }

    pub fn erase(&self, verdict: &EraseVerdict) {
        self.update(|run| {
            let (install, setup) = run.steps.split_first_mut().expect("an installation step");
            install.erase = Some(verdict.clone());
            if matches!(verdict, EraseVerdict::Failed { .. }) {
                for step in setup {
                    step.state = StepState::Skipped;
                }
            }
        });
    }

    /// A fast worker can finish before we see its first progress report.
    pub fn installed(&self) {
        self.update(|run| {
            let install = &mut run.steps[0];
            install.estimated_completion_at = None;
            if install.kind == StepKind::Restore
                && install
                    .system
                    .as_ref()
                    .is_some_and(|s| matches!(s.os.as_str(), "iOS" | "iPadOS"))
                && !matches!(install.erase, Some(EraseVerdict::Failed { .. }))
            {
                install.state = StepState::Active;
                install.installed_at = Some(Utc::now());
                install.progress = None;
                return;
            }
            install.state = StepState::Complete;
            install.progress = Some(Progress {
                percent: 100,
                name: "Complete".into(),
            });
        });
    }

    pub fn preparing(&self) {
        self.update(|run| {
            let step = &mut run.steps[0];
            step.state = StepState::Pending;
            step.progress = None;
            step.estimated_completion_at = None;
        });
    }

    pub fn prompt(&self, prompt: Option<PairingPrompt>) {
        self.update(|run| {
            if let Some(step) = run
                .steps
                .iter_mut()
                .find(|step| matches!(step.state, StepState::Active | StepState::Pending))
            {
                step.prompt = prompt;
            }
        });
    }

    pub fn start(&self) {
        self.update(|run| {
            if let Some(next) = run
                .steps
                .iter_mut()
                .find(|s| matches!(s.state, StepState::Pending | StepState::Active))
            {
                next.state = StepState::Active;
            }
        });
    }

    pub fn complete(&self) {
        self.update(|run| {
            let current = run
                .steps
                .iter_mut()
                .find(|s| s.state == StepState::Active)
                .expect("an active step");
            current.estimated_completion_at = None;
            current.state = StepState::Complete;
        });
    }

    /// Publish discovery and the steps it ruled out together. A skipped step
    /// should never appear as the next operation, even to a live subscriber.
    /// A later session keeps the steps an earlier one completed.
    pub fn checked_setup(&self, skipped: &[StepKind]) {
        self.update(|run| {
            for step in &mut run.steps {
                if step.kind == StepKind::CheckSetup {
                    step.state = StepState::Complete;
                } else if skipped.contains(&step.kind) && step.state != StepState::Complete {
                    step.state = StepState::Skipped;
                }
            }
        });
    }

    pub fn skip(&self) {
        self.update(|run| {
            let next = run
                .steps
                .iter_mut()
                .find(|step| matches!(step.state, StepState::Pending | StepState::Active))
                .expect("a remaining setup step");
            next.state = StepState::Skipped;
        });
    }

    pub fn applied_language(&self, language: SetupLanguage) {
        self.update(|run| {
            let current = run
                .steps
                .iter_mut()
                .find(|s| s.kind == StepKind::SetRegion)
                .expect("a requested region");
            current.language = Some(language);
            current.state = StepState::Complete;
        });
    }

    pub fn fail(&self, error: &anyhow::Error) {
        let run = self.snapshot();
        if run.steps[0].restarting() {
            log::warn!("{}: {error:#}", hub_port(self.hub, self.port));
            self.stop(
                StepState::Unconfirmed,
                format!(
                    "Installation complete. Check the device. {}",
                    crate::post_restore::message(error)
                ),
            );
            return;
        }
        let state = if run.steps[0].state == StepState::Pending {
            StepState::NotStarted
        } else {
            crate::post_restore::error_state(error)
        };
        let level = if state == StepState::OnDevice {
            Level::Warn
        } else {
            Level::Error
        };
        let message = crate::post_restore::message(error);
        let diagnostic = format!("{error:#}");
        if message != diagnostic {
            log::log!(level, "{}: {diagnostic}", hub_port(self.hub, self.port));
        }
        self.end(level, state, message);
    }

    pub fn stop(&self, state: StepState, message: String) {
        self.end(Level::Error, state, message);
    }

    fn end(&self, level: Level, state: StepState, message: String) {
        let _ = self.change(level, |run| {
            let mut remaining = run
                .steps
                .iter_mut()
                .filter(|s| matches!(s.state, StepState::Active | StepState::Pending));
            if let Some(current) = remaining.next() {
                current.estimated_completion_at = None;
                current.state = state;
                current.prompt = None;
                current.error = Some(message);
            }
            for step in remaining {
                step.state = StepState::Skipped;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::tests::{ECID, HUB};
    use iasis_protocol::Port;

    fn waiting() -> PortWork {
        Run::restore(
            HUB,
            Target {
                port: Port::ALL[0],
                generation: 1,
                ecid: Some(ECID),
            },
            Operation::Restore,
            None,
            Default::default(),
        )
    }

    #[test]
    fn cancellation_wins_even_if_the_final_image_check_already_passed() {
        let run = waiting();
        assert!(run.cancel().is_err());
        let image = run.acquire(|| {
            assert!(run.record().can_cancel());
            run.check_acquisition()?;
            run.cancel()?;
            assert!(!run.record().can_cancel());
            assert!(run.check_acquisition().is_err());
            Ok("image")
        });
        run.fail(&image.unwrap_err());
        assert_eq!(run.snapshot().steps[0].state, StepState::NotStarted);
        assert!(!run.busy());
        let run = waiting();
        assert_eq!(run.acquire(|| Ok("ready")).unwrap(), "ready");
        assert!(run.cancel().is_err());
    }

    #[test]
    fn failure_to_record_the_image_blocks_launch_and_later_failures_keep_the_live_result() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("1.json");
        let image = SystemVersion {
            os: "iOS".into(),
            version: "27".into(),
            build: "24A1".into(),
        };
        let run = waiting();
        run.assign(1, path.clone(), Arc::default()).unwrap();
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let failure = run.image(image.clone(), None).unwrap_err();
        run.fail(&failure);
        assert!(run.record().unsaved());
        assert_eq!(run.snapshot().steps[0].state, StepState::NotStarted);
        fs::remove_dir(&path).unwrap();

        let run = waiting();
        run.assign(2, path.clone(), Arc::default()).unwrap();
        run.image(image.clone(), None).unwrap();
        let saved = Run::reopen(2, &path, Arc::default()).unwrap().snapshot();
        assert_eq!(saved.device_ecid(), Some(ECID));
        assert_eq!(saved.steps[0].system.as_ref(), Some(&image));
        run.start();
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        run.complete();
        assert!(run.record().unsaved());
        assert_eq!(run.snapshot().steps[0].state, StepState::Complete);
    }

    #[test]
    fn an_unchanged_worker_verdict_retries_a_failed_correction() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("1.json");
        let original = dir.path().join("old.json");
        let run = waiting();
        run.assign(1, path.clone(), Arc::default()).unwrap();
        run.start();
        let confirmed = EraseVerdict::Confirmed {
            evidence: "result=0".into(),
        };
        let failed = EraseVerdict::Failed {
            evidence: "result=-1".into(),
        };
        run.erase(&confirmed);

        fs::rename(&path, &original).unwrap();
        fs::create_dir(&path).unwrap();
        run.erase(&failed);
        assert!(run.record().unsaved());
        fs::remove_dir(&path).unwrap();
        fs::rename(&original, &path).unwrap();

        let saved = || {
            Run::reopen(1, &path, Arc::default())
                .unwrap()
                .snapshot()
                .steps[0]
                .erase
                .clone()
        };
        run.state.lock().unwrap().retry_at = Some(Instant::now() + SAVE_RETRY);
        run.erase(&failed);
        assert_eq!(saved(), Some(confirmed));
        run.state.lock().unwrap().retry_at = Some(Instant::now());
        run.erase(&failed);
        assert!(!run.record().unsaved());
        assert_eq!(saved(), Some(failed));
    }

    #[test]
    fn a_trust_prompt_keeps_the_job_active_until_it_continues_or_stops() {
        let target = Target {
            port: Port::ALL[0],
            generation: 1,
            ecid: Some(ECID),
        };
        let run = Run::restore(HUB, target, Operation::Restore, None, Default::default());
        for prompt in [PairingPrompt::Unlock, PairingPrompt::Trust] {
            run.prompt(Some(prompt));
            let snapshot = run.snapshot();
            assert_eq!(snapshot.prompt(), Some(prompt));
            assert!(run.busy());
            assert!(snapshot.active_restore().is_none());
            assert!(!snapshot.finished());
        }
        run.prompt(None);
        assert!(run.snapshot().prompt().is_none());
        assert!(run.busy());
        run.prompt(Some(PairingPrompt::Trust));
        run.stop(
            StepState::NotStarted,
            "The device declined to trust this computer.".into(),
        );
        assert!(run.snapshot().prompt().is_none());
        assert!(!run.busy());
    }

    #[test]
    fn setup_found_already_complete_succeeds_and_skips_the_rest() {
        for enroll in [false, true] {
            let options = SetupOptions {
                region: SetupLanguage {
                    language: "en-AU".into(),
                    locale: "en_AU".into(),
                },
                enroll,
            };
            let run = Run::setup(
                1,
                Target {
                    port: Port::ALL[0],
                    generation: 1,
                    ecid: Some(1),
                },
                &options,
                Default::default(),
            );
            run.start();
            run.checked_setup(&StepKind::SETUP);
            assert_eq!(
                run.snapshot().operations()[0].state,
                iasis_api::OperationState::Complete
            );
            assert!(
                run.snapshot().steps[1..]
                    .iter()
                    .all(|s| s.state == StepState::Skipped)
            );
        }
    }

    #[test]
    fn a_new_session_keeps_the_region_it_finds_accepted_by_the_first() {
        let region = SetupLanguage {
            language: "en-AU".into(),
            locale: "en_AU".into(),
        };
        let options = SetupOptions {
            region: region.clone(),
            enroll: false,
        };
        let target = Target {
            port: Port::ALL[0],
            generation: 1,
            ecid: Some(1),
        };
        let run = Run::setup(1, target, &options, Default::default());
        run.start();
        run.checked_setup(&[]);
        run.start();
        run.applied_language(region.clone());
        run.start();
        run.checked_setup(&[StepKind::SetRegion]);
        run.start();
        run.complete();
        let steps = run.snapshot().steps;
        assert!(steps.iter().all(|s| s.state == StepState::Complete));
        assert_eq!(steps[1].language, Some(region));
    }

    #[test]
    fn first_boot_is_part_of_restore_even_without_automatic_setup() {
        let target = Target {
            port: Port::ALL[0],
            generation: 1,
            ecid: Some(42),
        };
        let make = |operation, os: &str| {
            let run = Run::restore(1, target, operation, None, Default::default());
            run.image(
                SystemVersion {
                    os: os.into(),
                    version: "27.3".into(),
                    build: "24C69".into(),
                },
                None,
            )
            .unwrap();
            run.progress(
                &Progress {
                    percent: 98,
                    name: "Installing".into(),
                },
                Some(Utc::now()),
            );
            run.installed();
            run
        };
        for os in ["iOS", "iPadOS"] {
            let run = make(Operation::Restore, os);
            let Published {
                run: boot,
                finished_at: finished,
                ..
            } = run.record();
            assert!(finished.is_none() && boot.installed() && !boot.finished());
            assert!(boot.active_restore().is_none() && run.restoring_ecid().is_none());
            assert!(
                boot.steps[0].progress.is_none() && boot.steps[0].estimated_completion_at.is_none()
            );
            assert_eq!(boot.operations()[0].status, "Restarting");
            run.complete();
            assert!(run.finished_at().is_some());
            assert_eq!(
                run.snapshot().operations()[0].state,
                iasis_api::OperationState::Complete
            );
        }
        assert!(!make(Operation::Restore, "macOS").busy());
        assert!(!make(Operation::Revive, "iPadOS").busy());
    }

    #[test]
    fn interrupted_first_boot_preserves_the_installation_and_skips_setup() {
        let dir = tempfile::tempdir().unwrap();
        let job = dir.path().join("job");
        let models = Arc::new(Models::open(dir.path().join("models")));
        let setup = SetupOptions {
            region: SetupLanguage {
                language: "en".into(),
                locale: "en_AU".into(),
            },
            enroll: false,
        };
        let run = Run::restore(
            1,
            Target {
                port: Port::ALL[0],
                generation: 1,
                ecid: Some(42),
            },
            Operation::Restore,
            Some(&setup),
            Default::default(),
        );
        run.assign(1, job.clone(), models.clone()).unwrap();
        run.image(
            SystemVersion {
                os: "iOS".into(),
                version: "27.3".into(),
                build: "24C69".into(),
            },
            Some(&setup),
        )
        .unwrap();
        run.start();
        let erase = EraseVerdict::Confirmed {
            evidence: "confirmed".into(),
        };
        run.erase(&erase);
        run.installed();
        let reopened = Run::reopen(1, &job, models).unwrap();
        assert_eq!(reopened.snapshot(), run.snapshot());
        reopened.interrupt();
        run.fail(&anyhow::anyhow!("The selected device or port changed."));
        for result in [reopened.snapshot(), run.snapshot()] {
            assert!(result.installed() && result.finished());
            assert_eq!(result.steps[0].erase, Some(erase.clone()));
            assert_eq!(result.steps[0].state, StepState::Unconfirmed);
            assert_eq!(result.operations()[0].status, "Check device");
            assert!(
                result.steps[1..]
                    .iter()
                    .all(|s| s.state == StepState::Skipped)
            );
        }
    }

    #[test]
    fn erase_failure_stops_setup_after_a_successful_installation() {
        let settings = SetupOptions {
            region: SetupLanguage {
                language: "en".into(),
                locale: "en_US".into(),
            },
            enroll: true,
        };
        for erase in [
            EraseVerdict::Failed {
                evidence: "format_effaceable_storage result=-1".into(),
            },
            EraseVerdict::Unconfirmed,
            EraseVerdict::Confirmed {
                evidence: "format_effaceable_storage result=0".into(),
            },
        ] {
            let run = Run::restore(
                1,
                Target {
                    port: Port::ALL[0],
                    generation: 1,
                    ecid: Some(42),
                },
                Operation::Restore,
                Some(&settings),
                Default::default(),
            );
            run.start();
            run.erase(&erase);
            run.complete();
            let result = run.snapshot();
            assert_eq!(result.steps[0].state, StepState::Complete);
            assert_eq!(result.steps[0].erase.as_ref(), Some(&erase));
            if matches!(erase, EraseVerdict::Failed { .. }) {
                assert!(result.finished());
                assert_eq!(
                    result.operations()[0].state,
                    iasis_api::OperationState::Failed
                );
                assert!(
                    result.steps[1..]
                        .iter()
                        .all(|step| step.state == StepState::Skipped)
                );
            } else {
                assert!(run.busy());
                assert!(
                    result.steps[1..]
                        .iter()
                        .all(|step| step.state == StepState::Pending)
                );
            }
        }
    }

    #[test]
    fn the_requested_steps_survive_success_failure_and_reopening_the_run() {
        let settings = SetupOptions {
            region: SetupLanguage {
                language: "en-AU".into(),
                locale: "en_AU".into(),
            },
            enroll: true,
        };
        let work = Run::restore(
            1,
            Target {
                port: Port::ALL[0],
                generation: 1,
                ecid: Some(42),
            },
            Operation::Restore,
            Some(&settings),
            Default::default(),
        );
        let states = || {
            work.snapshot()
                .steps
                .iter()
                .map(|s| s.state)
                .collect::<Vec<_>>()
        };
        use StepState::*;
        assert_eq!(states(), [Pending, Pending, Pending, Pending, Pending]);
        let estimate = DateTime::from_timestamp_secs(1_800_000_000).unwrap();
        work.start();
        let waiting = &work.snapshot().steps[0];
        assert_eq!(waiting.state, Active);
        assert!(waiting.estimated_completion_at.is_none() && waiting.progress.is_none());
        let image = SystemVersion {
            os: "iOS".into(),
            version: "26.2".into(),
            build: "23C55".into(),
        };
        work.image(image.clone(), Some(&settings)).unwrap();
        let progress = Progress {
            percent: 100,
            name: "Complete".into(),
        };
        work.progress(&progress, Some(estimate));
        assert_eq!(
            work.snapshot().steps[0].estimated_completion_at,
            Some(estimate)
        );
        let retry = estimate + chrono::TimeDelta::minutes(5);
        work.preparing();
        let restarted = &work.snapshot().steps[0];
        assert!(restarted.estimated_completion_at.is_none() && restarted.progress.is_none());
        work.progress(&progress, Some(retry));
        work.complete();
        work.start();
        assert_eq!(states(), [Complete, Active, Pending, Pending, Pending]);
        work.complete();
        work.start();
        work.stop(Failed, "Unsupported locale".into());
        assert_eq!(states(), [Complete, Complete, Failed, Skipped, Skipped]);
        let snapshot = work.snapshot();
        assert_eq!(snapshot.steps[0].system, Some(image));
        assert_eq!(snapshot.steps[0].progress, Some(progress));
        assert_eq!(snapshot.steps[0].estimated_completion_at, None);
        assert_eq!(snapshot.steps[2].language, Some(settings.region));
        assert!(snapshot.finished());
        assert_eq!(
            snapshot.operations()[1].state,
            iasis_api::OperationState::Failed
        );
    }
}
