//! Copies one hub's log, reports what it missed and estimates when each entry happened.

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use iasis_protocol::{LOG_ENTRY_MAX, LogHeader, LogLevel};
use nusb::transfer::TransferError;

use super::{
    TIME, agent, reason,
    shareable::{Label, Reason, STALLED, Shown},
    time,
};
use crate::Error;

/// Bound each poll so a busy hub cannot monopolise the reader.
const READS: usize = 200;
/// Each second between an entry and its read adds this much to the estimate's error. 500 ppm
/// allows for a host clock being slewed, and 100 for the hub's and host's crystals.
const DRIFT: f64 = 600e-6;

/// A reply, with when it arrived and how long the request took.
pub(crate) struct LogReply {
    pub data: Vec<u8>,
    pub received: DateTime<Utc>,
    pub took: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cursor {
    boot: u32,
    /// Position after the last stored entry.
    next: u64,
}

/// Host-clock estimate of a hub event, with its uncertainty.
#[derive(Clone, Copy)]
struct Estimate {
    at: DateTime<Utc>,
    within: Duration,
}

pub(super) struct Follower {
    hub: Label,
    cursor: Option<Cursor>,
    /// The last stored entry's estimate, from the same boot as the cursor.
    last: Option<Estimate>,
    /// Report a failure once.
    failed: Option<Reason>,
}

impl Follower {
    /// Resume from the last stored entry.
    pub(super) fn new(hub: Label, cursor: Option<Cursor>) -> Self {
        Self {
            hub,
            cursor,
            last: None,
            failed: None,
        }
    }

    /// Read until caught up. `store` returns whether it kept a line. Reads change nothing on
    /// the hub, so the next call can read again from the last stored entry.
    pub(super) fn follow(
        &mut self,
        mut read: impl FnMut(u16) -> Result<LogReply, Error>,
        mut store: impl FnMut(&str) -> bool,
    ) {
        let mut asked = self.cursor.map_or(0, |cursor| cursor.next);
        for _ in 0..READS {
            let failure: Reason = match read(asked as u16) {
                Ok(reply) => match LogHeader::decode(&reply.data) {
                    Ok((header, entries)) => {
                        match self.take(asked, &reply, header, entries, &mut store) {
                            Some(next) => asked = next,
                            None => return,
                        }
                        continue;
                    }
                    Err(_) => "the reply wasn't a log".into(),
                },
                // A hub can also stall it while it restarts.
                Err(Error::Transfer(TransferError::Stall)) => {
                    reason!(
                        "the request {}, as it does on firmware without a log",
                        STALLED
                    )
                }
                Err(error) => Reason::of(&error),
            };
            let text = format!("log read failed: {failure}");
            if self.failed.as_ref() != Some(&failure)
                && store(&self.note(Utc::now(), LogLevel::Warning, &text))
            {
                self.failed = Some(failure);
            }
            return;
        }
    }

    /// Store a reply that starts where it should. Return the position to read next, or `None`
    /// once caught up or if a line can't be stored.
    fn take(
        &mut self,
        asked: u64,
        reply: &LogReply,
        header: LogHeader,
        entries: &[u8],
        store: &mut impl FnMut(&str) -> bool,
    ) -> Option<u64> {
        let known = self.cursor.filter(|cursor| cursor.boot == header.boot);
        let wanted = known.map_or(header.oldest, |cursor| cursor.next.max(header.oldest));
        if header.start != wanted {
            // The low 16 bits can match another position after a new boot or more than 64 KiB.
            if asked != wanted {
                return Some(wanted);
            }
            // The stored position isn't in this boot's log, so start again.
            self.cursor = None;
            return Some(header.oldest);
        }

        let mut last = self.last.filter(|_| known.is_some());
        let mut lines = Vec::new();
        let mut position = header.start;
        for entry in entries.split_inclusive(|byte| *byte == b'\n') {
            let start = position;
            position += entry.len() as u64;
            let line = self.line(reply, &header, entry, start..position, last);
            last = line.as_ref().map(|(estimate, _)| *estimate).or(last);
            lines.push((position, line));
        }
        let first = lines.iter().find_map(|(_, line)| line.as_ref());
        for (level, text) in self.notes(known, &header, &lines, first.map(|(at, _)| *at)) {
            if !store(&self.note(reply.received, level, &text)) {
                return None;
            }
        }
        self.failed = None;
        self.last = self.last.filter(|_| known.is_some());
        let boot = header.boot;
        self.cursor = Some(Cursor {
            boot,
            next: header.start,
        });
        for (end, line) in lines {
            if let Some((estimate, line)) = line {
                if !store(&line) {
                    return None;
                }
                self.last = Some(estimate);
            }
            self.cursor = Some(Cursor { boot, next: end });
        }
        (position != header.start).then_some(position)
    }

    /// What this reply shows about the log itself.
    fn notes(
        &self,
        known: Option<Cursor>,
        header: &LogHeader,
        lines: &[(u64, Option<(Estimate, String)>)],
        first: Option<Estimate>,
    ) -> Vec<(LogLevel, String)> {
        let (boot, start) = (header.boot, header.start);
        // A note's time is when this computer found the gap, so its text says where it ends.
        let until = first.map_or_else(String::new, |first| format!(", up to {}", time(first.at)));
        let mut notes = Vec::new();
        if self.failed.is_some() {
            notes.push((LogLevel::Info, "log reads resumed".into()));
        }
        if let Some(cursor) = known {
            if cursor.next < start {
                let text = format!(
                    "boot {boot:08x} log bytes {}-{start} were overwritten before they were \
                     stored{until}",
                    cursor.next
                );
                notes.push((LogLevel::Warning, text));
            }
        } else {
            let mut text = format!("boot {boot:08x} log read from its start");
            let mut level = LogLevel::Info;
            if start > 0 {
                level = LogLevel::Warning;
                text =
                    format!("boot {boot:08x} log bytes 0-{start} were already overwritten{until}");
            }
            if let Some(before) = self.cursor {
                text += &format!(
                    "; any entries after byte {} of boot {:08x} were lost",
                    before.next, before.boot
                );
            }
            notes.push((level, text));
        }
        let unreadable = lines.iter().filter(|(_, line)| line.is_none()).count();
        if unreadable > 0 {
            let text = format!("boot {boot:08x} log had {unreadable} unreadable entries");
            notes.push((LogLevel::Warning, text));
        }
        notes
    }

    fn note(&self, at: DateTime<Utc>, level: LogLevel, text: &str) -> String {
        agent(at, level, format_args!("{} {text}", Shown(&self.hub)))
    }

    /// An entry as a stored line, with its estimated time. `last` is the entry before it.
    fn line(
        &self,
        reply: &LogReply,
        header: &LogHeader,
        entry: &[u8],
        bytes: std::ops::Range<u64>,
        last: Option<Estimate>,
    ) -> Option<(Estimate, String)> {
        // Keep it to one printable line, so it can't pass for another.
        let text: String = entry
            .strip_suffix(b"\n")?
            .iter()
            .take(LOG_ENTRY_MAX)
            .map(|byte| match byte {
                b' '..=b'~' => *byte as char,
                _ => '?',
            })
            .collect();
        let mut parts = text.splitn(3, ' ');
        let uptime_us: u64 = parts.next()?.parse().ok()?;
        let level = LogLevel::read(parts.next()?)?;
        let text = parts.next()?;

        // The hub prepared the reply between the request and its arrival.
        let half = reply.took / 2;
        let age = Duration::from_micros(header.uptime_us.checked_sub(uptime_us)?);
        let before = TimeDelta::from_std(half.checked_add(age)?).ok()?;
        let mut estimate = Estimate {
            at: reply.received.checked_sub_signed(before)?,
            within: half + age.mul_f64(DRIFT),
        };
        // Log positions show the order. If this estimate is earlier only within both
        // uncertainties, move it up to the entry before.
        if let Some(last) = last
            && let Ok(early) = (last.at - estimate.at).to_std()
            && early <= last.within + estimate.within
        {
            estimate.at = last.at;
            estimate.within += early;
        }
        let delay = reply.received.timestamp_millis() - estimate.at.timestamp_millis();
        let delay = delay as f64 / 1000.0;
        let line = format!(
            "{} {level:<5} {} {text} [boot={:08x} up={}.{:06}s log={}-{} read={delay:+.3}s \
             ±{:.1}ms]",
            time(estimate.at),
            Shown(&self.hub),
            header.boot,
            uptime_us / 1_000_000,
            uptime_us % 1_000_000,
            bytes.start,
            bytes.end,
            estimate.within.as_secs_f64() * 1000.0,
        );
        Some((estimate, line))
    }
}

/// Where a stored line's entry ends, if it came from this hub.
pub(super) fn stored_cursor(line: &str, hub: Label) -> Option<Cursor> {
    let entry = line
        .get(TIME + " ERROR ".len()..)?
        .strip_prefix(&Shown(&hub).to_string())?;
    let (_, stored) = entry.rsplit_once(" [boot=")?;
    let (boot, stored) = stored.split_once(' ')?;
    let (_, bytes) = stored.split_once(" log=")?;
    let (_, next) = bytes.split_once(' ')?.0.split_once('-')?;
    Some(Cursor {
        boot: u32::from_str_radix(boot, 16).ok()?,
        next: next.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iasis_firmware::history::{Entry, Ring};
    use iasis_protocol::MAX_PACKET;
    use std::fmt::Write;

    /// The hub's own ring, with a clock the test controls.
    struct Hub {
        ring: Ring,
        boot: u32,
        uptime_us: u64,
        logged: u32,
    }

    impl Hub {
        fn new(boot: u32) -> Self {
            Self {
                ring: Ring::new(),
                boot,
                uptime_us: 1_000_000,
                logged: 0,
            }
        }

        fn log(&mut self, count: u32) {
            for _ in 0..count {
                self.uptime_us += 1000;
                let mut entry = Entry::new(self.uptime_us, LogLevel::Info);
                write!(entry, "entry {}", self.logged).unwrap();
                self.ring.push(entry.finish());
                self.logged += 1;
            }
        }

        fn reply(&self, low: u16) -> LogReply {
            let mut data = vec![0; MAX_PACKET];
            let length = self
                .ring
                .reply(self.boot, self.uptime_us, low, &mut data)
                .unwrap()
                .len();
            data.truncate(length);
            LogReply {
                data,
                received: at("2026-11-30T12:00:10.000Z"),
                took: Duration::from_millis(4),
            }
        }
    }

    fn at(time: &str) -> DateTime<Utc> {
        time.parse().unwrap()
    }

    /// When each test reply arrives.
    fn read_at() -> String {
        time(at("2026-11-30T12:00:10.000Z"))
    }

    fn label() -> Label {
        Label::from_digest("hub", [0xc4, 0x1e, 0x07])
    }

    fn followed(follower: &mut Follower, hub: &Hub) -> Vec<String> {
        let mut lines = Vec::new();
        follower.follow(
            |low| Ok(hub.reply(low)),
            |line| {
                lines.push(line.to_owned());
                true
            },
        );
        lines
    }

    fn entries(lines: &[String]) -> Vec<u32> {
        lines
            .iter()
            .filter_map(|line| {
                let (_, text) = line.split_once(" hub c41e07 entry ")?;
                text.split(' ').next()?.parse().ok()
            })
            .collect()
    }

    fn notes(lines: &[String]) -> Vec<&str> {
        lines
            .iter()
            .filter_map(|line| Some(line.split_once(" agent hub c41e07 ")?.1))
            .collect()
    }

    #[test]
    fn failed_reads_lose_nothing_and_repeat_nothing() {
        let mut hub = Hub::new(1);
        hub.log(2000);
        let mut follower = Follower::new(label(), None);
        let mut stored = Vec::new();
        // Every third reply is prepared by the hub but never reaches the host.
        for attempt in 0..1000 {
            let mut reads = 0;
            follower.follow(
                |low| {
                    reads += 1;
                    let reply = hub.reply(low);
                    if reads % 3 == 0 {
                        return Err(Error::Transfer(TransferError::Disconnected));
                    }
                    Ok(reply)
                },
                |line| {
                    stored.push(line.to_owned());
                    true
                },
            );
            if attempt < 20 {
                hub.log(3);
            }
        }
        stored.extend(followed(&mut follower, &hub));
        let first = entries(&stored)[0];
        let expected: Vec<_> = (first..hub.logged).collect();
        assert_eq!(entries(&stored), expected);
        assert!(!notes(&stored).iter().any(|note| note.contains("overwrote")));
    }

    #[test]
    fn overwritten_entries_are_reported_even_when_the_low_bits_match() {
        let mut hub = Hub::new(1);
        let mut follower = Follower::new(label(), None);
        hub.log(10);
        followed(&mut follower, &hub);
        let next = follower.cursor.unwrap().next;
        // Log whole multiples of 64 KiB, so the host's position has the same low 16 bits as
        // one the hub holds.
        let mut aliased = false;
        for _ in 0..20_000 {
            hub.log(1);
            let reply = hub.reply(next as u16);
            let (header, _) = LogHeader::decode(&reply.data).unwrap();
            if header.start > next && header.start as u16 == next as u16 {
                aliased = true;
                break;
            }
        }
        assert!(aliased);
        let lines = followed(&mut follower, &hub);
        let read = entries(&lines);
        let lost = read[0];
        assert!(lost > 10);
        assert_eq!(read, (lost..hub.logged).collect::<Vec<_>>());
        let start = lines[1].split_once("log=").unwrap().1;
        let start = start.split_once('-').unwrap().0;
        let until = &lines[1][..TIME];
        assert_eq!(
            notes(&lines),
            [format!(
                "boot 00000001 log bytes {next}-{start} were overwritten before they were stored, \
                 up to {until}"
            )]
        );
        // The computer found the gap when it read this reply, not when the entries were lost.
        assert!(lines[0].starts_with(&format!("{} WARN  agent ", read_at())));
        assert!(followed(&mut follower, &hub).is_empty());
    }

    #[test]
    fn a_new_boot_is_read_from_its_start_whatever_position_came_before() {
        let mut follower = Follower::new(label(), None);
        let mut hub = Hub::new(0x5f3c_2a91);
        hub.log(5);
        let lines = followed(&mut follower, &hub);
        assert_eq!(entries(&lines), [0, 1, 2, 3, 4]);
        let next = follower.cursor.unwrap().next;
        for count in [1, 4, 5, 6, 4000] {
            let mut follower = Follower::new(label(), follower.cursor);
            let mut hub = Hub::new(2);
            hub.log(count);
            let lines = followed(&mut follower, &hub);
            let read = entries(&lines);
            assert_eq!(read, (read[0]..count).collect::<Vec<_>>());
            assert_eq!(read[0] > 0, count == 4000);
            let note = notes(&lines)[0];
            assert!(note.starts_with(if count == 4000 {
                "boot 00000002 log bytes 0-"
            } else {
                "boot 00000002 log read from its start; "
            }));
            assert!(note.ends_with(&format!(
                "any entries after byte {next} of boot 5f3c2a91 were lost"
            )));
        }
    }

    #[test]
    fn a_restarted_agent_carries_on_from_its_stored_lines() {
        let mut hub = Hub::new(0x5f3c_2a91);
        hub.log(40);
        let mut follower = Follower::new(label(), None);
        let mut stored = followed(&mut follower, &hub);
        let last = stored.last().unwrap();
        assert_eq!(stored_cursor(last, label()), follower.cursor);
        let other = Label::from_digest("hub", [0xc4, 0x1e, 0x08]);
        assert_eq!(stored_cursor(last, other), None);
        assert_eq!(stored_cursor(&stored[0], label()), None);

        let cursor = stored
            .iter()
            .rev()
            .find_map(|line| stored_cursor(line, label()));
        hub.log(7);
        let mut follower = Follower::new(label(), cursor);
        let lines = followed(&mut follower, &hub);
        assert!(notes(&lines).is_empty());
        stored.extend(lines);
        assert_eq!(entries(&stored), (0..47).collect::<Vec<_>>());
    }

    #[test]
    fn an_impossible_position_starts_the_log_again() {
        let mut hub = Hub::new(1);
        hub.log(3);
        let cursor = Some(Cursor {
            boot: 1,
            next: 1 << 40,
        });
        let mut follower = Follower::new(label(), cursor);
        assert_eq!(entries(&followed(&mut follower, &hub)), [0, 1, 2]);
        assert!(followed(&mut follower, &hub).is_empty());
    }

    #[test]
    fn an_entrys_time_keeps_its_sources_and_grows_less_certain_with_age() {
        let mut hub = Hub::new(0x5f3c_2a91);
        hub.log(1);
        // The host couldn't read the hub for a minute.
        hub.uptime_us += 60_000_000;
        hub.log(1);
        let lines = followed(&mut Follower::new(label(), None), &hub);
        // The reply was prepared 2 ms before it arrived, 60.001 s after the first entry.
        let first = time(at("2026-11-30T11:59:09.997Z"));
        assert_eq!(
            lines[1],
            format!(
                "{first} INFO  hub c41e07 entry 0 [boot=5f3c2a91 up=1.001000s log=0-18 \
                 read=+60.003s ±38.0ms]"
            )
        );
        let second = time(at("2026-11-30T12:00:09.998Z"));
        assert_eq!(
            lines[2],
            format!(
                "{second} INFO  hub c41e07 entry 1 [boot=5f3c2a91 up=61.002000s log=18-37 \
                 read=+0.002s ±2.0ms]"
            )
        );
        // A note's time is when the computer read the log, however old its entries are.
        let note = format!("{} INFO  agent hub c41e07 boot 5f3c2a91 ", read_at());
        assert!(lines[0].starts_with(&note));
    }

    #[test]
    fn one_boots_entries_stay_in_order_when_their_estimates_overlap() {
        let mut hub = Hub::new(1);
        let mut follower = Follower::new(label(), None);
        let mut lines = Vec::new();
        // Each reply takes less time than the last, so each estimate would be earlier.
        for took in [13, 2] {
            hub.log(1);
            follower.follow(
                |low| {
                    let mut reply = hub.reply(low);
                    reply.took = Duration::from_millis(took);
                    reply.received -= TimeDelta::milliseconds(13 - took as i64);
                    Ok(reply)
                },
                |line| {
                    lines.push(line.to_owned());
                    true
                },
            );
        }
        assert_eq!(entries(&lines), [0, 1]);
        let [_, first, second] = &lines[..] else {
            panic!("{lines:?}");
        };
        let first_time = first[..TIME].to_owned();
        assert!(second.starts_with(&first_time), "{lines:?}");
        assert!(first.ends_with(" ±6.5ms]"), "{first}");
        assert!(second.ends_with(" ±6.5ms]"), "{second}");
        // An earlier time that the uncertainties can't explain is a clock change, so it's kept.
        hub.log(1);
        follower.follow(
            |low| {
                let mut reply = hub.reply(low);
                reply.received -= TimeDelta::seconds(60);
                Ok(reply)
            },
            |line| {
                lines.push(line.to_owned());
                true
            },
        );
        assert!(lines.last().unwrap()[..TIME] < *first_time);
    }

    #[test]
    fn a_line_that_cant_be_stored_is_read_again() {
        let mut hub = Hub::new(1);
        hub.log(200);
        let mut follower = Follower::new(label(), None);
        let mut lines = Vec::new();
        for room in [0, 1, 5, 80, 1000] {
            let full = lines.len() + room;
            follower.follow(
                |low| Ok(hub.reply(low)),
                |line| {
                    let stored = lines.len() < full;
                    if stored {
                        lines.push(line.to_owned());
                    }
                    stored
                },
            );
            hub.log(3);
        }
        assert_eq!(notes(&lines).len(), 1);
        let read = entries(&lines);
        assert_eq!(read, (0..read.len() as u32).collect::<Vec<_>>());
        assert_eq!(read.len(), 212);
    }

    #[test]
    fn a_bad_entry_is_counted_and_a_strange_one_stays_on_one_line() {
        let mut follower = Follower::new(label(), None);
        let header = LogHeader {
            boot: 1,
            oldest: 0,
            start: 0,
            uptime_us: 50,
        };
        let entries = b"nonsense\n60 I from the future\n5 D level\n7 E a\r\x1b[2K2026 E host b\n";
        let reply = LogReply {
            data: [&header.encode()[..], entries].concat(),
            received: at("2026-11-30T12:00:10.000Z"),
            took: Duration::ZERO,
        };
        let mut lines = Vec::new();
        let mut reads = 0;
        follower.follow(
            |_| {
                reads += 1;
                let mut reply = LogReply {
                    data: reply.data.clone(),
                    ..reply
                };
                if reads > 1 {
                    let start = entries.len() as u64;
                    reply.data = LogHeader { start, ..header }.encode().to_vec();
                }
                Ok(reply)
            },
            |line| {
                lines.push(line.to_owned());
                true
            },
        );
        assert_eq!(
            notes(&lines)[1],
            "boot 00000001 log had 3 unreadable entries"
        );
        assert_eq!(lines.len(), 3);
        assert!(lines[2].contains(" ERROR hub c41e07 a??[2K2026 E host b [boot="));
    }

    #[test]
    fn a_failure_is_reported_once_until_the_log_is_read_again() {
        let mut hub = Hub::new(1);
        hub.log(1);
        let mut follower = Follower::new(label(), None);
        let mut lines = Vec::new();
        let mut fail = |follower: &mut Follower, error: fn() -> Error| {
            follower.follow(
                |_| Err(error()),
                |line| {
                    lines.push(line.to_owned());
                    true
                },
            );
        };
        for _ in 0..3 {
            fail(&mut follower, || Error::Transfer(TransferError::Stall));
        }
        for _ in 0..3 {
            fail(&mut follower, || {
                Error::Transfer(TransferError::Disconnected)
            });
        }
        lines.extend(followed(&mut follower, &hub));
        assert_eq!(
            notes(&lines)[..3],
            [
                &format!(
                    "log read failed: the request {STALLED}, as it does on firmware without a log"
                ),
                "log read failed: USB transfer: device disconnected",
                "log reads resumed"
            ]
        );
        assert_eq!(notes(&followed(&mut follower, &hub)).len(), 0);
    }
}
