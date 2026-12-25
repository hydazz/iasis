//! Diagnostic reports include firmware messages verbatim. Keep ECIDs, hub names
//! and vendor payloads out of this log.

use core::{
    fmt::{self, Write},
    sync::atomic::{AtomicU32, Ordering},
};

use embassy_rp::clocks::RoscRng;
use embassy_sync::blocking_mutex::PanicMutex;
use embassy_time::Instant;
use iasis_firmware::history::{Allowance, Entry, Ring};
use iasis_protocol::{LogLevel, PORT_COUNT};

static BOOT: AtomicU32 = AtomicU32::new(0);
static RING: PanicMutex<Ring> = PanicMutex::new(Ring::new());
/// The allowance for entries that aren't about a port.
pub const HUB: usize = PORT_COUNT;
static ALLOWANCES: PanicMutex<[Allowance; PORT_COUNT + 1]> =
    PanicMutex::new([Allowance::FULL; PORT_COUNT + 1]);

/// Entries with a port use its allowance. Others use the hub's.
macro_rules! log {
    ($level:ident, port $index:expr, $($text:tt)+) => {
        $crate::log::write(
            iasis_protocol::LogLevel::$level,
            $index,
            format_args!($($text)+),
        )
    };
    ($level:ident, $($text:tt)+) => {
        $crate::log::write(
            iasis_protocol::LogLevel::$level,
            $crate::log::HUB,
            format_args!($($text)+),
        )
    };
}
pub(crate) use log;

pub fn start() {
    BOOT.store(RoscRng.next_u32(), Ordering::Relaxed);
}

/// The random ID of this run.
pub fn boot() -> u32 {
    BOOT.load(Ordering::Relaxed)
}

/// Add an entry about the port with this index, or about the hub for [`HUB`].
pub fn write(level: LogLevel, index: usize, text: fmt::Arguments<'_>) {
    let now = Instant::now().as_micros();
    if ALLOWANCES.lock(|all| all[index].take(now, level)) {
        push(now, level, index, text);
    }
}

/// Add a line of a voltage capture. Captures are already limited, so they don't use an
/// allowance.
pub fn capture(index: usize, text: fmt::Arguments<'_>) {
    push(Instant::now().as_micros(), LogLevel::Info, index, text);
}

fn push(now: u64, level: LogLevel, index: usize, text: fmt::Arguments<'_>) {
    let mut entry = Entry::new(now, level);
    if index != HUB {
        let _ = write!(entry, "port {}: ", index + 1);
    }
    let _ = entry.write_fmt(text);
    RING.lock(|ring| ring.push(entry.finish()));
}

pub fn report_drops() {
    for index in 0..=HUB {
        let now = Instant::now().as_micros();
        if let Some(count) = ALLOWANCES.lock(|all| all[index].dropped(now)) {
            let text = format_args!("log rate limit dropped {count} entries");
            push(now, LogLevel::Warning, index, text);
        }
    }
}

/// Fill a reply to [`iasis_protocol::GET_LOG`].
pub fn reply(low: u16, reply: &mut [u8]) -> Option<&[u8]> {
    let uptime_us = Instant::now().as_micros();
    RING.lock(|ring| ring.reply(boot(), uptime_us, low, reply))
}
