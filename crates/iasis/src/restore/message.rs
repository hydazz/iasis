//! Redact arguments in idevicerestore log messages before recording them in host history.

use std::{collections::HashSet, fmt, fs::File, io::Read, path::Path, sync::LazyLock};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::history::{REDACTED, Shareable, Token};

/// Only [`Message::new`] makes one. The worker then passes it to the agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Message(String);

impl Shareable for Message {
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Manifest keys and strings can appear in restore messages. Use the IPSW's own
/// manifest to recognise component and model names.
pub(crate) fn manifest(ipsw: &Path) -> Result<HashSet<String>> {
    let mut archive = zip::ZipArchive::new(File::open(ipsw)?)?;
    let mut bytes = Vec::new();
    archive
        .by_name("BuildManifest.plist")?
        .read_to_end(&mut bytes)?;
    let mut text = HashSet::new();
    collect(&plist::from_bytes(&bytes)?, &mut text);
    Ok(text)
}

fn collect(value: &plist::Value, text: &mut HashSet<String>) {
    match value {
        plist::Value::Array(values) => values.iter().for_each(|value| collect(value, text)),
        plist::Value::Dictionary(values) => {
            for (key, value) in values {
                text.insert(key.clone());
                collect(value, text);
            }
        }
        plist::Value::String(value) => {
            text.insert(value.clone());
        }
        _ => {}
    }
}

/// idevicerestore's fixed values, including its names for a device's mode.
const WORDS: [&str; 9] = [
    "Unknown", "WTF", "DFU", "Port DFU", "Recovery", "Restore", "Normal", "true", "false",
];

/// What libirecovery and the operating system call their errors.
static ERRORS: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let usb = (-32..=0).map(|code| {
        // SAFETY: it returns static text for every code.
        let text = unsafe { std::ffi::CStr::from_ptr(restorekit_sys::irecv_strerror(code)) };
        text.to_string_lossy().into_owned()
    });
    let os = (1..=150).filter_map(|code| {
        let text = std::io::Error::from_raw_os_error(code).to_string();
        Some(
            text.strip_suffix(&format!(" (os error {code})"))?
                .to_owned(),
        )
    });
    usb.chain(os).collect()
});

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// At most 32 bits, so it can't be an ECID.
    Integer,
    Text,
    Other,
}

enum Part {
    Fixed(String),
    Value(Kind),
}

/// Split a printf format into fixed text and values.
fn parse(format: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut fixed = String::new();
    let mut rest = format;
    while let Some((before, after)) = rest.split_once('%') {
        fixed += before;
        if let Some(after) = after.strip_prefix('%') {
            fixed.push('%');
            rest = after;
            continue;
        }
        let after = after.trim_start_matches(|c: char| "-+ #0.*".contains(c) || c.is_ascii_digit());
        let length = after.len()
            - after
                .trim_start_matches(['h', 'l', 'j', 'z', 't', 'L'])
                .len();
        let (length, after) = after.split_at(length);
        let mut characters = after.chars();
        let kind = match (characters.next(), length) {
            (Some('d' | 'i' | 'u' | 'x' | 'X'), "" | "h" | "hh") => Kind::Integer,
            (Some('s'), "") => Kind::Text,
            _ => Kind::Other,
        };
        rest = characters.as_str();
        parts.push(Part::Fixed(std::mem::take(&mut fixed)));
        parts.push(Part::Value(kind));
    }
    parts.push(Part::Fixed(fixed + rest));
    parts
}

/// Split a value from the rest of its line. `None` if it's unclear where the value ends.
fn take<'a>(kind: Kind, rest: &'a str, next: &str) -> Option<(&'a str, &'a str)> {
    if kind == Kind::Integer {
        let value = rest.trim_start_matches(' ');
        let end = value.find(|c: char| !c.is_ascii_hexdigit() && !"+-x".contains(c));
        return Some(value.split_at(end.unwrap_or(value.len())));
    }
    if next.is_empty() {
        return Some((rest, ""));
    }
    let mut ends = rest.match_indices(next);
    let (end, _) = ends.next()?;
    // The value could hold this text too.
    ends.next().is_none().then(|| rest.split_at(end))
}

fn integer(value: &str) -> bool {
    let hex = value.trim_start_matches("0x");
    let number = value.parse().or_else(|_| i64::from_str_radix(hex, 16));
    number.is_ok_and(|number| (i32::MIN.into()..=u32::MAX.into()).contains(&number))
}

/// Text that isn't about one device, or that parses as a version, build or model.
fn shareable(value: &str, manifest: &HashSet<String>) -> bool {
    let tokens = [Token::version, Token::build, Token::model];
    manifest.contains(value)
        || WORDS.contains(&value)
        || ERRORS.contains(value)
        || tokens.iter().any(|token| token(value).is_some())
}

impl Message {
    /// `None` if the format has no words, since its values would be all it says.
    pub(crate) fn new(format: &str, line: &str, manifest: &HashSet<String>) -> Option<Self> {
        let parts = parse(format);
        let fixed = |index| match parts.get(index) {
            Some(Part::Fixed(text)) => text.as_str(),
            _ => "",
        };
        let letters = |text: &str| text.contains(|c: char| c.is_ascii_alphabetic());
        if !(0..parts.len()).any(|index| letters(fixed(index))) {
            return None;
        }
        let mut shown = String::new();
        let mut rest = Some(line);
        for (index, part) in parts.iter().enumerate() {
            let kind = match part {
                Part::Fixed(text) => {
                    shown += text;
                    rest = rest.and_then(|rest| rest.strip_prefix(text.as_str()));
                    continue;
                }
                Part::Value(kind) => *kind,
            };
            // Two values with nothing between them can't be told apart.
            let next = fixed(index + 1);
            let last = index + 2 >= parts.len();
            let taken = rest
                .filter(|_| kind == Kind::Integer || !next.is_empty() || last)
                .and_then(|rest| take(kind, rest, next));
            rest = taken.map(|(_, rest)| rest);
            let value = taken.map(|(value, _)| value).filter(|value| match kind {
                Kind::Integer => integer(value),
                Kind::Text => {
                    // Formats that start with a value and a colon start with a function name.
                    let function = shown.is_empty() && next.starts_with(':');
                    shareable(value, manifest) || function && Token::symbol(value).is_some()
                }
                // A size can be 64-bit, like an ECID.
                Kind::Other => {
                    next.starts_with(" bytes") && value.bytes().all(|byte| byte.is_ascii_digit())
                }
            });
            shown += value.unwrap_or(REDACTED);
        }
        Some(Self(shown))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{Shown, tests::PRIVATE};

    fn shown(format: &str, line: &str) -> Option<String> {
        let manifest = [
            "RestoreRamDisk",
            "Ap,RestoreTMU",
            "Customer Erase Install (IPSW)",
        ];
        let manifest = manifest.map(String::from).into();
        Message::new(format, line, &manifest).map(|message| Shown(&message).to_string())
    }

    #[test]
    fn a_message_keeps_its_words_numbers_and_known_names() {
        for (format, line) in [
            (
                "Unable to send %s component: %s",
                "Unable to send RestoreRamDisk component: Broken pipe",
            ),
            (
                "%s: Unable to send data to ASR (%d of %u)",
                "asr_send_payload: Unable to send data to ASR (-256 of 4096)",
            ),
            (
                "Unexpected tag 0x%08x, expected 0x%08x",
                "Unexpected tag 0x0000001f, expected 0xdeadbeef",
            ),
            ("Sent 100%% of %s", "Sent 100% of Ap,RestoreTMU"),
            (
                "Sending %s (%zu bytes)...",
                "Sending RestoreRamDisk (12345678901 bytes)...",
            ),
            ("Found device in %s mode", "Found device in Port DFU mode"),
            (
                "Identified device as %s, build %s of %s",
                "Identified device as iPhone14,6, build 24B156 of 27.2.1",
            ),
            ("Variant: %s", "Variant: Customer Erase Install (IPSW)"),
            ("Unable to restore device", "Unable to restore device"),
        ] {
            assert_eq!(shown(format, line).as_deref(), Some(line));
        }
        #[cfg(unix)]
        assert_eq!(
            shown(
                "Unable to open %s: %s",
                "Unable to open /Users/robin: Permission denied"
            ),
            Some("Unable to open <redacted>: Permission denied".into())
        );
    }

    #[test]
    fn a_value_that_could_identify_something_is_left_out() {
        for private in PRIVATE {
            for (format, line) in [
                ("Device ECID: %s", format!("Device ECID: {private}")),
                ("%s", private.into()),
                ("%s: failed (%d)", format!("{private}: failed (5)")),
                (
                    "Found %s in %s mode",
                    format!("Found {private} in {private} mode"),
                ),
                // Not the line this format makes.
                ("Failed with %d", format!("Failed with {private}")),
                ("Found device %d", format!("Lost {private}")),
                ("Device %s%d", format!("Device {private}{private}")),
            ] {
                let text = shown(format, &line).unwrap_or_default();
                assert!(!text.contains(private), "{text}");
            }
        }
        // ECIDs are 64-bit, and a list of hex pairs could be a nonce.
        for (format, line) in [
            ("ECID: %llu", "ECID: 7365887390543728"),
            ("ECID: %lu", "ECID: 12345"),
            ("ECID: %016llx", "ECID: 001a2b3c4d5e6f70"),
            ("ECID: %u", "ECID: 7365887390543728"),
            ("%02x ", "a4 "),
        ] {
            assert!(shown(format, line).is_none_or(|text| text == "ECID: <redacted>"));
        }
        // The text after a value appears twice, so it's unclear where the value ends.
        assert_eq!(
            shown("Failed %s (%d)", "Failed a (1) b (2)").as_deref(),
            Some("Failed <redacted> (<redacted>)")
        );
    }
}
