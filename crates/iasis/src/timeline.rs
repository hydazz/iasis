//! Follow 1 port's voltage and events through the hub's short sample buffer.

use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use iasis_api::{Timeline, TimelineSample};
use iasis_protocol::{Link, Port, PortPower, PortStatus, PowerAgreement, PowerPolicy, Supply, Usb};

use crate::{host::TimelineBatch, text::words::milli};

/// The hub samples every 10 ms. A longer step means a client or the hub fell behind.
const GAP_MS: u64 = 30;

pub(crate) struct Cursor {
    port: Port,
    /// The hub's boot, when that was, and the last sample sent.
    from: Option<(u32, DateTime<Utc>, u64)>,
    power: Option<PortPower>,
    status: Option<PortStatus>,
    supply: Option<(Supply, u32)>,
}

impl Cursor {
    pub fn new(port: Port) -> Self {
        Self {
            port,
            from: None,
            power: None,
            status: None,
            supply: None,
        }
    }

    /// What's new since the last batch. The first batch only sets where to start, so a new
    /// recording can't replay the end of the last one.
    pub fn read(&mut self, batch: &TimelineBatch, now: DateTime<Utc>) -> Result<Option<Timeline>> {
        let index = self.port.index();
        let Some(newest) = batch.trace.samples.last().map(|sample| sample.ms) else {
            return Ok(None);
        };
        let status = batch.status.as_ref().map(|status| status.ports[index]);
        let supply = batch
            .status
            .as_ref()
            .map(|status| (status.supply, status.power_budget_mw));
        let Some((boot, started, from)) = self.from else {
            let started = now - chrono::Duration::milliseconds(newest as i64);
            self.from = Some((batch.trace.boot, started, newest));
            (self.status, self.supply) = (status, supply);
            return Ok(None);
        };
        ensure!(boot == batch.trace.boot, "The hub restarted");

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
                    event: None,
                });
            }
            last = sample.ms;
            let mut events = Vec::new();
            if sample.power[index] != self.power {
                self.power = sample.power[index];
                events.push(agreement(self.power));
            }
            // The hub coalesces its status, so this marks when the change was seen.
            if sample.ms == newest {
                if let Some(now) = supply
                    && self.supply.replace(now).is_some_and(|old| old != now)
                {
                    events.push(match now.0 {
                        Supply::External => format!("Hub budget {} W", milli(now.1)),
                        Supply::HostPresence => "Hub on host power".into(),
                        Supply::Off => "Hub output off".into(),
                    });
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
                event: (!events.is_empty()).then(|| events.join(" / ")),
            });
        }
        self.from = Some((boot, started, last));
        if samples.is_empty() {
            return Ok(None);
        }
        let readings = batch
            .trace
            .samples
            .iter()
            .filter_map(|sample| sample.mv[index]);
        let (sum, count) =
            readings.fold((0, 0), |(sum, count), mv| (sum + u32::from(mv), count + 1));
        Ok(Some(Timeline {
            average_mv: sum.checked_div(count),
            samples,
        }))
    }
}

fn output(millivolts: u16, milliamps: u16) -> String {
    let current = match milliamps {
        1000.. => format!("{} A", milli(milliamps.into())),
        _ => format!("{milliamps} mA"),
    };
    format!("{} V {current}", milli(millivolts.into()))
}

fn agreement(power: Option<PortPower>) -> String {
    let Some(power) = power else {
        return "No agreement".into();
    };
    let kind = match power.agreement {
        PowerAgreement::Pd => "USB PD",
        PowerAgreement::TypeC => "USB-C",
        PowerAgreement::Supply => "Supplying",
    };
    format!("{kind} {}", output(power.millivolts, power.milliamps))
}

fn changes(old: &PortStatus, new: &PortStatus, events: &mut Vec<String>) {
    if old.enabled != new.enabled {
        events.push(if new.enabled { "Port on" } else { "Port off" }.into());
    }
    if old.power_policy != new.power_policy {
        events.push(match new.power_policy {
            PowerPolicy::Automatic => "Automatic".into(),
            PowerPolicy::Limit(watts) => format!("Limit {watts} W"),
            PowerPolicy::Priority(watts) => format!("Priority {watts} W"),
            PowerPolicy::Supply(set) => {
                format!("Power Supply {}", output(set.millivolts, set.milliamps))
            }
        });
    }
    if old.orientation != new.orientation
        || old.generation != new.generation && new.orientation.is_some()
    {
        events.push(match new.orientation {
            Some(cc) => format!("{cc} attached"),
            None => "CC detached".into(),
        });
    }
    if old.link != new.link
        && let Some(link) = new.link
    {
        events.push(
            match link {
                Link::Usb2 => "USB 2",
                Link::Usb3 => "USB 3",
                Link::Down => "USB disconnected",
            }
            .into(),
        );
    }
    let enumerated = |status: &PortStatus| status.observed.is_some_and(|o| o.usb != Usb::Absent);
    if !enumerated(old) && enumerated(new) {
        events.push("USB enumerated".into());
    }
    if old.error != new.error
        && let Some(error) = new.error
    {
        events.push(error.text().into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iasis_protocol::{Orientation, PowerSample, Setpoint, Status};
    use std::time::Instant;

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
        };
        let mut status = Status::default();
        let mut batch = TimelineBatch {
            next: Instant::now(),
            trace: iasis_protocol::Timeline {
                boot: 1,
                samples: vec![sample(1000, Some(5000), None)],
            },
            status: Some(status),
        };
        let now = DateTime::from_timestamp_millis(1_800_000_001_000).unwrap();
        let mut cursor = Cursor::new(port);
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
        assert_eq!(read.average_mv, Some(5100));
        let point = |ms: u64, mv, event: Option<&str>| TimelineSample {
            ms: 1_800_000_000_000 + ms,
            mv,
            event: event.map(Into::into),
        };
        assert_eq!(
            read.samples,
            [
                point(1010, Some(5000), Some("USB PD 5 V 3 A")),
                point(
                    1020,
                    Some(5300),
                    Some("Hub budget 86.457 W / CC1 attached / USB 2")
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
                point(1021, None, None),
                point(1090, None, Some("USB PD 15 V 1 A")),
                point(1100, None, Some("No agreement / Power Supply 5 V 500 mA")),
            ]
        );

        batch.trace.boot = 2;
        assert!(cursor.read(&batch, later).is_err());
    }
}
