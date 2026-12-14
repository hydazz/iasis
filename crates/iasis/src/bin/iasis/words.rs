//! The words for the agent's meanings, shared by every view.

use chrono::{DateTime, Utc};
use iasis_api::{
    DeviceMode, EraseVerdict, HubView, JobKind, OperationRun, OperationStep, Outcome,
    PairingPrompt, PortPower, PortStatus, PortView, PowerAgreement, Shortage, StepKind, StepState,
    Supply, SystemVersion, UsbLink,
};

pub fn waiting(prompt: PairingPrompt) -> &'static str {
    match prompt {
        PairingPrompt::Trust => "Waiting for trust",
        PairingPrompt::Unlock => "Waiting for unlock",
    }
}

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
            step,
            percent,
            finish_at,
        } => port
            .run
            .as_ref()
            .and_then(OperationRun::prompt)
            .map_or_else(
                || working(step, percent, finish_at, now),
                |prompt| waiting(prompt).into(),
            ),
        PortStatus::Restarting => "Restarting".into(),
        PortStatus::EnteringDfu => "Entering DFU".into(),
        PortStatus::DfuUnconfirmed => "DFU unconfirmed".into(),
        PortStatus::ContinueOnDevice if port.run.as_ref().is_some_and(|run| run.installed()) => {
            "Restored · Continue on device".into()
        }
        PortStatus::ContinueOnDevice => "Continue on device".into(),
        PortStatus::Finished { kind, outcome } => self::outcome(kind, outcome, port.run.as_ref()),
        PortStatus::Empty => "Empty".into(),
        PortStatus::Idle => String::new(),
        PortStatus::WaitingForPower => "Waiting for power".into(),
        PortStatus::NotDfuPort => "Not the DFU port".into(),
        PortStatus::Identifying => "Identifying".into(),
        PortStatus::WaitingForUsb => "Waiting for USB".into(),
        PortStatus::WaitingForDevice => "Waiting for device".into(),
        PortStatus::Dfu => "DFU".into(),
        PortStatus::Recovery => "Recovery".into(),
    }
}

/// Piped progress changes once per ten percentage points.
pub fn progress_event(step: StepKind, percent: Option<u8>) -> String {
    working(step, percent.map(|value| value / 10 * 10), None, Utc::now())
}

/// What's under way, such as `Restoring 30% — ~7 min`.
pub fn working(
    step: StepKind,
    percent: Option<u8>,
    finish_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> String {
    let mut text = match (step, percent) {
        (StepKind::Restore, None) => "Preparing restore",
        (StepKind::Revive, None) => "Preparing revive",
        _ => doing(step),
    }
    .to_owned();
    if let Some(percent) = percent {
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

fn doing(step: StepKind) -> &'static str {
    match step {
        StepKind::Restore => "Restoring",
        StepKind::Revive => "Reviving",
        StepKind::CheckSetup => "Checking setup",
        StepKind::SetRegion => "Setting language and region",
        StepKind::Activate => "Activating",
        StepKind::RequestEnrollment => "Requesting enrollment",
    }
}

pub fn job_kind(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Restore => "Restore",
        JobKind::Revive => "Revive",
        JobKind::AdvanceSetup => "Advance Setup",
    }
}

/// A finished job's result. A restore that installed but couldn't finish setup is told apart
/// from one that failed.
pub fn outcome(kind: JobKind, outcome: Outcome, run: Option<&OperationRun>) -> String {
    let erase_failed = run
        .and_then(|run| run.steps.first())
        .is_some_and(|step| matches!(step.erase, Some(EraseVerdict::Failed { .. })));
    if erase_failed {
        return "Erase failed".into();
    }
    let (done, noun) = match kind {
        JobKind::Restore => ("Restore complete", "Restore"),
        JobKind::Revive => ("Revive complete", "Revive"),
        JobKind::AdvanceSetup => ("Setup steps complete", "Setup"),
    };
    match (outcome, kind) {
        (Outcome::Succeeded, _) => done.into(),
        (Outcome::Partial, _) => {
            let follow_up = run
                .and_then(|run| {
                    run.steps.iter().find_map(|step| {
                        let title = match step.kind {
                            StepKind::Activate => "Activation",
                            StepKind::RequestEnrollment => "Enrollment request",
                            StepKind::CheckSetup => "Setup",
                            StepKind::SetRegion => "Region",
                            other => step_title(other),
                        };
                        Some(match step.state {
                            StepState::Failed => format!("{title} failed"),
                            StepState::NotStarted => format!("{title} did not start"),
                            StepState::Unconfirmed => format!("{title} unconfirmed"),
                            StepState::OnDevice => "Continue on device".into(),
                            _ => return None,
                        })
                    })
                })
                .unwrap_or_else(|| "Setup incomplete".into());
            if kind == JobKind::AdvanceSetup {
                follow_up
            } else {
                format!("Restored · {follow_up}")
            }
        }
        (Outcome::Failed, _)
            if run
                .and_then(|r| r.steps.first())
                .is_some_and(|s| s.state == StepState::NotStarted) =>
        {
            format!("{noun} did not start")
        }
        (Outcome::Failed, _) => format!("{noun} failed"),
        (Outcome::Unconfirmed, _) => format!("{noun} unconfirmed"),
    }
}

/// The reason a run stopped, from the step that stopped it.
pub fn reason(run: &OperationRun) -> Option<&str> {
    run.steps
        .iter()
        .find(|step| {
            matches!(
                step.state,
                StepState::Failed
                    | StepState::NotStarted
                    | StepState::Unconfirmed
                    | StepState::OnDevice
            )
        })
        .and_then(|step| step.error.as_deref())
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
    let mut parts = vec![];
    // A failed erase is the result, whatever the restore itself reported.
    if !erase_failed {
        parts.push(match step.state {
            StepState::Pending => "Pending".into(),
            StepState::NotStarted => "Not started".into(),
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
                    step.kind,
                    step.progress.as_ref().map(|progress| progress.percent),
                    step.estimated_completion_at,
                    now,
                ),
            },
            StepState::Complete => "Done".into(),
            StepState::Failed => "Failed".into(),
            StepState::Unconfirmed => "Unconfirmed".into(),
            StepState::OnDevice => "Continue on the device".into(),
            StepState::Skipped => "Skipped".into(),
        });
    }
    if let Some(message) = step
        .prompt
        .map(PairingPrompt::instruction)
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

/// The power agreement, such as `PD 20 V 3.25 A` or `USB-C 5 V 1.5 A`. It never reads as draw.
pub fn power(power: PortPower) -> String {
    match power.agreement {
        PowerAgreement::Pd => format!(
            "PD {} V {} A",
            milli(power.millivolts.into()),
            milli(power.milliamps.into())
        ),
        PowerAgreement::TypeC => format!(
            "USB-C {} V {} A",
            milli(power.millivolts.into()),
            milli(power.milliamps.into())
        ),
    }
}

pub fn watts(power: PortPower) -> String {
    let milliwatts = u32::from(power.millivolts) * u32::from(power.milliamps) / 1000;
    format!("{} W", milli(milliwatts))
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
        format!("{} Gb/s", mbps / 1000)
    } else {
        format!("{mbps} Mb/s")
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
        Supply::Brick => "Power supply",
        Supply::Host => "Host power",
        Supply::Off => "No power",
    };
    match hub.shortage {
        Some(Shortage::NoPower) => "Needs power".into(),
        Some(Shortage::Limit) => format!("{source}, limit reached"),
        None => source.into(),
    }
}

/// The hub's power, such as `Power supply (68.25 of 90 W allocated)`.
pub fn supply(hub: &HubView) -> String {
    let mut text = source(hub);
    if let Some(pool) = hub.pool {
        text.push_str(&format!(
            " ({} of {} W allocated)",
            milli(pool.allocated_mw),
            milli(pool.budget_mw)
        ));
    }
    text
}

pub fn size(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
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
    fn numbers_drop_trailing_zeros() {
        assert_eq!(milli(3_250), "3.25");
        assert_eq!(milli(5_000), "5");
        assert_eq!(milli(500), "0.5");
        assert_eq!(milli(68_250), "68.25");
    }

    #[test]
    fn power_names_its_agreement_not_a_draw() {
        let pd = PortPower {
            agreement: PowerAgreement::Pd,
            millivolts: 20_000,
            milliamps: 3_250,
        };
        assert_eq!(power(pd), "PD 20 V 3.25 A");
        assert_eq!(watts(pd), "65 W");
        let type_c = PortPower {
            agreement: PowerAgreement::TypeC,
            millivolts: 5_000,
            milliamps: 1_500,
        };
        assert_eq!(power(type_c), "USB-C 5 V 1.5 A");
    }

    #[test]
    fn time_left_rounds_to_minutes() {
        let now = DateTime::from_timestamp_secs(1_800_000_000).unwrap();
        let after = |secs| remaining(now + chrono::TimeDelta::seconds(secs), now);
        assert_eq!(after(-5), None);
        assert_eq!(after(20), Some("<1 min".into()));
        assert_eq!(after(7 * 60 + 10), Some("~7 min".into()));
        assert_eq!(after(95 * 60), Some("~1 h 35 min".into()));
    }

    #[test]
    fn rates_use_the_larger_unit_when_it_is_whole() {
        assert_eq!(rate(10_000), "10 Gb/s");
        assert_eq!(rate(480), "480 Mb/s");
        assert_eq!(rate(12), "12 Mb/s");
    }
}
