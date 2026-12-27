//! Follow 1 port's voltage and events through the hub's short sample buffer.

use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use iasis_api::{Timeline, TimelineEvent, TimelineSample};
use iasis_protocol::{
    Link, Port, PortPower, PortStatus, PowerAgreement, PowerPolicy, Status, Supply, Usb,
};

use crate::{host::TimelineBatch, text::words::milli};

/// The hub samples every 10 ms. A longer step means a client or the hub fell behind.
const GAP_MS: u64 = 30;

pub(crate) struct Cursor {
    port: Port,
    record: bool,
    pub next: Instant,
    /// The hub's boot, when that was, and the last sample sent.
    from: Option<(u32, DateTime<Utc>, u64)>,
    power: Option<PortPower>,
    /// Last sample at a change seen in status, including a switch to or from host power.
    changed_at: Option<u64>,
    status: Option<PortStatus>,
    supply: Option<(Supply, u32)>,
}

impl Cursor {
    pub fn new(port: Port, record: bool) -> Self {
        Self {
            port,
            record,
            next: Instant::now(),
            from: None,
            power: None,
            changed_at: None,
            status: None,
            supply: None,
        }
    }

    /// An output change warrants a new reading before the next regular update.
    fn changed(&self, status: Option<&Status>) -> bool {
        let output = |port: &PortStatus| {
            (
                port.generation,
                port.enabled,
                port.supply,
                port.power(),
                port.vbus_ok,
                crate::view::fault(port),
            )
        };
        self.status.as_ref().map(output) != status.map(|s| output(&s.ports[self.port.index()]))
    }

    /// Status notifications are shared by every hub. Only read USB early for
    /// an electrical change on the port this inspector is following.
    pub fn poll(&mut self, link: &crate::host::Link) -> Result<Option<Timeline>> {
        let early = Instant::now() < self.next;
        if early && !self.changed(link.status().as_ref()) {
            return Ok(None);
        }
        let batch = link.timeline()?;
        if early && !self.changed(batch.status.as_ref()) {
            // A concurrent recording still has the pre-change window cached.
            self.next = batch.next;
            return Ok(None);
        }
        self.read(&batch, Utc::now())
    }

    /// Use the first window for the live reading. Record only samples that follow it.
    pub fn read(&mut self, batch: &TimelineBatch, now: DateTime<Utc>) -> Result<Option<Timeline>> {
        self.next = batch.next;
        let index = self.port.index();
        let Some(latest) = batch.trace.samples.last() else {
            return Ok(None);
        };
        let newest = latest.ms;
        let status = batch.status.as_ref().map(|status| status.ports[index]);
        let supply = batch
            .status
            .as_ref()
            .map(|status| (status.supply, status.power_budget_mw));
        let (boot, started, from) = if let Some(cursor) = self.from {
            cursor
        } else {
            (self.status, self.supply) = (status, supply);
            self.power = latest.power[index];
            let started = now - chrono::Duration::milliseconds(newest as i64);
            (batch.trace.boot, started, newest)
        };
        ensure!(boot == batch.trace.boot, "The hub restarted");

        // Host power and Off both have no agreement in the trace. Show the
        // latest conversion at a switch, then average only the new output.
        let changed = self.changed(batch.status.as_ref());
        if changed {
            self.changed_at = Some(newest);
        }
        let mut until = newest;
        let readings = batch.trace.samples.iter().rev().map_while(|sample| {
            if sample.power[index] != latest.power[index]
                || until - sample.ms > GAP_MS
                || sample.ms != newest && self.changed_at.is_some_and(|at| sample.ms <= at)
            {
                return None;
            }
            until = sample.ms;
            sample.mv[index]
        });
        let (sum, count) =
            readings.fold((0, 0), |(sum, count), mv| (sum + u32::from(mv), count + 1));
        let average_mv = sum.checked_div(count);
        if !self.record {
            // Take one fresh window after a switch. The first sample can
            // still be on the ramp.
            if !changed {
                self.next = Instant::now() + Duration::from_secs(1);
            }
            self.status = status;
            self.from = Some((boot, started, newest));
            return Ok(Some(Timeline {
                average_mv,
                samples: Vec::new(),
            }));
        }

        let mut samples = Vec::new();
        let mut last = from;
        let time = |ms: u64| (started.timestamp_millis() + ms as i64) as u64;
        for sample in batch
            .trace
            .samples
            .iter()
            .skip_while(|sample| sample.ms <= from)
        {
            if sample.ms - last > GAP_MS {
                samples.push(TimelineSample {
                    ms: time(last) + 1,
                    mv: None,
                    events: Vec::new(),
                    current: None,
                });
            }
            last = sample.ms;
            let mut events = Vec::new();
            if sample.power[index] != self.power {
                events.push(agreement(self.power, sample.power[index]));
                self.power = sample.power[index];
            }
            // The hub coalesces its status, so this marks when the change was seen.
            if sample.ms == newest {
                if let Some(now) = supply
                    && self.supply.replace(now).is_some_and(|old| old != now)
                {
                    events.push(observed(match now.0 {
                        Supply::External => format!("Hub budget {} W", milli(now.1)),
                        Supply::HostPresence => "Hub on host power".into(),
                        Supply::Off => "Hub output off".into(),
                    }));
                }
                if let Some(now) = status
                    && let Some(old) = self.status.replace(now)
                {
                    changes(&old, &now, &mut events);
                }
            }
            samples.push(TimelineSample {
                ms: time(sample.ms),
                mv: sample.mv[index],
                events,
                current: sample.current.map(|scan| iasis_api::CurrentSample {
                    ms: time(scan.ms),
                    ua: scan.ua[index],
                }),
            });
        }
        if self.from.is_some() && samples.is_empty() {
            return Ok(None);
        }
        self.from = Some((boot, started, last));
        Ok(Some(Timeline {
            average_mv,
            samples,
        }))
    }
}

fn output(millivolts: u16, kind: &str, milliamps: u16) -> String {
    let current = match milliamps {
        1000.. => format!("{} A", milli(milliamps.into())),
        _ => format!("{milliamps} mA"),
    };
    format!("{} V {current} {kind}", milli(millivolts.into()))
}

fn agreement(previous: Option<PortPower>, power: Option<PortPower>) -> TimelineEvent {
    use PowerAgreement::{Pd, Supply, TypeC};
    let label = if let Some(power) = power {
        let kind = match power.agreement {
            Pd => "contract",
            TypeC => "advertised",
            Supply => "supply",
        };
        output(power.millivolts, kind, power.milliamps)
    } else {
        match previous.map(|power| power.agreement) {
            Some(Pd) => "Contract ended",
            Some(Supply) => "Supply stopped",
            _ => "Advertisement ended",
        }
        .into()
    };
    TimelineEvent {
        label,
        contract_mv: power
            .filter(|power| power.agreement == Pd)
            .map(|power| power.millivolts),
        fault: false,
        observed: false,
    }
}

fn observed(label: impl Into<String>) -> TimelineEvent {
    TimelineEvent {
        label: label.into(),
        contract_mv: None,
        fault: false,
        observed: true,
    }
}

fn changes(old: &PortStatus, new: &PortStatus, events: &mut Vec<TimelineEvent>) {
    if old.enabled != new.enabled {
        events.push(observed(if new.enabled {
            "Power enabled"
        } else {
            "Power disabled"
        }));
    }
    if old.power_policy != new.power_policy {
        match new.power_policy {
            PowerPolicy::Automatic => events.push(observed("Automatic")),
            PowerPolicy::Limit(watts) => events.push(observed(format!("Limit {watts} W"))),
            PowerPolicy::Priority(watts) => events.push(observed(format!("Priority {watts} W"))),
            // The trace timestamps the output change. Status can arrive in a later batch.
            PowerPolicy::Supply(_) => {}
        }
    }
    if old.orientation != new.orientation
        || old.generation != new.generation && new.orientation.is_some()
    {
        events.push(observed(match new.orientation {
            Some(cc) => format!("{cc} attached"),
            None => "CC detached".into(),
        }));
    }
    let enumerated = |status: &PortStatus| status.observed.is_some_and(|o| o.usb != Usb::Absent);
    let appeared = !enumerated(old) && enumerated(new);
    let link = match new.link {
        Some(Link::Usb2) => Some("USB 2"),
        Some(Link::Usb3) => Some("USB 3"),
        _ => None,
    };
    if appeared {
        events.push(observed(format!("{} enumerated", link.unwrap_or("USB"))));
    } else if old.link != new.link
        && let Some(link) = link
    {
        events.push(observed(format!("{link} link")));
    }
    if matches!(old.link, Some(Link::Usb2 | Link::Usb3)) && new.link == Some(Link::Down) {
        events.push(observed("USB link down"));
    }
    let fault = crate::view::fault(new);
    if crate::view::fault(old) != fault {
        events.push(TimelineEvent {
            fault: fault.is_some(),
            ..observed(fault.unwrap_or("Fault cleared"))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iasis_protocol::{Orientation, PowerSample, Setpoint};

    #[test]
    fn the_inspector_follows_its_output_without_streaming_samples() {
        let port = Port::ALL[1];
        let mut cursor = Cursor::new(port, false);
        let now = Utc::now();
        let mut status = Status::default();
        let sample = |ms, mv| PowerSample {
            ms,
            mv: [Some(mv); iasis_protocol::PORT_COUNT],
            power: [None; iasis_protocol::PORT_COUNT],
            current: None,
        };
        let mut batch = TimelineBatch {
            next: Instant::now(),
            status: Some(status),
            trace: iasis_protocol::Timeline {
                boot: 7,
                samples: vec![sample(10, 5010), sample(20, 4990)],
            },
        };
        let first = cursor.read(&batch, now).unwrap().unwrap();
        assert_eq!(first.average_mv, Some(5000));
        assert!(first.samples.is_empty());

        status.ports[0].enabled = !status.ports[0].enabled;
        status.ports[1].vbus_mv = Some(4991);
        status.ports[1].link = Some(Link::Usb2);
        assert!(!cursor.changed(Some(&status)));
        status.ports[1].state = iasis_protocol::PortState::Fault;
        assert!(cursor.changed(Some(&status)));
        status.ports[1] = PortStatus::default();
        status.ports[1].enabled = !status.ports[1].enabled;
        assert!(cursor.changed(Some(&status)));

        // Neither side of a host-power switch has a PD agreement.
        status.ports[1].supply = Supply::HostPresence;
        batch.status = Some(status);
        batch.trace.samples = vec![sample(1000, 79), sample(1010, 497)];
        let next = cursor.read(&batch, now).unwrap().unwrap();
        assert!(next.samples.is_empty());
        assert_eq!(next.average_mv, Some(497));
        assert_eq!(cursor.next, batch.next);
        assert!(!cursor.changed(Some(&status)));
        batch
            .trace
            .samples
            .extend([sample(1020, 5210), sample(1030, 5230)]);
        let steady = cursor.read(&batch, now).unwrap().unwrap();
        assert_eq!(steady.average_mv, Some(5220));
        assert!(cursor.next > batch.next);

        status.ports[1].supply = Supply::Off;
        batch.status = Some(status);
        batch.trace.samples.push(sample(1040, 81));
        assert_eq!(
            cursor.read(&batch, now).unwrap().unwrap().average_mv,
            Some(81)
        );
        batch.trace.boot = 8;
        assert!(cursor.read(&batch, now).is_err());
    }

    #[test]
    fn a_fault_without_an_error_code_still_marks_the_trace() {
        let before = PortStatus::default();
        let tripped = PortStatus {
            state: iasis_protocol::PortState::Fault,
            ..before
        };
        let mut events = vec![];
        changes(&before, &tripped, &mut events);
        changes(&tripped, &tripped, &mut events);
        changes(&tripped, &before, &mut events);
        assert_eq!(
            events,
            [
                TimelineEvent {
                    fault: true,
                    ..observed("Port fault")
                },
                observed("Fault cleared"),
            ]
        );
    }

    #[test]
    fn a_current_scan_keeps_its_own_time_and_port() {
        let sample = |ms, scan: Option<u64>| PowerSample {
            ms,
            mv: [Some(5000); 5],
            power: [None; 5],
            current: scan.map(|ms| iasis_protocol::CurrentSample {
                ms,
                ua: [None, Some(-40_000), None, None, None],
            }),
        };
        let mut batch = TimelineBatch {
            next: Instant::now(),
            trace: iasis_protocol::Timeline {
                boot: 1,
                samples: vec![sample(1000, None)],
            },
            status: None,
        };
        let now = DateTime::from_timestamp_millis(1_800_000_001_000).unwrap();
        let mut cursor = Cursor::new(Port::ALL[1], true);
        cursor.read(&batch, now).unwrap();
        batch
            .trace
            .samples
            .extend([sample(1010, Some(1007)), sample(1020, None)]);
        let read = cursor.read(&batch, now).unwrap().unwrap();
        assert_eq!(
            read.samples
                .into_iter()
                .map(|sample| sample.current)
                .collect::<Vec<_>>(),
            [
                Some(iasis_api::CurrentSample {
                    ms: 1_800_000_001_007,
                    ua: Some(-40_000)
                }),
                None
            ]
        );
    }

    #[test]
    fn a_recording_starts_fresh_and_marks_only_changes_on_its_port() {
        let port = Port::ALL[1];
        let pd = |millivolts, milliamps| PortPower {
            agreement: PowerAgreement::Pd,
            millivolts,
            milliamps,
        };
        let sample = |ms, mv, power| PowerSample {
            ms,
            mv: [Some(20_000), mv, None, None, None],
            power: [Some(pd(20_000, 3000)), power, None, None, None],
            current: None,
        };
        let mut status = Status::default();
        let mut batch = TimelineBatch {
            next: Instant::now(),
            trace: iasis_protocol::Timeline {
                boot: 1,
                samples: vec![
                    sample(980, Some(9000), Some(pd(9000, 1000))),
                    sample(990, Some(4980), None),
                    sample(1000, Some(5000), None),
                ],
            },
            status: Some(status),
        };
        let now = DateTime::from_timestamp_millis(1_800_000_001_000).unwrap();
        let mut cursor = Cursor::new(port, true);
        let initial = cursor.read(&batch, now).unwrap().unwrap();
        assert_eq!(initial.average_mv, Some(4990));
        assert!(initial.samples.is_empty());
        assert_eq!(cursor.read(&batch, now).unwrap(), None);

        status.supply = Supply::External;
        status.power_budget_mw = 86_457;
        status.ports[0].enabled = true;
        status.ports[1].orientation = Some(Orientation::Cc1);
        status.ports[1].link = Some(Link::Usb2);
        batch.status = Some(status);
        batch.trace.samples.extend([
            sample(1010, Some(5000), Some(pd(5000, 3000))),
            sample(1020, Some(5300), Some(pd(5000, 3000))),
        ]);
        let later = now + chrono::Duration::seconds(9);
        let read = cursor.read(&batch, later).unwrap().unwrap();
        assert_eq!(read.average_mv, Some(5150));
        let point = |ms: u64, mv, events| TimelineSample {
            ms: 1_800_000_000_000 + ms,
            mv,
            events,
            current: None,
        };
        let contract = |mv, label: &str| TimelineEvent {
            label: label.into(),
            contract_mv: Some(mv),
            fault: false,
            observed: false,
        };
        assert_eq!(
            read.samples,
            [
                point(1010, Some(5000), vec![contract(5000, "5 V 3 A contract")]),
                point(
                    1020,
                    Some(5300),
                    vec![
                        observed("Hub budget 86.457 W"),
                        observed("CC1 attached"),
                        observed("USB 2 link")
                    ]
                ),
            ]
        );
        assert_eq!(cursor.read(&batch, later).unwrap(), None);

        // The same power at another voltage is still a new agreement.
        status.ports[1].power_policy = PowerPolicy::Supply(Setpoint {
            millivolts: 5000,
            milliamps: 500,
        });
        batch.status = Some(status);
        batch.trace.samples = vec![
            sample(1090, None, Some(pd(15_000, 1000))),
            sample(1100, None, None),
        ];
        let read = cursor.read(&batch, later).unwrap().unwrap();
        assert_eq!(read.average_mv, None);
        assert_eq!(
            read.samples,
            [
                point(1021, None, vec![]),
                point(1090, None, vec![contract(15_000, "15 V 1 A contract")]),
                point(
                    1100,
                    None,
                    vec![TimelineEvent {
                        label: "Contract ended".into(),
                        contract_mv: None,
                        fault: false,
                        observed: false
                    }]
                ),
            ]
        );

        // An edit while off produced no output. The live step belongs to its sample,
        // even if the matching setting appears later in the status stream.
        let supply = |millivolts| {
            Some(PortPower {
                agreement: PowerAgreement::Supply,
                millivolts,
                milliamps: 500,
            })
        };
        batch.trace.samples = vec![
            sample(1110, Some(5000), supply(5000)),
            sample(1120, Some(4200), supply(4200)),
        ];
        let read = cursor.read(&batch, later).unwrap().unwrap();
        assert_eq!(read.samples[1].events[0].label, "4.2 V 500 mA supply");
        status.ports[1].power_policy = PowerPolicy::Supply(Setpoint {
            millivolts: 4200,
            milliamps: 500,
        });
        batch.status = Some(status);
        batch.trace.samples = vec![sample(1130, Some(4200), supply(4200))];
        let read = cursor.read(&batch, later).unwrap().unwrap();
        assert!(read.samples[0].events.is_empty());

        // A contract present on opening isn't a transition. The first change can be
        // several observations at the same instant, including a fault.
        let mut fresh = Cursor::new(port, true);
        batch.trace.samples = vec![sample(1200, Some(5000), Some(pd(5000, 3000)))];
        assert!(fresh.read(&batch, now).unwrap().unwrap().samples.is_empty());
        status.ports[1].observed = Some(iasis_protocol::Observed {
            usb: Usb::Other,
            ecid: None,
        });
        status.ports[1].error = Some(iasis_protocol::PortError::Voltage);
        batch.status = Some(status);
        batch
            .trace
            .samples
            .push(sample(1210, Some(5000), Some(pd(5000, 3000))));
        let read = fresh.read(&batch, later).unwrap().unwrap();
        assert_eq!(
            read.samples[0].events,
            [
                observed("USB 2 enumerated"),
                TimelineEvent {
                    fault: true,
                    ..observed("VBUS out of range")
                }
            ]
        );

        // The readout must follow the new rail, even if most of the ring is still at 5 V.
        batch
            .trace
            .samples
            .push(sample(1220, Some(14_880), Some(pd(15_000, 1000))));
        let reading = |cursor: &mut Cursor, batch: &TimelineBatch| {
            cursor.read(batch, later).unwrap().unwrap().average_mv
        };
        assert_eq!(reading(&mut fresh, &batch), Some(14_880));
        batch
            .trace
            .samples
            .push(sample(1230, None, Some(pd(15_000, 1000))));
        assert_eq!(reading(&mut fresh, &batch), None);
        batch
            .trace
            .samples
            .push(sample(1240, Some(14_860), Some(pd(15_000, 1000))));
        assert_eq!(reading(&mut fresh, &batch), Some(14_860));
        batch
            .trace
            .samples
            .push(sample(1340, Some(14_850), Some(pd(15_000, 1000))));
        assert_eq!(reading(&mut fresh, &batch), Some(14_850));

        batch.trace.boot = 2;
        assert!(cursor.read(&batch, later).is_err());
    }
}
