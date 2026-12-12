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
    writeln!(report, "Hub {:016x}", hub.serial)?;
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
    use crate::topology::Snapshot;
    use crate::{
        history::tests::{ECID, HUB},
        identity::AppleDevice,
        topology::{Attachment, Speed},
    };
    use iasis_api::SystemVersion;
    use iasis_protocol::{
        Build, DebugActions, FaultContract, FaultSample, HostSession, HubName, Orientation,
        PortError, PortState, Settings, Status, Supply,
    };

    fn hub() -> HubNow {
        let name = HubName::new("Bench").unwrap();
        let mut status = Status {
            uptime_ms: 5_000,
            thermistor_ratio_ppm: [Some(500_000), None],
            rp_die_mc: Some(27_500),
            settings: Settings {
                name,
                brightness: 50,
            },
            host: Some(HostSession {
                id: 7,
                restore_ready: true,
                internet_sharing: true,
                restore_remaining_secs: None,
            }),
            ..Status::default()
        };
        let port = &mut status.ports[2];
        port.state = PortState::Contract;
        port.generation = 17;
        port.orientation = Some(Orientation::Cc2);
        port.contract_mv = 20_000;
        port.contract_ma = 3_250;
        port.supply = Supply::Brick;
        port.vbus_mv = Some(20_010);
        port.error = Some(PortError::Voltage);
        port.fault_sample = Some(FaultSample {
            uptime_ms: 4_500,
            state: PortState::Contract,
            contract: Some(FaultContract {
                millivolts: 20_000,
                operating_ma: 3_250,
                limit_ma: 3_500,
            }),
            ..FaultSample::default()
        });
        port.ecid = Some(ECID);
        port.debug_actions = DebugActions::Listed([0x0106; 12]);
        let management = crate::Topology {
            bus: "02".into(),
            port_chain: vec![3, 6],
        };
        let mut snapshot = Snapshot::vacant(&management);
        let topology = snapshot.ports[2].usb2.clone();
        let (product, serial) = ("iPad", format!("00008140{ECID:016X}"));
        snapshot.ports[2].devices.push(crate::topology::UsbDevice {
            topology,
            vendor_id: 0x05ac,
            product_id: 0x12ab,
            apple: AppleDevice::from_usb(0x05ac, 0x12ab, 0x1601, Some(product), Some(&serial)),
            serial_number: Some(serial),
            product: Some(product.into()),
            speed: Speed::High,
            attachment: Attachment::default(),
            info: None,
        });
        let info = Info {
            protocol: iasis_protocol::VERSION,
            firmware: [0, 1, 0],
            build: Build([0xea; 20]),
            debug_assertions: false,
            name,
        };
        let mut view = crate::view::hub(HUB, &info, &status);
        let row = &mut view.ports[2];
        row.device = Some("iPad mini".into());
        row.model = Some("iPad16,1".into());
        row.serial = Some("FVFXJ0ABCDEF".into());
        row.system = Some(SystemVersion {
            os: "iPadOS".into(),
            version: "26.0".into(),
            build: "23A341".into(),
        });
        HubNow {
            serial: HUB,
            listed: true,
            info: Some(info),
            latest: Some((view, crate::view::diagnostics(HUB, status, &snapshot))),
        }
    }

    #[test]
    fn each_hub_and_device_is_identified_and_each_value_is_readable() {
        let mut report = String::new();
        head(&mut report, &[hub()]).unwrap();
        for expected in [
            "\nHub 0123456789abcdef\n  name: Bench\n",
            "IasisOS 0.1.0+eaeaeaea, compatible protocol, USB device listed\n",
            "  temperature: A 25 °C, B unknown\n  RP2354 die: 27.5 °C\n",
            "  uptime: 5.000 s, ",
            "  host USB: upstream unknown, session: yes, USB 2 hub 02-3\n",
            "  port 3: attached, PD contract, CC2, attachment 17\n",
            "    device: iPad mini, iPad16,1, serial FVFXJ0ABCDEF, ECID 00100000a5150006, \
             iPadOS 26.0 (23A341)\n",
            "  port 4: disabled\n    supply: off, no contract, VBUS unknown, ",
            "supply: charging power, contract 20.00 V 3.25 A, VBUS 20.01 V, 0.00 W allocated",
            "    error: VBUS out of range\n",
            "latest fault: 4.500 s after start, attached, PD contract, VBUS unknown, fault pins \
             unknown, contract 20.00 V 3.25 A (limit 3.50 A), pending contract none\n",
            "    USB device 05ac:12ab iPad, booted, iPad16,1, ECID 00100000a5150006, High Speed, \
             serial 0000814000100000A5150006\n",
        ] {
            assert!(report.contains(expected), "{expected}\n{report}");
        }
        // No Rust names.
        for name in ["Some(", "None", " {", "::", "Vbus", "Usb"] {
            assert!(!report.contains(name), "{name}\n{report}");
        }
    }

    #[test]
    fn a_hub_without_a_session_still_says_what_is_known() {
        let mut report = String::new();
        let mut hub = hub();
        hub.latest = None;
        hub.listed = false;
        hub.info.as_mut().unwrap().protocol ^= 1;
        head(&mut report, &[hub]).unwrap();
        assert!(report.contains("  name: Bench\n"));
        assert!(report.contains("incompatible protocol, USB device not listed"));
        assert!(report.contains("no current status"));
    }

    #[test]
    fn a_hub_that_cant_be_mapped_doesnt_say_its_ports_are_empty() {
        let mut report = String::new();
        let mut hub = hub();
        let (_, diagnostics) = hub.latest.as_mut().unwrap();
        diagnostics.ports[2].devices.clear();
        diagnostics.unmapped = Some("USB enumeration failed".into());
        head(&mut report, &[hub]).unwrap();
        assert!(report.contains("can't be matched to ports: USB enumeration failed"));
        assert!(!report.contains("no matching USB device"));
    }

    #[test]
    fn this_computers_version_is_found() {
        let system = system();
        assert!(!system.contains("unknown"), "{system}");
    }
}
