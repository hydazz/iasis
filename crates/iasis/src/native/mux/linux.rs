//! The agent serves usbmuxd for the Apple devices on Iasis hubs while it runs and opens no
//! other device. Restore workers inherit it.

use std::{io, process::Command};

use anyhow::Context;

use super::Lease;

/// Hold the server for the agent's lifetime.
pub fn serve() -> anyhow::Result<restorekit::SharedUsbmuxd> {
    restorekit::serve_usbmuxd(crate::topology::behind_hub).context("starting usbmuxd")
}

pub(crate) fn lease(_: &mut Command) -> io::Result<Lease> {
    Ok(Lease {})
}

pub(crate) fn missing() -> Option<iasis_api::Prerequisite> {
    None
}

pub(crate) fn missing_for(_: crate::identity::AppleMode) -> Option<iasis_api::Prerequisite> {
    None
}
