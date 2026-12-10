//! Diagnostic report shared by the app, CLI and agent API.

use std::fmt::{self, Display, Write};

use anyhow::Result;
use chrono::Utc;
use iasis_api::{HubView, PortView};
use iasis_protocol::{FaultContract, HostRp, Info, Milli, Port, PortFaults, PortStatus, Status};

use super::{time, timeline};
use crate::{topology::Snapshot, update, view};

pub(crate) struct HubNow {
    pub serial: u64,
    /// The computer lists the hub's management USB device.
    pub listed: bool,
    pub info: Option<Info>,
    /// The hub's latest status, with what the computer and the app show for it.
    pub latest: Option<(Status, Snapshot, HubView)>,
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

fn known(value: Option<impl Display>, unit: &str) -> String {
    value.map_or("unknown".into(), |value| format!("{value}{unit}"))
}

fn volts(millivolts: Option<u16>) -> String {
    known(millivolts.map(|mv| Milli(mv.into())), " V")
}

fn seconds(milliseconds: u64) -> String {
    format!("{}.{:03} s", milliseconds / 1000, milliseconds % 1000)
}

fn yes(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn fault_pins(pins: Option<PortFaults>) -> String {
    pins.map_or("fault pins unknown".into(), |pins| pins.to_string())
}

fn describe(report: &mut String, hub: &HubNow) -> fmt::Result {
    writeln!(report, "Hub {:016x}", hub.serial)?;
    let latest = hub.latest.as_ref();
    let name = latest
        .map(|(status, ..)| status.settings.name)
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
    let Some((status, snapshot, view)) = latest else {
        return writeln!(report, "  no current status");
    };
    writeln!(
        report,
        "  uptime: {}, CHIP_RESET {:#x}, WATCHDOG_REASON {}, started by an update: {}",
        seconds(status.uptime_ms),
        status.reset_reason,
        status.watchdog_reason,
        yes(status.retained_update)
    )?;
    writeln!(
        report,
        "  supply: {}, {} of {} W allocated, input {} ({} V requested), input fault: {}",
        status.supply,
        Milli(status.allocated_mw()),
        Milli(status.charging_budget_mw),
        volts(status.bus_mv),
        Milli(status.brick_requested_mv.into()),
        yes(status.brick_input_fault)
    )?;
    writeln!(
        report,
        "  host: Rp {}, current limit {} A, eFuse fault pin {} ({} assertions since boot), \
         power short: {}",
        HostRp(status.host_allowance_ma),
        Milli(status.host_limit_ma.into()),
        if status.host_limiter_fault {
            "asserted"
        } else {
            "clear"
        },
        status.host_limiter_assertions,
        yes(status.host_power_short)
    )?;
    writeln!(
        report,
        "  host USB: upstream {}, session: {}",
        known(snapshot.upstream_mbps, " Mb/s"),
        yes(status.host.is_some())
    )?;
    writeln!(
        report,
        "  I2C: {} timeouts, {} recoveries, isolated channels {:#x}, root fault: {}",
        status.i2c_timeouts,
        status.i2c_recoveries,
        status.i2c_isolated,
        yes(status.i2c_root_fault)
    )?;
    let [a, b] = status.thermistor_ratio_ppm.map(|ratio| {
        known(
            ratio.and_then(view::temperature).map(|c| c.round() as i32),
            " °C",
        )
    });
    writeln!(report, "  temperature: A {a}, B {b}")?;
    writeln!(
        report,
        "  RP2354 die: {}",
        view::die_temperature(status.rp_die_mc)
    )?;
    if let Some(reason) = &snapshot.unmapped {
        writeln!(report, "  USB devices can't be matched to ports: {reason}")?;
    }
    for (port, row) in Port::ALL.into_iter().zip(&view.ports) {
        describe_port(report, port, &status.ports[port.index()], row)?;
        let devices = &snapshot.ports[port.index()].devices;
        if devices.is_empty() && snapshot.unmapped.is_none() {
            writeln!(report, "    no matching USB device")?;
        }
        for device in devices {
            writeln!(report, "    USB device {device}")?;
        }
    }
    Ok(())
}

fn describe_port(
    report: &mut String,
    port: Port,
    state: &PortStatus,
    row: &PortView,
) -> fmt::Result {
    write!(report, "  port {}: {}", port.number(), state.state)?;
    match state.orientation {
        Some(orientation) => {
            writeln!(report, ", {orientation}, attachment {}", state.generation)?;
        }
        None => writeln!(report)?,
    }
    if let Some(device) = device(row) {
        writeln!(report, "    device: {device}")?;
    }
    let contract_now = match state.contract_mv {
        0 if state.type_c_ma > 0 => format!(
            "no contract, {} A allowed at 5 V",
            Milli(state.type_c_ma.into())
        ),
        0 => "no contract".into(),
        mv => format!(
            "contract {} V {} A",
            Milli(mv.into()),
            Milli(state.contract_ma.into())
        ),
    };
    writeln!(
        report,
        "    supply: {}, {contract_now}, VBUS {}, {} W allocated",
        state.supply,
        volts(state.vbus_mv),
        Milli(state.allocated_mw)
    )?;
    writeln!(
        report,
        "    USB link: {}, Apple debug actions: {}, {}",
        known(state.link, ""),
        state.debug_actions,
        fault_pins(state.faults)
    )?;
    writeln!(
        report,
        "    counters: {} hard resets initiated, {} received, {} requests rejected, {} PD writes \
         repeated, {} faults",
        state.hard_resets_sent,
        state.hard_resets_received,
        state.requests_rejected,
        state.pd_write_retries,
        state.recoveries
    )?;
    if let Some(error) = state.error {
        writeln!(report, "    error: {error}")?;
    }
    if let Some(sample) = state.fault_sample {
        writeln!(
            report,
            "    latest fault: {} after start, {}, VBUS {}, {}, contract {}, pending contract {}",
            seconds(sample.uptime_ms),
            sample.state,
            volts(sample.vbus_mv),
            fault_pins(sample.faults),
            contract(sample.contract),
            contract(sample.target)
        )?;
    }
    Ok(())
}

/// What the app shows for a port's device. It stays through the restarts Iasis starts.
fn device(row: &PortView) -> Option<String> {
    let system = row.system.as_ref();
    let parts = [
        row.device.clone(),
        row.model.clone(),
        row.serial.as_ref().map(|serial| format!("serial {serial}")),
        row.ecid.as_ref().map(|ecid| format!("ECID {ecid}")),
        system.map(|system| format!("{} {} ({})", system.os, system.version, system.build)),
    ];
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn contract(contract: Option<FaultContract>) -> String {
    contract.map_or("none".into(), |contract| {
        format!(
            "{} V {} A (limit {} A)",
            Milli(contract.millivolts.into()),
            Milli(contract.operating_ma.into()),
            Milli(contract.limit_ma.into())
        )
    })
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
    use crate::{
        history::tests::{ECID, HUB},
        identity::AppleDevice,
        topology::{Attachment, Speed},
    };
    use iasis_api::SystemVersion;
    use iasis_protocol::{
        Build, DebugActions, FaultSample, HostSession, HubName, Orientation, PortError, PortState,
        Settings, Supply,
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
        let mut view = view::hub(HUB, &info, &status);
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
            latest: Some((status, snapshot, view)),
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
            "  host USB: upstream unknown, session: yes\n",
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
        let (_, snapshot, _) = hub.latest.as_mut().unwrap();
        snapshot.ports[2].devices.clear();
        snapshot.unmapped = Some("USB enumeration failed".into());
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
