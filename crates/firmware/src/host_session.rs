//! Host reports renew an exclusive lease on the hub.

use core::cell::Cell;
use iasis_pd::power::{PortDemand, Reservation};
use iasis_protocol::{
    Gesture, HOST_SESSION_MS, HostControl, HostReport, HostSession, OperationPhase,
    OperationStatus, PortReport, PortStatus, RestoreSelection, Status,
};

pub fn entry(report: &HostReport, index: usize, port: &PortStatus) -> Option<PortReport> {
    report.ports[index]
        .filter(|entry| entry.generation == port.generation && port.orientation.is_some())
}

/// Requirements of the operation held on this attachment, including during USB restarts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PowerRequirements {
    pub keep_host_feed: bool,
    /// Preserve the voltage and offer list and prioritize the funded contract.
    pub protect_contract: bool,
}

impl PowerRequirements {
    /// A report can arrive between electrical samples. Apply it to the live
    /// commitment when pricing a request or allocating the pool.
    pub fn reserve(self, mut demand: PortDemand) -> PortDemand {
        if self.protect_contract && demand.reservation.supply_mw().is_none() {
            demand.reservation = Reservation::Continuous;
        }
        demand
    }
}

pub fn power_requirements(port: &PortStatus) -> PowerRequirements {
    PowerRequirements {
        keep_host_feed: port.operation.is_some_and(|job| {
            matches!(
                job.phase,
                OperationPhase::Preparing | OperationPhase::Running
            )
        }),
        protect_contract: port.restoring(),
    }
}

pub fn shutting_down(port: &PortStatus) -> bool {
    port.operation.is_some_and(|job| {
        job.phase == OperationPhase::ShuttingDown
            && job.kind == iasis_protocol::JobKind::Restore
            && Some(job.ecid) == port.ecid
    })
}

pub fn feedback(target: Option<u64>, entry: PortReport) -> Option<OperationStatus> {
    entry.operation.filter(|job| {
        job.ecid != 0 && job.progress <= 100 && target.is_none_or(|id| id == job.ecid)
    })
}

#[derive(Default)]
pub struct Session {
    last: Cell<Option<HostSession>>,
    deadline: Cell<u64>,
    identified: Cell<Option<RestoreSelection>>,
}

impl Session {
    pub fn disconnect(&self) {
        self.deadline.set(0);
        self.identified.set(None);
    }

    pub fn active(&self, now: u64) -> Option<HostSession> {
        if now < self.deadline.get() {
            self.last.get()
        } else {
            self.disconnect();
            None
        }
    }

    pub fn take_identified(&self, now: u64) -> Option<RestoreSelection> {
        self.active(now)?;
        self.identified.take()
    }

    /// A host must choose a new session ID after its lease expires.
    pub fn report(&self, session: HostSession, now: u64) -> bool {
        let active = self.active(now).map(|session| session.id);
        let id = session.id;
        if active != Some(id)
            && (active.is_some() || id == 0 || self.last.get().is_some_and(|last| last.id == id))
        {
            return false;
        }
        self.last.set(Some(session));
        self.deadline.set(now + HOST_SESSION_MS);
        true
    }

    pub fn apply(&self, command: HostControl, status: &Status, now: u64) -> bool {
        let active = self.active(now);
        match command {
            HostControl::Identified(selection)
                if active
                    .is_some_and(|host| host.id == selection.session && host.restore_ready)
                    && status.button.is_some_and(|event| {
                        event.session == Some(selection.session)
                            && event.gesture == Gesture::Restore
                            && event.id == selection.request
                    })
                    && selection
                        .ecids
                        .iter()
                        .enumerate()
                        .all(|(i, &id)| id == 0 || !selection.ecids[..i].contains(&id)) =>
            {
                self.identified.set(Some(selection));
            }
            HostControl::End(id) if active.is_some_and(|host| host.id == id) => self.disconnect(),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iasis_protocol::{ButtonEvent, OperationPhase, OperationStatus};

    fn report(id: u32, restore_ready: bool) -> HostReport {
        HostReport {
            session: HostSession {
                id,
                restore_ready,
                internet_sharing: false,
                restore_remaining_secs: None,
            },
            ports: [None; 5],
        }
    }

    #[test]
    fn power_protection_follows_the_job_even_without_usb() {
        let mut port = PortStatus::default();
        for (phase, keep_host_feed, protect_contract) in [
            (OperationPhase::Preflight, false, false),
            (OperationPhase::Preparing, true, false),
            (OperationPhase::Running, true, true),
            (OperationPhase::Unlock, false, false),
            (OperationPhase::Trust, false, false),
            (
                OperationPhase::Setup(iasis_protocol::StepKind::Activate),
                false,
                false,
            ),
            (OperationPhase::Restarting, false, false),
            (OperationPhase::Complete, false, false),
            (OperationPhase::ShuttingDown, false, false),
            (OperationPhase::NotStarted, false, false),
            (OperationPhase::EraseFailed, false, false),
            (
                OperationPhase::Unconfirmed(iasis_protocol::StepKind::Restore),
                false,
                false,
            ),
            (
                OperationPhase::OnDevice(iasis_protocol::StepKind::Activate),
                false,
                false,
            ),
            (
                OperationPhase::Failed(iasis_protocol::StepKind::Restore),
                false,
                false,
            ),
        ] {
            port.operation = Some(OperationStatus {
                kind: iasis_protocol::JobKind::Restore,
                ecid: 42,
                phase,
                progress: 0,
            });
            assert_eq!(
                power_requirements(&port),
                PowerRequirements {
                    keep_host_feed,
                    protect_contract
                }
            );
        }
    }

    #[test]
    fn a_report_reprices_the_same_sample_without_republishing_it() {
        let contract = iasis_pd::Contract::usb(9000, 2000);
        let sample = PortDemand {
            attached: true,
            active: Some(contract),
            advertised_mw: 40_000,
            ..Default::default()
        };
        let mut port = PortStatus::default();
        assert_eq!(power_requirements(&port).reserve(sample).held_mw(), 40_000);
        port.operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Revive,
            ecid: 42,
            phase: OperationPhase::Running,
            progress: 1,
        });
        // Loss of host observation leaves the running job in force.
        assert!(port.observed.is_none());
        let protected = power_requirements(&port).reserve(sample);
        assert_eq!(protected.held_mw(), contract.cost_mw());
        assert_eq!(protected.reservation, Reservation::Continuous);

        port.operation = None;
        assert_eq!(power_requirements(&port).reserve(sample).held_mw(), 40_000);
        let stale = PortDemand {
            reservation: Reservation::Contract,
            ..sample
        };
        assert_eq!(
            power_requirements(&port).reserve(stale).reservation,
            Reservation::Contract
        );
    }

    #[test]
    fn shutdown_requires_the_reported_mac_on_this_port() {
        let mut port = PortStatus {
            operation: Some(OperationStatus {
                kind: iasis_protocol::JobKind::Restore,
                ecid: 42,
                phase: OperationPhase::ShuttingDown,
                progress: 100,
            }),
            ..PortStatus::default()
        };
        assert!(!shutting_down(&port));
        port.ecid = Some(43);
        assert!(!shutting_down(&port));
        port.ecid = Some(42);
        assert!(shutting_down(&port));
        port.operation.as_mut().unwrap().phase = OperationPhase::Complete;
        assert!(!shutting_down(&port));
    }

    #[test]
    fn one_host_holds_the_hub_until_its_reports_stop() {
        let session = Session::default();
        let status = Status::default();
        assert!(!session.report(report(0, false).session, 0));
        assert!(session.report(report(1, false).session, 0));
        assert!(!session.report(report(2, false).session, 1));
        let sharing = HostSession {
            internet_sharing: true,
            ..report(1, true).session
        };
        assert!(session.report(sharing, 2000));
        assert!(!session.report(report(2, false).session, 3000));
        assert_eq!(session.active(4999), Some(sharing));
        assert_eq!(session.active(5000), None);
        assert!(!session.report(report(1, true).session, 5001));
        assert!(session.report(report(2, false).session, 5001));
        assert_eq!(session.active(5001), Some(report(2, false).session));
        assert!(session.apply(HostControl::End(2), &status, 5002));
        assert_eq!(session.active(5003), None);
    }

    #[test]
    fn a_report_describes_one_attachment_and_no_other() {
        use iasis_protocol::{AppleMode, Observed, Orientation, Usb};
        let mut report = report(1, false);
        report.ports[2] = Some(PortReport {
            generation: 7,
            restore_access: iasis_protocol::RestoreAccess::InDfu,
            observed: Observed {
                usb: Usb::Apple(AppleMode::Dfu),
                ecid: Some(1),
            },
            operation: None,
            fetch: None,
        });
        let mut port = PortStatus {
            generation: 7,
            orientation: Some(Orientation::Cc1),
            ..PortStatus::default()
        };
        assert_eq!(entry(&report, 2, &port), report.ports[2]);
        assert_eq!(entry(&report, 1, &port), None);
        port.generation = 9;
        assert_eq!(entry(&report, 2, &port), None);
        port.generation = 7;
        port.orientation = None;
        assert_eq!(entry(&report, 2, &port), None);
    }

    #[test]
    fn the_matching_host_report_replaces_the_entire_operation() {
        use iasis_protocol::{AppleMode, Observed, Usb};
        let done = OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 1,
            phase: OperationPhase::Complete,
            progress: 100,
        };
        let mut entry = PortReport {
            generation: 1,
            observed: Observed {
                usb: Usb::Apple(AppleMode::Booted),
                ecid: Some(1),
            },
            restore_access: iasis_protocol::RestoreAccess::Unavailable,
            operation: None,
            fetch: None,
        };
        assert_eq!(feedback(Some(1), entry), None);
        entry.fetch = Some(10);
        assert_eq!(feedback(Some(1), entry), None);
        let preparing = OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            phase: OperationPhase::Preparing,
            progress: 0,
            ..done
        };
        entry.operation = Some(preparing);
        assert_eq!(feedback(Some(1), entry), Some(preparing));
        entry.operation = None;
        entry.fetch = None;
        assert_eq!(feedback(Some(2), entry), None);
        assert_eq!(feedback(None, entry), None);
        entry.operation = Some(done);
        assert_eq!(feedback(Some(1), entry), Some(done));
        assert_eq!(feedback(Some(2), entry), None);
    }

    #[test]
    fn identification_answers_the_current_button_request_in_its_session() {
        let session = Session::default();
        let selection = RestoreSelection {
            session: 3,
            request: 9,
            ecids: [42, 0, 0, 0, 0],
        };
        let mut status = Status::default();
        assert!(session.report(report(3, true).session, 10));
        assert!(!session.apply(HostControl::Identified(selection), &status, 11));
        status.button = Some(ButtonEvent {
            session: Some(3),
            id: 9,
            gesture: Gesture::Restore,
            ports: 1,
            generations: [1; 5],
        });
        assert!(session.apply(HostControl::Identified(selection), &status, 12));
        assert_eq!(session.take_identified(13), Some(selection));
        assert_eq!(session.take_identified(14), None);
        let duplicate = RestoreSelection {
            ecids: [42, 42, 0, 0, 0],
            ..selection
        };
        assert!(!session.apply(HostControl::Identified(duplicate), &status, 15));
        session.disconnect();
        assert!(!session.apply(HostControl::Identified(selection), &status, 16));
    }
}
