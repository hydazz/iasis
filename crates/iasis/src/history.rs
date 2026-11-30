//! Files of the agent's log records and its hubs' log entries, for diagnostic reports.

mod files;
mod follower;
pub(crate) mod report;

use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use chrono::{DateTime, Local, SecondsFormat, TimeDelta, Utc};
use log::Level;

use crate::{Hub, home::Home, permissions};
use files::Files;
use follower::Follower;
pub(crate) use follower::LogReply;

/// Only the agent opens this.
static HISTORY: OnceLock<History> = OnceLock::new();

struct History {
    log: Mutex<Log>,
    hubs: Mutex<HashMap<u64, Arc<Mutex<Follower>>>>,
}

pub(crate) fn open(home: &Home) -> Result<()> {
    // On Windows, a new file takes its folder's access.
    permissions::private_directory(&home.state)?;
    let files = Files::open(home.state.join("history")).context("opening the history")?;
    let _ = HISTORY.set(History::new(files));
    Ok(())
}

/// Store a log record, if this process has opened the history.
pub(crate) fn record(level: Level, target: &str, text: &fmt::Arguments) {
    let Some(history) = HISTORY.get() else {
        return;
    };
    let (at, text) = (Utc::now(), text.to_string());
    let lines: Vec<_> = text
        .lines()
        .map(|text| entry(at, level, target, text))
        .collect();
    history.append(&lines.join("\n"), 1);
}

/// Copy a hub's new log entries. This works with any firmware that keeps a log.
pub(crate) fn follow(hub: &Hub) {
    let Some(history) = HISTORY.get() else {
        return;
    };
    let serial = hub.serial();
    let follower = history
        .hubs
        .lock()
        .unwrap()
        .entry(serial)
        .or_insert_with(|| {
            let cursor = history.log.lock().unwrap().files.cursor(serial);
            Arc::new(Mutex::new(Follower::new(serial, cursor)))
        })
        .clone();
    // Hold only this hub's lock while waiting on USB.
    let mut follower = follower.lock().unwrap();
    follower.follow(|low| hub.log(low), |line| history.append(line, 0));
}

/// Every stored line in time order. Lines with the same time keep their stored order.
fn timeline() -> Result<Vec<String>> {
    let history = HISTORY
        .get()
        .context("The agent couldn't open its history")?;
    let lines = history.log.lock().unwrap().files.lines()?;
    // A line that was cut short can have no time. Keep it after the line before it.
    let mut last = DateTime::<Utc>::MIN_UTC;
    let mut timed: Vec<_> = lines
        .into_iter()
        .map(|line| {
            last = stamp(&line).unwrap_or(last);
            (last, line)
        })
        .collect();
    timed.sort_by_key(|(at, _)| *at);
    Ok(timed.into_iter().map(|(_, line)| line).collect())
}

/// How long a line's time is. It has the computer's UTC offset.
const TIME: usize = "2026-11-30T23:00:01.310+11:00".len();

fn time(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local)
        .to_rfc3339_opts(SecondsFormat::Millis, false)
}

fn stamp(line: &str) -> Option<DateTime<Utc>> {
    let at = DateTime::parse_from_rfc3339(line.get(..TIME)?).ok()?;
    Some(at.to_utc())
}

/// The target of the history's own lines.
const TARGET: &str = module_path!();

/// A line about what this computer saw or did, under the log target that recorded it. Its
/// time is when that happened.
fn entry(at: DateTime<Utc>, level: Level, target: &str, text: impl fmt::Display) -> String {
    format!("{} {level:<5} {target}: {text}", time(at))
}

impl History {
    fn new(files: Files) -> Self {
        Self {
            log: Mutex::new(Log::new(files)),
            hubs: Mutex::default(),
        }
    }

    fn append(&self, lines: &str, records: u32) -> bool {
        let (stored, failures) = self.log.lock().unwrap().append(lines, records);
        // The logger stores these here too, so the lock has to be free.
        for (level, failure) in failures {
            log::log!(level, "{failure}");
        }
        stored
    }
}

/// The wall clock has moved this far against the steady one.
const CLOCK_STEP: Duration = Duration::from_secs(1);

/// Its methods run with it locked, and the logger needs that lock. They return failures
/// instead of logging them.
struct Log {
    files: Files,
    clock: (DateTime<Utc>, Instant),
    /// Set while lines can't be written.
    missing: Option<Missing>,
}

struct Missing {
    since: DateTime<Utc>,
    error: String,
    /// Log records lost. Hub entries are read again later.
    records: u32,
}

impl Log {
    fn new(files: Files) -> Self {
        Self {
            files,
            clock: (Utc::now(), Instant::now()),
            missing: None,
        }
    }

    /// Return whether the lines were stored, with any failures to log. `records` is how many
    /// log records are lost if they weren't. A write failure is returned once, until a write
    /// works again.
    fn append(&mut self, lines: &str, records: u32) -> (bool, Vec<(Level, String)>) {
        let now = (Utc::now(), Instant::now());
        let (wall, steady) = std::mem::replace(&mut self.clock, now);
        let note = |text: fmt::Arguments<'_>| entry(now.0, Level::Warn, TARGET, text);
        let recovered = self.missing.as_ref().map(|missing| {
            note(format_args!(
                "couldn't be written since {}, {} records lost: {}",
                time(missing.since),
                missing.records,
                missing.error
            ))
        });
        let stepped = step(now.0 - wall, now.1 - steady).map(|moved| {
            note(format_args!(
                "wall clock moved {:+.3} s against the monotonic clock (sleep or clock change)",
                moved.as_seconds_f64()
            ))
        });
        let notes = [recovered, stepped].into_iter().flatten();
        let mut all = notes.chain([lines.to_owned()]);
        let written = all.try_for_each(|lines| self.files.append(&lines));

        let mut failures = Vec::new();
        if let Some(error) = self.files.undeleted.take() {
            let failure = format!("Couldn't delete old history: {error}");
            failures.push((Level::Warn, failure));
        }
        if let Err(error) = &written {
            let missing = self.missing.get_or_insert_with(|| {
                let failure = format!("Couldn't write the history: {error}");
                failures.push((Level::Error, failure));
                Missing {
                    since: now.0,
                    error: error.to_string(),
                    records: 0,
                }
            });
            missing.records = missing.records.saturating_add(records);
        } else {
            self.missing = None;
        }
        (written.is_ok(), failures)
    }
}

fn step(wall: TimeDelta, steady: Duration) -> Option<TimeDelta> {
    let moved = wall - TimeDelta::from_std(steady).ok()?;
    (moved.abs() >= TimeDelta::from_std(CLOCK_STEP).ok()?).then_some(moved)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const ECID: u64 = 0x0010_0000_a515_0006;
    pub(crate) const HUB: u64 = 0x0123_4567_89ab_cdef;

    #[test]
    fn only_a_real_jump_between_the_clocks_is_reported() {
        let seconds = TimeDelta::seconds;
        assert_eq!(step(seconds(10), Duration::from_millis(9001)), None);
        assert_eq!(
            step(seconds(3610), Duration::from_secs(10)),
            Some(seconds(3600))
        );
        assert_eq!(
            step(seconds(-50), Duration::from_secs(10)),
            Some(seconds(-60))
        );
    }
}
