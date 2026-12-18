//! macOS supplies its own usbmuxd. On Linux the agent serves one for the devices on its hubs.
//! Windows uses Apple's, or starts a private instance for a restore.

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

#[cfg(target_os = "linux")]
pub use linux::serve;
pub(crate) use platform::{lease, missing, missing_for};

/// Probe away from client request threads.
pub(crate) fn probe() {
    #[cfg(windows)]
    platform::probe();
}

pub(crate) struct Lease {
    #[cfg(windows)]
    server: Option<restorekit::usbmuxd::UsbmuxdGuard>,
}

impl Lease {
    /// Apple's Windows listener needs no embedded server guard.
    pub(crate) fn uses_apple_devices(&self) -> bool {
        #[cfg(windows)]
        {
            self.server.is_none()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}
