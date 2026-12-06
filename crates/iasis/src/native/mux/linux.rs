//! The agent serves usbmuxd for the Apple devices on Iasis hubs while it runs and opens no
//! other device. Restore workers inherit its address.

use std::{io, process::Command};

use anyhow::Context;
use restorekit::usbmuxd::UsbmuxdGuard;

use super::Lease;

/// Hold the server for the agent's lifetime.
pub fn serve() -> anyhow::Result<UsbmuxdGuard> {
    UsbmuxdGuard::serve(crate::topology::behind_hub).context("starting usbmuxd")
}

pub(crate) fn lease(command: &mut Command) -> io::Result<Lease> {
    command.env("RESTOREKIT_SHARED_USBMUXD", std::process::id().to_string());
    Ok(Lease {})
}

pub(crate) fn missing() -> Option<iasis_api::Prerequisite> {
    None
}

pub(crate) fn missing_for(_: crate::identity::AppleMode) -> Option<iasis_api::Prerequisite> {
    None
}
