//! Presentation rules shared by the window, the tray and the Activity window. They match the
//! macOS app's `Device.swift` and `OperationRun.swift`.

use chrono::{DateTime, Utc};
use iasis_api::{
    Confirmed, DeviceKind, DeviceMode, EraseVerdict, HubView, Image, JobKind, JobRecord, Offer,
    OperationRun, OperationStep, Outcome, PairingPrompt, Planned, Port, PortPower, PortStatus,
    PortView, PowerAgreement, Prerequisite, Progress, Release, Request, RestoreOptions, Selection,
    SetupAction, SetupChoices, SharingPort, Shortage, State, StepKind, StepState, Target, UsbLink,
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

    pub fn run(&self) -> Option<&OperationRun> {
        self.port.run.as_ref()
    }

    /// During a restart the agent retains the identity while the port is unoccupied.
    pub fn is_present(&self) -> bool {
        self.port.enabled && (self.port.occupied || self.port.device.is_some())
    }

    pub fn name(&self) -> String {
        if !self.port.enabled {
            "Off".into()
        } else if let Some(device) = &self.port.device {
            device.clone()
        } else if !self.port.occupied {
            "Empty".into()
        } else if self.port.status == PortStatus::Identifying {
            "Identifying…".into()
        } else {
            "Unknown Device".into()
        }
    }

    /// The device-kind icon for anything attached. A device the agent hasn't identified gets
    /// the unknown icon.
    pub fn kind(&self) -> Option<&'static str> {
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

    /// The one note after the device's name: what needs attention, a finished job's result or
    /// the Apple mode.
    pub fn note(&self) -> Option<Note> {
        match self.port.status {
            PortStatus::Working { .. } => {
                let prompt = self.run()?.prompt()?;
                Some(Note {
                    detail: Some(prompt.instruction().into()),
                    ..Note::new(waiting_title(prompt))
                })
            }
            PortStatus::WaitingForImage | PortStatus::Restarting | PortStatus::EnteringDfu => None,
            PortStatus::Finished { kind, outcome } => {
                let run = self.run()?;
                let title = outcome_title(kind, outcome, run);
                Some(match follow_up(outcome, run) {
                    Some(step) => Note::new(&format!("{title} · {step}")),
                    None => Note::new(&title),
                })
            }
            PortStatus::Dfu | PortStatus::Recovery | PortStatus::Idle
                if self.port.mode != Some(DeviceMode::Booted) =>
            {
                self.state().map(Note::new)
            }
            _ => self.attention(),
        }
    }

    /// What the port needs, or is waiting for, before it can go on.
    pub fn attention(&self) -> Option<Note> {
        Some(match self.port.status {
            PortStatus::Off => Note {
                alert: true,
                ..Note::new(self.port.fault.as_deref()?)
            },
            PortStatus::Fault => Note {
                alert: true,
                ..Note::new(self.port.fault.as_deref().unwrap_or("Fault"))
            },
            PortStatus::WaitingForImage => Note::new("Waiting for Image"),
            PortStatus::Restarting => Note::new("Restarting"),
            PortStatus::EnteringDfu => Note::new("Entering DFU"),
            PortStatus::DfuUnconfirmed => Note::new("DFU Unconfirmed"),
            PortStatus::ContinueOnDevice => Note {
                detail: self.run().and_then(|run| {
                    run.steps
                        .iter()
                        .find(|step| step.state == StepState::OnDevice)?
                        .error
                        .clone()
                }),
                ..Note::new(if self.run().is_some_and(OperationRun::installed) {
                    "Restored · Continue on Device"
                } else {
                    "Continue on Device"
                })
            },
            PortStatus::WaitingForPower => Note::new("Waiting for Power"),
            PortStatus::NotDfuPort => Note {
                detail: Some("Move the cable to the Mac's DFU port.".into()),
                ..Note::new("Not the DFU Port")
            },
            PortStatus::WaitingForUsb | PortStatus::WaitingForDevice => Note {
                detail: Some("Turn on or unlock the device so it can be identified.".into()),
                ..Note::new(if self.port.status == PortStatus::WaitingForUsb {
                    "Waiting for USB"
                } else {
                    "Waiting for Device"
                })
            },
            PortStatus::Empty
            | PortStatus::Identifying
            | PortStatus::Working { .. }
            | PortStatus::Finished { .. }
            | PortStatus::Dfu
            | PortStatus::Recovery
            | PortStatus::Idle => return None,
        })
    }

    pub fn mark(&self) -> Mark {
        match self.port.status {
            PortStatus::Working { .. } if self.run().and_then(OperationRun::prompt).is_some() => {
                Mark::None
            }
            PortStatus::Working { percent, .. } => {
                Mark::Progress(percent.map(|percent| f64::from(percent) / 100.0))
            }
            PortStatus::WaitingForImage | PortStatus::Restarting | PortStatus::EnteringDfu => {
                Mark::Progress(None)
            }
            PortStatus::Finished {
                outcome: Outcome::Failed,
                ..
            } => Mark::Failed,
            PortStatus::Finished {
                outcome: Outcome::Unconfirmed,
                ..
            } => Mark::Unconfirmed,
            _ => Mark::None,
        }
    }

    /// The step under way, such as `Restoring 43%`.
    pub fn activity(&self) -> Option<String> {
        match self.port.status {
            PortStatus::Working { step, percent, .. } if self.mark() != Mark::None => {
                Some(working_title(step, percent))
            }
            _ => None,
        }
    }

    /// The status in a few words, as the tray menu and the row's mark say it.
    pub fn summary(&self) -> Option<String> {
        match self.port.status {
            PortStatus::Working { .. } => self
                .activity()
                .or_else(|| self.note().map(|note| note.text)),
            PortStatus::WaitingForImage | PortStatus::Restarting | PortStatus::EnteringDfu => {
                self.attention().map(|note| note.text)
            }
            _ => self.note().map(|note| note.text),
        }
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
            || self.port.serial.is_some()
            || self.ecid().is_some()
    }

    pub fn appears_in_status_menu(&self) -> bool {
        self.is_present() || !self.port.enabled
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
    Failed,
    Unconfirmed,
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
    /// The models the image serves, named as the image settings name them.
    pub models: String,
    pub build: String,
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
            models: image.map_or_else(|| fetch.version.clone(), image_device_title),
            build: fetch.build.clone(),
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

/// What a selection allows. Restore can plan a subset and explain the rest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceActions {
    pub dfu: Option<Request>,
    pub restart: Option<Request>,
    pub advance_setup: Option<Request>,
    pub revive: Option<Vec<Selection>>,
    pub restore: Option<Vec<Selection>>,
}

impl DeviceActions {
    pub fn new(rows: &[Device]) -> Self {
        let mut actions = Self::default();
        let devices: Vec<&Device> = rows.iter().filter(|device| device.is_present()).collect();
        if devices.is_empty() || !devices.iter().all(|device| device.port.occupied) {
            return actions;
        }
        if let Some(hubs) = selections(&devices) {
            if devices.iter().any(|device| device.port.restore) {
                actions.restore = Some(hubs.clone());
            }
            if devices.iter().all(|device| device.port.restore) {
                actions.revive = Some(hubs.clone());
            }
            if devices.iter().all(|device| device.port.reboot) {
                actions.restart = Some(Request::Reboot { hubs });
            }
        }
        let entering: Vec<&Device> = devices
            .iter()
            .copied()
            .filter(|device| device.port.mode != Some(DeviceMode::Dfu))
            .collect();
        if !entering.is_empty()
            && entering.iter().all(|device| device.port.dfu)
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

/// The selected hubs that have reached their host power limit, warned before a restore or
/// revive. Each names its hub when there's more than one.
pub fn power_warnings(state: &State, restore: &[Selection]) -> Vec<(Option<String>, String)> {
    state
        .hubs
        .iter()
        .filter(|hub| restore.iter().any(|selection| selection.hub == hub.serial))
        .filter(|hub| hub.shortage == Some(Shortage::Limit))
        .map(|hub| {
            let title = (state.hubs.len() > 1).then(|| hub.title.clone());
            (title, "Power limit reached.".to_owned())
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub title: &'static str,
    pub latest: bool,
}

pub struct RestoreConfirmation {
    pub planned: Vec<Planned>,
    pub skipped: Vec<String>,
}

impl RestoreConfirmation {
    /// Names the release each device was offered, so the agent installs what the choice
    /// described.
    pub fn request(&self, latest: bool) -> Request {
        Request::Restore {
            devices: self
                .planned
                .iter()
                .map(|planned| Confirmed {
                    ecid: planned.ecid.clone(),
                    build: planned
                        .offer
                        .as_ref()
                        .and_then(|offer| offer.chosen(latest))
                        .map(|release| release.build.clone()),
                })
                .collect(),
            latest,
            options: RestoreOptions::default(),
        }
    }

    /// Names the model only when one device is planned.
    pub fn title(&self) -> String {
        let subject = match self.planned.as_slice() {
            [one] => one.device.as_deref().map_or_else(
                || "this device".into(),
                |name| format!("“{}”", short_name(name)),
            ),
            planned => format!("{} devices", planned.len()),
        };
        format!("Restore {subject} to factory settings?")
    }

    pub fn message(&self) -> String {
        let mut message = String::from("This erases all data and can't be undone.");
        let several = self
            .planned
            .windows(2)
            .any(|pair| pair[0].hub != pair[1].hub);
        let describe =
            |release: &Release| format!("{} {} ({})", release.os, release.version, release.build);
        for device in &self.planned {
            message.push_str("\n\n");
            if several {
                message.push_str(&format!("{} · ", device.hub));
            }
            message.push_str(&format!("Port {} · ", device.port.number()));
            if let Some(name) = &device.device {
                message.push_str(&format!("{name} · "));
            }
            message.push_str(&device.ecid);
            message.push('\n');
            let offer = device.offer.as_ref();
            match offer {
                Some(Offer {
                    newer: true,
                    held: Some(local),
                    latest: Some(latest),
                    ..
                }) => message.push_str(&format!(
                    "Local {} · Latest {}",
                    describe(local),
                    describe(latest)
                )),
                _ => message.push_str(
                    &offer
                        .and_then(|offer| offer.chosen(false))
                        .map(describe)
                        .unwrap_or_else(|| "Release to be determined".into()),
                ),
            }
        }
        if !self.skipped.is_empty() {
            message.push_str("\n\n");
            message.push_str(&self.skipped.join("\n"));
        }
        message
    }

    pub fn choices(&self) -> Vec<Choice> {
        if !self
            .planned
            .iter()
            .any(|planned| planned.offer.as_ref().is_some_and(|offer| offer.newer))
        {
            return vec![Choice {
                title: "Restore",
                latest: false,
            }];
        }
        vec![
            Choice {
                title: "Restore with Latest Signed Releases",
                latest: true,
            },
            Choice {
                title: "Prefer Local Images and Restore",
                latest: false,
            },
        ]
    }
}

/// A model name without its qualifier, such as `MacBook Air` for `MacBook Air (13-inch, M5)`.
pub(crate) fn short_name(name: &str) -> &str {
    name.split(" (").next().unwrap_or(name)
}

pub fn power_reading(power: &PortPower) -> String {
    let (millivolts, milliamps) = (u64::from(power.millivolts), u64::from(power.milliamps));
    let current = if (1..1000).contains(&milliamps) {
        format!("{milliamps} mA")
    } else {
        format!("{} A", scaled(milliamps, 1000))
    };
    format!(
        "{}{} V {current} ({} W)",
        if power.agreement == PowerAgreement::Pd {
            ""
        } else {
            "USB-C "
        },
        scaled(millivolts, 1000),
        scaled(millivolts * milliamps, 1_000_000)
    )
}

/// `value / divisor` for a power-of-ten divisor, without trailing zeros.
fn scaled(value: u64, divisor: u64) -> String {
    let (whole, fraction) = (value / divisor, value % divisor);
    if fraction == 0 {
        return whole.to_string();
    }
    let width = divisor.ilog10() as usize;
    let digits = format!("{fraction:0width$}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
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
        StepState::Active => kind_active_title(step.kind).into(),
        StepState::Complete => kind_completed_title(step.kind).into(),
        StepState::OnDevice => "Continue on Device".into(),
        StepState::NotStarted => format!("{subject} Did Not Start"),
        StepState::Failed => format!("{subject} Failed"),
        StepState::Unconfirmed => format!("{subject} Unconfirmed"),
        StepState::Skipped => format!("{kind} Skipped"),
    }
}

pub fn is_active_restore(step: &OperationStep) -> bool {
    step.state == StepState::Active && matches!(step.kind, StepKind::Restore | StepKind::Revive)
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
        StepKind::SetRegion => "Setting Language and Region",
        StepKind::Activate => "Activating",
        StepKind::RequestEnrollment => "Requesting Enrollment",
    }
}

fn kind_completed_title(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Restore => "Restore Complete",
        StepKind::Revive => "Revive Complete",
        StepKind::CheckSetup => "Setup Checked",
        StepKind::SetRegion => "Language and Region Set",
        StepKind::Activate => "Activated",
        StepKind::RequestEnrollment => "Enrollment Requested",
    }
}

/// A step under way, such as `Restoring 43%`.
pub fn working_title(step: StepKind, percent: Option<u8>) -> String {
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
                step: StepKind::Restore | StepKind::Revive,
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

/// A finished job's result. A failed erase is the result, whatever the restore reported.
pub fn outcome_title(kind: JobKind, outcome: Outcome, run: &OperationRun) -> String {
    let erase_failed = run
        .steps
        .first()
        .is_some_and(|step| matches!(step.erase, Some(EraseVerdict::Failed { .. })));
    let (done, noun) = match kind {
        JobKind::Restore => ("Restored", "Restore"),
        JobKind::Revive => ("Revived", "Revive"),
        JobKind::AdvanceSetup => ("Setup Incomplete", "Setup"),
    };
    match (outcome, kind) {
        (Outcome::Failed, _) if erase_failed => "Erase Failed".into(),
        (Outcome::Succeeded, JobKind::AdvanceSetup) => "Setup Steps Complete".into(),
        (Outcome::Succeeded, _) => format!("{noun} Complete"),
        (Outcome::Partial, _) => done.into(),
        (Outcome::Failed, _)
            if run
                .steps
                .first()
                .is_some_and(|step| step.state == StepState::NotStarted) =>
        {
            format!("{noun} Did Not Start")
        }
        (Outcome::Failed, _) => format!("{noun} Failed"),
        (Outcome::Unconfirmed, _) => format!("{noun} Unconfirmed"),
    }
}

/// The step that didn't finish after a partial job.
pub fn follow_up(outcome: Outcome, run: &OperationRun) -> Option<String> {
    match outcome {
        Outcome::Partial => run
            .steps
            .iter()
            .find(|step| !matches!(step.state, StepState::Complete | StepState::Skipped))
            .map(state_title),
        Outcome::Succeeded | Outcome::Failed | Outcome::Unconfirmed => None,
    }
}

fn waiting_title(prompt: PairingPrompt) -> &'static str {
    match prompt {
        PairingPrompt::Trust => "Waiting for Trust",
        PairingPrompt::Unlock => "Waiting for Unlock",
    }
}

/// A job's result, or its step under way.
pub fn job_result(job: &JobRecord) -> String {
    if let Some(outcome) = job.outcome {
        return outcome_title(job.kind, outcome, &job.run);
    }
    if let Some(prompt) = job.run.prompt() {
        return waiting_title(prompt).to_owned();
    }
    job.run
        .steps
        .iter()
        .find(|step| matches!(step.state, StepState::Active | StepState::Pending))
        .map_or_else(
            || "In Progress".into(),
            |step| {
                working_title(
                    step.kind,
                    step.progress.as_ref().map(|progress| progress.percent),
                )
            },
        )
}

pub fn job_follow_up(job: &JobRecord) -> Option<String> {
    match job.outcome? {
        Outcome::Succeeded if job.run.no_changes() => Some("No changes were needed.".into()),
        Outcome::Failed | Outcome::Unconfirmed => {
            job.run.steps.iter().find_map(|s| s.error.clone())
        }
        outcome => follow_up(outcome, &job.run),
    }
}

pub fn image_title(os: &str, version: &str) -> String {
    if os.is_empty() {
        version.to_owned()
    } else {
        format!("{os} {version}")
    }
}

/// The devices an image serves, as briefly as they can be told apart.
pub fn image_device_title(image: &Image) -> String {
    let names: Vec<String> = image
        .models
        .iter()
        .map(|model| model.replace("WiFi", "Wi-Fi"))
        .collect();
    if image.os == "macOS" && names.len() != 1 {
        return "Mac".into();
    }
    let Some(first) = names.first() else {
        return image.id.clone();
    };
    match names.len() {
        1 => first.clone(),
        2 => {
            if let Some(wifi) = names.iter().find(|name| name.contains("Wi-Fi"))
                && names.contains(&wifi.replace("Wi-Fi", "Cellular"))
            {
                let family = wifi
                    .replace("(Wi-Fi, ", "(")
                    .replace(", Wi-Fi, ", ", ")
                    .replace(", Wi-Fi)", ")")
                    .replace(" (Wi-Fi)", "");
                if &family != wifi {
                    return family;
                }
            }
            format!("{} and {}", names[0], names[1])
        }
        count => format!("{first} + {} more", count - 1),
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
    fn internet_sharing_follows_the_active_port_on_its_hub() {
        let mut state = fixtures::state();
        let mut other = state.hubs[0].clone();
        other.serial = "80000000a515000f".into();
        state.hubs.push(other);
        let sharing = |state: &State| -> Vec<DeviceId> {
            devices(state)
                .iter()
                .filter(|device| device.shares_internet())
                .map(Device::id)
                .collect()
        };
        // Port 3 is active on the first hub. Port 4 is listed but inactive.
        assert_eq!(
            sharing(&state),
            [DeviceId {
                hub: "a0000000a5150010".into(),
                port: port(3)
            }]
        );
        state.sharing.as_mut().unwrap().ports.clear();
        assert!(sharing(&state).is_empty());
    }

    #[test]
    fn a_port_is_named_by_what_it_holds() {
        let mut state = fixtures::state();
        let name = |state: &State, port: usize| devices(state)[port - 1].name();
        assert_eq!(name(&state, 1), "Empty");
        assert_eq!(name(&state, 2), "MacBook Air (13-inch, M5)");
        assert_eq!(name(&state, 5), "Unknown Device");
        state.hubs[0].ports[0].occupied = true;
        state.hubs[0].ports[0].status = PortStatus::Identifying;
        assert_eq!(name(&state, 1), "Identifying…");
        state.hubs[0].ports[1].enabled = false;
        assert_eq!(name(&state, 2), "Off");
    }

    #[test]
    fn a_peripheral_can_report_a_serial_without_an_apple_mode() {
        let mut state = fixtures::state();
        let port = &mut state.hubs[0].ports[0];
        port.occupied = true;
        port.device = Some("USB JTAG/serial debug unit".into());
        port.usb = Some(iasis_api::Usb::Absent);
        assert!(!devices(&state)[0].has_identity());
        state.hubs[0].ports[0].serial = Some("A123".into());
        let device = &devices(&state)[0];
        assert!(device.has_identity());
        assert!(device.state().is_none());
    }

    #[test]
    fn a_device_the_agent_holds_keeps_its_row_while_its_port_is_unoccupied() {
        let mut state = fixtures::state();
        let port = &mut state.hubs[0].ports[3];
        port.device = Some("MacBook Neo".into());
        port.status = PortStatus::Restarting;
        port.occupied = false;
        let restarting = devices(&state)[3].clone();
        assert_eq!(restarting.name(), "MacBook Neo");
        assert!(restarting.is_present() && restarting.appears_in_status_menu());
        assert_eq!(actions(&[restarting]), DeviceActions::default());
    }

    #[test]
    fn the_ecid_reads_as_apple_configurator_shows_it() {
        let state = fixtures::state();
        assert_eq!(
            devices(&state)[1].ecid().as_deref(),
            Some("0x100000A5150007")
        );
        assert_eq!(devices(&state)[0].ecid(), None);
    }

    #[test]
    fn power_readings_mark_a_type_c_current_and_scale_their_units() {
        for (agreement, millivolts, milliamps, expected) in [
            (PowerAgreement::TypeC, 5000, 1500, "USB-C 5 V 1.5 A (7.5 W)"),
            (PowerAgreement::Pd, 20000, 780, "20 V 780 mA (15.6 W)"),
            (PowerAgreement::Pd, 20000, 2250, "20 V 2.25 A (45 W)"),
            (PowerAgreement::Pd, 20000, 0, "20 V 0 A (0 W)"),
        ] {
            let power = PortPower {
                agreement,
                millivolts,
                milliamps,
            };
            assert_eq!(power_reading(&power), expected);
        }
    }

    /// The contract's example holds a port in each status.
    #[test]
    fn a_completed_restore_keeps_its_failed_setup_step_visible() {
        let mut state = fixtures::contract();
        let job = &state.jobs[0];
        let port = &mut state.hubs[0].ports[0];
        port.mode = Some(DeviceMode::Booted);
        port.job = Some(job.id);
        port.run = Some(job.run.clone());
        port.status = PortStatus::Finished {
            kind: job.kind,
            outcome: job.outcome.unwrap(),
        };
        let list = devices(&state);
        assert_eq!(
            list[0].summary().as_deref(),
            Some("Restored · Region Failed")
        );
        assert_eq!(
            list[0].run().unwrap().steps[2].error.as_deref(),
            Some("The device does not support the requested region")
        );
    }

    #[test]
    fn a_row_says_what_the_agents_status_means() {
        let mut state = fixtures::contract();
        let text = |text: &str| Some(text.to_owned());
        let shown: Vec<(Option<String>, Mark)> = devices(&state)
            .iter()
            .map(|device| (device.summary(), device.mark()))
            .collect();
        assert_eq!(
            shown,
            [
                (text("Restoring 42%"), Mark::Progress(Some(0.42))),
                (None, Mark::None),
                (text("Overcurrent"), Mark::None),
                (text("Waiting for USB"), Mark::None),
                (text("Overcurrent"), Mark::None),
                (text("Waiting for Image"), Mark::Progress(None)),
                (text("Restarting"), Mark::Progress(None)),
                (text("Entering DFU"), Mark::Progress(None)),
                (text("DFU Unconfirmed"), Mark::None),
                (text("Restored · Continue on Device"), Mark::None),
                (None, Mark::None),
                (text("Waiting for Power"), Mark::None),
                (text("Not the DFU Port"), Mark::None),
                (text("Waiting for Device"), Mark::None),
                (text("Recovery"), Mark::None),
                // A booted device has nothing to say.
                (None, Mark::None),
                (text("DFU"), Mark::None),
                (None, Mark::None),
                (None, Mark::None),
                (None, Mark::None),
            ]
        );
        let list = devices(&state);
        for device in list
            .iter()
            .filter(|d| matches!(d.mark(), Mark::Progress(_)))
        {
            assert!(device.note().is_none());
        }
        assert!(list[2].note().is_some_and(|fault| fault.alert));
        assert_eq!(
            list[19].port.downstream_hub.as_ref(),
            Some(&state.hubs[1].serial)
        );
        assert!(list[4].note().is_some_and(|fault| fault.alert));
        assert_eq!(
            list[9].note().and_then(|note| note.detail).as_deref(),
            Some("Choose a Wi-Fi network on the device")
        );
        let names: Vec<String> = [4, 10, 13].map(|index| list[index].name()).into();
        assert_eq!(names, ["Off", "Empty", "Apple Device"]);
        assert_eq!(usb_title(&list[3].port), None);
        assert_eq!(
            usb_title(&list[13].port).as_deref(),
            Some("USB 2 (480 Mb/s) · Debug USB")
        );
        let instruction = list[13].attention().unwrap().detail;
        assert!(instruction.is_some());
        assert_eq!(instruction, list[3].attention().unwrap().detail);
        let icons = [4, 10, 13].map(|index| list[index].kind());
        assert_eq!(icons, [None, None, Some(UNKNOWN_ICON)]);
        assert_eq!(list[13].state(), None);
        assert_eq!(
            usb_title(&list[16].port).as_deref(),
            Some("USB 2 (480 Mb/s) · Debug USB")
        );
        // Another hub on a port shows as itself.
        assert_eq!(
            (list[19].name(), list[19].kind()),
            ("Bench B".to_owned(), Some("tools.iasis-symbolic"))
        );

        // Any device that answers the hub but not USB needs attention, whatever its kind.
        state.hubs[0].ports[3].kind = Some(DeviceKind::MacBook);
        assert_eq!(devices(&state)[3].summary(), text("Waiting for USB"));
        state.hubs[3].ports[1].mode = Some(DeviceMode::PortDfu);
        assert_eq!(devices(&state)[16].summary(), text("Port DFU"));
    }

    #[test]
    fn the_job_list_shows_each_result_and_what_it_left_undone() {
        let mut state = fixtures::contract();
        let shown: Vec<(String, Option<String>)> = state
            .jobs
            .iter()
            .map(|job| (job_result(job), job_follow_up(job)))
            .collect();
        let row = |result: &str, follow_up: Option<&str>| {
            (result.to_owned(), follow_up.map(str::to_owned))
        };
        assert_eq!(
            shown,
            [
                row("Restored", Some("Region Failed")),
                row("Setup Steps Complete", None),
                row("Restoring 42%", None),
                row("Revive Unconfirmed", Some("The device disconnected")),
                row("Erase Failed", None),
            ]
        );

        let mut checking = state.jobs[1].clone();
        for step in &mut checking.run.steps[1..] {
            step.state = StepState::Skipped;
        }
        assert_eq!(job_result(&checking), "Setup Steps Complete");
        let mut waiting = state.jobs[2].clone();
        waiting.run.steps[0].state = StepState::Pending;
        waiting.run.steps[0].progress = None;
        state.hubs[0].ports[0].status = PortStatus::Working {
            step: StepKind::Restore,
            percent: None,
            finish_at: None,
        };
        for (prompt, title, instruction) in [
            (
                PairingPrompt::Trust,
                "Waiting for Trust",
                "Tap Trust on the device.",
            ),
            (
                PairingPrompt::Unlock,
                "Waiting for Unlock",
                "Unlock the device.",
            ),
        ] {
            waiting.run.steps[0].prompt = Some(prompt);
            state.hubs[0].ports[0].run = Some(waiting.run.clone());
            let list = devices(&state);
            assert_eq!(job_result(&waiting), title);
            assert_eq!(list[0].summary().as_deref(), Some(title));
            let note = list[0].note().unwrap();
            assert_eq!(note.text, title);
            assert_eq!(note.detail.as_deref(), Some(instruction));
            assert_eq!(list[0].mark(), Mark::None);
            assert!(restore_finishes(&list).is_empty());
        }

        let mut failed = state.jobs[4].clone();
        failed.run.steps[0].erase = None;
        assert_eq!(job_result(&failed), "Restore Failed");
        let mut restored = state.jobs[0].clone();
        restored.outcome = Some(Outcome::Succeeded);
        restored.run.steps.truncate(1);
        assert_eq!(job_follow_up(&restored), None);
        restored.run.steps[0].erase = Some(EraseVerdict::Unconfirmed);
        assert_eq!(job_follow_up(&restored), None);
    }

    #[test]
    fn only_an_active_restore_reports_its_percent() {
        let state = fixtures::state();
        let mut run = devices(&state)[2].port.run.clone().unwrap();
        assert_eq!(
            active_restore_progress(&run.steps[0]).map(|progress| progress.percent),
            Some(43)
        );
        for finished in [StepState::Failed, StepState::Complete] {
            run.steps[0].state = finished;
            assert!(active_restore_progress(&run.steps[0]).is_none());
        }
    }

    #[test]
    fn the_estimate_is_the_last_finish_while_every_active_restore_has_one() {
        let mut state = fixtures::state();
        let remaining =
            |state: &State, now| minutes_remaining(restore_finishes(&devices(state)), now);
        let working = |step, finish_at| PortStatus::Working {
            step,
            percent: Some(0),
            finish_at,
        };
        // The iPad's restore is due at 1000 s and a Mac's revive at 1090 s.
        state.hubs[0].ports[2].status = working(StepKind::Restore, Some(at(1000)));
        state.hubs[0].ports[3].status = working(StepKind::Revive, Some(at(1090)));
        assert_eq!(remaining(&state, at(935)), Some(3));
        assert_eq!(remaining(&state, at(999)), Some(2));
        assert_eq!(remaining(&state, at(1000)), None);

        // A restore with no estimate makes the whole estimate unknown.
        state.hubs[0].ports[1].status = working(StepKind::Restore, None);
        assert!(remaining(&state, at(935)).is_none());

        // Setup steps and finished restores leave the estimate. Under a minute reads as zero.
        state.hubs[0].ports[1].status = working(StepKind::SetRegion, None);
        state.hubs[0].ports[2].status = PortStatus::Finished {
            kind: JobKind::Restore,
            outcome: Outcome::Succeeded,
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
        other.serial = "80000000a515000f".into();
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
                    hub: "a0000000a5150010".into(),
                    session: 77,
                    targets: targets.clone()
                },
                Selection {
                    hub: "80000000a515000f".into(),
                    session: 9,
                    targets
                },
            ])
        );
        let mixed = actions(&on(&state, &[3, 4]));
        assert!(mixed.restore.is_some() && mixed.revive.is_none());
        let ready = actions(&on(&state, &[2, 4]));
        assert_eq!(ready.restore, ready.revive);
        state.hubs[1].session = None;
        assert!(actions(&on(&state, &[2, 4])).restore.is_none());
    }

    #[test]
    fn a_restore_offers_the_latest_release_only_when_it_is_newer_than_the_held_one() {
        let release = |version: &str, build: &str| Release {
            os: "macOS".into(),
            version: version.into(),
            build: build.into(),
            bytes: 25_600_000_000,
        };
        let (newest, older) = (release("27.2.1", "26B131"), release("26.6", "25G80"));
        let offer = |held: &Release| Offer {
            latest: Some(newest.clone()),
            held: Some(held.clone()),
            problem: None,
            newer: *held != newest,
        };
        let planned = |number: u8, ecid: &str, offer: Offer| Planned {
            ecid: ecid.into(),
            hub: "a0000000a5150010".into(),
            port: port(number),
            device: None,
            offer: Some(offer),
        };
        let mut plan = vec![
            planned(2, "00100000a5150007", offer(&newest)),
            planned(
                4,
                "00020000a5150009",
                Offer {
                    latest: Some(newest.clone()),
                    ..Offer::default()
                },
            ),
        ];
        let confirm = |planned: &[Planned]| RestoreConfirmation {
            planned: planned.to_vec(),
            skipped: vec![],
        };
        let mut partial = confirm(&plan);
        partial
            .skipped
            .push("Skipped port 5. The device disconnected.".into());
        assert!(partial.message().contains("Skipped port 5."));
        assert!(partial.message().contains("Port 2 · 00100000a5150007"));
        assert!(partial.message().contains("macOS 27.2.1 (26B131)"));
        assert_eq!(partial.request(false), confirm(&plan).request(false));
        let latest_flags = |planned: &[Planned]| -> Vec<bool> {
            confirm(planned)
                .choices()
                .iter()
                .map(|choice| choice.latest)
                .collect()
        };
        assert_eq!(latest_flags(&plan), [false]);

        plan[0].offer = Some(offer(&older));
        assert_eq!(latest_flags(&plan), [true, false]);
        let builds = |latest| -> Vec<Option<String>> {
            let Request::Restore { devices, .. } = confirm(&plan).request(latest) else {
                panic!("expected a restore");
            };
            devices.into_iter().map(|device| device.build).collect()
        };
        let build = |build: &str| Some(build.to_owned());
        assert_eq!(builds(true), [build("26B131"), build("26B131")]);
        assert_eq!(builds(false), [build("25G80"), build("26B131")]);
        plan[0].offer = Some(Offer {
            problem: Some("no route".into()),
            ..Offer::default()
        });
        assert_eq!(latest_flags(&plan), [false]);

        assert_eq!(
            confirm(&plan).request(true),
            Request::Restore {
                devices: vec![
                    Confirmed {
                        ecid: "00100000a5150007".into(),
                        build: None,
                    },
                    Confirmed {
                        ecid: "00020000a5150009".into(),
                        build: Some("26B131".into()),
                    },
                ],
                latest: true,
                options: RestoreOptions::default(),
            }
        );
        assert_eq!(
            confirm(&plan[..1]).title(),
            "Restore this device to factory settings?"
        );
        plan[0].device = Some("MacBook Air (13-inch, M5)".into());
        let one = confirm(&plan[..1]);
        assert_eq!(
            one.request(false),
            Request::Restore {
                devices: vec![Confirmed {
                    ecid: "00100000a5150007".into(),
                    build: None,
                }],
                latest: false,
                options: RestoreOptions::default(),
            }
        );
        assert_eq!(one.title(), "Restore “MacBook Air” to factory settings?");
        assert_eq!(
            confirm(&plan).title(),
            "Restore 2 devices to factory settings?"
        );
    }

    #[test]
    fn actions_require_every_selected_device() {
        let mut state = fixtures::state();
        let hub = "a0000000a5150010";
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
            Some(Request::Reboot {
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
        assert_eq!(offered.restore.unwrap()[0].targets.len(), 2);
        assert!(offered.revive.is_none() && offered.advance_setup.is_none());
        assert_eq!(
            offered.dfu,
            Some(Request::Dfu {
                hubs: selections(&[&devices(&state)[3]]).unwrap()
            })
        );
        state.hubs[0].ports[3].dfu = false;
        for mode in [DeviceMode::Dfu, DeviceMode::PortDfu] {
            state.hubs[0].ports[3].mode = Some(mode);
            assert!(actions(&chosen(&state)).dfu.is_none());
        }
        state.hubs[0].ports[3].dfu = true;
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

    #[test]
    fn a_power_warning_names_its_hub_only_among_several() {
        let mut state = fixtures::state();
        state.hubs[0].shortage = Some(Shortage::Limit);
        let mut cart = state.hubs[0].clone();
        cart.serial = "80000000a515000f".into();
        cart.title = "Cart".into();
        let mut spare = cart.clone();
        spare.serial = "spare".into();
        spare.title = "Spare".into();
        state.hubs.extend([cart, spare]);
        let selection = |hub: &str| Selection {
            hub: hub.into(),
            session: 77,
            targets: Vec::new(),
        };
        assert_eq!(
            power_warnings(
                &state,
                &[selection("80000000a515000f"), selection("a0000000a5150010")]
            ),
            [
                (Some("Repair Bench".into()), "Power limit reached.".into()),
                (Some("Cart".into()), "Power limit reached.".into()),
            ]
        );
        state.hubs.truncate(1);
        assert_eq!(
            power_warnings(&state, &[selection("a0000000a5150010")]),
            [(None, "Power limit reached.".into())]
        );
        // A hub with no power for any port has nothing for a restore to share.
        state.hubs[0].shortage = Some(Shortage::NoPower);
        assert_eq!(power_warnings(&state, &[selection("a0000000a5150010")]), []);
    }

    #[test]
    fn image_titles_distinguish_device_models() {
        let images = fixtures::state().images.images;
        assert_eq!(image_device_title(&images[0]), "Mac");
        let mut ipad = images[1].clone();
        assert_eq!(image_device_title(&ipad), "iPad (Wi-Fi, 10th generation)");
        ipad.models.push("iPad (Cellular, 10th generation)".into());
        assert_eq!(image_device_title(&ipad), "iPad (10th generation)");
        ipad.models = vec![
            "iPad (WiFi, 9th generation)".into(),
            "iPad (Cellular, 10th generation)".into(),
        ];
        let title = image_device_title(&ipad);
        assert!(title.contains("9th generation") && title.contains("10th generation"));
    }
}
