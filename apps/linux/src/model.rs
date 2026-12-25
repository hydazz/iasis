//! Presentation rules shared by the window, the tray and the Activity window. They match the
//! macOS app's `Device.swift` and `OperationRun.swift`.

use chrono::{DateTime, TimeDelta, Utc};
use iasis_api::{
    DeviceKind, DeviceMode, DfuAction, EraseVerdict, HubView, Image, JobKind, JobRecord,
    OperationState, OperationStep, OperationSummary, Planned, Port, PortPower, PortStatus,
    PortView, PowerAgreement, PowerPolicy, Prerequisite, Progress, Request, Selection, SetupAction,
    SharingPort, Shortage, State, StepKind, StepState, Supply, SupplyProfile, SupplyVoltage,
    Target, UsbIdentity, UsbLink,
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
    pub hub_supply: Supply,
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

    pub fn name(&self) -> Option<String> {
        if !self.port.enabled {
            return None;
        }
        if let Some(name) = &self.port.device {
            return Some(name.clone());
        }
        if self.is_supply() {
            return Some("Power Supply".into());
        }
        if self.port.status == PortStatus::Identifying {
            return Some("Identifying…".into());
        }
        self.port.occupied.then(|| "Unknown Device".into())
    }

    pub fn is_supply(&self) -> bool {
        self.port.occupied && matches!(self.port.power_policy, PowerPolicy::Supply(_))
    }

    pub fn alternate_source(&self) -> Option<&'static str> {
        if self.port.enabled && self.port.feed != self.hub_supply {
            power_source(self.port.feed)
        } else {
            None
        }
    }

    pub fn power_rating(&self) -> String {
        if let Some(name) = self.alternate_source() {
            return name.into();
        }
        if let PowerPolicy::Supply(setting) = self.port.power_policy {
            return voltage_and_current(setting.millivolts, setting.milliamps);
        }
        self.port
            .power
            .map(|power| voltage_and_current(power.millivolts, power.milliamps))
            .unwrap_or_default()
    }

    /// Only Power and the tray spell these out beside the port.
    pub fn power_issue(&self) -> Option<String> {
        self.port.fault.clone().or_else(|| {
            (self.port.status == PortStatus::WaitingForPower).then(|| "Waiting for power".into())
        })
    }

    pub fn power_help(&self) -> Option<String> {
        if let Some(mut issue) = self.power_issue() {
            if self.port.status == PortStatus::WaitingForPower
                && let Some(hint) = &self.port.hint
            {
                issue.push_str(&format!(". {}", hint.detail));
            }
            return Some(issue);
        }
        if !self.port.enabled {
            return Some("Power off".into());
        }
        if let Some(power) = self.port.power {
            return Some(format!(
                "{} {}",
                power_title_for(power.agreement),
                power_reading(power)
            ));
        }
        power_source(self.port.feed).map(|source| format!("{source} power"))
    }

    pub fn output(&self) -> Option<&'static str> {
        let PortStatus::Supplying { voltage } = self.port.status else {
            return None;
        };
        Some(match voltage {
            SupplyVoltage::AtSetpoint => return None,
            SupplyVoltage::Below => "Below setpoint",
            SupplyVoltage::Above => "Above setpoint",
            SupplyVoltage::Unavailable => "Voltage unavailable",
        })
    }

    pub fn kind(&self) -> Option<&'static str> {
        self.is_present().then(|| {
            if self.is_supply() {
                crate::row::PLUG_ICON
            } else {
                kind_icon(self.port.kind)
            }
        })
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
                if let Some(instruction) = self.port.intervention() {
                    return Some(instruction.into());
                }
                format!("{} {}", operation_title(op.kind), op.status.to_lowercase())
            }
            _ => return None,
        })
    }

    /// The result that needs attention wins over an idle mode. The inspector keeps
    /// the complete instruction and the outcome of each step.
    pub fn row_status(&self) -> Option<String> {
        let port = &self.port;
        if port.status == PortStatus::WaitingForPower || !port.enabled {
            return None;
        }
        if let Some(op) = port.operation() {
            let action = match op.kind {
                JobKind::AdvanceSetup => "Setup",
                kind => operation_title(kind),
            };
            match op.state {
                OperationState::Intervention => return Some(op.status.clone()),
                OperationState::Failed => return Some(format!("{action} Failed")),
                OperationState::Unconfirmed => return Some(format!("{action} Unconfirmed")),
                _ => {}
            }
        }
        if let Some(hint) = &port.hint {
            return Some(hint.title.clone());
        }
        match port.status {
            PortStatus::DfuUnconfirmed | PortStatus::WaitingForImage => self.activity(),
            PortStatus::Supplying { .. } => self.output().map(str::to_owned),
            _ => None,
        }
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
fn selections(devices: &[&Device]) -> Option<Vec<Selection>> {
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
    (!hubs.is_empty()).then_some(hubs)
}

#[derive(Clone, Debug, PartialEq)]
pub struct HubDevices {
    pub hub: HubView,
    pub updating: bool,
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
                    hub_supply: hub.supply,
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
                updating: state.updating_hubs.contains(&hub.serial),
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
    /// The image, such as `iPadOS 27.2.1`.
    pub title: String,
    pub fraction: f64,
    pub percent: u64,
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
        })
    }
}

/// Only retry a fault on its own. A group power-on skips enabled ports.
fn power_targets(rows: &[Device], on: bool) -> Option<Vec<&Device>> {
    let retry =
        on && matches!(rows, [device] if device.port.enabled && device.port.fault.is_some());
    rows.iter()
        .filter(|d| d.port.enabled != on || retry)
        .map(|d| d.port.switchable.then_some(d))
        .collect()
}

fn power_on_title(targets: &[&Device], multiple: bool) -> Option<String> {
    Some(if targets.first()?.port.enabled {
        "Retry Power".into()
    } else {
        power_title(targets.len(), multiple, "On")
    })
}

fn power_title(count: usize, multiple: bool, state: &str) -> String {
    if multiple {
        let ports = if count == 1 { "Port" } else { "Ports" };
        format!("Turn {count} {ports} {state}")
    } else {
        format!("Turn Power {state}")
    }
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
    multiple: bool,
    pub dfu: Option<Vec<Selection>>,
    pub restart: Option<Vec<Selection>>,
    pub power_on: Vec<Request>,
    pub power_off: Vec<Request>,
    power_on_title: Option<String>,
    power_off_title: Option<String>,
    pub power_cycle: Option<Vec<Selection>>,
    pub advance_setup: Option<Vec<Selection>>,
    pub restore: Option<Vec<Selection>>,
}

impl DeviceActions {
    pub fn device_labels(&self) -> [String; 5] {
        let suffix = |targets: &Option<Vec<Selection>>, connector: &str| {
            let Some(hubs) = targets.as_ref().filter(|_| self.multiple) else {
                return String::new();
            };
            let count = hubs.iter().map(|hub| hub.targets.len()).sum::<usize>();
            format!(
                "{connector} {count} Device{}",
                if count == 1 { "" } else { "s" }
            )
        };
        let install = suffix(&self.restore, "");
        [
            format!("Restore{install}…"),
            format!("Revive{install}"),
            format!("Enter DFU{}", suffix(&self.dfu, " on")),
            format!("Restart{}", suffix(&self.restart, "")),
            format!("Advance Setup{}", suffix(&self.advance_setup, " on")),
        ]
    }

    pub fn power_labels(&self) -> [Option<&str>; 3] {
        [
            self.power_on_title.as_deref(),
            self.power_off_title.as_deref(),
            self.power_cycle.as_ref().map(|_| "Cycle Power"),
        ]
    }

    pub fn new(rows: &[Device]) -> Self {
        let enable = power_targets(rows, true).unwrap_or_default();
        let disable = power_targets(rows, false).unwrap_or_default();
        let multiple = rows.len() > 1;
        let mut actions = Self {
            multiple,
            power_on_title: power_on_title(&enable, multiple),
            power_off_title: (!disable.is_empty())
                .then(|| power_title(disable.len(), multiple, "Off")),
            power_on: power_requests(enable, true),
            power_off: power_requests(disable, false),
            ..Self::default()
        };
        if let [device] = rows {
            actions.job = device.job.as_ref().map(|job| job.id);
            actions.label = true;
        }
        let devices: Vec<&Device> = rows
            .iter()
            .filter(|d| d.is_present() && !d.is_supply())
            .collect();
        if let [device] = rows
            && device.port.occupied
            && device.port.power_cycle
        {
            actions.power_cycle = selections(&[device]);
        }
        // A retained identity is still selected during a restart, but the hub
        // can't act on it until it is attached again.
        let targets = |needed: &[&Device], accepts: fn(&PortView) -> bool| {
            if needed.iter().all(|d| d.port.occupied && accepts(&d.port)) {
                selections(needed)
            } else {
                None
            }
        };
        actions.restore = targets(&devices, |p| p.restore);
        actions.restart = targets(&devices, |p| p.restart);
        let entering: Vec<_> = devices
            .iter()
            .copied()
            .filter(|device| !device.port.occupied || device.port.dfu != Some(DfuAction::Complete))
            .collect();
        actions.dfu = targets(&entering, |p| p.dfu == Some(DfuAction::Enter));
        let setup: Vec<_> = devices
            .into_iter()
            .filter(|device| {
                !device.port.occupied || device.port.advance_setup != Some(SetupAction::Complete)
            })
            .collect();
        actions.advance_setup = targets(&setup, |p| p.advance_setup.is_some());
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

pub fn power_source(feed: Supply) -> Option<&'static str> {
    match feed {
        Supply::Host => Some("Host"),
        Supply::External => Some("External"),
        Supply::Off => None,
    }
}

pub fn power_title_for(agreement: PowerAgreement) -> &'static str {
    match agreement {
        PowerAgreement::Pd => "PD Contract",
        PowerAgreement::TypeC => "Advertised Power",
        PowerAgreement::Supply => "Setpoint",
    }
}

fn voltage_and_current(millivolts: u16, milliamps: u16) -> String {
    format!(
        "{} V {}",
        scaled(millivolts.into(), 1000),
        amps(milliamps.into())
    )
}

pub fn power_reading(power: PortPower) -> String {
    if power.agreement == PowerAgreement::Supply {
        voltage_and_current(power.millivolts, power.milliamps)
    } else {
        profile(power.millivolts, power.milliamps)
    }
}

pub fn supply_profile_reading(supply: SupplyProfile) -> String {
    profile(supply.millivolts, supply.milliamps)
}

/// Such as `15 V 3 A (45 W)`.
fn profile(millivolts: u16, milliamps: u16) -> String {
    let microwatts = u64::from(millivolts) * u64::from(milliamps);
    format!(
        "{} ({} W)",
        voltage_and_current(millivolts, milliamps),
        scaled(microwatts, 1_000_000)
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

/// The port's USB connection, such as `USB 3 (10 Gb/s), Debug USB`.
pub fn usb_title(port: &PortView) -> Option<String> {
    let Some(link) = port.link else {
        return port.debug_usb.then(|| "Debug USB".into());
    };
    let mut title = link_title(link, port.link_mbps);
    if port.debug_usb {
        title.push_str(", Debug USB");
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

/// Round live estimates to minutes. An elapsed estimate is no longer useful.
pub fn minutes_remaining(finish: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Option<i64> {
    let seconds = iasis_api::restore_remaining_secs([finish], now)?;
    Some(if seconds < 60 {
        0
    } else {
        (f64::from(seconds) / 60.0).round() as i64
    })
}

pub fn time_remaining(minutes: i64) -> String {
    format!("{} remaining", about_minutes(minutes))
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

pub fn port_location(hub: &str, port: Port) -> String {
    format!("{hub} · {}", port.number())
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
        if let Some(minutes) = minutes_remaining(progress.estimated_completion_at, now()) {
            size.push_str(&format!(" · {}", time_remaining(minutes)));
        }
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
        Some(DeviceKind::IPad) => TABLET_ICON,
        Some(DeviceKind::IPhone) => "phone-apple-iphone-symbolic",
        Some(DeviceKind::IPod) => "multimedia-player-apple-ipod-touch-symbolic",
        Some(DeviceKind::MacBook) => "tools.iasis-laptop-symbolic",
        Some(DeviceKind::MacPro) => "tools.iasis-pc-case-symbolic",
        Some(kind) if kind.is_mac() => "computer-symbolic",
        Some(DeviceKind::HomePod | DeviceKind::HomePodMini) => "audio-speakers-symbolic",
        Some(DeviceKind::AppleTv) => "tv-symbolic",
        Some(DeviceKind::AppleWatch) => WATCH_ICON,
        Some(DeviceKind::AppleVision) => GOGGLES_ICON,
        Some(DeviceKind::UsbHub) => crate::row::LINK_ICON,
        Some(DeviceKind::Iasis) => "tools.iasis-symbolic",
        _ => UNKNOWN_ICON,
    }
}

pub const UNKNOWN_ICON: &str = "dialog-question-symbolic";
pub const ARCHIVE_ICON: &str = "tools.iasis-file-archive-symbolic";
const TABLET_ICON: &str = "tools.iasis-tablet-symbolic";
const WATCH_ICON: &str = "tools.iasis-watch-symbolic";
const GOGGLES_ICON: &str = "tools.iasis-rectangle-goggles-symbolic";

pub fn system_icon(os: &str) -> &'static str {
    match os {
        "macOS" => "computer-symbolic",
        "iPadOS" => TABLET_ICON,
        "iOS" => "phone-apple-iphone-symbolic",
        "tvOS" => "tv-symbolic",
        "watchOS" => WATCH_ICON,
        "visionOS" => GOGGLES_ICON,
        "HomePod Software" => "audio-speakers-symbolic",
        _ => ARCHIVE_ICON,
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
    fn attachment_name_follows_discovery() {
        let mut device = devices(&fixtures::state()).remove(0);
        device.port.occupied = true;
        device.port.device = None;
        device.port.status = PortStatus::Identifying;
        assert_eq!(device.name().as_deref(), Some("Identifying…"));
        device.port.status = PortStatus::Idle;
        assert_eq!(device.name().as_deref(), Some("Unknown Device"));
        device.port.device = Some("USB Serial".into());
        assert_eq!(device.name().as_deref(), Some("USB Serial"));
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

        assert_eq!(actions(&list[1..2]).power_cycle, selections(&[&list[1]]));
        assert!(
            actions(&[list[1].clone(), list[3].clone()])
                .power_cycle
                .is_none()
        );
    }

    #[test]
    fn power_marks_the_actual_feed_and_commands_keep_the_setpoint() {
        let mut rows = devices(&fixtures::state());
        let supply = |millivolts| {
            PowerPolicy::Supply(iasis_api::Setpoint {
                millivolts,
                milliamps: 1000,
            })
        };
        assert_eq!(rows[1].power_rating(), "9 V 3 A");
        assert_eq!(rows[0].power_rating(), "");
        rows[0].hub_supply = Supply::Host;
        rows[0].port.feed = Supply::Host;
        assert_eq!(rows[0].power_rating(), "");
        assert_eq!(rows[0].power_help().as_deref(), Some("Host power"));
        rows[0].hub_supply = Supply::External;
        assert_eq!(rows[0].power_rating(), "Host");
        assert_eq!(power_source(rows[0].port.feed), Some("Host"));
        rows[0].port.feed = Supply::Off;
        rows[0].port.enabled = false;
        rows[0].port.power_policy = supply(20_000);
        rows[4].port.power_policy = supply(9000);
        assert_eq!(rows[0].power_rating(), "20 V 1 A");
        assert!(rows[0].name().is_none());
        assert_eq!(rows[0].power_issue(), None);
        assert_eq!(rows[0].power_help().as_deref(), Some("Power off"));
        assert!(rows[0].row_status().is_none());
        assert_eq!(actions(&rows[4..]).power_labels()[0], Some("Retry Power"));
        assert_eq!(actions(&rows).power_labels()[0], Some("Turn 1 Port On"));
        rows[1].port.enabled = false;
        assert_eq!(
            actions(&rows[1..2]).power_labels()[0],
            Some("Turn Power On")
        );
        assert_eq!(actions(&rows).power_labels()[0], Some("Turn 2 Ports On"));
        rows[1].port.power_policy = supply(9000);
        let menu = actions(&rows);
        assert_eq!(menu.power_labels()[0], Some("Turn 2 Ports On"));
        rows[0].port.power_policy = supply(9000);
        rows[1].port.power_policy = supply(20_000);
        assert_eq!(menu.power_labels(), actions(&rows).power_labels());
        assert_ne!(menu, actions(&rows));
    }

    #[test]
    fn a_waiting_port_is_enabled_and_can_be_switched_off() {
        let mut row = devices(&fixtures::state()).remove(1);
        row.port.status = PortStatus::WaitingForPower;
        row.port.hint = row.port.connection_hint(Supply::External);
        row.port.feed = Supply::Off;
        row.port.power = None;
        row.port.power_cycle = false;
        assert_eq!(row.power_issue().as_deref(), Some("Waiting for power"));
        assert!(row.row_status().is_none());
        assert!(power_source(row.port.feed).is_none());
        assert_eq!(
            actions(&[row]).power_labels(),
            [None, Some("Turn Power Off"), None]
        );
    }

    #[test]
    fn power_readings_mark_a_type_c_current_and_scale_their_units() {
        for (agreement, millivolts, milliamps, expected) in [
            (PowerAgreement::Pd, 15000, 2330, "15 V 2.33 A (34.95 W)"),
            (PowerAgreement::TypeC, 5000, 1500, "5 V 1.5 A (7.5 W)"),
            (PowerAgreement::Pd, 20000, 780, "20 V 780 mA (15.6 W)"),
            (PowerAgreement::Pd, 20000, 2250, "20 V 2.25 A (45 W)"),
            (PowerAgreement::Pd, 20000, 0, "20 V 0 A (0 W)"),
            (PowerAgreement::Supply, 12000, 1500, "12 V 1.5 A"),
        ] {
            let power = PortPower {
                agreement,
                millivolts,
                milliamps,
            };
            assert_eq!(power_reading(power), expected);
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
        assert_eq!(device.row_status().as_deref(), Some("Setup Failed"));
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
        assert_eq!(
            devices(&state)[3].row_status().as_deref(),
            Some("Restore Unconfirmed")
        );
    }

    #[test]
    fn a_live_prompt_takes_precedence_over_progress() {
        let mut state = fixtures::state();
        let instruction = "Unlock the iPad";
        state.hubs[0].ports[2].operations = vec![OperationSummary {
            kind: JobKind::Restore,
            state: OperationState::Intervention,
            status: "Unlock".into(),
            detail: Some(instruction.into()),
        }];
        let device = &devices(&state)[2];
        assert_eq!(device.row_status().as_deref(), Some("Unlock"));
        assert_eq!(device.summary().as_deref(), Some(instruction));
        assert_eq!(device.mark(), Mark::Intervention);
    }

    #[test]
    fn an_individual_estimate_expires_at_its_finish() {
        let finish = Some(at(1090));
        assert_eq!(minutes_remaining(finish, at(935)), Some(3));
        assert_eq!(minutes_remaining(finish, at(1030)), Some(1));
        assert_eq!(minutes_remaining(finish, at(1031)), Some(0));
        assert_eq!(minutes_remaining(finish, at(1090)), None);
        assert_eq!(minutes_remaining(None, at(935)), None);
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
        assert!(mixed.restore.is_none());
        state.hubs[1].session = None;
        assert!(actions(&on(&state, &[2, 4])).restore.is_none());
    }

    #[test]
    fn counts_and_requests_skip_only_empty_or_satisfied_targets() {
        let mut state = fixtures::state();
        state.hubs[0].ports[1].restore = true;
        let rows = on(&state, &[1, 2, 4]);
        let offered = actions(&rows);
        assert_eq!(rows[1].state(), Some("DFU"));
        assert!(rows[1].row_status().is_none());
        assert_eq!(
            offered.device_labels(),
            [
                "Restore 2 Devices…",
                "Revive 2 Devices",
                "Enter DFU on 1 Device",
                "Restart 2 Devices",
                "Advance Setup",
            ]
        );
        assert_eq!(offered.restore, selections(&[&rows[1], &rows[2]]));
        assert_eq!(offered.restart, offered.restore);
        assert_eq!(offered.dfu, selections(&[&rows[2]]));
        assert_eq!(offered.power_labels()[1], Some("Turn 3 Ports Off"));
        assert_eq!(offered.power_off.len(), 3);

        // A retained identity is not an empty socket or a confirmed DFU device.
        state.hubs[0].ports[1].occupied = false;
        let pending = actions(&on(&state, &[1, 2, 4]));
        assert!(pending.dfu.is_none() && pending.restart.is_none() && pending.restore.is_none());
        assert!(actions(&on(&state, &[2, 3])).power_off.is_empty());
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
        assert!(all.dfu.is_none() && all.restart.is_none());
        let selection = |targets: Vec<Target>| {
            vec![Selection {
                hub: hub.into(),
                session: 77,
                targets,
            }]
        };
        let list = devices(&state);
        let pair = actions(&[list[1].clone(), list[3].clone()]);
        assert_eq!(pair.dfu, Some(selection(vec![other])));
        assert_eq!(pair.restart, Some(selection(vec![mac, other])));
        assert_eq!(
            actions(&[list[3].clone()]).dfu,
            Some(selection(vec![other]))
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
        assert!(offered.advance_setup.is_none());
        assert_eq!(offered.dfu, selections(&[&devices(&state)[3]]));
        state.hubs[0].ports[3].dfu = None;
        for mode in [DeviceMode::Dfu, DeviceMode::PortDfu] {
            state.hubs[0].ports[3].mode = Some(mode);
            assert!(actions(&chosen(&state)).dfu.is_none());
        }
        state.hubs[0].ports[3].dfu = Some(DfuAction::Enter);
        // The displayed mode survives even when the agent can no longer confirm it.
        state.hubs[0].ports[1].dfu = None;
        assert!(actions(&chosen(&state)).dfu.is_none());
    }

    #[test]
    fn advance_setup_leaves_out_devices_with_nothing_left_to_set_up() {
        let mut state = fixtures::state();
        let offered = |state: &State, ports: &[u8]| -> Vec<u8> {
            match actions(&on(state, ports)).advance_setup {
                None => Vec::new(),
                Some(hubs) => hubs
                    .iter()
                    .flat_map(|hub| &hub.targets)
                    .map(|target| target.port.number())
                    .collect(),
            }
        };
        state.hubs[0].ports[1].advance_setup = Some(SetupAction::Advance);
        state.hubs[0].ports[3].advance_setup = Some(SetupAction::Complete);
        assert_eq!(offered(&state, &[2, 4]), [2]);
        assert_eq!(
            actions(&on(&state, &[2, 4])).device_labels()[4],
            "Advance Setup on 1 Device"
        );
        assert!(offered(&state, &[4]).is_empty());

        state.hubs[0].ports[2].advance_setup = Some(SetupAction::Check);
        assert_eq!(offered(&state, &[2, 3, 4]), [2, 3]);

        // A device that can't take Advance Setup withholds it.
        state.hubs[0].ports[3].advance_setup = None;
        assert!(offered(&state, &[2, 4]).is_empty());
    }
}
