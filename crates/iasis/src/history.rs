//! Diagnostic history combines firmware log entries with host events. Host messages
//! use fixed format strings and [`Shareable`] values. Firmware supplies its own text.

mod files;
mod follower;
pub(crate) mod report;
mod shareable;

use std::{
    collections::HashMap,
    fmt, fs, io,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use chrono::{DateTime, Local, SecondsFormat, TimeDelta, Utc};
use iasis_protocol::LogLevel;
use sha2::{Digest, Sha256};

use crate::{Hub, home::Home, permissions, topology};
use files::Files;
use follower::Follower;
pub(crate) use follower::LogReply;
#[cfg(target_os = "macos")]
pub(crate) use shareable::os_error;
pub(crate) use shareable::{
    Explained, Hex, Label, NO_FINAL_STATUS, REDACTED, Reason, STALLED, Shareable, Shown, Token,
    UsbDevice, device_status, exit_status, lockdown_error, private, reason,
};

/// Add an event. Its text is fixed when it's compiled, and its values must be
/// [`Shareable`]. `concat!` stops the text from capturing variables that skip that check.
macro_rules! history {
    ($level:ident, $text:literal $(, $value:expr)* $(,)?) => {
        $crate::history::history!((iasis_protocol::LogLevel::$level), $text $(, $value)*)
    };
    (($level:expr), $text:literal $(, $value:expr)* $(,)?) => {
        $crate::history::record(
            $level,
            format_args!(concat!($text) $(, $crate::history::Shown(&$value))*),
        )
    };
}
pub(crate) use history;

static HISTORY: OnceLock<History> = OnceLock::new();

struct History {
    salt: [u8; 32],
    log: Mutex<Log>,
    hubs: Mutex<HashMap<u64, Arc<Mutex<Follower>>>>,
}

pub(crate) fn open(home: &Home) -> Result<()> {
    let history = History {
        salt: salt(&home.state.join("history-salt"))?,
        log: Mutex::new(Log::new(
            Files::open(home.state.join("history")).context("opening the history")?,
        )),
        hubs: Mutex::default(),
    };
    if HISTORY.set(history).is_ok() {
        let firmware = crate::update::carried();
        history!(
            Info,
            "Iasis {} started, bundled IasisOS build {}",
            env!("CARGO_PKG_VERSION"),
            firmware
        );
    }
    Ok(())
}

/// A persistent, host-local salt keeps hub and device labels stable across reports.
fn salt(path: &Path) -> Result<[u8; 32]> {
    match fs::read(path) {
        Ok(salt) => {
            if let Ok(salt) = salt.try_into() {
                permissions::private_file(path)?;
                return Ok(salt);
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("reading the history salt"),
    }
    let mut salt = [0; 32];
    getrandom::fill(&mut salt).context("making the history salt")?;
    let directory = path.parent().context("missing state directory")?;
    permissions::private_directory(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    permissions::private_file(file.path())?;
    io::Write::write_all(&mut file, &salt)?;
    file.persist(path).context("saving the history salt")?;
    Ok(salt)
}

pub(crate) fn hub(serial: u64) -> Label {
    label("hub", serial)
}

pub(crate) fn device(ecid: u64) -> Label {
    label("device", ecid)
}

fn label(kind: &'static str, id: u64) -> Label {
    // Without a history there is nowhere to record the label.
    let salt = HISTORY.get().map_or([0; 32], |history| history.salt);
    Label::new(kind, &salt, id)
}

impl Label {
    fn new(kind: &'static str, salt: &[u8; 32], id: u64) -> Self {
        let digest = Sha256::new()
            .chain_update(salt)
            .chain_update(kind)
            .chain_update(id.to_le_bytes())
            .finalize();
        Self::from_digest(kind, [digest[0], digest[1], digest[2]])
    }
}

pub(crate) fn listed(devices: &[topology::UsbDevice]) -> Vec<UsbDevice> {
    devices
        .iter()
        .map(|device| UsbDevice {
            vendor: device.vendor_id,
            product: device.product_id,
            speed: device.speed,
            mode: device.apple.as_ref().map(|apple| apple.mode),
        })
        .collect()
}

/// Use [`history!`], which checks each value.
pub(crate) fn record(level: LogLevel, text: fmt::Arguments<'_>) {
    #[cfg(test)]
    tests::RECORDED.lock().unwrap().push(text.to_string());
    if let Some(history) = HISTORY.get() {
        history.log.lock().unwrap().record(level, text);
    }
}

/// Copy a hub's new log entries. This works with any firmware that keeps a log.
pub(crate) fn follow(hub: &Hub) {
    let Some(history) = HISTORY.get() else {
        return;
    };
    let follower = history
        .hubs
        .lock()
        .unwrap()
        .entry(hub.serial())
        .or_insert_with(|| {
            let label = Label::new("hub", &history.salt, hub.serial());
            let cursor = history.log.lock().unwrap().files.cursor(label);
            Arc::new(Mutex::new(Follower::new(label, cursor)))
        })
        .clone();
    // Hold only this hub's lock while waiting on USB.
    let mut follower = follower.lock().unwrap();
    follower.follow(
        |low| hub.log(low),
        |line| history.log.lock().unwrap().append(line),
    );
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

/// A line about what this computer saw or did. Its time is when that happened.
fn agent(at: DateTime<Utc>, level: LogLevel, text: fmt::Arguments<'_>) -> String {
    format!("{} {level:<5} agent {text}", time(at))
}

/// The wall clock has moved this far against the steady one.
const CLOCK_STEP: Duration = Duration::from_secs(1);

struct Log {
    files: Files,
    clock: (DateTime<Utc>, Instant),
    /// Set while lines can't be written.
    missing: Option<Missing>,
}

struct Missing {
    since: DateTime<Utc>,
    reason: Reason,
    /// The agent's lost events. Hub entries are read again later.
    events: u32,
}

impl Log {
    fn new(files: Files) -> Self {
        Self {
            files,
            clock: (Utc::now(), Instant::now()),
            missing: None,
        }
    }

    fn record(&mut self, level: LogLevel, text: fmt::Arguments<'_>) {
        let stored = self.append(&agent(Utc::now(), level, text));
        if let Some(missing) = self.missing.as_mut().filter(|_| !stored) {
            missing.events = missing.events.saturating_add(1);
        }
    }

    /// Return whether the line was stored.
    fn append(&mut self, line: &str) -> bool {
        let now = (Utc::now(), Instant::now());
        let (wall, steady) = std::mem::replace(&mut self.clock, now);
        let note = |text: fmt::Arguments<'_>| agent(now.0, LogLevel::Warning, text);
        let recovered = self.missing.as_ref().map(|missing| {
            note(format_args!(
                "history couldn't be written since {}, {} agent events lost: {}",
                time(missing.since),
                missing.events,
                missing.reason
            ))
        });
        let stepped = step(now.0 - wall, now.1 - steady).map(|moved| {
            note(format_args!(
                "wall clock moved {:+.3} s against the monotonic clock (sleep or clock change)",
                moved.as_seconds_f64()
            ))
        });
        let notes = [recovered, stepped].into_iter().flatten();
        let mut lines = notes.chain([line.to_owned()]);
        match lines.try_for_each(|line| self.files.append(&line)) {
            Ok(()) => self.missing = None,
            Err(error) if self.missing.is_none() => {
                log::error!("Couldn't write the history: {error}");
                self.missing = Some(Missing {
                    since: now.0,
                    reason: Reason::of(&error),
                    events: 0,
                });
            }
            Err(_) => {}
        }
        self.missing.is_none()
    }
}

fn step(wall: TimeDelta, steady: Duration) -> Option<TimeDelta> {
    let moved = wall - TimeDelta::from_std(steady).ok()?;
    (moved.abs() >= TimeDelta::from_std(CLOCK_STEP).ok()?).then_some(moved)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Every event recorded by any test.
    pub(super) static RECORDED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// The same device, person, computer and network as text can show them.
    pub(crate) const PRIVATE: [&str; 16] = [
        "001a2b3c4d5e6f70",
        "001A2B3C4D5E6F70",
        "0x1a2b3c4d5e6f70",
        "7365887390543728",
        "00008140-001A2B3C4D5E6F70",
        "0123456789abcdef",
        "1a 2b 3c 4d 5e 6f 70 81",
        "5f1c22e0b2d8a4c7c0f1ab17d7e0c4b1e2aa9d35",
        "FVFXJ0ABCDEF",
        "Robin's MacBook Air",
        "robins-macbook-air.local",
        "robin@example.com",
        "/Users/robin/Downloads",
        r"C:\Users\robin",
        "a4:83:e7:12:34:56",
        "198.51.100.20",
    ];
    /// An ECID and a hub serial that match some of [`PRIVATE`].
    pub(crate) const ECID: u64 = 0x001a_2b3c_4d5e_6f70;
    pub(crate) const HUB: u64 = 0x0123_4567_89ab_cdef;

    /// Events that mention `label`, after checking that no event or line of `text` shows
    /// anything private.
    pub(crate) fn shared(label: Label, text: &str) -> Vec<String> {
        let recorded = RECORDED.lock().unwrap().clone();
        for line in recorded.iter().map(String::as_str).chain(text.lines()) {
            for private in PRIVATE {
                assert!(!line.contains(private), "{line}");
            }
        }
        let label = Shown(&label).to_string();
        recorded
            .into_iter()
            .filter(|line| line.contains(&label))
            .collect()
    }

    #[test]
    fn private_text_is_consistent() {
        assert_eq!(format!("{ECID:016x}"), PRIVATE[0]);
        assert_eq!(format!("{ECID}"), PRIVATE[3]);
        assert_eq!(format!("{HUB:016x}"), PRIVATE[5]);
    }

    #[test]
    fn a_label_is_stable_and_differs_by_id_kind_and_computer() {
        let here = [1; 32];
        let label = |kind, salt, id| Shown(&Label::new(kind, salt, id)).to_string();
        let device = label("device", &here, 0x0012_3456_789a_bcde);
        assert_eq!(device, label("device", &here, 0x0012_3456_789a_bcde));
        assert_eq!(device.len(), "device ".len() + 6);
        let others = [
            label("device", &here, 0x0012_3456_789a_bcdf),
            label("hub", &here, 0x0012_3456_789a_bcde).replace("hub", "device"),
            label("device", &[2; 32], 0x0012_3456_789a_bcde),
        ];
        assert!(!others.contains(&device));
    }

    #[test]
    fn the_salt_is_private_and_kept() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state/history-salt");
        let made = salt(&path).unwrap();
        assert_ne!(made, [0; 32]);
        assert_eq!(salt(&path).unwrap(), made);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::write(&path, "short").unwrap();
        assert_ne!(salt(&path).unwrap(), made);
    }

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
