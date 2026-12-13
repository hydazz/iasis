//! Host reports renew an exclusive lease on the hub.

use core::cell::Cell;
use iasis_protocol::{
    Gesture, HOST_SESSION_MS, HostControl, HostReport, HostSession, PortReport, PortStatus,
    RestorePhase, RestoreSelection, RestoreStatus, Status,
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

pub fn power_requirements(port: &PortStatus) -> PowerRequirements {
    PowerRequirements {
        keep_host_feed: port.operating(),
        protect_contract: port.restoring(),
    }
}

pub fn restore_feedback(
    previous: Option<RestoreStatus>,
    target: Option<u64>,
    entry: PortReport,
) -> Option<RestoreStatus> {
    entry
        .restore
        .filter(|job| {
            job.ecid != 0 && job.progress <= 100 && target.is_none_or(|id| id == job.ecid)
        })
        .or_else(|| {
            previous.filter(|job| job.phase == RestorePhase::Reported && target == Some(job.ecid))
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
    use iasis_protocol::{ButtonEvent, RestorePhase, RestoreStatus};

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
            (RestorePhase::Preparing, true, false),
            (RestorePhase::Running, true, true),
            (RestorePhase::Reported, false, false),
            (RestorePhase::Failed, false, false),
        ] {
            port.restore = Some(RestoreStatus {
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
            restore: None,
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
    fn a_completed_restore_survives_the_host_dropping_its_job() {
        use iasis_protocol::{AppleMode, Observed, Usb};
        let done = RestoreStatus {
            ecid: 1,
            phase: RestorePhase::Reported,
            progress: 100,
        };
        let mut entry = PortReport {
            generation: 1,
            observed: Observed {
                usb: Usb::Apple(AppleMode::Booted),
                ecid: Some(1),
            },
            restore_access: iasis_protocol::RestoreAccess::Unavailable,
            restore: None,
            fetch: None,
        };
        assert_eq!(restore_feedback(Some(done), Some(1), entry), Some(done));
        entry.fetch = Some(10);
        assert_eq!(restore_feedback(Some(done), Some(1), entry), Some(done));
        let preparing = RestoreStatus {
            phase: RestorePhase::Preparing,
            progress: 0,
            ..done
        };
        entry.restore = Some(preparing);
        assert_eq!(
            restore_feedback(Some(done), Some(1), entry),
            Some(preparing)
        );
        entry.restore = None;
        entry.fetch = None;
        assert_eq!(restore_feedback(Some(done), Some(2), entry), None);
        assert_eq!(restore_feedback(Some(done), None, entry), None);
        entry.restore = Some(done);
        assert_eq!(restore_feedback(None, Some(2), entry), None);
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
