//! The hub log is a ring of text entries. Hosts read it by position, so reading never
//! changes it.

use core::fmt::{self, Write};

use iasis_protocol::{LOG_ENTRY_MAX, LogHeader, LogLevel};

/// The low 16 bits of a position are its index.
const BYTES: usize = 1 << 16;
/// Leaves every position in the ring, including its end, with different low 16 bits.
const HELD: u64 = BYTES as u64 - 1;

pub struct Ring {
    bytes: [u8; BYTES],
    oldest: u64,
    end: u64,
}

impl Ring {
    pub const fn new() -> Self {
        Self {
            bytes: [0; BYTES],
            oldest: 0,
            end: 0,
        }
    }

    /// Add an entry that ends in a newline, dropping whole entries to fit it.
    pub fn push(&mut self, entry: &[u8]) {
        let end = self.end + entry.len() as u64;
        while end - self.oldest > HELD {
            while self.bytes[index(self.oldest)] != b'\n' {
                self.oldest += 1;
            }
            self.oldest += 1;
        }
        let at = index(self.end);
        let (first, rest) = entry.split_at(entry.len().min(BYTES - at));
        self.bytes[at..at + first.len()].copy_from_slice(first);
        self.bytes[..rest.len()].copy_from_slice(rest);
        self.end = end;
    }

    /// An empty payload means the reader caught up. Reject buffers too small for the
    /// header and the longest entry, even if the ring is empty.
    pub fn reply<'a>(
        &self,
        boot: u32,
        uptime_us: u64,
        low: u16,
        reply: &'a mut [u8],
    ) -> Option<&'a [u8]> {
        let (header, entries) = reply.split_at_mut_checked(LogHeader::BYTES)?;
        if entries.len() < LOG_ENTRY_MAX {
            return None;
        }
        let (start, length) = self.read(low, entries);
        header.copy_from_slice(
            &LogHeader {
                boot,
                oldest: self.oldest,
                start,
                uptime_us,
            }
            .encode(),
        );
        Some(&reply[..LogHeader::BYTES + length])
    }

    /// Copy whole entries from the position with these low 16 bits, or from the oldest entry
    /// if the ring doesn't hold it. Return where the copy starts and its length.
    fn read(&self, low: u16, out: &mut [u8]) -> (u64, usize) {
        let behind = u64::from((self.end as u16).wrapping_sub(low));
        let start = self
            .end
            .checked_sub(behind)
            .filter(|start| *start >= self.oldest)
            .unwrap_or(self.oldest);
        let length = out.len().min((self.end - start) as usize);
        let at = index(start);
        let first = length.min(BYTES - at);
        out[..first].copy_from_slice(&self.bytes[at..at + first]);
        out[first..length].copy_from_slice(&self.bytes[..length - first]);
        let whole = out[..length].iter().rposition(|byte| *byte == b'\n');
        (start, whole.map_or(0, |newline| newline + 1))
    }
}

impl Default for Ring {
    fn default() -> Self {
        Self::new()
    }
}

fn index(position: u64) -> usize {
    usize::from(position as u16)
}

const CUT: &[u8] = b"...";

/// An entry being written. Text that doesn't fit ends in an ellipsis.
pub struct Entry {
    bytes: [u8; LOG_ENTRY_MAX],
    length: usize,
    cut: bool,
}

impl Entry {
    pub fn new(uptime_us: u64, level: LogLevel) -> Self {
        let mut entry = Self {
            bytes: [0; LOG_ENTRY_MAX],
            length: 0,
            cut: false,
        };
        let _ = write!(entry, "{uptime_us} {} ", level.letter());
        entry
    }

    pub fn finish(&mut self) -> &[u8] {
        if self.cut {
            self.bytes[self.length - CUT.len()..self.length].copy_from_slice(CUT);
        }
        self.bytes[self.length] = b'\n';
        &self.bytes[..=self.length]
    }
}

impl Write for Entry {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        // Leave room for the newline.
        let left = LOG_ENTRY_MAX - 1 - self.length;
        self.cut |= text.len() > left;
        for byte in text.bytes().take(left) {
            self.bytes[self.length] = match byte {
                b' '..=b'~' => byte,
                _ => b'?',
            };
            self.length += 1;
        }
        Ok(())
    }
}

/// Strip the build directory from source paths before logging a panic.
pub fn source(path: &str) -> &str {
    let mut folder = None;
    let (mut before, mut start) = (0, 0);
    for part in path.split(['/', '\\']) {
        if part == "src" {
            folder = Some(before);
        }
        before = start;
        start += part.len() + 1;
    }
    &path[folder.unwrap_or(before)..]
}

/// Each port has its own allowance so a noisy port cannot use the other ports' allowances.
#[derive(Clone, Copy)]
pub struct Allowance {
    left: u64,
    earned_us: u64,
    dropped: u32,
}

impl Allowance {
    /// Covers an attachment through PD negotiation and Apple's debug messages.
    const BURST: u64 = 128;
    const EARN_US: u64 = 62_500;

    pub const FULL: Self = Self {
        left: Self::BURST,
        earned_us: 0,
        dropped: 0,
    };

    fn earn(&mut self, now_us: u64) {
        let earned = now_us.saturating_sub(self.earned_us) / Self::EARN_US;
        self.left = (self.left + earned).min(Self::BURST);
        self.earned_us += earned * Self::EARN_US;
    }

    /// Use one entry. Errors don't need one.
    pub fn take(&mut self, now_us: u64, level: LogLevel) -> bool {
        self.earn(now_us);
        if level == LogLevel::Error {
            return true;
        }
        if self.left == 0 {
            self.dropped = self.dropped.saturating_add(1);
            return false;
        }
        self.left -= 1;
        true
    }

    /// Take the number of entries dropped, once there's room for one that reports it.
    pub fn dropped(&mut self, now_us: u64) -> Option<u32> {
        self.earn(now_us);
        if self.dropped == 0 || self.left == 0 {
            return None;
        }
        self.left -= 1;
        Some(core::mem::take(&mut self.dropped))
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use std::{format, string::String, vec, vec::Vec};

    fn pushed(ring: &mut Ring, text: &str) {
        ring.push(format!("{text}\n").as_bytes());
    }

    fn read(ring: &Ring, from: u64, size: usize) -> (u64, String) {
        let mut out = vec![0; size];
        let (start, length) = ring.read(from as u16, &mut out);
        out.truncate(length);
        (start, String::from_utf8(out).unwrap())
    }

    #[test]
    fn a_read_can_be_repeated_and_continues_where_it_ended() {
        let mut ring = Ring::new();
        for text in ["one", "two", "three"] {
            pushed(&mut ring, text);
        }
        assert_eq!(read(&ring, 0, 100), (0, "one\ntwo\nthree\n".into()));
        assert_eq!(read(&ring, 0, 100), (0, "one\ntwo\nthree\n".into()));
        // A reply holds whole entries.
        assert_eq!(read(&ring, 0, 9), (0, "one\ntwo\n".into()));
        assert_eq!(read(&ring, 8, 9), (8, "three\n".into()));
        assert_eq!(read(&ring, 14, 9), (14, "".into()));
        pushed(&mut ring, "four");
        assert_eq!(read(&ring, 14, 9), (14, "four\n".into()));
    }

    #[test]
    fn a_reply_needs_room_for_its_header_and_the_longest_entry() {
        let mut ring = Ring::new();
        pushed(&mut ring, "one");
        let mut reply = [0; LogHeader::BYTES + LOG_ENTRY_MAX];
        let short = reply.len() - 1;
        assert!(ring.reply(7, 9, 0, &mut reply[..short]).is_none());
        let whole = ring.reply(7, 9, 0, &mut reply).unwrap();
        let (header, entries) = LogHeader::decode(whole).unwrap();
        assert_eq!((header.boot, header.oldest, header.start), (7, 0, 0));
        assert_eq!((header.uptime_us, entries), (9, &b"one\n"[..]));
    }

    #[test]
    fn the_ring_drops_whole_entries_and_reports_where_it_starts() {
        let mut ring = Ring::new();
        let mut starts = Vec::new();
        let mut end = 0u64;
        for number in 0..20_000 {
            let text = format!("entry {number} {}", "x".repeat(number % 37));
            starts.push(end);
            end += text.len() as u64 + 1;
            pushed(&mut ring, &text);
            assert!(end - ring.oldest <= HELD);
        }
        let oldest = ring.oldest;
        let first = starts.binary_search(&oldest).expect("an entry starts here");
        assert!(end - oldest > HELD - 64);

        // Every position in the ring, including its end, reads back from itself.
        for position in [&starts[first..], &[end]].concat() {
            assert_eq!(read(&ring, position, 64).0, position);
        }
        // A lost position reads from the oldest entry, or from one that shares its low 16
        // bits. Either way the reply doesn't start where the reader asked.
        for &lost in &starts[..first] {
            assert_ne!(read(&ring, lost, 64).0, lost);
        }
        assert_eq!(read(&ring, oldest - 1, 64).0, oldest);

        let mut next = oldest;
        let mut number = first;
        while next != end {
            let (start, text) = read(&ring, next, 1380);
            assert_eq!(start, next);
            for line in text.lines() {
                assert!(line.starts_with(&format!("entry {number} ")));
                number += 1;
            }
            next += text.len() as u64;
        }
        assert_eq!(number, 20_000);
    }

    #[test]
    fn an_entry_stays_on_one_printable_line_and_shows_where_it_was_cut() {
        let mut entry = Entry::new(u64::MAX, LogLevel::Warning);
        write!(entry, "port 1\n9 E forged \u{e9}").unwrap();
        assert_eq!(
            entry.finish(),
            b"18446744073709551615 W port 1?9 E forged ??\n"
        );
        let mut entry = Entry::new(1, LogLevel::Info);
        let room = LOG_ENTRY_MAX - 1 - "1 I ".len();
        write!(entry, "{}", "x".repeat(room)).unwrap();
        assert!(entry.finish().ends_with(b"xx\n"));
        write!(entry, "y").unwrap();
        assert_eq!(entry.finish().len(), LOG_ENTRY_MAX);
        assert!(entry.finish().ends_with(b"x...\n"));
    }

    #[test]
    fn a_source_file_leaves_out_the_path_to_its_crate() {
        for (path, kept) in [
            ("crates/firmware/src/ports.rs", "firmware/src/ports.rs"),
            (
                "/Users/someone/.cargo/registry/src/index.crates.io-1949cf/embassy-rp-0.10.0/src/pio/mod.rs",
                "embassy-rp-0.10.0/src/pio/mod.rs",
            ),
            (
                "/rustc/20ddd017/library/core/src/option.rs",
                "core/src/option.rs",
            ),
            (
                r"C:\Users\someone\iasis\crates\pd\src\power.rs",
                r"pd\src\power.rs",
            ),
            ("/Users/someone/target/out/config.rs", "config.rs"),
            ("src/main.rs", "src/main.rs"),
            ("main.rs", "main.rs"),
            ("", ""),
        ] {
            assert_eq!(source(path), kept);
        }
    }

    #[test]
    fn a_noisy_port_is_limited_and_its_drops_are_counted() {
        let mut port = Allowance::FULL;
        let kept = |port: &mut Allowance, from: u64, count: u64| {
            (0..count)
                .filter(|i| port.take(from + i, LogLevel::Info))
                .count()
        };
        assert_eq!(kept(&mut port, 1000, 500), 128);
        assert_eq!(port.dropped(2000), None);
        assert!(port.take(2000, LogLevel::Error));
        // It earns 16 entries a second. One reports the drops.
        assert_eq!(port.dropped(1_000_000), Some(372));
        assert_eq!(port.dropped(1_000_000), None);
        assert_eq!(kept(&mut port, 1_000_000, 500), 15);
        assert_eq!(kept(&mut port, 3_600_000_000, 500), 128);
    }
}
