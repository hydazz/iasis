//! A target's requested steps and results, retained by the agent.

use std::{
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};

use chrono::{DateTime, Utc};
use iasis_api::{
    Operation, OperationRun, OperationStep, PortView, Progress, SetupLanguage, SetupOptions,
    StepKind, StepState, SystemVersion, Target,
};
use log::Level;

use super::Cancelled;
use crate::{logging::hub_port, watch::Watch};

pub(crate) type PortWork = Arc<Run>;

pub(crate) struct Run {
    pub hub: u64,
    pub port: iasis_protocol::Port,
    session: Option<u32>,
    generation: u32,
    state: Mutex<OperationRun>,
    finished_at: OnceLock<Instant>,
    changes: Arc<Watch>,
}

fn step(kind: StepKind) -> OperationStep {
    OperationStep {
        kind,
        state: StepState::Pending,
        system: None,
        language: None,
        progress: None,
        estimated_completion_at: None,
        error: None,
    }
}

fn setup_steps(settings: &SetupOptions) -> Vec<OperationStep> {
    let mut steps = vec![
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
        session: Option<u32>,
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
            session,
            generation: target.generation,
            changes,
            state: Mutex::new(OperationRun { ecid, steps }),
            finished_at: OnceLock::new(),
        })
    }

    pub fn restore(
        hub: u64,
        target: Target,
        session: Option<u32>,
        operation: Operation,
        setup: Option<&SetupOptions>,
        changes: Arc<Watch>,
    ) -> PortWork {
        let mut steps = vec![step(match operation {
            Operation::Restore => StepKind::Restore,
            Operation::Revive => StepKind::Revive,
        })];
        if let Some(setup) = setup {
            steps.extend(setup_steps(setup));
        }
        Self::new(hub, target, session, steps, changes)
    }

    pub fn setup(
        hub: u64,
        target: Target,
        session: Option<u32>,
        settings: &SetupOptions,
        changes: Arc<Watch>,
    ) -> PortWork {
        Self::new(hub, target, session, setup_steps(settings), changes)
    }

    pub fn snapshot(&self) -> OperationRun {
        self.state.lock().unwrap().clone()
    }

    pub fn busy(&self) -> bool {
        self.finished_at().is_none()
    }

    pub fn finished_at(&self) -> Option<Instant> {
        self.finished_at.get().copied()
    }

    pub fn succeeded(&self) -> bool {
        self.state.lock().unwrap().succeeded()
    }

    pub fn ecid(&self) -> Option<u64> {
        self.state.lock().unwrap().device_ecid()
    }

    /// Keep the run visible while the same device restarts.
    pub fn visible(
        &self,
        port: &PortView,
        session: Option<u32>,
        held: bool,
    ) -> Option<OperationRun> {
        let state = self.state.lock().unwrap();
        let same = match (&state.ecid, &port.ecid) {
            (Some(expected), Some(actual)) => expected == actual && (port.occupied || held),
            (Some(_), None) => false,
            _ => port.occupied && self.session == session && self.generation == port.generation,
        };
        same.then(|| state.clone())
    }

    fn update(&self, edit: impl FnOnce(&mut OperationRun)) {
        self.change(Level::Error, edit);
    }

    /// Log each step whose state changes. `stopped` is the level for one that can't go on.
    fn change(&self, stopped: Level, edit: impl FnOnce(&mut OperationRun)) {
        let mut state = self.state.lock().unwrap();
        let before = state.clone();
        edit(&mut state);
        if *state == before {
            return;
        }
        if state.finished() {
            self.finished_at.get_or_init(Instant::now);
        }
        let states = before.steps.iter().map(|step| step.state);
        let states = states.chain(std::iter::repeat(StepState::Pending));
        for (step, before) in state.steps.iter().zip(states) {
            if step.state != before {
                let level = match step.state {
                    StepState::Failed | StepState::Unconfirmed | StepState::OnDevice => stopped,
                    _ => Level::Info,
                };
                log::log!(level, "{}: {step}", hub_port(self.hub, self.port));
            }
        }
        self.changes.changed();
    }

    pub fn identify(&self, ecid: u64) {
        if self.ecid() != Some(ecid) {
            log::info!(
                "{}: device identified as {ecid:016x}",
                hub_port(self.hub, self.port)
            );
        }
        self.update(|run| run.ecid = Some(format!("{ecid:016x}")));
    }

    pub fn image(&self, system: SystemVersion, setup: Option<&SetupOptions>) {
        self.update(|run| {
            run.steps[0].system = Some(system);
            // A device first identified in recovery gets its setup plan with its image.
            run.steps.truncate(1);
            if let Some(setup) = setup {
                run.steps.extend(setup_steps(setup));
            }
        });
    }

    pub fn progress(&self, progress: &Progress, estimated_completion_at: Option<DateTime<Utc>>) {
        self.update(|run| {
            let step = &mut run.steps[0];
            step.progress = Some(progress.clone());
            step.estimated_completion_at = estimated_completion_at;
        });
    }

    pub fn start_restore(&self, finish: DateTime<Utc>) {
        self.update(|run| {
            let step = &mut run.steps[0];
            step.state = StepState::Active;
            step.progress = Some(crate::restore::preparing_progress());
            step.estimated_completion_at = Some(finish);
        });
    }

    pub fn wait_for_image(&self) {
        self.update(|run| {
            let step = &mut run.steps[0];
            step.progress = None;
            step.estimated_completion_at = None;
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
        let state = crate::post_restore::error_state(error);
        let level = if state == StepState::OnDevice || error.is::<Cancelled>() {
            Level::Warn
        } else {
            Level::Error
        };
        self.end(level, state, format!("{error:#}"));
    }

    pub fn stop(&self, state: StepState, message: String) {
        self.end(Level::Error, state, message);
    }

    fn end(&self, level: Level, state: StepState, message: String) {
        self.change(level, |run| {
            let mut remaining = run
                .steps
                .iter_mut()
                .filter(|s| matches!(s.state, StepState::Active | StepState::Pending));
            if let Some(current) = remaining.next() {
                current.estimated_completion_at = None;
                current.state = state;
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
    use crate::{
        history::tests::{ECID, HUB},
        logging::tests::Seen,
    };
    use iasis_protocol::Port;

    #[test]
    fn a_run_logs_each_change_and_a_cancelled_erase_is_only_a_warning() {
        let seen = Seen::install();
        let logged = |port, error: anyhow::Error| {
            let target = Target {
                port,
                generation: 1,
                ecid: None,
            };
            let run = Run::restore(
                HUB,
                target,
                None,
                Operation::Restore,
                None,
                Default::default(),
            );
            for _ in 0..2 {
                run.start();
                run.identify(ECID);
            }
            run.fail(&error);
            seen.mentioning(&hub_port(HUB, port))
        };
        assert_eq!(
            logged(Port::ALL[3], anyhow::anyhow!("the hub restarted")),
            [
                "INFO iasis::job::run Hub 0123456789abcdef port 4: requested for an \
                 unidentified device: Restore",
                "INFO iasis::job::run Hub 0123456789abcdef port 4: Restore: in progress",
                "INFO iasis::job::run Hub 0123456789abcdef port 4: device identified as \
                 00100000a5150006",
                "ERROR iasis::job::run Hub 0123456789abcdef port 4: Restore: failed · the hub \
                 restarted",
            ]
        );
        let cancelled = Cancelled("erase cancelled".into());
        assert_eq!(
            logged(Port::ALL[4], cancelled.into()).pop().unwrap(),
            "WARN iasis::job::run Hub 0123456789abcdef port 5: Restore: failed · erase cancelled"
        );
    }

    #[test]
    fn activation_is_part_of_setup_with_or_without_enrollment() {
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
                Some(1),
                &options,
                Default::default(),
            );
            let mut expected = vec![StepKind::SetRegion, StepKind::Activate];
            if enroll {
                expected.push(StepKind::RequestEnrollment);
            }
            assert_eq!(
                run.snapshot()
                    .steps
                    .iter()
                    .map(|s| s.kind)
                    .collect::<Vec<_>>(),
                expected
            );
            run.stop(
                StepState::Skipped,
                "Setup Assistant is already complete.".into(),
            );
            assert!(run.snapshot().succeeded());
            assert!(
                run.snapshot()
                    .steps
                    .iter()
                    .all(|s| s.state == StepState::Skipped)
            );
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
            Some(1),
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
        assert_eq!(states(), [Pending, Pending, Pending, Pending]);
        let estimate = DateTime::from_timestamp_secs(1_800_000_000).unwrap();
        work.start_restore(estimate);
        assert_eq!(
            work.snapshot().steps[0].estimated_completion_at,
            Some(estimate)
        );
        work.wait_for_image();
        let waiting = &work.snapshot().steps[0];
        assert_eq!(waiting.state, Active);
        assert!(waiting.estimated_completion_at.is_none() && waiting.progress.is_none());
        work.start_restore(estimate);
        let image = SystemVersion {
            os: "iOS".into(),
            version: "26.2".into(),
            build: "23C55".into(),
        };
        work.image(image.clone(), Some(&settings));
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
        work.start_restore(retry);
        let restarted = &work.snapshot().steps[0];
        assert_eq!(restarted.estimated_completion_at, Some(retry));
        assert_eq!(
            restarted.progress,
            Some(crate::restore::preparing_progress())
        );
        work.progress(&progress, Some(retry));
        work.complete();
        work.start();
        assert_eq!(states(), [Complete, Active, Pending, Pending]);
        work.stop(Failed, "Unsupported locale".into());
        assert_eq!(states(), [Complete, Failed, Skipped, Skipped]);
        let snapshot = work.snapshot();
        assert_eq!(snapshot.steps[0].system, Some(image));
        assert_eq!(snapshot.steps[0].progress, Some(progress));
        assert_eq!(snapshot.steps[0].estimated_completion_at, None);
        assert_eq!(snapshot.steps[1].language, Some(settings.region));
        assert!(snapshot.finished() && !snapshot.succeeded());
    }
}
