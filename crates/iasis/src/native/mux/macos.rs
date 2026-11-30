//! macOS supplies its own usbmuxd.

use std::{io, process::Command};

use super::Lease;

pub(crate) fn lease(_: &mut Command) -> io::Result<Lease> {
    Ok(Lease {})
}

pub(crate) fn missing() -> Option<iasis_api::Prerequisite> {
    None
}

/// macOS provides usbmuxd as a system service.
pub(crate) fn state(_missing: bool) -> Option<&'static str> {
    None
}

pub(crate) fn missing_for(_: crate::identity::AppleMode) -> Option<iasis_api::Prerequisite> {
    None
}
