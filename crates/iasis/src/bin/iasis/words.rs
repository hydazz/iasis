//! The words for the agent's meanings, shared by every view.

use chrono::{DateTime, Utc};
use iasis_api::{
    DeviceMode, EraseVerdict, HubView, JobKind, OperationStep, OperationSummary, PortPower,
    PortStatus, PortView, PowerAgreement, Shortage, StepKind, StepState, Supply, SystemVersion,
    UsbLink,
};

/// The port's status in a few words. An idle device says nothing, so what needs attention
/// stands out.
pub fn status(port: &PortView, now: DateTime<Utc>) -> String {
    match port.status {
        PortStatus::Off => port
            .fault
            .as_ref()
            .map_or_else(|| "Off".into(), |fault| format!("Off · {fault}")),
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
        PortStatus::Empty => "Not connected".into(),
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

/// Piped progress changes once per ten percentage points.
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

pub fn step_title(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Restore => "Restore",
        StepKind::Revive => "Revive",
        StepKind::CheckSetup => "Check setup",
        StepKind::SetRegion => "Set region",
        StepKind::Activate => "Activate",
        StepKind::RequestEnrollment => "Request enrollment",
    }
}

/// A step's state with its details, as a job's detail view lists it.
pub fn step(step: &OperationStep, now: DateTime<Utc>) -> Vec<String> {
    let erase_failed = matches!(step.erase, Some(EraseVerdict::Failed { .. }));
    let mut parts = vec![match step.state {
        StepState::Pending => "Pending".into(),
        StepState::NotStarted => "Didn't start".into(),
        StepState::Active if step.restarting() => "Restarting".into(),
        StepState::Active => match &step.progress {
            Some(progress) if !progress.name.is_empty() => {
                let mut caption = format!("{} {}%", progress.name, progress.percent);
                if let Some(left) = step
                    .estimated_completion_at
                    .and_then(|at| remaining(at, now))
                {
                    caption.push_str(&format!(" — {left}"));
                }
                caption
            }
            _ => working(
                step.kind.operation(),
                step.progress.as_ref().map(|progress| progress.percent),
                step.estimated_completion_at,
                now,
            ),
        },
        StepState::Complete if erase_failed => "Installation complete".into(),
        StepState::Complete => "Complete".into(),
        StepState::Failed => "Failed".into(),
        StepState::Unconfirmed => "Unconfirmed".into(),
        StepState::OnDevice => "Incomplete".into(),
        StepState::Skipped => "Skipped".into(),
    }];
    if let Some(message) = step
        .prompt
        .map(|prompt| prompt.instruction(step.kind))
        .or(step.error.as_deref())
    {
        parts.push(message.to_owned());
    }
    if let Some(system) = &step.system {
        parts.push(self::system(system));
    }
    if let Some(language) = &step.language {
        parts.push(format!("{}, {}", language.language, language.locale));
    }
    if let Some(erase) = &step.erase
        && (erase_failed || step.state != StepState::Active)
    {
        parts.push(self::erase(erase));
    }
    parts
}

pub fn erase(verdict: &EraseVerdict) -> String {
    match verdict {
        EraseVerdict::Confirmed { .. } => "Erase confirmed".into(),
        EraseVerdict::Failed { evidence } => format!("Erase failed: {evidence}"),
        EraseVerdict::Unconfirmed => "Erase not confirmed".into(),
    }
}

pub fn system(system: &SystemVersion) -> String {
    format!("{} {} ({})", system.os, system.version, system.build)
}

/// The power agreement, such as `20V 3.25A (65W)` or `USB-C 5V 900mA (4.5W)`. The watts are
/// what it allows, not what the device draws.
pub fn power(power: PortPower) -> String {
    let (millivolts, milliamps) = (u32::from(power.millivolts), u32::from(power.milliamps));
    let current = if (1..1000).contains(&milliamps) {
        format!("{milliamps}mA")
    } else {
        format!("{}A", milli(milliamps))
    };
    let prefix = match power.agreement {
        PowerAgreement::Pd => "",
        PowerAgreement::TypeC => "USB-C ",
    };
    format!(
        "{prefix}{}V {current} ({}W)",
        milli(millivolts),
        milli(millivolts * milliamps / 1000)
    )
}

/// Power rounded to whole watts, for summaries.
pub fn whole_watts(milliwatts: u32) -> u32 {
    (milliwatts + 500) / 1000
}

/// Allocated power to a tenth of a watt, such as `28.4W`.
pub fn allocated(milliwatts: u32) -> String {
    let tenths = (milliwatts + 50) / 100;
    match tenths % 10 {
        0 => format!("{}W", tenths / 10),
        tenth => format!("{}.{tenth}W", tenths / 10),
    }
}

/// Thousandths as a short decimal: 3250 is `3.25`, 5000 is `5`.
pub fn milli(value: u32) -> String {
    let text = format!("{}.{:03}", value / 1000, value % 1000);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn generation(link: UsbLink) -> &'static str {
    match link {
        UsbLink::Usb => "USB",
        UsbLink::Usb2 => "USB 2",
        UsbLink::Usb3 => "USB 3",
    }
}

/// Prefer the negotiated rate to the USB generation in the overview.
pub fn link(port: &PortView) -> Option<String> {
    port.link_mbps
        .map(rate)
        .or_else(|| port.link.map(|link| generation(link).to_owned()))
}

pub fn rate(mbps: u16) -> String {
    if mbps >= 1000 && mbps.is_multiple_of(1000) {
        format!("{}Gb/s", mbps / 1000)
    } else {
        format!("{mbps}Mb/s")
    }
}

/// The device's USB presence for the port detail, with Debug USB as part of the connection.
pub fn usb(port: &PortView) -> Option<String> {
    if !port.enabled || !port.occupied {
        return None;
    }
    let mut connection = match (port.link, port.link_mbps) {
        (None, None) => return port.debug_usb.then(|| "Debug USB".into()),
        (Some(link), None) => generation(link).to_owned(),
        (link, Some(mbps)) => format!(
            "{} ({})",
            generation(link.unwrap_or(UsbLink::Usb)),
            rate(mbps)
        ),
    };
    if port.debug_usb {
        connection.push_str(" · Debug USB");
    }
    Some(connection)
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

/// Where the hub's port power comes from, or why it has none to give.
pub fn source(hub: &HubView) -> String {
    let source = match hub.supply {
        Supply::Brick => "External power",
        Supply::Host => "Host power",
        Supply::Off => "No power",
    };
    match hub.shortage {
        Some(Shortage::NoPower) => "Needs power".into(),
        Some(Shortage::Limit) if hub.supply == Supply::Brick => {
            format!("{source}, host limit reached")
        }
        Some(Shortage::Limit) => format!("{source}, limit reached"),
        None => source.into(),
    }
}

/// The hub's power, such as `External power (69W allocated of 70.4W)`.
pub fn supply(hub: &HubView) -> String {
    let mut text = source(hub);
    if let Some(pool) = hub.pool {
        text.push_str(&format!(
            " ({} allocated of {})",
            allocated(pool.allocated_mw),
            allocated(pool.budget_mw)
        ));
    }
    text
}

pub fn size(bytes: u64) -> String {
    format!("{:.1}GB", bytes as f64 / 1e9)
}

pub fn switch(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// Several items as `1, 2 and 3`.
pub fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_shows_the_agreement_and_the_watts_it_allows() {
        for (agreement, millivolts, milliamps, reading) in [
            (PowerAgreement::Pd, 20_000, 3_250, "20V 3.25A (65W)"),
            (PowerAgreement::Pd, 20_000, 780, "20V 780mA (15.6W)"),
            (PowerAgreement::Pd, 9_000, 2_220, "9V 2.22A (19.98W)"),
            (PowerAgreement::Pd, 5_000, 0, "5V 0A (0W)"),
            (PowerAgreement::TypeC, 5_000, 900, "USB-C 5V 900mA (4.5W)"),
            (PowerAgreement::TypeC, 5_000, 1_500, "USB-C 5V 1.5A (7.5W)"),
        ] {
            let power = PortPower {
                agreement,
                millivolts,
                milliamps,
            };
            assert_eq!(super::power(power), reading);
        }
    }
}
