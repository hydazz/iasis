//! Diagnostic report shared by the app, CLI and agent API.

use std::fmt::{self, Write};

use anyhow::Result;
use chrono::Utc;
use iasis_api::{Diagnostics, HubView};
use iasis_protocol::Info;

use super::{time, timeline};
use crate::{describe::known, update};

pub(crate) struct HubNow {
    pub serial: u64,
    /// The computer lists the hub's management USB device.
    pub listed: bool,
    pub info: Option<Info>,
    /// What the app shows for the hub, and the hub's latest status as the computer sees it.
    pub latest: Option<(HubView, Diagnostics)>,
}

pub(crate) fn report(hubs: &[HubNow]) -> Result<String> {
    let mut report = String::new();
    head(&mut report, hubs)?;
    for line in timeline()? {
        report.push_str(&line);
        report.push('\n');
    }
    Ok(report)
}

fn head(report: &mut String, hubs: &[HubNow]) -> fmt::Result {
    writeln!(report, "{}", update::versions())?;
    writeln!(report, "{} on {}", system(), std::env::consts::ARCH)?;
    writeln!(report, "Report made {}\n", time(Utc::now()))?;
    for hub in hubs {
        describe(report, hub)?;
        report.push('\n');
    }
    Ok(())
}

fn describe(report: &mut String, hub: &HubNow) -> fmt::Result {
    writeln!(report, "Hub {:016X}", hub.serial)?;
    let latest = hub.latest.as_ref();
    let name = latest
        .map(|(_, diagnostics)| diagnostics.status.settings.name)
        .or(hub.info.map(|info| info.name));
    let name = match &name {
        Some(name) if name.as_str().is_empty() => "none",
        Some(name) => name.as_str(),
        None => "unknown",
    };
    writeln!(report, "  name: {name}")?;
    let firmware = hub.info.as_ref().map(|info| {
        let protocol = if info.protocol == iasis_protocol::VERSION {
            "compatible"
        } else {
            "incompatible"
        };
        let version = update::describe(info.firmware, &info.build);
        format!("IasisOS {version}, {protocol} protocol")
    });
    writeln!(
        report,
        "  firmware: {}, USB device {}",
        known(firmware, ""),
        if hub.listed { "listed" } else { "not listed" }
    )?;
    let Some((view, diagnostics)) = latest else {
        return writeln!(report, "  no current status");
    };
    crate::describe::hub(report, view, diagnostics)
}

#[cfg(target_os = "macos")]
fn system() -> String {
    let path = "/System/Library/CoreServices/SystemVersion.plist";
    let file = plist::Value::from_file(path).ok();
    let file = file.as_ref().and_then(plist::Value::as_dictionary);
    let get = |key| known(file.and_then(|file| file.get(key)?.as_string()), "");
    format!(
        "macOS {} ({})",
        get("ProductVersion"),
        get("ProductBuildVersion")
    )
}

#[cfg(target_os = "linux")]
fn system() -> String {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="));
    let name = name.map_or("Linux", |name| name.trim_matches(['"', '\'']));
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").ok();
    format!(
        "{name}, kernel {}",
        known(kernel.as_deref().map(str::trim), "")
    )
}

#[cfg(windows)]
fn system() -> String {
    use windows_sys::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::System::SystemInformation::OSVERSIONINFOW,
    };
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure gives its own size.
    let read = unsafe { RtlGetVersion(&mut info) } == 0;
    let version = read.then(|| {
        let (major, minor) = (info.dwMajorVersion, info.dwMinorVersion);
        format!("{major}.{minor}.{}", info.dwBuildNumber)
    });
    format!("Windows {}", known(version, ""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computers_version_is_found() {
        let system = system();
        assert!(!system.contains("unknown"), "{system}");
    }
}
