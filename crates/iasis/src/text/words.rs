//! The words for values that several views show, so the same fact reads the same everywhere.

use chrono::{DateTime, Utc};
use iasis_api::{
    Cable, DeviceMode, HubView, JobKind, OperationSummary, Pool, PortPower, PortStatus, PortView,
    PowerAgreement, PowerPolicy, Supply, SupplyProfile, SupplyVoltage, SystemVersion, UsbIdentity,
    UsbLink,
};
use iasis_protocol::ThermistorLocation;

/// The port's status in a few words. An idle device says nothing, so what needs attention
/// stands out.
pub fn status(port: &PortView, now: DateTime<Utc>) -> String {
    match port.status {
        PortStatus::Off => port
            .fault
            .as_ref()
            .map_or_else(|| "Off".into(), |fault| format!("Off ({fault})")),
        PortStatus::Fault => port.fault.clone().unwrap_or_else(|| "Fault".into()),
        PortStatus::WaitingForImage => "Waiting for image".into(),
        PortStatus::Working {
            kind,
            percent,
            finish_at,
        } => port
            .intervention()
            .map_or_else(|| working(kind, percent, finish_at, now), str::to_owned),
        PortStatus::Restarting => "Restarting".into(),
        PortStatus::EnteringDfu => "Entering DFU".into(),
        PortStatus::DfuUnconfirmed => "DFU unconfirmed".into(),
        PortStatus::Finished { kind } => port
            .operation()
            .map_or_else(|| job_kind(kind).into(), headline),
        PortStatus::Supplying { voltage } => match voltage {
            SupplyVoltage::AtSetpoint => "Supplying power",
            SupplyVoltage::Below => "Below setpoint",
            SupplyVoltage::Above => "Above setpoint",
            SupplyVoltage::Unavailable => "Voltage unavailable",
        }
        .into(),
        PortStatus::Empty => "No device".into(),
        PortStatus::Idle => port
            .hint
            .as_ref()
            .map(|hint| hint.title.clone())
            .unwrap_or_default(),
        PortStatus::WaitingForPower => "Not enough power".into(),
        PortStatus::NotDfuPort => "Not the DFU port".into(),
        PortStatus::Identifying => "Identifying".into(),
        PortStatus::WaitingForUsb => "Waiting for USB".into(),
        PortStatus::WaitingForDevice => "Waiting for device".into(),
        PortStatus::Dfu => "DFU".into(),
        PortStatus::Recovery => "Recovery".into(),
    }
}

/// Progress for a pipe, which changes once per ten percentage points.
pub fn progress_event(step: JobKind, percent: Option<u8>) -> String {
    working(step, percent.map(|value| value / 10 * 10), None, Utc::now())
}

/// What's under way, such as `Restoring 30% — ~7 min`.
pub fn working(
    step: JobKind,
    percent: Option<u8>,
    finish_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> String {
    let mut text = match (step, percent) {
        (JobKind::Restore, None) => "Preparing restore",
        (JobKind::Revive, None) => "Preparing revive",
        (JobKind::Restore, _) => "Restoring",
        (JobKind::Revive, _) => "Reviving",
        (JobKind::AdvanceSetup, _) => "Advancing setup",
    }
    .to_owned();
    if let Some(percent) = percent.filter(|&p| p > 0) {
        text.push_str(&format!(" {percent}%"));
    }
    if let Some(left) = finish_at.and_then(|at| remaining(at, now)) {
        text.push_str(&format!(" — {left}"));
    }
    text
}

/// Time left as `~7 min`, or nothing once the estimate has passed.
pub fn remaining(at: DateTime<Utc>, now: DateTime<Utc>) -> Option<String> {
    let seconds = (at - now).num_seconds();
    if seconds <= 0 {
        return None;
    }
    let minutes = (seconds + 30) / 60;
    Some(match minutes {
        0 => "<1 min".into(),
        1..60 => format!("~{minutes} min"),
        _ => format!("~{} h {} min", minutes / 60, minutes % 60),
    })
}

pub fn job_kind(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Restore => "Restore",
        JobKind::Revive => "Revive",
        JobKind::AdvanceSetup => "Advance Setup",
    }
}

pub fn headline(op: &OperationSummary) -> String {
    format!("{} {}", job_kind(op.kind), op.status.to_lowercase())
}

pub fn with_detail(mut text: String, op: &OperationSummary) -> String {
    if let Some(detail) = &op.detail {
        text.push_str(": ");
        text.push_str(detail);
    }
    text
}

pub fn system(system: &SystemVersion) -> String {
    format!("{} {} ({})", system.os, system.version, system.build)
}

pub fn mode(mode: DeviceMode) -> &'static str {
    match mode {
        DeviceMode::Dfu => "DFU",
        DeviceMode::PortDfu => "Port DFU",
        DeviceMode::Recovery => "Recovery",
        DeviceMode::Restore => "Restore",
        DeviceMode::Booted => "Booted",
    }
}

/// The power agreement, such as `20V 3.25A (65W)` or `5V 900mA (4.5W)`. The watts are what it
/// allows, not what the device draws.
pub fn power(power: PortPower) -> String {
    let (millivolts, milliamps) = (u32::from(power.millivolts), u32::from(power.milliamps));
    let current = if (1..1000).contains(&milliamps) {
        format!("{milliamps}mA")
    } else {
        amps(milliamps)
    };
    format!(
        "{} {current} ({})",
        volts(millivolts),
        watts(millivolts * milliamps / 1000)
    )
}

pub fn agreement(agreement: PowerAgreement) -> &'static str {
    match agreement {
        PowerAgreement::Pd => "USB PD",
        PowerAgreement::TypeC => "Type-C current",
        PowerAgreement::Supply => "None",
    }
}

pub fn policy(policy: PowerPolicy) -> String {
    match policy.setpoint() {
        Some(setpoint) => format!(
            "Supply {} {}",
            volts(setpoint.millivolts.into()),
            amps(setpoint.milliamps.into())
        ),
        None => policy.to_string(),
    }
}

/// The power budget reserved for ports, in whole watts, such as `46/86W`.
pub fn reserved(pool: Pool) -> String {
    let watts = |mw: u32| (mw + 500) / 1000;
    format!("{}/{}W", watts(pool.reserved_mw), watts(pool.budget_mw))
}

/// Where the hub's port power comes from.
pub fn supply(hub: &HubView) -> &'static str {
    match hub.supply {
        Supply::External => "PD IN",
        Supply::Host => "Host",
        Supply::Off => "None",
    }
}

pub fn supply_profile(profile: SupplyProfile) -> String {
    format!(
        "{} {}",
        volts(profile.millivolts.into()),
        amps(profile.milliamps.into())
    )
}

fn generation(link: UsbLink) -> &'static str {
    match link {
        UsbLink::Usb => "USB",
        UsbLink::Usb2 => "USB 2",
        UsbLink::Usb3 => "USB 3",
    }
}

/// Prefer the negotiated rate to the USB generation in a table.
pub fn link(port: &PortView) -> Option<String> {
    port.link_mbps
        .map(rate)
        .or_else(|| port.link.map(|link| generation(link).to_owned()))
}

pub fn rate(mbps: u16) -> String {
    if mbps >= 1000 && mbps.is_multiple_of(1000) {
        format!("{}Gb/s", mbps / 1000)
    } else if mbps > 1000 {
        format!("{}Gb/s", milli(mbps.into()))
    } else {
        format!("{mbps}Mb/s")
    }
}

/// The port's device by name, as the apps show it.
pub fn device(port: &PortView) -> Option<String> {
    port.device.clone().or_else(|| match port.power_policy {
        _ if !port.occupied => None,
        PowerPolicy::Supply(_) => Some("Power supply".into()),
        _ => Some("Unknown device".into()),
    })
}

/// A USB device by its vendor and IDs, such as `Lenovo (17ef:a513)`.
pub fn usb_id(device: &UsbIdentity) -> String {
    let id = format!("{:04x}:{:04x}", device.vendor_id, device.product_id);
    match &device.vendor {
        Some(vendor) => format!("{vendor} ({id})"),
        None => id,
    }
}

/// What a cable carries, such as `Passive, 5A, USB 3 Gen 2`.
pub fn cable(cable: &Cable) -> String {
    let kind = if cable.active { "Active" } else { "Passive" };
    let current = cable.milliamps.map(|current| match current {
        0 => "no power".into(),
        current => amps(current.into()),
    });
    [
        Some(kind.into()),
        current,
        cable.usb.clone(),
        (!cable.supported).then(|| "unsupported cable termination".into()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<String>>()
    .join(", ")
}

/// The device's USB link with its rate, such as `USB 3 (10Gb/s)`.
pub fn usb(port: &PortView) -> Option<String> {
    if !port.enabled || !port.occupied {
        return None;
    }
    match (port.link, port.link_mbps) {
        (None, None) => None,
        (Some(link), None) => Some(generation(link).to_owned()),
        (link, Some(mbps)) => Some(format!(
            "{} ({})",
            generation(link.unwrap_or(UsbLink::Usb)),
            rate(mbps)
        )),
    }
}

/// An ECID as the apps show it, such as `0x184A2EC2401C`.
pub fn ecid(hex: &str) -> String {
    u64::from_str_radix(hex, 16).map_or_else(|_| hex.to_owned(), |ecid| format!("{ecid:#X}"))
}

/// Thousandths as an exact decimal: 3250 is `3.25`, 5000 is `5`.
pub fn milli(value: u32) -> String {
    let text = format!("{}.{:03}", value / 1000, value % 1000);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

pub fn volts(millivolts: u32) -> String {
    format!("{}V", milli(millivolts))
}

pub fn amps(milliamps: u32) -> String {
    format!("{}A", milli(milliamps))
}

pub fn watts(milliwatts: u32) -> String {
    format!("{}W", milli(milliwatts))
}

/// A measured voltage to 10 mV, steady in width as it changes.
pub fn measured_volts(millivolts: u16) -> String {
    format!("{:.2}V", f64::from(millivolts) / 1000.0)
}

/// What a thermistor sits beside.
pub fn beside(location: ThermistorLocation) -> &'static str {
    match location {
        ThermistorLocation::Ports1And2Switches => "Ports 1-2 switches",
        ThermistorLocation::CoreRegulator => "Core regulator",
    }
}

pub fn celsius(millidegrees: i32) -> String {
    format!("{:.1}°C", f64::from(millidegrees) / 1000.0)
}

pub fn size(bytes: u64) -> String {
    format!("{:.1}GB", bytes as f64 / 1e9)
}

/// Several items as `1, 2 and 3`.
pub fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

pub fn switch(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

pub fn yes(value: bool) -> &'static str {
    if value { "Yes" } else { "No" }
}

/// A phrase as a value, which starts with a capital.
pub fn capitalised(phrase: &str) -> String {
    let mut chars = phrase.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// A value as a phrase after its subject, as in `Bench port 1: overcurrent`. Acronyms keep
/// their capitals.
pub fn phrase(value: &str) -> String {
    let mut chars = value.chars();
    match (chars.next(), chars.next()) {
        (Some(first), Some(second)) if second.is_lowercase() => {
            first.to_lowercase().chain([second]).chain(chars).collect()
        }
        _ => value.to_owned(),
    }
}
