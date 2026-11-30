//! The work requested for one attachment, shared by its port and submitting client.

use std::sync::{Arc, Mutex, OnceLock};

use chrono::{DateTime, Utc};
use iasis_api::{
    Operation, OperationRun, OperationStep, PortView, Progress, SetupLanguage, SetupOptions,
    StepKind, StepState, SystemVersion, Target,
};

use iasis_protocol::{LogLevel, Port};

use crate::{
    history::{self, Explained, Label, Reason, Token, history},
    watch::Watch,
};

pub(crate) type PortWork = Arc<Run>;

pub(crate) struct Run {
    /// Set once the run is reserved. The history records only reserved runs.
    hub: OnceLock<Label>,
    port: Port,
    session: Option<u32>,
    generation: u32,
    state: Mutex<OperationRun>,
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
        target: Target,
        session: Option<u32>,
        steps: Vec<OperationStep>,
        changes: Arc<Watch>,
    ) -> PortWork {
        Arc::new(Self {
            hub: OnceLock::new(),
            port: target.port,
            session,
            generation: target.generation,
            changes,
            state: Mutex::new(OperationRun {
                ecid: target.ecid.map(|id| format!("{id:016x}")),
                steps,
            }),
        })
    }

    pub fn restore(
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
        Self::new(target, session, steps, changes)
    }

    pub fn setup(
        target: Target,
        session: Option<u32>,
        settings: &SetupOptions,
        changes: Arc<Watch>,
    ) -> PortWork {
        Self::new(target, session, setup_steps(settings), changes)
    }

    /// Record this run's steps from here on.
    pub fn on(&self, hub: Label) {
        if self.hub.set(hub).is_ok() {
            let first = self.state.lock().unwrap().steps[0].kind;
            match self.ecid() {
                Some(ecid) => history!(
                    Info,
                    "{} {} {}: requested for {}",
                    hub,
                    self.port,
                    first,
                    history::device(ecid)
                ),
                None => history!(
                    Info,
                    "{} {} {}: requested for an unidentified device",
                    hub,
                    self.port,
                    first
                ),
            }
        }
    }

    pub fn hub(&self) -> Option<Label> {
        self.hub.get().copied()
    }

    pub fn snapshot(&self) -> OperationRun {
        self.state.lock().unwrap().clone()
    }

    pub fn busy(&self) -> bool {
        !self.state.lock().unwrap().finished()
    }

    pub fn succeeded(&self) -> bool {
        self.state.lock().unwrap().succeeded()
    }

    pub fn ecid(&self) -> Option<u64> {
        let state = self.state.lock().unwrap();
        u64::from_str_radix(state.ecid.as_deref()?, 16).ok()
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
        self.change(None, edit);
    }

    /// The reason and level apply to steps this change stops.
    fn change(&self, why: Option<(LogLevel, &Reason)>, edit: impl FnOnce(&mut OperationRun)) {
        let mut state = self.state.lock().unwrap();
        let before = state.clone();
        edit(&mut state);
        if *state == before {
            return;
        }
        if let Some(hub) = self.hub() {
            let states = before.steps.iter().map(|step| Some(step.state));
            let states = states.chain(std::iter::repeat(None));
            for (step, before) in state.steps.iter().zip(states) {
                if Some(step.state) != before {
                    self.record(hub, step, why);
                }
            }
        }
        self.changes.changed();
    }

    fn record(&self, hub: Label, step: &OperationStep, why: Option<(LogLevel, &Reason)>) {
        let (port, kind, state) = (self.port, step.kind, step.state);
        match (state, why) {
            (StepState::Pending, _) => {}
            (StepState::Failed | StepState::Unconfirmed | StepState::OnDevice, _) => {
                let unknown = Reason::default();
                let (level, reason) = why.unwrap_or((LogLevel::Error, &unknown));
                history!((level), "{} {} {}: {}: {}", hub, port, kind, state, *reason);
            }
            _ => history!(Info, "{} {} {}: {}", hub, port, kind, state),
        }
    }

    pub fn identify(&self, ecid: u64) {
        if let Some(hub) = self.hub().filter(|_| self.ecid() != Some(ecid)) {
            let device = history::device(ecid);
            history!(
                Info,
                "{} {} device identified as {}",
                hub,
                self.port,
                device
            );
        }
        self.update(|run| run.ecid = Some(format!("{ecid:016x}")));
    }

    pub fn image(&self, system: SystemVersion, setup: Option<&SetupOptions>) {
        if let Some(hub) = self.hub() {
            history!(
                Info,
                "{} {} image version {} (build {})",
                hub,
                self.port,
                Token::version(&system.version),
                Token::build(&system.build)
            );
        }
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

    /// Show the full error to the operator. Record only its shareable reason in history.
    pub fn fail(&self, error: &anyhow::Error) {
        let state = crate::post_restore::error_state(error);
        let explained = error.downcast_ref::<Explained>();
        let level = if state == StepState::OnDevice || explained.is_some_and(|e| e.cancelled) {
            LogLevel::Warning
        } else {
            LogLevel::Error
        };
        self.end(level, state, format!("{error:#}"), &error.into());
    }

    pub fn stop(&self, state: StepState, message: String, reason: Reason) {
        self.end(LogLevel::Error, state, message, &reason);
    }

    fn end(&self, level: LogLevel, state: StepState, message: String, reason: &Reason) {
        self.change(Some((level, reason)), |run| {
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

    #[test]
    fn a_failed_step_records_its_reason_and_nothing_private() {
        use crate::history::{Explained, tests as history};
        let settings = SetupOptions {
            region: SetupLanguage {
                language: "en-AU".into(),
                locale: "en_AU".into(),
            },
            enroll: true,
        };
        let hub = crate::history::hub(history::HUB);
        for private in history::PRIVATE {
            let run = Run::setup(
                Target {
                    port: Port::ALL[3],
                    generation: 1,
                    ecid: Some(history::ECID),
                },
                None,
                &settings,
                Default::default(),
            );
            run.on(hub);
            run.identify(history::ECID);
            run.image(
                SystemVersion {
                    os: private.into(),
                    version: private.into(),
                    build: private.into(),
                },
                Some(&settings),
            );
            run.start();
            let message = format!("{private} declined the request");
            run.fail(&Explained::new("the device declined the request", message).into());
            let error = run.snapshot().steps[0].error.clone();
            assert_eq!(error.unwrap(), format!("{private} declined the request"));
        }
        let events = history::shared(hub, "");
        for expected in [
            "port 4 Set region: requested for device ",
            "port 4 Set region: in progress",
            "port 4 Set region: failed: the device declined the request",
            "port 4 image version unknown (build unknown)",
        ] {
            assert!(
                events.iter().any(|event| event.contains(expected)),
                "{expected}: {events:#?}"
            );
        }
        // The language and region stay out of it too.
        assert!(
            !events.iter().any(|event| event.contains("en")
                && (event.contains("en-AU") || event.contains("en_AU")))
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
                Target {
                    port: iasis_protocol::Port::ALL[0],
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
                Reason::default(),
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
            Target {
                port: iasis_protocol::Port::ALL[0],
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
        work.stop(Failed, "Unsupported locale".into(), Reason::default());
        assert_eq!(states(), [Complete, Failed, Skipped, Skipped]);
        let snapshot = work.snapshot();
        assert_eq!(snapshot.steps[0].system, Some(image));
        assert_eq!(snapshot.steps[0].progress, Some(progress));
        assert_eq!(snapshot.steps[0].estimated_completion_at, None);
        assert_eq!(snapshot.steps[1].language, Some(settings.region));
        assert!(snapshot.finished() && !snapshot.succeeded());
    }
}
