//! Presentation rules shared by the window, the tray and the Activity window. They match the
//! macOS app's `Device.swift` and `OperationRun.swift`.

use chrono::{DateTime, TimeDelta, Utc};
use iasis_api::{
    DeviceKind, DeviceMode, DfuAction, EraseVerdict, HubView, Image, JobKind, JobRecord,
    OperationState, OperationStep, OperationSummary, Planned, Port, PortPower, PortStatus,
    PortView, PowerAgreement, PowerPolicy, Prerequisite, Progress, Request, Selection, SetupAction,
    SetupChoices, SharingPort, Shortage, State, StepKind, StepState, Supply, SupplyProfile,
    SupplyVoltage, Target, UsbIdentity, UsbLink,
};

use crate::locales;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId {
    pub hub: String,
    pub port: Port,
}

/// One port of one hub and what is on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub hub_title: String,
    pub hub: String,
    pub session: Option<u32>,
    pub port: PortView,
    pub job: Option<JobRecord>,
    /// Present only while the agent shares with this device: a booted Apple device on USB,
    /// with sharing on.
    pub sharing: Option<SharingPort>,
    pub needs: Option<Prerequisite>,
}

impl Device {
    pub fn id(&self) -> DeviceId {
        DeviceId {
            hub: self.hub.clone(),
            port: self.port.number,
        }
    }

    pub fn shares_internet(&self) -> bool {
        self.sharing.as_ref().is_some_and(|sharing| sharing.active)
    }

    /// During a restart the agent retains the identity while the port is unoccupied.
    pub fn is_present(&self) -> bool {
        self.port.enabled && (self.port.occupied || self.port.device.is_some())
    }

    pub fn name(&self) -> Option<&str> {
        if !self.port.enabled {
            None
        } else if self.port.status == PortStatus::Identifying {
            Some("Identifying…")
        } else if self.is_supply() {
            Some("Power Supply")
        } else {
            self.port
                .device
                .as_deref()
                .or(self.port.occupied.then_some("Unknown Device"))
        }
    }

    /// The hub drives the port itself and doesn't look for a device.
    fn is_supply(&self) -> bool {
        self.port.occupied && matches!(self.port.power_policy, PowerPolicy::Supply(_))
    }

    pub fn power_rating(&self) -> String {
        match (self.port.feed, self.port.power) {
            _ if !self.port.enabled => "Off".into(),
            (Supply::Host, _) => "Host".into(),
            (Supply::External, Some(power)) if power.agreement != PowerAgreement::Supply => {
                watts(power.milliwatts())
            }
            (Supply::External, _) => "PD IN".into(),
            (Supply::Off, _) => String::new(),
        }
    }

    pub fn power(&self) -> String {
        match self.port.feed {
            Supply::Host => "Host · 5 V shared".into(),
            Supply::External => match &self.port.power {
                Some(power) => format!("PD IN · {}", power_reading(power)),
                None => "PD IN".into(),
            },
            Supply::Off => match self.port.power_policy {
                PowerPolicy::Supply(setting) if !self.port.enabled => format!(
                    "Off · {} V / {} saved",
                    scaled(setting.millivolts.into(), 1000),
                    amps(setting.milliamps.into()),
                ),
                _ => "Off".into(),
            },
        }
    }

    pub fn output(&self) -> Option<&'static str> {
        let PortStatus::Supplying { voltage } = self.port.status else {
            return None;
        };
        Some(match voltage {
            SupplyVoltage::AtSetpoint => "At setpoint",
            SupplyVoltage::Below => "Below setpoint",
            SupplyVoltage::Above => "Above setpoint",
            SupplyVoltage::Unavailable => "Unavailable",
        })
    }

    /// The device-kind icon for anything attached. A device the agent hasn't identified gets
    /// the unknown icon.
    pub fn kind(&self) -> Option<&'static str> {
        if self.is_supply() {
            return Some("ac-adapter-symbolic");
        }
        self.is_present().then(|| kind_icon(self.port.kind))
    }

    pub fn state(&self) -> Option<&'static str> {
        Some(match self.port.mode? {
            DeviceMode::Dfu => "DFU",
            DeviceMode::PortDfu => "Port DFU",
            DeviceMode::Recovery => "Recovery",
            DeviceMode::Restore => "Restore",
            DeviceMode::Booted => "Booted",
        })
    }

    /// Matches the hexadecimal ECID shown in Apple Configurator.
    pub fn ecid(&self) -> Option<String> {
        let ecid = u64::from_str_radix(self.port.ecid.as_deref()?, 16).ok()?;
        Some(format!("0x{ecid:X}"))
    }

    pub fn note(&self) -> Option<Note> {
        if let Some(fault) = &self.port.fault {
            return Some(Note {
                alert: true,
                ..Note::new(fault)
            });
        }
        self.port.hint.as_ref().map(|hint| Note {
            text: hint.title.clone(),
            detail: Some(hint.detail.clone()),
            alert: false,
        })
    }

    pub fn mark(&self) -> Mark {
        match self.port.status {
            PortStatus::Working { .. } if self.port.intervention().is_some() => Mark::Intervention,
            PortStatus::Working { percent, .. } => {
                Mark::Progress(percent.filter(|p| *p > 0).map(|p| f64::from(p) / 100.0))
            }
            PortStatus::WaitingForImage | PortStatus::Restarting | PortStatus::EnteringDfu => {
                Mark::Progress(None)
            }
            PortStatus::DfuUnconfirmed => Mark::Unconfirmed,
            PortStatus::Finished { .. } => self
                .port
                .operation()
                .map_or(Mark::None, |op| op.state.into()),
            _ => Mark::None,
        }
    }

    pub fn activity(&self) -> Option<String> {
        Some(match self.port.status {
            PortStatus::WaitingForImage => "Waiting for Image".into(),
            PortStatus::Restarting => "Restarting".into(),
            PortStatus::EnteringDfu => "Entering DFU".into(),
            PortStatus::DfuUnconfirmed => "DFU Unconfirmed".into(),
            PortStatus::Working { kind, percent, .. } => {
                if let Some(message) = self.port.intervention() {
                    message.into()
                } else {
                    match kind {
                        JobKind::AdvanceSetup => "Advancing Setup".into(),
                        JobKind::Restore => working_title(StepKind::Restore, percent),
                        JobKind::Revive => working_title(StepKind::Revive, percent),
                    }
                }
            }
            PortStatus::Finished { .. } => {
                let op = self.port.operation()?;
                format!("{} {}", operation_title(op.kind), op.status.to_lowercase())
            }
            _ => return None,
        })
    }

    pub fn summary(&self) -> Option<String> {
        self.activity()
            .or_else(|| self.note().map(|note| note.text))
    }

    pub fn installed_system(&self) -> Option<String> {
        let run = &self.job.as_ref()?.run;
        if !run.installed() {
            return None;
        }
        let system = run.steps.first()?.system.as_ref()?;
        Some(format!("{} {}", system.os, system.version))
    }

    pub fn restore_target(&self) -> Target {
        Target {
            port: self.port.number,
            generation: self.port.generation,
            ecid: self
                .port
                .ecid
                .as_deref()
                .and_then(|ecid| u64::from_str_radix(ecid, 16).ok()),
        }
    }

    pub fn has_identity(&self) -> bool {
        self.port.mode.is_some()
            || self.port.system.is_some()
            || self.port.usb_device.is_some()
            || self.port.serial.is_some()
            || self.ecid().is_some()
    }

    pub fn appears_in_status_menu(&self) -> bool {
        self.is_present()
            || self.port.fault.is_some()
            || matches!(self.port.status, PortStatus::Working { .. })
    }
}

/// The one note after a device's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub detail: Option<String>,
    pub alert: bool,
}

impl Note {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            detail: None,
            alert: false,
        }
    }
}

/// The row's one mark for an operation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    None,
    /// Restore progress as a fraction, or `None` while the operation runs without one.
    Progress(Option<f64>),
    Complete,
    Intervention,
    Failed,
    Unconfirmed,
}

impl From<OperationState> for Mark {
    fn from(state: OperationState) -> Self {
        match state {
            OperationState::Running => Self::Progress(None),
            OperationState::Complete => Self::Complete,
            OperationState::Intervention => Self::Intervention,
            OperationState::Failed => Self::Failed,
            OperationState::Unconfirmed => Self::Unconfirmed,
        }
    }
}

pub fn operation_title(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Restore => "Restore",
        JobKind::Revive => "Revive",
        JobKind::AdvanceSetup => "Advance Setup",
    }
}

pub fn fraction(progress: &Progress) -> Option<f64> {
    (progress.percent > 0).then(|| f64::from(progress.percent) / 100.0)
}

pub fn operation_mark(job: &JobRecord, op: &OperationSummary) -> Mark {
    if op.state == OperationState::Running && op.kind != JobKind::AdvanceSetup {
        let progress = job
            .run
            .active_restore()
            .and_then(|step| step.progress.as_ref());
        return Mark::Progress(progress.and_then(fraction));
    }
    op.state.into()
}

/// Capture the hub session and port generation so replacements cannot inherit pending actions.
pub fn selections(devices: &[&Device]) -> Option<Vec<Selection>> {
    let mut hubs: Vec<Selection> = Vec::new();
    for device in devices {
        let session = device.session?;
        let target = device.restore_target();
        match hubs.iter_mut().find(|hub| hub.hub == device.hub) {
            Some(hub) => hub.targets.push(target),
            None => hubs.push(Selection {
                hub: device.hub.clone(),
                session,
                targets: vec![target],
            }),
        }
    }
    Some(hubs)
}

#[derive(Clone, Debug, PartialEq)]
pub struct HubDevices {
    pub hub: HubView,
    pub devices: Vec<Device>,
}

pub fn hub_devices(state: &State) -> Vec<HubDevices> {
    state
        .hubs
        .iter()
        .map(|hub| {
            let devices = hub
                .ports
                .iter()
                .map(|port| Device {
                    hub_title: hub.title.clone(),
                    hub: hub.serial.clone(),
                    session: hub.session,
                    port: port.clone(),
                    job: port
                        .job
                        .and_then(|id| state.jobs.iter().rev().find(|job| job.id == id))
                        .cloned(),
                    sharing: state.sharing.as_ref().and_then(|sharing| {
                        sharing
                            .ports
                            .iter()
                            .find(|shared| shared.hub == hub.serial && shared.port == port.number)
                            .cloned()
                    }),
                    needs: state
                        .missing
                        .iter()
                        .find(|missing| port.needs.as_ref() == Some(&missing.id))
                        .cloned(),
                })
                .collect();
            HubDevices {
                hub: hub.clone(),
                devices,
            }
        })
        .collect()
}

#[cfg(test)]
pub fn devices(state: &State) -> Vec<Device> {
    hub_devices(state)
        .into_iter()
        .flat_map(|hub| hub.devices)
        .collect()
}

/// The download under way, as the window and tray show it.
pub struct Download {
    pub id: String,
    /// The image, such as `iPadOS 27.2.1`.
    pub title: String,
    pub fraction: f64,
    pub percent: u64,
    done: u64,
    bytes: u64,
    finish: Option<DateTime<Utc>>,
}

impl Download {
    pub fn new(state: &State) -> Option<Self> {
        let fetch = state.images.fetch.as_ref()?;
        let image = state
            .images
            .images
            .iter()
            .find(|image| image.id == fetch.id);
        Some(Self {
            id: fetch.id.clone(),
            title: image.map_or_else(
                || fetch.version.clone(),
                |image| image_title(&image.os, &image.version),
            ),
            fraction: if fetch.bytes > 0 {
                fetch.done as f64 / fetch.bytes as f64
            } else {
                0.0
            },
            percent: fetch.done.saturating_mul(100) / fetch.bytes.max(1),
            done: fetch.done,
            bytes: fetch.bytes,
            finish: fetch.estimated_completion_at,
        })
    }

    /// The line under the progress bar, such as `4.7 GB of 10.9 GB — About 4 min`.
    pub fn detail(&self, now: DateTime<Utc>) -> String {
        let size = format!("{} of {}", byte_count(self.done), byte_count(self.bytes));
        match minutes_remaining([self.finish], now) {
            Some(minutes) => format!("{size} — {}", about_minutes(minutes)),
            None => size,
        }
    }
}

/// Only retry a fault on its own. A group power-on skips enabled ports.
fn power_targets(rows: &[Device], on: bool) -> Vec<&Device> {
    let retry =
        on && matches!(rows, [device] if device.port.enabled && device.port.fault.is_some());
    let targets: Vec<_> = rows
        .iter()
        .filter(|d| d.port.enabled != on || retry)
        .collect();
    if targets.iter().all(|device| device.port.switchable) {
        targets
    } else {
        Vec::new()
    }
}

fn power_on_title(targets: &[&Device]) -> Option<String> {
    let name = if targets.first()?.port.enabled {
        "Retry Power"
    } else {
        "Turn Power On"
    };
    let outputs = targets
        .iter()
        .map(|device| device.port.power_policy.setpoint().map(|s| s.millivolts))
        .collect::<std::collections::BTreeSet<_>>();
    if outputs.iter().all(Option::is_none) {
        return Some(name.into());
    }
    let labels = outputs
        .into_iter()
        .map(|mv| match mv {
            None => "USB".into(),
            Some(mv) => format!("{} V", scaled(mv.into(), 1000)),
        })
        .collect::<Vec<_>>();
    Some(format!("{name} ({})", labels.join(", ")))
}

fn power_requests(targets: Vec<&Device>, on: bool) -> Vec<Request> {
    targets
        .into_iter()
        .map(|device| Request::Power {
            hub: device.hub.clone(),
            port: device.port.number,
            on,
            supply: device.port.power_policy.setpoint().filter(|_| on),
        })
        .collect()
}

/// What a selection allows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceActions {
    pub job: Option<u64>,
    /// One port is selected, with or without a device.
    pub label: bool,
    pub dfu: Option<Request>,
    pub restart: Option<Request>,
    pub power_on: Vec<Request>,
    pub power_off: Vec<Request>,
    power_on_title: Option<String>,
    pub power_cycle: Option<Request>,
    pub advance_setup: Option<Request>,
    pub revive: Option<Vec<Selection>>,
    pub restore: Option<Vec<Selection>>,
}

impl DeviceActions {
    pub fn power_labels(&self) -> [Option<&str>; 3] {
        [
            self.power_on_title.as_deref(),
            (!self.power_off.is_empty()).then_some("Turn Power Off"),
            self.power_cycle.as_ref().map(|_| "Cycle Power"),
        ]
    }

    pub fn new(rows: &[Device]) -> Self {
        let enable = power_targets(rows, true);
        let mut actions = Self {
            power_on_title: power_on_title(&enable),
            power_on: power_requests(enable, true),
            power_off: power_requests(power_targets(rows, false), false),
            ..Self::default()
        };
        if let [device] = rows {
            actions.job = device.job.as_ref().map(|job| job.id);
            actions.label = true;
        }
        let devices: Vec<&Device> = rows.iter().filter(|device| device.is_present()).collect();
        if devices.is_empty() || !devices.iter().all(|device| device.port.occupied) {
            return actions;
        }
        if let Some(hubs) = selections(&devices) {
            if rows.len() == 1 && rows[0].port.power_cycle {
                actions.power_cycle = Some(Request::PowerCycle { hubs: hubs.clone() });
            }
            if devices.iter().all(|device| device.port.restore) {
                actions.restore = Some(hubs.clone());
                actions.revive = Some(hubs.clone());
            }
            if devices.iter().all(|device| device.port.restart) {
                actions.restart = Some(Request::Restart { hubs });
            }
        }
        let entering: Vec<&Device> = devices
            .iter()
            .copied()
            .filter(|device| device.port.dfu != Some(DfuAction::Complete))
            .collect();
        if !entering.is_empty()
            && entering
                .iter()
                .all(|device| device.port.dfu == Some(DfuAction::Enter))
            && let Some(hubs) = selections(&entering)
        {
            actions.dfu = Some(Request::Dfu { hubs });
        }
        // Leave out devices that already have everything the restore settings ask for.
        if devices
            .iter()
            .all(|device| device.port.advance_setup.is_some())
        {
            let needing: Vec<&Device> = devices
                .iter()
                .copied()
                .filter(|device| device.port.advance_setup != Some(SetupAction::Complete))
                .collect();
            if let Some(hubs) = selections(&needing).filter(|hubs| !hubs.is_empty()) {
                actions.advance_setup = Some(Request::AdvanceSetup {
                    hubs,
                    setup: SetupChoices::default(),
                });
            }
        }
        actions
    }
}

/// What a hub's header calls out: an access error, else a power shortage.
pub fn hub_message(hub: &HubView) -> Option<&str> {
    hub.notice
        .as_deref()
        .or(hub.shortage.map(|reason| match reason {
            Shortage::NoPower => "Needs Power",
            Shortage::Limit => "Power Limit Reached",
        }))
}

pub struct RestoreConfirmation<'a> {
    pub planned: &'a [Planned],
}

impl RestoreConfirmation<'_> {
    pub const MESSAGE: &str = "This erases all data and can't be undone.";

    /// Names the model only when one device is planned.
    pub fn title(&self) -> String {
        let subject = match self.planned {
            [one] => one.device.as_deref().map_or_else(
                || "this device".into(),
                |name| format!("“{}”", short_name(name)),
            ),
            planned => format!("{} devices", planned.len()),
        };
        format!("Restore {subject}\nto factory settings?")
    }
}

/// A model name without its qualifier, such as `MacBook Air` for `MacBook Air (13-inch, M5)`.
pub(crate) fn short_name(name: &str) -> &str {
    name.split(" (").next().unwrap_or(name)
}

pub fn usb_id(device: &UsbIdentity) -> String {
    format!("{:04x}:{:04x}", device.vendor_id, device.product_id)
}

pub fn power_reading(power: &PortPower) -> String {
    let kind = match power.agreement {
        PowerAgreement::Pd | PowerAgreement::Supply => "",
        PowerAgreement::TypeC => "USB-C ",
    };
    format!("{kind}{}", profile(power.millivolts, power.milliamps))
}

pub fn supply_profile_reading(supply: SupplyProfile) -> String {
    profile(supply.millivolts, supply.milliamps)
}

/// Such as `15 V 3 A (45 W)`.
fn profile(millivolts: u16, milliamps: u16) -> String {
    let (millivolts, milliamps) = (u64::from(millivolts), u64::from(milliamps));
    format!(
        "{} V {} ({} W)",
        scaled(millivolts, 1000),
        amps(milliamps),
        scaled(millivolts * milliamps, 1_000_000)
    )
}

pub fn amps(milliamps: u64) -> String {
    if (1..1000).contains(&milliamps) {
        format!("{milliamps} mA")
    } else {
        format!("{} A", scaled(milliamps, 1000))
    }
}

/// `value / divisor` for a power-of-ten divisor, without trailing zeros.
pub fn scaled(value: u64, divisor: u64) -> String {
    let (whole, fraction) = (value / divisor, value % divisor);
    if fraction == 0 {
        return whole.to_string();
    }
    let width = divisor.ilog10() as usize;
    let digits = format!("{fraction:0width$}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

/// A measured voltage, such as `15.02 V`.
pub fn volts(millivolts: Option<u32>) -> String {
    millivolts.map_or_else(
        || "—".into(),
        |mv| format!("{:.2} V", f64::from(mv) / 1000.0),
    )
}

/// Rounded for a list, where [`power_reading`] gives the exact agreement.
pub fn watts(milliwatts: u32) -> String {
    format!("{} W", scaled(u64::from(milliwatts + 50) / 100, 10))
}

pub fn whole_watts(milliwatts: u32) -> u32 {
    (milliwatts + 500) / 1000
}

/// The port's USB connection, such as `USB 3 (10 Gb/s) · Debug USB`.
pub fn usb_title(port: &PortView) -> Option<String> {
    let Some(link) = port.link else {
        return port.debug_usb.then(|| "Debug USB".into());
    };
    let mut title = link_title(link, port.link_mbps);
    if port.debug_usb {
        title.push_str(" · Debug USB");
    }
    Some(title)
}

/// Such as "USB 3 (10 Gb/s)".
pub fn link_title(link: UsbLink, mbps: Option<u16>) -> String {
    let name = match link {
        UsbLink::Usb => "USB",
        UsbLink::Usb2 => "USB 2",
        UsbLink::Usb3 => "USB 3",
    };
    match mbps {
        Some(mbps) if mbps >= 1000 => format!("{name} ({} Gb/s)", mbps / 1000),
        Some(mbps) => format!("{name} ({mbps} Mb/s)"),
        None => name.to_owned(),
    }
}

/// The OS a step installs, or the language and region it sets.
pub fn step_detail(step: &OperationStep) -> Option<String> {
    if let Some(system) = &step.system {
        return Some(format!(
            "{} {} ({})",
            system.os, system.version, system.build
        ));
    }
    let language = step.language.as_ref()?;
    let region =
        locales::region_name(locales::region_of(&language.locale)).unwrap_or(&language.locale);
    Some(format!("{region} · {}", language.language))
}

pub fn state_title(step: &OperationStep) -> String {
    let kind = kind_title(step.kind);
    let subject = match step.kind {
        StepKind::CheckSetup => "Setup",
        StepKind::SetRegion => "Region",
        StepKind::Activate => "Activation",
        StepKind::RequestEnrollment => "Enrollment Request",
        _ => kind,
    };
    match step.state {
        StepState::Pending => format!("{kind} Pending"),
        StepState::Active if step.restarting() => "Restarting".into(),
        StepState::Active => kind_active_title(step.kind).into(),
        StepState::Complete => kind_completed_title(step.kind).into(),
        StepState::OnDevice => "Incomplete".into(),
        StepState::NotStarted => format!("{subject} didn't start"),
        StepState::Failed => format!("{subject} Failed"),
        StepState::Unconfirmed => format!("{subject} Unconfirmed"),
        StepState::Skipped => format!("{kind} Skipped"),
    }
}

pub fn is_active_restore(step: &OperationStep) -> bool {
    step.state == StepState::Active
        && step.installed_at.is_none()
        && matches!(step.kind, StepKind::Restore | StepKind::Revive)
}

pub fn active_restore_progress(step: &OperationStep) -> Option<&Progress> {
    step.progress.as_ref().filter(|_| is_active_restore(step))
}

pub fn kind_title(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Restore => "Restore",
        StepKind::Revive => "Revive",
        StepKind::CheckSetup => "Check Setup",
        StepKind::SetRegion => "Set Region",
        StepKind::Activate => "Activate",
        StepKind::RequestEnrollment => "Request Enrollment",
    }
}

fn kind_active_title(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Restore => "Restoring",
        StepKind::Revive => "Reviving",
        StepKind::CheckSetup => "Checking Setup",
        StepKind::SetRegion => "Setting Language & Region",
        StepKind::Activate => "Activating",
        StepKind::RequestEnrollment => "Requesting Enrollment",
    }
}

fn kind_completed_title(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Restore => "Restore Complete",
        StepKind::Revive => "Revive Complete",
        StepKind::CheckSetup => "Setup Checked",
        StepKind::SetRegion => "Language & Region Set",
        StepKind::Activate => "Activated",
        StepKind::RequestEnrollment => "Enrollment Requested",
    }
}

/// A step under way, such as `Restoring 43%`.
pub fn working_title(step: StepKind, percent: Option<u8>) -> String {
    if percent == Some(0) {
        return kind_active_title(step).into();
    }
    match percent {
        Some(percent) => format!("{} {percent}%", kind_active_title(step)),
        None if matches!(step, StepKind::Restore | StepKind::Revive) => {
            format!("Preparing {}", kind_title(step))
        }
        None => kind_active_title(step).into(),
    }
}

pub fn erase_title(erase: &EraseVerdict) -> String {
    match erase {
        EraseVerdict::Confirmed { .. } => "Erase confirmed".into(),
        EraseVerdict::Failed { evidence } if evidence.is_empty() => "Erase failed".into(),
        EraseVerdict::Failed { evidence } => format!("Erase failed: {evidence}"),
        EraseVerdict::Unconfirmed => "Erase not confirmed".into(),
    }
}

/// When each restore or revive under way among the devices should finish, if known.
pub fn restore_finishes<'a>(
    devices: impl IntoIterator<Item = &'a Device>,
) -> Vec<Option<DateTime<Utc>>> {
    devices
        .into_iter()
        .filter_map(|device| match device.port.status {
            PortStatus::Working {
                kind: JobKind::Restore | JobKind::Revive,
                percent: Some(_),
                finish_at,
                ..
            } => Some(finish_at),
            _ => None,
        })
        .collect()
}

/// Minutes until the last finish, while every finish is known and still ahead.
pub fn minutes_remaining(
    finishes: impl IntoIterator<Item = Option<DateTime<Utc>>>,
    now: DateTime<Utc>,
) -> Option<i64> {
    let seconds = iasis_api::restore_remaining_secs(finishes, now)?;
    Some(if seconds < 60 {
        0
    } else {
        (f64::from(seconds) / 60.0).round() as i64
    })
}

pub fn time_remaining(minutes: i64) -> String {
    format!("{} remaining", about_minutes(minutes))
}

/// The window subtitle while restores run, such as `3 restores — About 14 min remaining`.
pub fn restores_subtitle(count: usize, minutes: Option<i64>) -> String {
    let restores = if count == 1 {
        "1 restore".to_owned()
    } else {
        format!("{count} restores")
    };
    match (count, minutes) {
        (0, _) => String::new(),
        (_, None) => format!("{restores} in progress"),
        (_, Some(minutes)) => format!("{restores} — {}", time_remaining(minutes)),
    }
}

pub fn about_minutes(minutes: i64) -> String {
    if minutes == 0 {
        "Less than a minute".into()
    } else {
        format!("About {minutes} min")
    }
}

pub fn now() -> DateTime<Utc> {
    std::time::SystemTime::now().into()
}

/// How long a job ran, or has run so far.
pub fn job_duration(job: &JobRecord, now: DateTime<Utc>) -> TimeDelta {
    (job.finished_at.unwrap_or(now) - job.started_at).max(TimeDelta::zero())
}

/// A duration in abbreviated units, as macOS writes it: `1 hr, 5 min, 3 sec`.
pub fn duration_text(duration: TimeDelta) -> String {
    let seconds = duration.num_seconds().max(0);
    let parts: Vec<String> = [
        (seconds / 3600, "hr"),
        (seconds / 60 % 60, "min"),
        (seconds % 60, "sec"),
    ]
    .into_iter()
    .filter(|(value, _)| *value > 0)
    .map(|(value, unit)| format!("{value} {unit}"))
    .collect();
    if parts.is_empty() {
        "0 sec".into()
    } else {
        parts.join(", ")
    }
}

/// The local date and time to the second, in the locale's own formats.
pub fn local_time(at: DateTime<Utc>) -> String {
    gtk::glib::DateTime::from_unix_local(at.timestamp())
        .and_then(|local| local.format("%x %X"))
        .map(String::from)
        .unwrap_or_default()
}

pub fn image_title(os: &str, version: &str) -> String {
    if os.is_empty() {
        version.to_owned()
    } else {
        format!("{os} {version}")
    }
}

pub fn image_subtitle(image: &Image, fetch: Option<&iasis_api::Fetch>) -> String {
    let mut size = byte_count(image.bytes);
    if let Some(progress) = fetch.filter(|f| f.id == image.id) {
        size = format!("{} of {size}", byte_count(progress.done));
    }
    if let Some(summary) = &image.summary {
        format!("{summary} · {size}")
    } else {
        size
    }
}

pub fn images_summary(images: &[Image]) -> String {
    let held: Vec<&Image> = images.iter().filter(|image| image.ready).collect();
    match held.len() {
        0 => "0 images".into(),
        count => format!(
            "{count} image{} · {}",
            if count == 1 { "" } else { "s" },
            byte_count(held.iter().map(|image| image.bytes).sum())
        ),
    }
}

pub fn byte_count(bytes: u64) -> String {
    gtk::glib::format_size(bytes).to_string()
}

pub fn kind_icon(kind: Option<DeviceKind>) -> &'static str {
    match kind {
        Some(DeviceKind::IPad) => "computer-apple-ipad-symbolic",
        Some(DeviceKind::IPhone) => "phone-apple-iphone-symbolic",
        Some(DeviceKind::IPod) => "multimedia-player-apple-ipod-touch-symbolic",
        Some(kind) if kind.is_mac() => "computer-symbolic",
        Some(DeviceKind::HomePod | DeviceKind::HomePodMini) => "audio-speakers-symbolic",
        Some(DeviceKind::AppleTv) => "tv-symbolic",
        Some(DeviceKind::AppleWatch) => "preferences-system-time-symbolic",
        Some(DeviceKind::UsbHub) => "tools.iasis-usb-symbolic",
        Some(DeviceKind::Iasis) => "tools.iasis-symbolic",
        _ => UNKNOWN_ICON,
    }
}

pub const UNKNOWN_ICON: &str = "dialog-question-symbolic";

pub fn system_icon(os: &str) -> &'static str {
    match os {
        "macOS" => "computer-symbolic",
        "iPadOS" => "computer-apple-ipad-symbolic",
        "iOS" => "phone-apple-iphone-symbolic",
        "tvOS" => "tv-symbolic",
        "watchOS" => "preferences-system-time-symbolic",
        "HomePod Software" => "audio-speakers-symbolic",
        _ => "package-x-generic-symbolic",
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::fixtures;

    fn actions(devices: &[Device]) -> DeviceActions {
        DeviceActions::new(devices)
    }

    fn port(number: u8) -> Port {
        Port::try_from(number).unwrap()
    }

    /// The devices on the numbered ports of every hub.
    fn on(state: &State, ports: &[u8]) -> Vec<Device> {
        devices(state)
            .into_iter()
            .filter(|device| ports.contains(&device.port.number.number()))
            .collect()
    }

    fn target(number: u8, generation: u32, ecid: u64) -> Target {
        Target {
            port: port(number),
            generation,
            ecid: Some(ecid),
        }
    }

    fn at(seconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(seconds, 0).unwrap()
    }

    #[test]
    fn job_duration_stops_at_the_recorded_finish() {
        let jobs = fixtures::state().jobs;
        let now = jobs[0].started_at + TimeDelta::seconds(90);
        assert_eq!(job_duration(&jobs[1], now), TimeDelta::minutes(29));
        assert_eq!(job_duration(&jobs[0], now), TimeDelta::seconds(90));
        assert_eq!(
            job_duration(&jobs[0], now - TimeDelta::seconds(120)),
            TimeDelta::zero()
        );
    }

    /// One port the hub can't switch blocks the group. Only a fault on its own retries.
    #[test]
    fn power_requests_change_only_ports_the_hub_can_switch() {
        let mut state = fixtures::state();
        let hub = state.hubs[0].serial.clone();
        let command = |index: usize, on| Request::Power {
            hub: hub.clone(),
            port: Port::ALL[index],
            on,
            supply: None,
        };
        let list = devices(&state);
        assert_eq!(actions(&list[1..2]).power_off, [command(1, false)]);
        assert!(actions(&list[1..2]).power_on.is_empty());
        assert!(actions(&list[1..3]).power_off.is_empty());
        assert_eq!(actions(&list[4..5]).power_on, [command(4, true)]);

        state.hubs[0].ports[0].enabled = false;
        let list = devices(&state);
        let group = [list[0].clone(), list[1].clone(), list[4].clone()];
        assert_eq!(actions(&group).power_on, [command(0, true)]);
        state.hubs[0].ports[0].switchable = false;
        assert!(actions(&devices(&state)[..2]).power_on.is_empty());

        assert_eq!(
            actions(&list[1..2]).power_cycle,
            Some(Request::PowerCycle {
                hubs: selections(&[&list[1]]).unwrap()
            })
        );
        assert!(
            actions(&[list[1].clone(), list[3].clone()])
                .power_cycle
                .is_none()
        );
    }

    #[test]
    fn power_follows_the_port_feed_and_only_names_voltages_being_enabled() {
        let mut rows = devices(&fixtures::state());
        let supply = |millivolts| {
            PowerPolicy::Supply(iasis_api::Setpoint {
                millivolts,
                milliamps: 1000,
            })
        };
        assert_eq!(rows[1].power_rating(), "27 W");
        assert_eq!(rows[0].power_rating(), "");
        rows[0].port.feed = Supply::Host;
        assert_eq!(rows[0].power_rating(), "Host");
        assert_eq!(rows[0].power(), "Host · 5 V shared");
        rows[0].port.feed = Supply::Off;
        rows[0].port.enabled = false;
        rows[0].port.power_policy = supply(20_000);
        rows[4].port.power_policy = supply(9000);
        assert_eq!(rows[0].power_rating(), "Off");
        assert_eq!(rows[0].power(), "Off · 20 V / 1 A saved");
        assert_eq!(
            actions(&rows[4..]).power_labels()[0],
            Some("Retry Power (9 V)")
        );
        assert_eq!(
            actions(&rows).power_labels()[0],
            Some("Turn Power On (20 V)")
        );
        rows[1].port.enabled = false;
        assert_eq!(
            actions(&rows[1..2]).power_labels()[0],
            Some("Turn Power On")
        );
        assert_eq!(
            actions(&rows).power_labels()[0],
            Some("Turn Power On (USB, 20 V)")
        );
        rows[1].port.power_policy = supply(9000);
        let menu = actions(&rows);
        assert_eq!(menu.power_labels()[0], Some("Turn Power On (9 V, 20 V)"));
        rows[0].port.power_policy = supply(9000);
        rows[1].port.power_policy = supply(20_000);
        assert_eq!(menu.power_labels(), actions(&rows).power_labels());
        assert_ne!(menu, actions(&rows));
    }

    #[test]
    fn power_readings_mark_a_type_c_current_and_scale_their_units() {
        for (agreement, millivolts, milliamps, expected) in [
            (PowerAgreement::TypeC, 5000, 1500, "USB-C 5 V 1.5 A (7.5 W)"),
            (PowerAgreement::Pd, 20000, 780, "20 V 780 mA (15.6 W)"),
            (PowerAgreement::Pd, 20000, 2250, "20 V 2.25 A (45 W)"),
            (PowerAgreement::Pd, 20000, 0, "20 V 0 A (0 W)"),
            (PowerAgreement::Supply, 12000, 1500, "12 V 1.5 A (18 W)"),
        ] {
            let power = PortPower {
                agreement,
                millivolts,
                milliamps,
            };
            assert_eq!(power_reading(&power), expected);
        }
    }

    /// The port's status names the operation whose result the row shows.
    #[test]
    fn a_restored_device_still_shows_failed_setup() {
        let mut state = fixtures::state();
        let operation = |kind, result, status: &str, detail: Option<&str>| OperationSummary {
            kind,
            state: result,
            status: status.into(),
            detail: detail.map(Into::into),
        };
        let port = &mut state.hubs[0].ports[3];
        port.status = PortStatus::Finished {
            kind: JobKind::AdvanceSetup,
        };
        port.operations = vec![
            operation(JobKind::Restore, OperationState::Complete, "Complete", None),
            operation(
                JobKind::AdvanceSetup,
                OperationState::Failed,
                "Failed",
                Some("Invalid Profile (MCProfileErrorDomain 1000)"),
            ),
        ];
        let device = &devices(&state)[3];
        assert_eq!(device.mark(), Mark::Failed);
        assert_eq!(device.summary().as_deref(), Some("Advance Setup failed"));

        let port = &mut state.hubs[0].ports[3];
        port.status = PortStatus::Finished {
            kind: JobKind::Restore,
        };
        port.operations = vec![
            operation(
                JobKind::Restore,
                OperationState::Unconfirmed,
                "Unconfirmed",
                Some("Installation complete. Erase not confirmed."),
            ),
            operation(
                JobKind::AdvanceSetup,
                OperationState::Complete,
                "Complete",
                None,
            ),
        ];
        assert_eq!(devices(&state)[3].mark(), Mark::Unconfirmed);
    }

    #[test]
    fn a_live_prompt_takes_precedence_over_progress() {
        let mut state = fixtures::state();
        let instruction = "Unlock the iPad";
        state.hubs[0].ports[2].operations = vec![OperationSummary {
            kind: JobKind::Restore,
            state: OperationState::Intervention,
            status: "Waiting".into(),
            detail: Some(instruction.into()),
        }];
        let device = &devices(&state)[2];
        assert_eq!(device.summary().as_deref(), Some(instruction));
        assert_eq!(device.mark(), Mark::Intervention);
    }

    #[test]
    fn the_estimate_is_the_last_finish_while_every_active_restore_has_one() {
        let mut state = fixtures::state();
        let remaining =
            |state: &State, now| minutes_remaining(restore_finishes(&devices(state)), now);
        let working = |kind, finish_at| PortStatus::Working {
            kind,
            percent: Some(0),
            finish_at,
        };
        // The iPad's restore is due at 1000 s and a Mac's revive at 1090 s.
        state.hubs[0].ports[2].status = working(JobKind::Restore, Some(at(1000)));
        state.hubs[0].ports[3].status = working(JobKind::Revive, Some(at(1090)));
        assert_eq!(remaining(&state, at(935)), Some(3));
        assert_eq!(remaining(&state, at(999)), Some(2));
        assert_eq!(remaining(&state, at(1000)), None);

        // A restore with no estimate makes the whole estimate unknown.
        state.hubs[0].ports[1].status = working(JobKind::Restore, None);
        assert!(remaining(&state, at(935)).is_none());

        // Setup steps and finished restores leave the estimate. Under a minute reads as zero.
        state.hubs[0].ports[1].status = working(JobKind::AdvanceSetup, None);
        state.hubs[0].ports[2].status = PortStatus::Finished {
            kind: JobKind::Restore,
        };
        assert_eq!(remaining(&state, at(1030)), Some(1));
        assert_eq!(remaining(&state, at(1031)), Some(0));
        assert_eq!(remaining(&state, at(1090)), None);
    }

    #[test]
    fn a_restore_pins_every_attachment_across_hubs() {
        let mut state = fixtures::state();
        state.hubs[0].ports[1].restore = true;
        let mut other = state.hubs[0].clone();
        other.serial = "80000000A515000F".into();
        other.name = "Cart".into();
        other.session = Some(9);
        state.hubs.push(other);

        let targets = vec![
            target(2, 2, 0x0010_0000_a515_0007),
            target(4, 4, 0x0002_0000_a515_0009),
        ];
        assert_eq!(
            actions(&on(&state, &[2, 4])).restore,
            Some(vec![
                Selection {
                    hub: "A0000000A5150010".into(),
                    session: 77,
                    targets: targets.clone()
                },
                Selection {
                    hub: "80000000A515000F".into(),
                    session: 9,
                    targets
                },
            ])
        );
        let mixed = actions(&on(&state, &[3, 4]));
        assert!(mixed.restore.is_none() && mixed.revive.is_none());
        let ready = actions(&on(&state, &[2, 4]));
        assert_eq!(ready.restore, ready.revive);
        state.hubs[1].session = None;
        assert!(actions(&on(&state, &[2, 4])).restore.is_none());
    }

    #[test]
    fn actions_require_every_selected_device() {
        let mut state = fixtures::state();
        let hub = "A0000000A5150010";
        let all = actions(&devices(&state));
        let (mac, other) = (
            target(2, 2, 0x0010_0000_a515_0007),
            target(4, 4, 0x0002_0000_a515_0009),
        );
        assert!(all.dfu.is_none() && all.restart.is_none() && all.revive.is_none());
        let selection = |targets: Vec<Target>| {
            vec![Selection {
                hub: hub.into(),
                session: 77,
                targets,
            }]
        };
        let list = devices(&state);
        let pair = actions(&[list[1].clone(), list[3].clone()]);
        assert_eq!(
            pair.dfu,
            Some(Request::Dfu {
                hubs: selection(vec![other])
            })
        );
        assert_eq!(
            pair.restart,
            Some(Request::Restart {
                hubs: selection(vec![mac, other])
            })
        );
        assert_eq!(
            actions(&[list[3].clone()]).dfu,
            Some(Request::Dfu {
                hubs: selection(vec![other])
            })
        );
        state.hubs[0].ports[1].restore = true;
        assert_eq!(
            actions(&[devices(&state)[1].clone()]).restore,
            Some(selection(vec![mac]))
        );
    }

    #[test]
    fn enter_dfu_goes_only_to_devices_that_need_it() {
        let mut state = fixtures::state();
        let chosen = |state: &State| {
            let list = devices(state);
            vec![list[0].clone(), list[1].clone(), list[3].clone()]
        };
        let offered = actions(&chosen(&state));
        assert!(offered.restart.is_some());
        assert!(offered.restore.is_none());
        assert!(offered.revive.is_none() && offered.advance_setup.is_none());
        assert_eq!(
            offered.dfu,
            Some(Request::Dfu {
                hubs: selections(&[&devices(&state)[3]]).unwrap()
            })
        );
        state.hubs[0].ports[3].dfu = None;
        for mode in [DeviceMode::Dfu, DeviceMode::PortDfu] {
            state.hubs[0].ports[3].mode = Some(mode);
            assert!(actions(&chosen(&state)).dfu.is_none());
        }
        state.hubs[0].ports[3].dfu = Some(DfuAction::Enter);
        state.hubs[0].ports[1].dfu = None;
        state.hubs[0].ports[1].mode = Some(DeviceMode::PortDfu);
        assert!(actions(&chosen(&state)).dfu.is_none());
    }

    #[test]
    fn advance_setup_leaves_out_devices_with_nothing_left_to_set_up() {
        let mut state = fixtures::state();
        let offered = |state: &State, ports: &[u8]| -> Vec<u8> {
            match actions(&on(state, ports)).advance_setup {
                None => Vec::new(),
                Some(Request::AdvanceSetup { hubs, setup }) => {
                    assert!(setup.is_empty());
                    hubs.iter()
                        .flat_map(|hub| &hub.targets)
                        .map(|target| target.port.number())
                        .collect()
                }
                Some(request) => panic!("{request:?} is not Advance Setup"),
            }
        };
        state.hubs[0].ports[1].advance_setup = Some(SetupAction::Advance);
        state.hubs[0].ports[3].advance_setup = Some(SetupAction::Complete);
        assert_eq!(offered(&state, &[2, 4]), [2]);
        assert!(offered(&state, &[4]).is_empty());

        state.hubs[0].ports[2].advance_setup = Some(SetupAction::Check);
        assert_eq!(offered(&state, &[2, 3, 4]), [2, 3]);

        // A device that can't take Advance Setup withholds it.
        state.hubs[0].ports[3].advance_setup = None;
        assert!(offered(&state, &[2, 4]).is_empty());
    }
}
