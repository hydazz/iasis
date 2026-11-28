//! System logging for the agent and its helpers. Workers reserve stdout for records and send
//! diagnostic text to the agent on stderr.

use std::io::Write;

use log::{Level, LevelFilter, Log, Metadata, Record};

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

#[cfg(target_os = "macos")]
struct System {
    logs: std::sync::Mutex<std::collections::HashMap<String, oslog::OsLog>>,
}

#[cfg(target_os = "macos")]
impl System {
    fn new() -> Self {
        Self {
            logs: std::sync::Mutex::default(),
        }
    }
}

#[cfg(target_os = "macos")]
impl Log for System {
    fn enabled(&self, _: &Metadata) -> bool {
        true
    }

    /// Use the default unified-log level for info messages so they persist to disk.
    fn log(&self, record: &Record) {
        let level = match record.level() {
            Level::Error | Level::Warn => oslog::Level::Error,
            Level::Info => oslog::Level::Default,
            Level::Debug => oslog::Level::Info,
            Level::Trace => oslog::Level::Debug,
        };
        let category = category(record);
        let mut logs = self.logs.lock().unwrap();
        logs.entry(category.to_owned())
            .or_insert_with(|| oslog::OsLog::new("com.hydaz.Iasis", category))
            .with_level(level, &record.args().to_string());
    }

    fn flush(&self) {}
}

/// Prefix stderr lines with syslog priority when writing to the systemd journal.
#[cfg(target_os = "linux")]
struct System {
    journal: bool,
}

#[cfg(target_os = "linux")]
impl System {
    fn new() -> Self {
        Self {
            journal: std::env::var_os("JOURNAL_STREAM").is_some(),
        }
    }
}

#[cfg(target_os = "linux")]
impl Log for System {
    fn enabled(&self, _: &Metadata) -> bool {
        true
    }

    fn log(&self, record: &Record) {
        let priority = match record.level() {
            Level::Error => 3,
            Level::Warn => 4,
            Level::Info => 6,
            Level::Debug | Level::Trace => 7,
        };
        let prefix = if self.journal {
            format!("<{priority}>")
        } else {
            String::new()
        };
        let line = format!("{prefix}{}: {}\n", category(record), record.args());
        let _ = std::io::stderr().lock().write_all(line.as_bytes());
    }

    fn flush(&self) {}
}

/// The installer registers a Windows event source with a message file for plain text.
#[cfg(windows)]
struct System {
    source: windows_sys::Win32::Foundation::HANDLE,
}

// SAFETY: an event source handle may be used from any thread.
#[cfg(windows)]
unsafe impl Send for System {}
#[cfg(windows)]
unsafe impl Sync for System {}

#[cfg(windows)]
impl System {
    fn new() -> Self {
        let name: Vec<u16> = "Iasis".encode_utf16().chain([0]).collect();
        Self {
            source: unsafe {
                windows_sys::Win32::System::EventLog::RegisterEventSourceW(
                    std::ptr::null(),
                    name.as_ptr(),
                )
            },
        }
    }
}

#[cfg(windows)]
impl Log for System {
    fn enabled(&self, _: &Metadata) -> bool {
        !self.source.is_null()
    }

    fn log(&self, record: &Record) {
        use windows_sys::Win32::System::EventLog::{
            EVENTLOG_ERROR_TYPE, EVENTLOG_INFORMATION_TYPE, EVENTLOG_WARNING_TYPE, ReportEventW,
        };
        if self.source.is_null() {
            return;
        }
        let kind = match record.level() {
            Level::Error => EVENTLOG_ERROR_TYPE,
            Level::Warn => EVENTLOG_WARNING_TYPE,
            _ => EVENTLOG_INFORMATION_TYPE,
        };
        let text: Vec<u16> = format!("{}: {}", category(record), record.args())
            .encode_utf16()
            .chain([0])
            .collect();
        let strings = [text.as_ptr()];
        unsafe {
            ReportEventW(
                self.source,
                kind,
                0,
                0,
                std::ptr::null_mut(),
                1,
                0,
                strings.as_ptr(),
                std::ptr::null(),
            );
        }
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
