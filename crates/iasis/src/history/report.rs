//! Diagnostic report shared by the app, CLI and agent API.

use std::{
    fmt::{self, Write},
    time::Duration,
};

use anyhow::Result;
use chrono::Utc;
use iasis_protocol::{FaultContract, HostRp, Info, Milli, Port, PortStatus, Status};

use super::{Hex, Label, Reason, Shown, Token, reason, time, timeline};
use crate::{topology::Snapshot, view};

/// A line of the report. Its values are checked like [`super::history!`]'s.
macro_rules! line {
    ($report:expr, $text:literal $(, $value:expr)* $(,)?) => {
        writeln!($report, concat!($text) $(, Shown(&$value))*)
    };
}

pub(crate) struct HubNow {
    pub label: Label,
    /// The computer lists the hub's management USB device.
    pub listed: bool,
    pub info: Option<Info>,
    pub sample: Option<(Status, Snapshot)>,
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
    let version = env!("CARGO_PKG_VERSION");
    let firmware = crate::update::carried();
    line!(
        report,
        "Iasis {}, bundled IasisOS build {}",
        version,
        firmware
    )?;
    let system = System::read();
    let (name, version, arch) = (system.name, system.version, std::env::consts::ARCH);
    match system.detail {
        Some((what, value)) => {
            line!(
                report,
                "{} {} ({} {}) on {}",
                name,
                version,
                what,
                value,
                arch
            )?;
        }
        None => line!(report, "{} {} on {}", name, version, arch)?,
    }
    writeln!(report, "Report made {}\n", time(Utc::now()))?;
    for hub in hubs {
        describe(report, hub)?;
        report.push('\n');
    }
    Ok(())
}

fn pin(asserted: bool) -> &'static str {
    if asserted { "asserted" } else { "clear" }
}

fn describe(report: &mut String, hub: &HubNow) -> fmt::Result {
    line!(report, "{}", hub.label)?;
    let listed = if hub.listed { "listed" } else { "not listed" };
    match &hub.info {
        Some(info) => {
            let [major, minor, patch] = info.firmware;
            let protocol = if info.protocol == iasis_protocol::VERSION {
                "compatible"
            } else {
                "incompatible"
            };
            line!(
                report,
                "  firmware: IasisOS {}.{}.{}+{}, {} protocol, USB device {}",
                major,
                minor,
                patch,
                info.build,
                protocol,
                listed
            )?;
        }
        None => line!(report, "  firmware: unknown, USB device {}", listed)?,
    }
    let Some((status, snapshot)) = &hub.sample else {
        return line!(report, "  no current status");
    };
    line!(
        report,
        "  uptime: {}, CHIP_RESET {}, WATCHDOG_REASON {}, started by an update: {}",
        Duration::from_millis(status.uptime_ms),
        Hex(status.reset_reason),
        status.watchdog_reason,
        status.retained_update
    )?;
    line!(
        report,
        "  supply: {}, {} of {} W allocated, input {} V ({} V requested), input fault: {}",
        status.supply,
        Milli(status.allocated_mw()),
        Milli(status.charging_budget_mw),
        status.bus_mv.map(|mv| Milli(mv.into())),
        Milli(status.brick_requested_mv.into()),
        status.brick_input_fault
    )?;
    line!(
        report,
        "  host: Rp {}, current limit {} A, eFuse fault pin {} ({} assertions since boot)",
        HostRp(status.host_allowance_ma),
        Milli(status.host_limit_ma.into()),
        pin(status.host_limiter_fault),
        status.host_limiter_assertions
    )?;
    line!(
        report,
        "  host USB: {} Mb/s upstream, session: {}",
        snapshot.upstream_mbps,
        status.host.is_some()
    )?;
    line!(
        report,
        "  I2C: {} timeouts, {} recoveries, isolated channels {}, root fault: {}",
        status.i2c_timeouts,
        status.i2c_recoveries,
        Hex(status.i2c_isolated.into()),
        status.i2c_root_fault
    )?;
    let [a, b] = status.thermistor_adc.map(|adc| {
        let celsius = adc.and_then(view::temperature);
        celsius.map(|celsius| celsius.round() as i32)
    });
    line!(report, "  temperature: A {} °C, B {} °C", a, b)?;
    if let Some(reason) = &snapshot.unmapped {
        line!(
            report,
            "  USB devices can't be matched to ports: {}",
            *reason
        )?;
    }
    for port in Port::ALL {
        let state = &status.ports[port.index()];
        describe_port(report, port, state)?;
        let devices = super::listed(&snapshot.ports[port.index()].devices);
        if devices.is_empty() && snapshot.unmapped.is_none() {
            line!(report, "    no matching USB device")?;
        }
        for device in devices {
            line!(report, "    USB device {}", device)?;
        }
    }
    Ok(())
}

fn describe_port(report: &mut String, port: Port, state: &PortStatus) -> fmt::Result {
    match state.orientation {
        Some(orientation) => line!(
            report,
            "  {}: {}, {}, attachment {}",
            port,
            state.state,
            orientation,
            state.generation
        )?,
        None => line!(report, "  {}: {}", port, state.state)?,
    }
    let contract_now = match state.contract_mv {
        0 => "no contract".into(),
        mv => reason!(
            "contract {} V {} A",
            Milli(mv.into()),
            Milli(state.contract_ma.into())
        ),
    };
    line!(
        report,
        "    supply: {}, {}, VBUS {} V, {} W allocated",
        state.supply,
        contract_now,
        state.vbus_mv.map(|mv| Milli(mv.into())),
        Milli(state.allocated_mw)
    )?;
    line!(
        report,
        "    USB link: {}, Apple debug actions: {}, power fault pin {}, CC fault pin {}",
        state.link,
        state.debug_actions,
        state.faults.map(|pins| pin(pins.power)),
        state.faults.map(|pins| pin(pins.cc))
    )?;
    line!(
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
        line!(report, "    error: {}", error)?;
    }
    if let Some(sample) = state.fault_sample {
        line!(
            report,
            "    latest fault: {} after start, {}, VBUS {} V, power fault pin {}, CC fault pin {}, \
             contract {}, pending contract {}",
            Duration::from_millis(sample.uptime_ms),
            sample.state,
            sample.vbus_mv.map(|mv| Milli(mv.into())),
            sample.faults.map(|pins| pin(pins.power)),
            sample.faults.map(|pins| pin(pins.cc)),
            contract(sample.contract),
            contract(sample.target)
        )?;
    }
    Ok(())
}

fn contract(contract: Option<FaultContract>) -> Reason {
    contract.map_or("none".into(), |contract| {
        reason!(
            "{} V {} A (limit {} A)",
            Milli(contract.millivolts.into()),
            Milli(contract.operating_ma.into()),
            Milli(contract.limit_ma.into())
        )
    })
}

/// The operating system, in forms that can't hold a name.
#[derive(Default)]
struct System {
    name: &'static str,
    version: Option<Token>,
    detail: Option<(&'static str, Token)>,
}

impl System {
    #[cfg(target_os = "macos")]
    fn read() -> Self {
        let path = "/System/Library/CoreServices/SystemVersion.plist";
        let file = plist::Value::from_file(path).ok();
        let file = file.as_ref().and_then(plist::Value::as_dictionary);
        let get = |key| file?.get(key)?.as_string();
        Self {
            name: "macOS",
            version: get("ProductVersion").and_then(Token::version),
            detail: get("ProductBuildVersion")
                .and_then(Token::build)
                .map(|build| ("build", build)),
        }
    }

    #[cfg(target_os = "linux")]
    fn read() -> Self {
        let file = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let get = |key| {
            let value = file.lines().find_map(|line| line.strip_prefix(key))?;
            Some(value.trim_matches('"'))
        };
        let name = match get("ID=") {
            Some("ubuntu") => "Ubuntu",
            Some("debian") => "Debian",
            _ => "another Linux",
        };
        let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
        let end = kernel.find(|c: char| !c.is_ascii_digit() && c != '.');
        Self {
            name,
            version: get("VERSION_ID=").and_then(Token::version),
            detail: Token::version(&kernel[..end.unwrap_or(kernel.len())])
                .map(|kernel| ("kernel", kernel)),
        }
    }

    #[cfg(windows)]
    fn read() -> Self {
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
        let version = format!(
            "{}.{}.{}",
            info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
        );
        Self {
            name: "Windows",
            version: Token::version(&version).filter(|_| read),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        history::tests::{ECID, HUB, PRIVATE, shared},
        identity::AppleDevice,
        topology::{Attachment, Speed},
    };
    use iasis_protocol::{
        AppleMode, Build, DebugActions, FaultSample, HostSession, HubName, Observed, Orientation,
        PortError, PortState, RestorePhase, RestoreStatus, Settings, Supply, Usb,
    };

    fn hub(private: &str) -> HubNow {
        let name = HubName::new(&private.chars().take(16).collect::<String>());
        let name = name.unwrap_or_default();
        let mut status = Status {
            uptime_ms: 5_000,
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
        port.observed = Some(Observed {
            usb: Usb::Apple(AppleMode::Dfu),
            ecid: Some(ECID),
        });
        port.restore = Some(RestoreStatus {
            ecid: ECID,
            phase: RestorePhase::Running,
            progress: 40,
        });
        port.debug_actions = DebugActions::Listed([0x0106; 12]);
        let management = crate::Topology {
            bus: private.into(),
            port_chain: vec![3, 6],
        };
        let mut snapshot = Snapshot::vacant(&management);
        let topology = snapshot.ports[2].usb2.clone();
        let serial = format!("CPID:8132 ECID:{ECID:016X} SRNM:[{private}]");
        snapshot.ports[2].devices.push(crate::topology::UsbDevice {
            topology,
            vendor_id: 0x05ac,
            product_id: 0x1227,
            apple: AppleDevice::from_usb(0x05ac, 0x1227, 0, Some(private), Some(&serial)),
            serial_number: Some(serial),
            product: Some(private.into()),
            speed: Speed::High,
            attachment: Attachment::default(),
            info: None,
        });
        HubNow {
            label: crate::history::hub(HUB),
            listed: true,
            info: Some(Info {
                protocol: iasis_protocol::VERSION,
                firmware: [0, 1, 0],
                build: Build([0xea; 20]),
                debug_assertions: false,
                name,
            }),
            sample: Some((status, snapshot)),
        }
    }

    #[test]
    fn the_current_state_leaves_out_every_identity() {
        for private in PRIVATE {
            let mut report = String::new();
            head(&mut report, &[hub(private)]).unwrap();
            shared(crate::history::hub(HUB), &report);
            for expected in [
                "IasisOS 0.1.0+eaeaeaea, compatible protocol, USB device listed",
                "  uptime: 5.000 s, ",
                "Mb/s upstream, session: yes",
                "  port 3: attached, PD contract, CC2, attachment 17\n",
                "  port 4: disabled\n    supply: off, no contract, VBUS unknown V, ",
                "supply: charging power, contract 20.00 V 3.25 A, VBUS 20.01 V, 0.00 W allocated",
                "    error: VBUS out of range\n",
                "latest fault: 4.500 s after start, attached, PD contract, VBUS unknown V, ",
                "contract 20.00 V 3.25 A (limit 3.50 A), pending contract none\n",
                "    USB device 05ac:1227 DFU, High Speed\n",
            ] {
                assert!(report.contains(expected), "{expected}\n{report}");
            }
            // No Rust names.
            for name in ["Some(", "None", " {", "::", "Vbus", "Usb"] {
                assert!(!report.contains(name), "{name}\n{report}");
            }
            let id = format!("{ECID:x}");
            assert!(!report.to_lowercase().contains(&id));
        }
    }

    #[test]
    fn a_hub_without_a_session_still_says_what_is_known() {
        let mut report = String::new();
        let mut hub = hub("");
        hub.sample = None;
        hub.listed = false;
        hub.info.as_mut().unwrap().protocol ^= 1;
        head(&mut report, &[hub]).unwrap();
        assert!(report.contains("incompatible protocol, USB device not listed"));
        assert!(report.contains("no current status"));
    }

    #[test]
    fn a_hub_that_cant_be_mapped_doesnt_say_its_ports_are_empty() {
        let mut report = String::new();
        let mut hub = hub("");
        let (_, snapshot) = hub.sample.as_mut().unwrap();
        snapshot.ports[2].devices.clear();
        snapshot.unmapped = Some("USB enumeration failed".into());
        head(&mut report, &[hub]).unwrap();
        assert!(report.contains("can't be matched to ports: USB enumeration failed"));
        assert!(!report.contains("no matching USB device"));
    }

    #[test]
    fn this_computers_version_is_found() {
        let system = System::read();
        assert!(!system.name.is_empty());
        #[cfg(target_os = "macos")]
        assert!(system.version.is_some() && system.detail.is_some());
        #[cfg(windows)]
        assert!(system.version.is_some());
    }
}
