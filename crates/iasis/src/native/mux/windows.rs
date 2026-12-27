//! Prefer Apple's usbmuxd. The private Windows instance uses WinUSB for devices in restore mode
//! only. Booted devices need Apple's service, which Apple Devices runs in the login session.

use std::{io, process::Command};

use restorekit::usbmuxd::{DriverBinding, MuxPort, UsbmuxdGuard, mux_port};

use super::Lease;

pub(crate) fn lease(command: &mut Command) -> io::Result<Lease> {
    let server = UsbmuxdGuard::for_worker(command, DriverBinding::External, &mut |_| {})
        .map_err(io::Error::other)?;
    Ok(Lease { server })
}

pub(crate) fn apple_devices() -> bool {
    mux_port() == MuxPort::Apple
}

/// A booted iPhone or iPad needs Apple's service: to enter recovery, to confirm it started
/// after a restore and for setup.
pub(crate) fn missing() -> Option<iasis_api::Prerequisite> {
    (!apple_devices()).then(|| iasis_api::Prerequisite {
        id: "apple-devices".into(),
        name: "Apple Devices".into(),
        url: Some("https://apps.microsoft.com/detail/9NP83LWLPZ9K".into()),
        reason: "Open Apple Devices to restore or set up an iPhone or iPad.".into(),
    })
}

/// Other restore modes can use the private mux.
pub(crate) fn missing_for(mode: crate::identity::AppleMode) -> Option<iasis_api::Prerequisite> {
    (mode == crate::identity::AppleMode::Booted)
        .then(missing)
        .flatten()
}
