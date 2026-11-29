//! System logging for the agent and its helpers. Workers reserve stdout for records and send
//! diagnostic text to the agent on stderr.

#[cfg(target_os = "linux")]
#[path = "logging/linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "logging/macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "logging/windows.rs"]
mod platform;

use std::io::Write;

use log::{Level, LevelFilter, Log, Metadata, Record};

use platform::System;

pub fn system() {
    install(Box::new(System::new()));
}

pub fn terminal() {
    install(Box::new(Terminal));
}

fn install(logger: Box<dyn Log>) {
    if log::set_boxed_logger(Box::new(Kept(logger))).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
}

struct Kept(Box<dyn Log>);

impl Log for Kept {
    fn enabled(&self, metadata: &Metadata) -> bool {
        let floor = if metadata.target().starts_with("iasis") {
            Level::Info
        } else {
            Level::Warn
        };
        metadata.level() <= floor && self.0.enabled(metadata)
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            self.0.log(record);
        }
    }

    fn flush(&self) {
        self.0.flush();
    }
}

const ERROR: &str = "error: ";
const WARNING: &str = "warning: ";

fn line(level: Level, text: &std::fmt::Arguments) -> String {
    match level {
        Level::Error => format!("{ERROR}{text}\n"),
        Level::Warn => format!("{WARNING}{text}\n"),
        _ => format!("{text}\n"),
    }
}

/// Decode a child process's log line. Unprefixed output from native libraries defaults to
/// info.
pub(crate) fn read(line: &str) -> (Level, &str) {
    if let Some(text) = line.strip_prefix(ERROR) {
        (Level::Error, text)
    } else if let Some(text) = line.strip_prefix(WARNING) {
        (Level::Warn, text)
    } else {
        (Level::Info, line)
    }
}

fn category<'a>(record: &Record<'a>) -> &'a str {
    let target = record.target();
    target
        .strip_prefix("iasis::")
        .unwrap_or_else(|| target.split("::").next().unwrap_or(target))
}

struct Terminal;

impl Log for Terminal {
    fn enabled(&self, _: &Metadata) -> bool {
        true
    }

    fn log(&self, record: &Record) {
        let line = line(record.level(), record.args());
        let _ = std::io::stderr().lock().write_all(line.as_bytes());
    }

    fn flush(&self) {}
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct Seen(Mutex<Vec<String>>);

    impl Log for Seen {
        fn enabled(&self, _: &Metadata) -> bool {
            true
        }

        fn log(&self, record: &Record) {
            let seen = format!("{} {} {}", record.level(), record.target(), record.args());
            self.0.lock().unwrap().push(seen);
        }

        fn flush(&self) {}
    }

    #[test]
    fn the_host_keeps_its_own_info_and_other_crates_warnings() {
        let seen = std::sync::Arc::new(Seen::default());
        let kept = Kept(Box::new(seen.clone()));
        for (level, target) in [
            (Level::Info, "iasis::restore"),
            (Level::Info, "iasisd"),
            (Level::Debug, "iasis::agent"),
            (Level::Info, "nusb::platform::macos_iokit"),
            (Level::Warn, "nusb::platform::macos_iokit"),
            (Level::Error, "restorekit::usbmuxd"),
        ] {
            kept.log(
                &Record::builder()
                    .level(level)
                    .target(target)
                    .args(format_args!("message"))
                    .build(),
            );
        }
        assert_eq!(
            *seen.0.lock().unwrap(),
            [
                "INFO iasis::restore message",
                "INFO iasisd message",
                "WARN nusb::platform::macos_iokit message",
                "ERROR restorekit::usbmuxd message",
            ]
        );
    }

    #[test]
    fn a_line_reads_back_at_its_level() {
        for level in [Level::Error, Level::Warn, Level::Info] {
            let written = line(level, &format_args!("Could not read data (-256)."));
            assert_eq!(
                read(written.trim_end()),
                (level, "Could not read data (-256).")
            );
        }
        assert_eq!(read("libusb: printed"), (Level::Info, "libusb: printed"));
    }
}
