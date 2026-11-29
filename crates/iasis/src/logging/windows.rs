use log::{Level, Log, Metadata, Record};
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::EventLog::{
        EVENTLOG_ERROR_TYPE, EVENTLOG_INFORMATION_TYPE, EVENTLOG_WARNING_TYPE,
        RegisterEventSourceW, ReportEventW,
    },
};

use super::category;

/// The installer registers a Windows event source with a message file for plain text.
pub(super) struct System {
    source: HANDLE,
}

// SAFETY: an event source handle may be used from any thread.
unsafe impl Send for System {}
unsafe impl Sync for System {}

impl System {
    pub(super) fn new() -> Self {
        let name: Vec<u16> = "Iasis".encode_utf16().chain([0]).collect();
        Self {
            source: unsafe { RegisterEventSourceW(std::ptr::null(), name.as_ptr()) },
        }
    }
}

impl Log for System {
    fn enabled(&self, _: &Metadata) -> bool {
        !self.source.is_null()
    }

    fn log(&self, record: &Record) {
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
