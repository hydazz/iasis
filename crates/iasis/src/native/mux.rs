//! Use the system usbmuxd on Linux and macOS. Windows can start a private instance for a
//! restore.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(windows)]
use windows as platform;

pub(crate) use platform::{lease, missing, missing_for};

/// Probe away from client request threads. The Linux check can block for seconds.
pub(crate) fn probe() {
    #[cfg(not(target_os = "macos"))]
    platform::probe();
}

pub(crate) struct Lease {
    #[cfg(windows)]
    _server: Option<restorekit::usbmuxd::UsbmuxdGuard>,
}
