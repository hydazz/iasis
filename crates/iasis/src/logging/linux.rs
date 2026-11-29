use std::io::Write;

use log::{Level, Log, Metadata, Record};

use super::category;

/// Prefix stderr lines with syslog priority when writing to the systemd journal.
pub(super) struct System {
    journal: bool,
}

impl System {
    pub(super) fn new() -> Self {
        Self {
            journal: std::env::var_os("JOURNAL_STREAM").is_some(),
        }
    }
}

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
