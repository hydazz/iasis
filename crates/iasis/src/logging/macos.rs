use std::{collections::HashMap, sync::Mutex};

use log::{Level, Log, Metadata, Record};

use super::category;

pub(super) struct System {
    logs: Mutex<HashMap<String, oslog::OsLog>>,
}

impl System {
    pub(super) fn new() -> Self {
        Self {
            logs: Mutex::default(),
        }
    }
}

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
