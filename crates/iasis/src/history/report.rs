//! Diagnostic report shared by the app, CLI and agent API.

use std::fmt::{self, Write};

use anyhow::Result;
use chrono::Utc;
use iasis_api::{Diagnostics, HubView, State};
use iasis_protocol::Info;

use super::{time, timeline};
use crate::{
    text::{self, Context, Details, Section},
    update,
};

pub(crate) struct HubNow {
    pub serial: u64,
    /// The computer lists the hub's management USB device.
    pub listed: bool,
    pub info: Option<Info>,
    /// What the app shows for the hub, and the hub's latest status as the computer sees it.
    pub latest: Option<(HubView, Diagnostics)>,
}

pub(crate) fn report(state: &State, hubs: &[HubNow]) -> Result<String> {
    let mut report = String::new();
    head(&mut report, state, hubs)?;
    for line in timeline()? {
        report.push_str(&line);
        report.push('\n');
    }
    Ok(report)
}

fn head(report: &mut String, state: &State, hubs: &[HubNow]) -> fmt::Result {
    writeln!(report, "{}", update::versions())?;
    writeln!(report, "{} on {}", system(), std::env::consts::ARCH)?;
    writeln!(report, "Report made {}\n", time(Utc::now()))?;
    let cx = Context {
        state,
        now: Utc::now(),
    };
    for hub in hubs {
        let sections = match &hub.latest {
            // The same text as `iasis hub show -v`.
            Some((view, diagnostics)) => text::hub_verbose(cx, view, diagnostics),
            None => vec![unread(hub)],
        };
        writeln!(report, "{}", text::render(&sections))?;
    }
    Ok(())
}

/// A hub the agent can't read, with what it knows from the hub's USB device.
fn unread(hub: &HubNow) -> Section {
    let mut details = Details::default();
    let name = hub.info.map(|info| info.name);
    details.add_some("Name", name.as_ref().map(|name| name.as_str().to_owned()));
    details.add_some(
        "IasisOS",
        hub.info
            .map(|info| update::describe(info.firmware, &info.build)),
    );
    details.add_some(
        "Protocol",
        hub.info.map(|info| {
            if info.protocol == iasis_protocol::VERSION {
                "Compatible"
            } else {
                "Incompatible"
            }
        }),
    );
    details.add(
        "USB device",
        if hub.listed { "Listed" } else { "Not listed" },
    );
    details.add("Status", "Unavailable");
    Section {
        heading: format!("{:016X}", hub.serial),
        details,
    }
}

fn known(value: Option<String>) -> String {
    value.unwrap_or_else(|| "unknown".into())
}

#[cfg(target_os = "macos")]
fn system() -> String {
    let path = "/System/Library/CoreServices/SystemVersion.plist";
    let file = plist::Value::from_file(path).ok();
    let file = file.as_ref().and_then(plist::Value::as_dictionary);
    let get = |key: &str| known(file.and_then(|file| Some(file.get(key)?.as_string()?.to_owned())));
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
        known(kernel.as_deref().map(|kernel| kernel.trim().to_owned()))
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
    format!("Windows {}", known(version))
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
