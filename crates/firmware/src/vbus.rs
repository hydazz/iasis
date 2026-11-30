//! A port's recent VBUS readings, held when something goes wrong so they can be logged later.

use core::fmt;

const READINGS: usize = 128;
/// Readings taken after the event.
const AFTER: usize = 32;
const PER_LINE: usize = 8;
/// Limits how much of the log one port's captures can use.
const APART_US: u64 = 5_000_000;

#[derive(Clone, Copy)]
struct Reading {
    /// Low 32 bits of the uptime when it was taken, in microseconds.
    at_us: u32,
    mv: Option<u16>,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Following,
    Finishing { left: usize },
    Held,
}

pub struct Recorder {
    readings: [Reading; READINGS],
    /// Readings taken since the last capture.
    taken: usize,
    state: State,
    event_us: Option<u64>,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            readings: [Reading { at_us: 0, mv: None }; READINGS],
            taken: 0,
            state: State::Following,
            event_us: None,
        }
    }
}

impl Recorder {
    /// Add a reading. Return true if it finishes a capture.
    pub fn take(&mut self, at_us: u64, mv: Option<u16>) -> bool {
        if self.state == State::Held {
            return false;
        }
        self.readings[self.taken % READINGS] = Reading {
            at_us: at_us as u32,
            mv,
        };
        self.taken += 1;
        if let State::Finishing { left } = &mut self.state {
            *left -= 1;
            if *left == 0 {
                self.state = State::Held;
                return true;
            }
        }
        false
    }

    /// Hold the readings around this event. Return false if the last capture is too recent.
    pub fn capture(&mut self, now_us: u64) -> bool {
        let recent = self
            .event_us
            .is_some_and(|last| now_us.saturating_sub(last) < APART_US);
        if self.state != State::Following || recent {
            return false;
        }
        self.event_us = Some(now_us);
        self.state = State::Finishing { left: AFTER };
        true
    }

    /// One line of a finished capture. `None` after the last line.
    pub fn line(&self, number: usize) -> Option<Line<'_>> {
        let held = self.taken.min(READINGS);
        let first = number * PER_LINE;
        (self.state == State::Held && first < held).then(|| Line {
            recorder: self,
            from: self.taken - held + first,
            to: (self.taken - held + first + PER_LINE).min(self.taken),
        })
    }

    pub fn release(&mut self) {
        if self.state == State::Held {
            self.taken = 0;
            self.state = State::Following;
        }
    }
}

/// The event's uptime, then each reading as `milliseconds from the event:volts`.
pub struct Line<'a> {
    recorder: &'a Recorder,
    from: usize,
    to: usize,
}

impl fmt::Display for Line<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let event_us = self.recorder.event_us.unwrap_or_default();
        write!(
            f,
            "(ms:V, 0 = uptime {}.{:06} s)",
            event_us / 1_000_000,
            event_us % 1_000_000
        )?;
        for number in self.from..self.to {
            let reading = self.recorder.readings[number % READINGS];
            let offset = reading.at_us.wrapping_sub(event_us as u32) as i32;
            let sign = if offset < 0 { "-" } else { "" };
            let (ms, us) = (offset.unsigned_abs() / 1000, offset.unsigned_abs() % 1000);
            write!(f, " {sign}{ms}.{us:03}:")?;
            match reading.mv {
                Some(mv) => write!(f, "{}.{:03}", mv / 1000, mv % 1000)?,
                None => f.write_str("failed")?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use std::{string::ToString, vec::Vec};

    fn lines(recorder: &Recorder) -> Vec<std::string::String> {
        (0..)
            .map_while(|number| recorder.line(number))
            .map(|line| line.to_string())
            .collect()
    }

    #[test]
    fn a_capture_keeps_each_readings_own_time_around_the_event() {
        let mut recorder = Recorder::default();
        // The low 32 bits of the time wrap between readings.
        let start = u64::from(u32::MAX) - 150_000;
        let at = |number: u64| start + number * 1000 + (number % 7) * 13;
        for number in 0..200 {
            recorder.take(at(number), Some(20_000 + number as u16));
        }
        let event = at(199) + 400;
        assert!(recorder.capture(event));
        assert!(recorder.line(0).is_none());
        for number in 200..300 {
            let finished = recorder.take(at(number), (number != 231).then_some(4000));
            assert_eq!(finished, number == 231);
        }
        let lines = lines(&recorder);
        let seconds = std::format!("{}.{:06}", event / 1_000_000, event % 1_000_000);
        let start = std::format!("(ms:V, 0 = uptime {seconds} s) ");
        let readings: Vec<_> = lines
            .iter()
            .flat_map(|line| line.strip_prefix(&start).unwrap().split(' '))
            .collect();
        assert_eq!(readings.len(), READINGS);
        let prefix = "18446744073709551615 I charging input ";
        let longest = lines.iter().map(|line| prefix.len() + line.len()).max();
        assert!(longest.unwrap() < iasis_protocol::LOG_ENTRY_MAX);
        let expected = (200 - 96..200 + 32).map(|number: u64| {
            let offset = at(number) as i64 - event as i64;
            let sign = if offset < 0 { "-" } else { "" };
            let (ms, us) = (offset.abs() / 1000, offset.abs() % 1000);
            let volts = match number {
                231 => "failed".into(),
                200.. => "4.000".into(),
                _ => std::format!("20.{number:03}"),
            };
            std::format!("{sign}{ms}.{us:03}:{volts}")
        });
        assert_eq!(readings, expected.collect::<Vec<_>>());
    }

    #[test]
    fn captures_wait_for_the_last_one_and_keep_their_distance() {
        let mut recorder = Recorder::default();
        recorder.take(10, Some(5000));
        assert!(recorder.capture(20));
        assert!(!recorder.capture(30));
        for number in 0..40 {
            recorder.take(100 + number, Some(5000));
        }
        // Only one reading came before this event.
        let readings = lines(&recorder).concat();
        assert_eq!(readings.matches(":5.000").count(), 33);
        assert!(!recorder.capture(APART_US * 2));
        recorder.release();
        assert!(lines(&recorder).is_empty());
        assert!(!recorder.capture(APART_US));
        assert!(recorder.capture(APART_US + 20));
    }
}
